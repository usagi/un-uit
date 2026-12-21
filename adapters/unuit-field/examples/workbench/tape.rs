//! Semantic trace, scoped to a trial epoch. No raw key events, text or host invocation.
use super::*;
use std::{collections::BTreeMap, path::Path};
#[derive(Default)]
pub(super) struct Tape {
	pub tabs: BTreeMap<Id, Id>,
	values: BTreeMap<Id, i64>,
	steps: Vec<String>,
	overflow: bool,
}
impl Tape {
	pub fn read(&self, n: &Node) -> i64 {
		self.values.get(&n.id).copied().unwrap_or_else(|| {
			if matches!(n.kind, Text | Search | CaptionInput) {
				n.label.chars().count() as i64
			} else if n.data() {
				n.initial().unwrap_or(0).into()
			} else {
				n.value
			}
		})
	}
	pub fn view(&self, d: &Document, key: &str) -> String {
		let Some(n) = d.target(key) else {
			return format!("未接続    {key}");
		};
		let value = self.read(n);
		if n.data() {
			return n
				.rows
				.iter()
				.find(|r| i64::from(r.id) == value)
				.map_or("—".into(), |r| format!("{}    {}", r.name, r.detail));
		}
		match n.kind {
			Check => if value == 1 { "ON" } else { "OFF" }.into(),
			Text | Search | CaptionInput => format!("{value} 文字"),
			_ => format!("{value} %"),
		}
	}
	fn push(&mut self, n: &Node, op: &str, v: i64) -> String {
		if self.steps.len() >= 4096 {
			self.overflow = true;
			return "記録上限   /   初期化してください".into();
		}
		let line = format!("{op}\t{}\t{}\t{}\t{}\t{v}", n.group, n.id, n.kind.tag(), n.link);
		let label = format!("● {}    /    {op}    #{}    {}    →    {v}", self.steps.len() + 1, n.id, n.link);
		self.steps.push(line);
		label
	}
	pub fn tab(&mut self, n: &Node) -> String {
		self.tabs.insert(n.group, n.id);
		self.push(n, "tab", 0)
	}
	pub fn observe(&mut self, d: &Document, f: &Form<Id>, out: Outcome<Id>) -> Option<String> {
		let id = match out {
			Outcome::Toggled(id, _) | Outcome::Changed(id) | Outcome::Activate(id) | Outcome::Submit(id) => id,
			_ => return None,
		};
		let n = d.nodes.iter().find(|n| n.id == id && n.enabled)?;
		if matches!(n.kind, Action | Primary) {
			let target = if let Some((_, key)) = n.link.split_once('@') {
				let Some(field) = d.target(key) else {
					return Some(format!("未解決または重複   {key}"));
				};
				if field.data() && self.read(field) == 0 {
					return Some("選択なし".into());
				}
				self.read(field)
			} else {
				0
			};
			return Some(self.push(n, "command", target));
		}
		let v = match n.kind {
			Text | Search | CaptionInput => {
				self.values.insert(id, f.field(id)?.value().chars().count() as i64);
				return Some("テキストは記録対象外".into());
			}
			Check => i64::from(f.checked(id)?),
			Numeric | Slider => f.number(id)?.display_value(f.field(id)?.value()),
			_ => i64::from(f.selected(id)?),
		};
		self.values.insert(id, v);
		Some(self.push(n, "set", v))
	}
	fn encode(&self) -> Result<String, String> {
		if self.overflow || self.steps.is_empty() {
			return Err("記録なし、または4096件超過".into());
		}
		Ok(format!("UNUIT-TRACE\t1\t{}\n{}\n", self.steps.len(), self.steps.join("\n")))
	}
	pub fn check(&self, doc: &Document, save: bool) -> Result<String, String> {
		let s = self.encode()?;
		let count = replay(doc, &s)?;
		if save {
			let path = document::save(Path::new("."), ".trace", &s).map_err(|e| e.to_string())?;
			Ok(format!("{count} 件一致   /   {}", path.display()))
		} else {
			Ok(format!("再生一致   /   {count} 件"))
		}
	}
}
fn replay(doc: &Document, s: &str) -> Result<usize, String> {
	trial::validate(doc)?;
	let mut lines = s.lines();
	let count = lines
		.next()
		.and_then(|h| h.strip_prefix("UNUIT-TRACE\t1\t"))
		.and_then(|n| n.parse::<usize>().ok())
		.filter(|n| (1..=4096).contains(n))
		.ok_or("invalid trace header")?;
	if !s.ends_with('\n') || lines.clone().count() != count {
		return Err("incomplete trace".into());
	}
	let mut forms = BTreeMap::new();
	let mut t = Tape::default();
	for (i, line) in lines.enumerate() {
		let err = format!("step {} diverged", i + 1);
		let parts: Vec<_> = line.split('\t').collect();
		if parts.len() != 6 {
			return Err(err);
		}
		let id: Id = parts[2].parse().map_err(|_| err.clone())?;
		let v: i64 = parts[5].parse().map_err(|_| err.clone())?;
		let n = doc.nodes.iter().find(|n| n.id == id && n.enabled).ok_or(&err)?;
		let mut child = n;
		while child.group != 0 {
			let parent = doc.get(child.group);
			if parent.link == "tabs"
				&& !(parts[0] == "tab" && child.id == id)
				&& t.tabs
					.get(&parent.id)
					.copied()
					.or_else(|| doc.nodes.iter().find(|c| c.group == parent.id && c.kind == Group).map(|c| c.id))
					!= Some(child.id)
			{
				return Err(err);
			}
			child = parent
		}
		if n.kind == Group {
			if n.group == 0 || doc.get(n.group).link != "tabs" {
				return Err(err);
			}
			t.tab(n);
		} else {
			let f = forms.entry(n.group).or_insert_with(|| doc.form(n.group, false));
			let out = match n.kind {
				Action | Primary | Check => f.activate(id),
				Numeric | Slider => {
					let e = f.field_mut(id).ok_or(&err)?;
					e.clear();
					e.insert(&v.to_string()).map_err(|_| &err)?;
					f.commit_number(id).map_err(|_| &err)?;
					Outcome::Changed(id)
				}
				Text | Search | CaptionInput => return Err(err),
				_ => f.click(Hit {
					id,
					item: Some(v.try_into().map_err(|_| &err)?),
				}),
			};
			t.observe(doc, f, out);
		}
		if t.steps.len() != i + 1 || t.steps[i] != line {
			return Err(err);
		}
	}
	Ok(count)
}
pub fn cli() -> native::Result<()> {
	use std::io::Read;
	let args: Vec<_> = std::env::args_os().skip(2).collect();
	let [doc, file] = args.as_slice() else {
		return Err("--replay DOC TRACE".into());
	};
	let (d, _) = document::read_file(Path::new(doc))?;
	let mut s = String::new();
	std::fs::File::open(file)?.take(1_000_001).read_to_string(&mut s)?;
	println!("{} steps matched", replay(&d, &s)?);
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn stable_command_target_and_no_free_text() {
		let mut d = Studio::new().doc;
		d.selected = 102;
		d.current_mut().link = "gain".into();
		d.selected = 103;
		d.current_mut().link = "preview@gain".into();
		let mut f = d.form(1, false);
		let mut t = Tape::default();
		f.field_mut(101).unwrap().insert("private").unwrap();
		t.observe(&d, &f, Outcome::Changed(101));
		f.field_mut(102).unwrap().clear();
		f.field_mut(102).unwrap().insert("85").unwrap();
		f.commit_number(102).unwrap();
		t.observe(&d, &f, Outcome::Changed(102));
		let event = f.activate(103);
		t.observe(&d, &f, event);
		let s = t.encode().unwrap();
		assert!(!s.contains("private"));
		assert_eq!(replay(&d, &s), Ok(2));
		for bad in [
			s.replace("@gain\t85", "@gain\t84"),
			s.trim_end().to_string(),
			s.replace("slider", "number"),
			s.replace("set\t1", "set\t2"),
		] {
			assert!(replay(&d, &bad).is_err())
		}
		d.current_mut().enabled = false;
		assert!(replay(&d, &s).is_err());
		d.current_mut().link = "preview@absent".into();
		assert!(trial::validate(&d).is_err())
	}
	#[test]
	fn tab_routes_reject_hidden_actions() {
		let mut d = Studio::new().doc;
		let mut root = Node::new(3, Group, "Tabs", 0);
		root.link = "tabs".into();
		d.nodes.push(root);
		for id in [1, 2] {
			d.selected = id;
			d.current_mut().group = 3
		}
		let mut tape = Tape::default();
		tape.tab(d.get(2));
		let mut f = d.form(1, false);
		let e = f.activate(103);
		tape.observe(&d, &f, e);
		assert!(replay(&d, &tape.encode().unwrap()).is_err());
		tape.steps.pop();
		tape.tab(d.get(1));
		tape.observe(&d, &f, e);
		assert_eq!(replay(&d, &tape.encode().unwrap()), Ok(3))
	}
	#[cfg(feature = "data")]
	#[test]
	fn edit_rows_and_detect_retargeting() {
		let mut m = Studio::new();
		m.dispatch(Edit::Action(22)).unwrap();
		let id = m.doc.selected;
		let mut f = inspector(&m, None).unwrap();
		links::edit(&mut m, &mut f, 30);
		links::edit(&mut m, &mut f, 305);
		let added = m.doc.current().rows[2].id;
		assert!(added > 2);
		links::edit(&mut m, &mut f, 307);
		assert_eq!(m.doc.current().rows[1].id, added);
		let s = m.doc.encode(m.next);
		let (mut d, _) = Document::parse(&s).unwrap();
		assert_eq!(m.doc.source(), d.source());
		assert!(Document::parse(&s.replace(&format!("@\t{added}\t"), "@\t1\t")).is_none());
		let mut f = d.form(1, false);
		let e = f.click(Hit { id, item: Some(added) });
		let mut t = Tape::default();
		t.observe(&d, &f, e);
		let trace = t.encode().unwrap();
		d.selected = id;
		d.current_mut().rows.swap(1, 2);
		assert_eq!(replay(&d, &trace), Ok(1));
		d.current_mut().rows.pop();
		assert!(replay(&d, &trace).is_err());
		d.current_mut().rows.clear();
		assert!(d.form(1, false).records(id).unwrap().is_empty());
		m.history(false);
		assert_eq!(m.doc.current().rows[2].id, added);
		m.history(true);
		assert_eq!(m.doc.current().rows[1].id, added);
		m.dispatch(Edit::Action(23)).unwrap();
		m.doc.current_mut().rows[1].detail = "2".into();
		assert!(Document::parse(&m.doc.encode(m.next)).is_none())
	}
}
