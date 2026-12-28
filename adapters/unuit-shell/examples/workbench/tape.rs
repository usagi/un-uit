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
	let mut page = Playback::default();
	let (count, lines) = trace(s, "UNUIT-TRACE\t1\t")?;
	for (i, line) in lines.enumerate() {
		page.step(doc, line, false).map_err(|_| format!("step {} diverged", i + 1))?;
	}
	Ok(count)
}
fn trace<'a>(s: &'a str, prefix: &str) -> Result<(usize, std::str::Lines<'a>), String> {
	let mut lines = s.lines();
	let count = lines
		.next()
		.and_then(|h| h.strip_prefix(prefix))
		.and_then(|n| n.parse::<usize>().ok())
		.filter(|n| (1..=4096).contains(n))
		.ok_or("invalid trace header")?;
	if !s.ends_with('\n') || lines.clone().count() != count {
		return Err("incomplete trace".into());
	}
	Ok((count, lines))
}

#[derive(Default)]
struct Playback {
	forms: BTreeMap<Id, Form<Id>>,
	tape: Tape,
}
impl Playback {
	fn step(&mut self, doc: &Document, line: &str, project: bool) -> Result<Option<Id>, String> {
		let forms = &mut self.forms;
		let t = &mut self.tape;
		let err = String::from("operation diverged");
		let parts: Vec<_> = line.split('\t').collect();
		if parts.len() != 6 {
			return Err(err);
		}
		let id: Id = parts[2].parse().map_err(|_| err.clone())?;

		let n = doc.nodes.iter().find(|n| n.id == id).ok_or(&err)?;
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
		if parts[1] != n.group.to_string() || parts[3] != n.kind.tag() || parts[4] != n.link {
			return Err(err);
		}
		if project && parts[0] == "expect" && !matches!(n.kind, Action | Primary | Group | Text | Search | CaptionInput) {
			let f = forms.entry(n.group).or_insert_with(|| doc.form(n.group, false));
			let actual = match n.kind {
				Check => i64::from(f.checked(id).ok_or(&err)?),
				Numeric | Slider => f.number(id).ok_or(&err)?.display_value(f.field(id).ok_or(&err)?.value()),
				_ => i64::from(f.selected(id).unwrap_or(0)),
			};
			if actual != t.read(n) || actual.to_string() != parts[5] {
				return Err(format!("state mismatch #{id}"));
			}
			return Ok(None);
		}
		// Explicit model stimuli, never execute host code or infer permissions from labels.
		if project && matches!(parts[0], "disable" | "running" | "ready" | "blocked") {
			use unuit_ui::commands::{Entry, State};
			if !matches!(n.kind, Action | Primary) || parts[5].trim().is_empty() {
				return Err(err);
			}
			let f = forms.entry(n.group).or_insert_with(|| doc.form(n.group, false));
			if parts[0] == "blocked" {
				if f.click(Hit { id, item: None }) != Outcome::Consumed
					|| f.focus_on(id)
					|| f.intent(Intent::Invoke(id)) != Outcome::Consumed
					|| f.enabled(id)
					|| f.command_reason(id) != Some(parts[5])
					|| f.current_notice() != Some((Severity::Info, parts[5]))
				{
					return Err(format!("block or reason mismatch #{id}"));
				}
			} else {
				let mut entry = Entry::new(id, n.label.clone(), ());
				entry.state = match parts[0] {
					"disable" => State::Disabled(parts[5].to_owned().into()),
					"running" => State::Running(parts[5].to_owned().into()),
					"ready" if parts[5] == "-" && n.enabled => State::Ready,
					_ => return Err(err),
				};
				if !entry.sync(f) {
					return Err(err);
				}
			}
			return Ok(None);
		}
		if !n.enabled {
			return Err(err);
		}
		let v: i64 = parts[5].parse().map_err(|_| err.clone())?;
		let before = t.steps.len();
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

		if t.steps.len() != before + 1 || t.steps[before] != line {
			return Err(err);
		}
		Ok((parts[0] == "command").then_some(id))
	}
}

/// UNAPP-TRACE 1 adds source and expected destination page names before
/// each six-column trace step. Use the same name twice for in-place actions.
/// Model events disable/running/ready use the last column for a reason or "-";
/// blocked and expect assert the displayed reason and retained value respectively.
#[cfg(test)]
fn replay_project(p: &project::Project, s: &str) -> Result<usize, String> {
	replay_observed(p, s, None)
}

