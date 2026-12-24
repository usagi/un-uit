//! Shared by the build script and native component editor. A base is a stable
//! ID offset chosen by the author, never an index in the list of instances.
use super::{Document, Kind, LIMIT, MAX_ID, MAX_LABEL, Node, Wiring, project, valid_name};
use std::{
	collections::{BTreeMap, HashSet},
	path::Path,
};

type Fields<'a> = Vec<&'a str>;
type Library<'a> = BTreeMap<&'a str, Vec<Fields<'a>>>;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Param {
	Caption,
	Columns,
	Gap,
	Minimum,
	Link,
}
type Schema<'a> = BTreeMap<&'a str, Param>;
fn require<'a>(schema: &mut Schema<'a>, expr: &'a str, ty: Param) -> Result<(), String> {
	if let Some(name) = expr.strip_prefix('$') {
		if !valid_name(name) || schema.insert(name, ty).is_some_and(|old| old != ty) {
			return Err(format!("invalid or conflicting parameter {name} ({ty:?})"));
		}
	} else {
		match ty {
			Param::Columns => {
				number(expr, 1, 3)?;
			}
			Param::Gap => {
				gap(expr)?;
			}
			Param::Minimum => {
				minimum(expr)?;
			}
			_ => {}
		}
	}
	Ok(())
}
// Derive the contract even for definitions with no instances. Reject ambiguous
// names (e.g. a label also used as a column count), including through children.
fn schemas<'a>(defs: &Library<'a>) -> Result<(), String> {
	let mut ready = BTreeMap::<&str, Schema>::new();
	for _ in 0..32 {
		let mut next = vec![];
		for (&name, rows) in defs {
			if ready.contains_key(name) || rows.iter().any(|r| r[0] == "nest" && !ready.contains_key(r[2])) {
				continue;
			}
			let mut schema = Schema::new();
			let mut ids = HashSet::new();
			for r in rows {
				if r[0] == "nest" {
					number(r[3], 0, MAX_ID - 1)?;
					let child = &ready[r[2]];
					let params = Args::new(&r[4..], None)?;
					if !child.keys().eq(params.values.keys()) {
						return Err(format!("{name}: expected {child:?} for {}", r[2]));
					}
					for (&k, &ty) in child {
						require(&mut schema, params.values[k], ty)?
					}
				} else {
					if !ids.insert(number(r[2], 1, MAX_ID - 1)?) {
						return Err(format!("{name}: duplicate local ID"));
					}
					if r[0] == "part" {
						require(&mut schema, r[3], Param::Caption)?;
						require(&mut schema, r[4], Param::Columns)?;
						require(&mut schema, r[5], Param::Gap)?;
						require(&mut schema, r[6], Param::Minimum)?;
					} else {
						if !matches!(r[3], "check" | "text" | "primary" | "action") {
							return Err(format!("{name}: invalid slot"));
						}
						require(&mut schema, r[4], Param::Caption)?;
						require(&mut schema, r[5], Param::Link)?;
					}
				}
			}
			next.push((name, schema));
		}
		if next.is_empty() {
			break;
		}
		ready.extend(next);
	}
	if ready.len() != defs.len() {
		return Err("missing child, cycle or nesting beyond 32 levels".into());
	}
	Ok(())
}
struct Args<'a> {
	values: BTreeMap<&'a str, &'a str>,
	used: HashSet<&'a str>,
}
impl<'a> Args<'a> {
	fn new(args: &[&'a str], mut outer: Option<&mut Self>) -> Result<Self, String> {
		let mut values = BTreeMap::new();
		for arg in args {
			let (name, value) = arg.split_once('=').ok_or("expected name=value")?;
			let v = match outer.as_deref_mut() {
				Some(a) => a.get(value)?,
				None => value,
			};
			if !valid_name(name) || values.insert(name, v).is_some() {
				return Err(format!("invalid or duplicate argument {name}"));
			}
		}
		Ok(Self {
			values,
			used: HashSet::new(),
		})
	}
	fn get(&mut self, v: &'a str) -> Result<&'a str, String> {
		if let Some(name) = v.strip_prefix('$') {
			self.used.insert(name);
			self.values.get(name).copied().ok_or_else(|| format!("missing argument {name}"))
		} else {
			Ok(v)
		}
	}
}
fn gap(v: &str) -> Result<u8, String> {
	let g = number(v, 0, 16)? as u8;
	if !g.is_multiple_of(4) {
		return Err("gap must be a multiple of 4".into());
	}
	Ok(g)
}
fn minimum(v: &str) -> Result<u16, String> {
	let w = number(v, 0, 65535)? as u16;
	if (1..56).contains(&w) {
		return Err("minimum must be 0 or >=56".into());
	}
	Ok(w)
}
fn number(v: &str, min: u32, max: u32) -> Result<u32, String> {
	v.parse()
		.ok()
		.filter(|x| (min..=max).contains(x))
		.ok_or_else(|| format!("expected {min}..{max}, got {v}"))
}
struct Expansion<'a, 'b> {
	defs: &'b Library<'a>,
	doc: &'b mut Document,
	claimed: HashSet<u32>,
	origins: BTreeMap<u32, (&'a str, &'a str)>,
}
impl<'a> Expansion<'a, '_> {
	fn expand(&mut self, name: &str, parent: u32, base: u32, mut args: Args<'a>, bind: bool) -> Result<(), String> {
		let rows = self.defs.get(name).ok_or_else(|| format!("unknown part {name}"))?;
		let mut root = parent;
		for row in rows {
			let r = row.as_slice();
			if let ["nest", _, child, delta, params @ ..] = r {
				let local = base
					.checked_add(number(delta, 0, MAX_ID - 1)?)
					.filter(|b| *b < MAX_ID)
					.ok_or("base overflow")?;
				self.expand(child, root, local, Args::new(params, Some(&mut args))?, bind)?;
				continue;
			}
			let id = base + number(r[2], 1, MAX_ID - 1)?;
			if id >= MAX_ID || self.claimed.len() >= LIMIT || !self.claimed.insert(id) {
				return Err(format!("duplicate or out-of-range ID #{id}"));
			}
			self.origins.insert(id, (r[1], r[2]));
			let mut node = Node {
				id,
				group: root,
				kind: Kind::Group,
				label: String::new(),
				input_label: String::new(),
				value: 1,
				enabled: true,
				preset: 0,
				gap: 8,
				grow: 0,
				span: 1,
				link: String::new(),
				wiring: Wiring::default(),
				rows: vec![],
			};
			match r {
				["part", _, _, title, cols, gutter, min, flow] => {
					root = id;
					node.label = args.get(title)?.into();
					node.value = number(args.get(cols)?, 1, 3)?.into();
					node.gap = gap(args.get(gutter)?)?;
					node.preset = minimum(args.get(min)?)?;
					node.link = (*flow).into();
				}
				["slot", _, _, kind, caption, link] => {
					node.kind = match *kind {
						"action" => Kind::Action,
						"primary" => Kind::Primary,
						"check" => Kind::Check,
						"text" => Kind::Text,
						_ => return Err(format!("unsupported slot {kind}")),
					};
					let title = args.get(caption)?;
					if node.kind == Kind::Text {
						node.input_label = title.into()
					} else {
						node.label = title.into()
					}
					if node.kind == Kind::Check {
						node.value = 0
					}
					node.link = args.get(link)?.into();
				}
				_ => return Err("invalid part or slot".into()),
			}
			if bind {
				let old = self
					.doc
					.nodes
					.iter_mut()
					.find(|n| n.id == id)
					.ok_or_else(|| format!("missing target #{id}"))?;
				if old.group != node.group || old.kind != node.kind || (!node.link.is_empty() && old.link != node.link) {
					return Err(format!("incompatible slot #{id}"));
				}
				if node.kind == Kind::Text {
					old.input_label = node.input_label
				} else {
					old.label = node.label
				}
				if node.kind == Kind::Group {
					old.value = node.value;
					old.gap = node.gap;
					old.preset = node.preset;
				}
			} else {
				if self.doc.nodes.len() >= LIMIT || self.doc.nodes.iter().any(|n| n.id == id) {
					return Err(format!("occupied or excessive ID #{id}"));
				}
				self.doc.nodes.push(node);
			}
		}

		if let Some(key) = args.values.keys().find(|k| !args.used.contains(**k)) {
			return Err(format!("unused argument {key}"));
		}
		Ok(())
	}
}
pub(super) fn compose(path: &Path, source: &str, watch: bool) -> Result<project::Project, String> {
	let mut lines = source.lines();
	if source.len() > 2_000_000 || lines.next() != Some("UNPARTS|1") {
		return Err("expected UNPARTS|1".into());
	}
	let mut defs = Library::new();
	let mut uses = vec![];
	let mut repeats = vec![];
	let mut definitions = BTreeMap::new();
	let mut origins = BTreeMap::new();
	for (i, line) in lines.enumerate() {
		let row: Vec<_> = line.split('|').collect();
		let bad = || format!("invalid component line {}", i + 2);
		if i >= 1024 || line.chars().any(char::is_control) || row.iter().any(|x| x.len() > MAX_LABEL) {
			return Err(bad());
		}
		if let ["part" | "slot", name, id, ..] = row.as_slice() {
			definitions.insert((*name, *id), i);
		}
		match row.as_slice() {
			["part", name, _, _, _, _, _, _] if valid_name(name) && !defs.contains_key(name) => {
				defs.insert(name, vec![row]);
			}
			["slot", name, _, _, _, _] | ["nest", name, _, _, ..] => defs.get_mut(name).ok_or_else(bad)?.push(row),
			["each", _, _, _, _] => repeats.push(row),
			["place" | "bind", _, _, _, _, ..] => uses.push((i + 2, row)),
			_ => return Err(bad()),
		}
	}
	schemas(&defs)?;
	let mut applied = 0;

	let mut bytes = 0;
	let mut app = project::Project::load_with(path, watch, |screen, doc| {
		let mut x = Expansion {
			defs: &defs,
			doc,
			claimed: HashSet::new(),
			origins: BTreeMap::new(),
		};
		for (line, row) in &uses {
			if row[1] != screen {
				continue;
			}
			applied += 1;

			let parent = number(row[2], 0, MAX_ID - 1)?;
			let base = number(row[4], 0, MAX_ID - 1)?;
			x.expand(row[3], parent, base, Args::new(&row[5..], None)?, row[0] == "bind")
				.map_err(|e| format!("line {line} {screen} {}: {e}", row[3]))?;
		}
		if !watch {
			for (id, source) in x.origins {
				origins.insert((screen.to_owned(), id), definitions[&source]);
			}
		}
		let text = x.doc.encode(MAX_ID);
		bytes += text.len();
		if bytes > 16_000_000 || Document::parse(&text).is_none() {
			return Err(format!("{screen}: invalid expanded tree or size"));
		}
		Ok(())
	})?;
	if applied != uses.len() {
		return Err("unknown instance screen".into());
	}
	app.check()?;
	app.origins = origins;
	app.repeats = render_repeats(&app, &repeats)?;
	Ok(app)
}

fn render_repeats(app: &project::Project, rows: &[Fields<'_>]) -> Result<String, String> {
	use std::fmt::Write;
	let mut out = String::new();
	let mut names = HashSet::new();
	let mut groups = HashSet::new();
	for r in rows {
		let page = app.pages.iter().find(|p| p.name == r[1]).ok_or("unknown repeat screen")?;
		let group = number(r[2], 1, MAX_ID - 1)?;
		let name = r[3];
		let module = format!("repeat_{name}");
		if !super::ident(name)
			|| !names.insert(name)
			|| !groups.insert((r[1], group))
			|| app.pages.iter().any(|p| p.name == module)
			|| app.name == module
		{
			return Err("invalid or duplicate repeat".into());
		}
		let mut slots = BTreeMap::new();
		for n in page.document.nodes.iter().filter(|n| n.group == group) {
			if !match n.kind {
				Kind::Text | Kind::Check => n.link.is_empty(),
				Kind::Action | Kind::Primary => !n.link.contains('@'),
				_ => false,
			} {
				return Err(format!("unsupported repeat slot #{}", n.id));
			}
			slots.insert(n.id, n.kind);
		}
		let mut fields = BTreeMap::new();
		let mut events = HashSet::new();
		let mut rules = vec![];
		for rule in r[4].split(',') {
			let parts: Vec<_> = rule.split(':').collect();
			let &[slot, field, guard, event] = parts.as_slice() else {
				return Err("expected id:state:condition:event".into());
			};
			let id = number(slot, 1, MAX_ID - 1)?;
			let kind = slots.remove(&id).ok_or("missing or duplicate repeat slot")?;
			if !super::ident(field) || !super::ident(event) || fields.insert(field, (id, kind)).is_some() || !events.insert(event) {
				return Err("invalid or duplicate state/event".into());
			}
			rules.push((id, field, guard, event, kind))
		}
		let mut conditions = String::new();
		let mut arms = String::new();
		let mut variants = String::new();
		let mut constants = String::new();
		for (id, field, guard, event, kind) in rules {
			if let Some(depth) = guard.strip_prefix('@') {
				let n = number(depth.trim_end_matches('+'), 0, 4095)?;
				if depth != n.to_string() && depth != format!("{n}+") {
					return Err("invalid level".into());
				}
				let op = if depth.ends_with('+') { "<" } else { "!=" };
				writeln!(conditions, "if row.depth(){op}{n}{{row=row.show({id},false);}}").unwrap();
			} else if guard != "*" {
				let condition = guard.strip_prefix('!').unwrap_or(guard);
				let Some(&(driver, Kind::Check)) = fields.get(condition) else {
					return Err("condition requires a local checkbox".into());
				};
				if id == driver || !r[4].split(',').any(|x| x.starts_with(&format!("{driver}:{condition}:*:"))) {
					return Err("condition driver must be unconditional".into());
				}
				let initial = page.document.get(driver).value != 0;
				let invert = if guard.starts_with('!') { "!" } else { "" };
				writeln!(
					conditions,
					"let on={invert}form.and_then(|f|f.local_checked(row.key(),{driver})).unwrap_or({initial});if !on{{row=row.show({id},false);}}"
				)
				.unwrap();
			}
			let pattern = match kind {
				Kind::Text => "Changed(k)",
				Kind::Check => "Toggled(k, _)",
				_ => "Activate(k)",
			};
			writeln!(arms, "({id},Outcome::{pattern}) if *k==id=>Signal::{event},").unwrap();
			writeln!(variants, "{event},").unwrap();
			writeln!(constants, "pub const slot_{field}:u32={id};").unwrap();
		}
		let (win, p) = (page.window, page.page);
		writeln!(
			out,
			r#"
#[allow(dead_code,non_camel_case_types,non_upper_case_globals,non_snake_case)]
mod {module}{{
 use unuit_ui::{{Item,Instance,Outcome}};
use unuit_shell::{{Result,shell::screen::Ui}};
 {constants}
 #[derive(Clone,Copy,Debug,Eq,PartialEq)] pub enum Signal{{{variants}}}
 pub fn event(ui:&Ui<'_>,id:u32,outcome:&Outcome<u32>)->Option<(Instance,Signal)>{{
 let target=ui.instance(id)?;
 if target.group!={group}||ui.site()!=({win},{p}){{return None}}
 Some((target,match (target.slot,outcome){{{arms}_=>return None}}))
 }}
 pub fn sync(ui:&mut Ui<'_>,items:impl IntoIterator<Item=Item>,window:std::ops::Range<usize>)->Result<(bool,usize)>{{
 if ui.site()!=({win},{p}){{return Err("wrong repeat screen".into())}}
 #[allow(unused_variables)] let form=ui.item_form({group});
 let rows=items.into_iter().take(4097).map(|row|{{#[allow(unused_mut)] let mut row=row;{conditions}row}}).collect::<Vec<_>>();
 ui.repeat_window({group},rows,window)
 }}
}}"#
		)
		.unwrap();
	}
	Ok(out)
}