/// With evidence, each model change must match a real observation in order.
/// No missing, stale, unmatched or trailing records are allowed.
fn replay_observed(p: &project::Project, s: &str, evidence: Option<&str>) -> Result<usize, String> {
	if evidence.is_some_and(|v| !v.ends_with('\n')) {
		return Err("incomplete gate evidence".into());
	}
	let mut records = evidence.map(str::lines);
	let mut revisions = BTreeMap::new();
	p.check()?;
	let (count, lines) = trace(s, "UNAPP-TRACE\t1\t")?;
	let mut pages = BTreeMap::new();
	let mut at = 0usize;
	for (i, line) in lines.enumerate() {
		let page = &p.pages[at];
		let err = |msg: &str| format!("step {} [{}] {msg}", i + 1, page.name);
		let mut parts = line.splitn(3, '\t');
		if parts.next() != Some(page.name.as_str()) {
			return Err(err("unexpected source"));
		}
		let dest = parts.next().ok_or_else(|| err("missing destination"))?;
		let op = parts.next().ok_or_else(|| err("missing operation"))?;
		if let Some(rows) = &mut records {
			let step: Vec<_> = op.split('\t').collect();
			if let [kind, _, id, _, link, reason] = step.as_slice()
				&& matches!(*kind, "ready" | "disable" | "running")
			{
				let row = rows.next().ok_or_else(|| err("missing gate observation"))?;
				let data: Vec<_> = row.split('\t').collect();
				let ["UNUIT-GATE", "1", source, key, command, revision, state, why] = data.as_slice() else {
					return Err(err("invalid gate observation"));
				};
				if *source != page.name || key != id || command != link || state != kind || why != reason {
					return Err(err("observed command state or reason differs"));
				}
				let rev = revision.parse::<u64>().map_err(|_| err("invalid revision"))?;
				if revisions.insert((at, *key), rev).is_some_and(|last| last >= rev) {
					return Err(err("stale gate observation"));
				}
			}
		}
		let run = pages.entry(at).or_insert_with(Playback::default);
		if let Some(id) = run.step(&page.document, op, true).map_err(|e| err(&e))? {
			let a = p
				.actions
				.iter()
				.find(|a| a.source == at && a.id == id)
				.ok_or_else(|| err("missing command"))?;
			if let Some(next) = a.target {
				for f in run.forms.values_mut() {
					f.set_active(false);
				}
				at = next;
				if let Some(entered) = pages.get_mut(&at) {
					for f in entered.forms.values_mut() {
						f.set_active(true)
					}
				}
			}
		}
		if p.pages[at].name != dest {
			return Err(err("unexpected destination"));
		}
	}
	if records.is_some_and(|mut rows| rows.next().is_some()) {
		return Err("unused gate observations".into());
	}
	Ok(count)
}
pub fn cli() -> native::Result<()> {
	use std::io::Read;
	let args: Vec<_> = std::env::args_os().skip(2).collect();
	let (doc, file, observed) = match args.as_slice() {
		[doc, file] => (doc, file, None),
		[doc, file, flag, log] if flag == "--observed" && Path::new(doc).extension().is_some_and(|e| e == "unapp") => {
			(doc, file, Some(log))
		}
		_ => return Err("--replay DOC TRACE [--observed GATES]".into()),
	};
	let read = |file: &std::ffi::OsString| -> native::Result<String> {
		let mut s = String::new();
		std::fs::File::open(file)?.take(1_000_001).read_to_string(&mut s)?;
		if s.len() > 1_000_000 {
			return Err("trace too large".into());
		}
		Ok(s)
	};
	let path = Path::new(doc);
	let s = read(file)?;
	let steps = if path.extension().is_some_and(|e| e == "unapp") {
		replay_observed(
			&project::Project::load(path, false)?,
			&s,
			observed.map(read).transpose()?.as_deref(),
		)?
	} else {
		replay(&document::read_file(path)?.0, &s)?
	};
	println!("{steps} steps matched");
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

/// Exercise isolated, real forms without invoking a product command or logging drafts.
/// F12 is a temporary probe binding, not a proposed product shortcut.
pub(super) fn audit_routes(doc: &Document) -> Result<usize, String> {
	use unuit_ui::{Chord, Command, Intent, Outcome::*};
	use winit::keyboard::{KeyCode, NamedKey, PhysicalKey};
	trial::validate(doc)?;
	let mut count = 0;
	let mut gates = BTreeMap::new();
	for n in &doc.nodes {
		let id = n.id;
		let mut check = |route: &str, ok: bool| {
			count += 1;
			if ok {
				Ok(())
			} else {
				Err(format!("#{id} 操作経路 {route} が宣言と不一致"))
			}
		};
		match n.kind {
			Group if doc.children(id).next().is_some() => {
				let mut f = doc.form(id, false);
				let mut order: Vec<_> = doc.children(id).filter(|c| c.enabled && f.enabled(c.id)).map(|c| c.id).collect();
				for reverse in [false, true] {
					f.clear_focus();
					let label = if reverse { "Shift+Tab" } else { "Tab" };
					if order.is_empty() {
						check(label, f.intent(Intent::Tab { reverse }) == Consumed)?;
					}
					for &next in order.iter().chain(order.first()) {
						check(
							&format!("{label} → #{next}"),
							f.intent(Intent::Tab { reverse }) == Focus(Some(next)),
						)?;
					}
					order.reverse();
				}
			}
			Action | Primary => {
				if !n.link.is_empty()
					&& let Some((other, enabled)) = gates.insert((n.group, &n.link), (id, n.enabled))
				{
					check(&format!("同一コマンド #{other} の有効条件"), enabled == n.enabled)?;
				}
				let mut f = doc.form(n.group, false);
				let code = KeyCode::F12;
				f.shortcut(id, None, Command::Activate, Some(Chord::physical(code, Default::default())))
					.map_err(|_| format!("#{id} shortcut"))?;
				let press = |f: &mut Form<Id>, repeat| {
					f.dispatch_shortcut(
						&winit::keyboard::Key::Named(NamedKey::F12),
						PhysicalKey::Code(code),
						Default::default(),
						repeat,
					)
				};
				for enabled in [true, false] {
					if enabled && !n.enabled {
						continue;
					}
					if !enabled {
						f.set_enabled(id, false);
					}
					let expected = if enabled { Activate(id) } else { Consumed };
					check("click", f.click(Hit { id, item: None }) == expected)?;
					check("focus", f.focus_on(id) == enabled)?;
					if enabled {
						check("Enter", f.key(unuit_ui::Key::Enter, false, false) == expected)?;
					}
					check("command", f.intent(Intent::Invoke(id)) == expected)?;
					check("shortcut", press(&mut f, false) == expected)?;
					check("repeat", press(&mut f, true) == Consumed)?;
				}
			}
			Text | Search | CaptionInput if n.enabled => {
				let mut f = doc.form(n.group, false);
				check("focus", f.focus_on(id))?;
				let field = f.field_mut(id).ok_or_else(|| format!("#{id} field"))?;
				let before = field.value().to_owned();
				field.insert("x").map_err(|_| format!("#{id} insert"))?;
				let after = field.value().to_owned();
				field.preedit("仮", None).map_err(|_| format!("#{id} preedit"))?;
				for op in [Intent::Escape, Intent::Undo, Intent::Redo, Intent::Tab { reverse: false }] {
					check("IME", f.intent(op) == Consumed && f.composing())?;
				}
				f.field_mut(id).unwrap().preedit("", None).map_err(|_| format!("#{id} cancel"))?;
				use unuit_ui::dialog::{Dialog, Routed};
				let mut h = native::Host::<Id>::default();
				h.open(&mut f, Dialog::new(id, "", Form::new([Control::button(id)]).unwrap()));
				check(
					"modal Undo",
					h.intent(&mut f, Intent::Undo)
						== Routed::Modal {
							dialog: id,
							outcome: Consumed,
						},
				)?;
				check("modal Esc", h.intent(&mut f, Intent::Escape) == Routed::Dismiss(id))?;
				h.close(&mut f);
				check("restore", f.active_focus() == Some(id) && f.field(id).unwrap().value() == after)?;
				check(
					"Undo",
					f.intent(Intent::Undo) == Changed(id) && f.field(id).unwrap().value() == before,
				)?;
				check("empty Undo", f.intent(Intent::Undo) == Consumed)?;
				check(
					"Redo",
					f.intent(Intent::Redo) == Changed(id) && f.field(id).unwrap().value() == after,
				)?;
				check(
					"Esc",
					f.intent(Intent::Escape) == Focus(None) && f.field(id).unwrap().value() == after,
				)?;
			}
			_ => {}
		}
	}
	Ok(count)
}
pub(super) fn routes_cli() -> native::Result<()> {
	let mut args = std::env::args_os().skip(2);
	let input = args.next().ok_or("--audit-routes FILE.unui")?;
	if args.next().is_some() {
		return Err("unexpected arguments".into());
	}
	let doc = document::read_file(Path::new(&input))?.0;
	println!("操作経路 {} 件", audit_routes(&doc)?);
	Ok(())
}

#[test]
fn command_and_field_routes() {
	let mut d = Studio::new().doc;
	assert!(audit_routes(&d).unwrap() >= 20);
	let n = d.nodes.iter_mut().find(|n| n.kind == Primary).unwrap();
	n.link = "apply".into();
	let mut other = n.clone();
	other.id = 500;
	other.enabled = !n.enabled;
	d.nodes.push(other);
	assert!(audit_routes(&d).unwrap_err().contains("同一コマンド"));
}

#[test]
fn replay_retains_state_and_checks_command_reasons_across_pages() {
	let dir = std::env::temp_dir().join(format!(
		"unuit-route-{}-{}",
		std::process::id(),
		std::time::SystemTime::now()
			.duration_since(std::time::UNIX_EPOCH)
			.unwrap()
			.as_nanos()
	));
	std::fs::create_dir(&dir).unwrap();
	let app = dir.join("test.unapp");
	std::fs::write(&app,"UNAPP\t1\tapp\nmain\t1\t1\t420\t320\tMain\nsettings\t1\t2\t420\t320\tMain\n>\tmain\t3\tedit\tnone\tsettings\n>\tmain\t4\tstart\tnone\t-\n>\tsettings\t3\tapply\tnone\tmain\n").unwrap();
	std::fs::write(dir.join("main.unui"),"UNUIT\t3\t5\t4\n1\t0\tgroup\t1\t1\t0\t8\t0\t1\t\t0\tRoot\n2\t1\tcheck\t0\t1\t0\t8\t0\t1\tmute\t0\tMute\n3\t1\taction\t1\t1\t0\t8\t0\t1\tedit\t0\tEdit\n4\t1\taction\t1\t1\t0\t8\t0\t1\tstart\t0\tStart\n").unwrap();
	std::fs::write(
		dir.join("settings.unui"),
		"UNUIT\t3\t4\t2\n1\t0\tgroup\t1\t1\t0\t8\t0\t1\t\t0\tRoot\n3\t1\taction\t1\t1\t0\t8\t0\t1\tapply\t0\tApply\n",
	)
	.unwrap();
	let p = project::Project::load(&app, false);
	std::fs::remove_dir_all(dir).unwrap();
	let p = p.unwrap();
	let trace = "UNAPP-TRACE\t1\t8\nmain\tmain\tset\t1\t2\tcheck\tmute\t1\nmain\tmain\trunning\t1\t4\taction\tstart\tConnecting\nmain\tsettings\tcommand\t1\t3\taction\tedit\t0\nsettings\tmain\tcommand\t1\t3\taction\tapply\t0\nmain\tmain\texpect\t1\t2\tcheck\tmute\t1\nmain\tmain\tblocked\t1\t4\taction\tstart\tConnecting\nmain\tmain\tready\t1\t4\taction\tstart\t-\nmain\tmain\tcommand\t1\t4\taction\tstart\t0\n";
	assert_eq!(replay_project(&p, trace), Ok(8));
	use unuit_ui::commands::{Entry, State};
	let mut e = Entry::new(4, "Start", ());
	let mut buf = Vec::new();
	e.state = State::Running("Connecting".into());
	e.write_gate(&mut buf, "main", "start", 1).unwrap();
	e.state = State::Ready;
	e.write_gate(&mut buf, "main", "start", 2).unwrap();
	let log = String::from_utf8(buf).unwrap();
	assert_eq!(replay_observed(&p, trace, Some(&log)), Ok(8));
	for bad in [
		log.replace("Connecting", "offline"),
		log.replace("start\t2", "start\t1"),
		log.replace("main", "other"),
		format!("{log}{log}"),
		log.lines().next().unwrap().to_owned() + "\n",
	] {
		assert!(replay_observed(&p, trace, Some(&bad)).is_err())
	}
	for bad in [
		trace.replace("main\tsettings\tcommand", "main\tmain\tcommand"),
		trace.replacen("Connecting", "Stale", 1),
		trace.replace("mute\t1\nmain\tmain\tblocked", "mute\t0\nmain\tmain\tblocked"),
		trace.replace("ready\t1", "disable\t1"),
		trace.replace("apply\t0", "apply\t2"),
	] {
		assert!(replay_project(&p, &bad).is_err());
	}
}
