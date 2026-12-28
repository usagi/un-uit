//! Build-script support. Enable only on the build dependency.
use crate::{Editor, Presentation, SplitRule};
use std::{fmt::Write, path::Path};
use unuit::layout::Track;
type Id = u32;
include!("blueprint.rs");
#[path = "geometry.rs"]
mod geometry;

/// Generate a dependency-free bounds(id, width, height) lookup in OUT_DIR.
/// Dimensions are logical. Only imported IDs are present. Input and painting
/// should use the same resolved rectangle. Keep product behavior in the host.
pub fn generate_layout(module: &str, document: impl AsRef<Path>, layout: impl AsRef<Path>) -> Result<(), String> {
	let src = project::read(document.as_ref(), true)?;
	let (doc, _) = Document::parse(&src).ok_or("invalid .unui")?;
	let layout = layout.as_ref();
	let map = geometry::Map::parse(&doc, &project::read(layout, true)?).map_err(|e| format!("{}: {e}", layout.display()))?;
	write_module(module, &map.rust())
}

/// Check both directions. A product must explicitly accept each named field,
/// product view and command. Layout-only groups are not ports.
pub fn compile(source: &str, contract: &[Port<'_>]) -> Result<String, String> {
	compile_with(source, contract, None)
}
fn compile_with(source: &str, contract: &[Port<'_>], mapping: Option<Mapping<'_>>) -> Result<String, String> {
	let (doc, _) = Document::parse(source).ok_or("invalid .unui document (syntax, identity, size, tree or field value)")?;
	let mut keys = HashSet::new();
	let mut commands = HashSet::new();
	let mut remaining: std::collections::BTreeMap<_, _> = contract.iter().map(|&(id, tag, name)| (id, (tag, name))).collect();
	if remaining.len() != contract.len() {
		return Err("duplicate contract ID".into());
	}
	let structured = doc.nodes.iter().any(|n| n.kind == Group && !n.link.is_empty());
	for n in &doc.nodes {
		let id = n.id;
		let link = n.link.as_str();
		match n.kind {
			Group => {
				let count = doc.nodes.iter().filter(|g| g.kind == Group && g.group == id).count();
				let branch = matches!(link, "tabs" | "split-y") || SplitRule::parse(link).is_some();
				if structured
					&& ((branch && count < 2) || (!branch && count != 0) || (!link.is_empty() && doc.children(id).next().is_some()))
				{
					return Err(format!("#{id}: invalid layout children"));
				}
				let Some(key) = link.strip_prefix("view:") else { continue };
				doc.target(key).ok_or_else(|| format!("#{id}: unresolved view {key}"))?;
			}
			Action | Primary => {
				if link.is_empty() || !commands.insert(link) {
					return Err(format!("#{id}: missing or duplicate command {link}"));
				}
				if let Some((_, key)) = link.split_once('@') {
					let field = doc.target(key).ok_or_else(|| format!("#{id}: unresolved argument {key}"))?;
					if matches!(field.kind, Text | Search | CaptionInput) {
						return Err(format!("#{id}: text argument forbidden"));
					}
				}
			}
			_ if link.is_empty() => continue,
			_ if !keys.insert(link) => return Err(format!("#{id}: duplicate field {link}")),
			_ => (),
		}
		let wanted = remaining
			.remove(&id)
			.ok_or_else(|| format!("#{id}: undeclared {} {link}", n.kind.tag()))?;
		if wanted != (n.kind.tag(), link) {
			return Err(format!("#{id}: expected {wanted:?}, found {} {link}", n.kind.tag()));
		}
	}
	if let Some((id, port)) = remaining.first_key_value() {
		return Err(format!("#{id}: missing {port:?}"));
	}
	let mut rust = doc.source();
	if let Some(m) = mapping {
		if doc.nodes.iter().any(|n| !n.wiring.member.is_empty()) {
			return Err("model mapping is already declared in the document".into());
		}
		rust.push_str(&adapters(contract, m)?);
	}
	Ok(rust)
}
/// Projection of one leaf group into a host-owned UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Region {
	/// A retained Form. The host supplies styling, rendering, input and effects.
	Form,
	/// Dependency-free button descriptors and exhaustive command enum. The
	/// host supplies any @argument from its own selection at activation time.
	Actions,
}
/// Generate one region in OUT_DIR from an existing .unui. Checks only its
/// public ports (order independent). Neither projection runs model wiring,
/// navigation or commands. The parent owns them. Keep the form across frames.
pub fn generate_region(module: &str, path: impl AsRef<Path>, group: u32, kind: Region, contract: &[Port<'_>]) -> Result<(), String> {
	let path = path.as_ref();
	let src = project::read(path, true)?;
	let (doc, _) = Document::parse(&src).ok_or_else(|| format!("{}: invalid .unui", path.display()))?;
	let rust = doc
		.region(group, kind == Region::Actions, Some(contract))
		.map_err(|e| format!("{}: {e}", path.display()))?;
	write_module(module, &rust)
}
/// Generate `OUT_DIR/<module>.rs` and tell Cargo to watch the source.
pub fn generate(module: &str, path: impl AsRef<Path>, contract: &[Port<'_>]) -> Result<(), String> {
	output(module, path.as_ref(), contract, None)
}
/// Also emit read/write adapters for a struct in the parent module. Only
/// explicitly mapped IDs participate. The compiler checks actual member types.
pub fn generate_bound(
	module: &str,
	path: impl AsRef<Path>,
	contract: &[Port<'_>],
	model: &str,
	fields: &[(Id, &str)],
) -> Result<(), String> {
	output(module, path.as_ref(), contract, Some((model, fields)))
}
fn output(module: &str, path: &Path, contract: &[Port<'_>], mapping: Option<Mapping<'_>>) -> Result<(), String> {
	use std::io::Read;

	let name = path.to_str().filter(|s| !s.contains(['\n', '\r'])).ok_or("invalid source path")?;
	println!("cargo:rerun-if-changed={name}");
	let mut text = String::new();
	std::fs::File::open(path)
		.and_then(|f| f.take(2_000_001).read_to_string(&mut text))
		.map_err(|e| format!("{name}: {e}"))?;
	let rust = compile_with(&text, contract, mapping).map_err(|e| format!("{name}: {e}"))?;
	write_module(module, &rust)
}
fn write_module(module: &str, rust: &str) -> Result<(), String> {
	if module.is_empty() || !module.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
		return Err("invalid output name".into());
	}
	let out = std::env::var_os("OUT_DIR").ok_or("missing Cargo OUT_DIR")?;
	let file = Path::new(&out).join(format!("{module}.rs"));
	if std::fs::read(&file).ok().as_deref() != Some(rust.as_bytes()) {
		std::fs::write(file, rust).map_err(|e| e.to_string())?
	}
	Ok(())
}
#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn host_regions_are_closed_and_checked() {
		let src = "UNUIT\t3\t6\t5\n1\t0\tgroup\t1\t1\t0\t8\t0\t1\t\t0\tRoot\n2\t1\tcheck\t1\t1\t0\t8\t0\t1\tactive\t0\tOther\n3\t0\tgroup\t1\t1\t0\t8\t0\t1\t\t0\tMore\n4\t3\taction\t1\t1\t0\t8\t0\t1\tload@active\t0\tLoad\n5\t3\tprimary\t1\t0\t0\t8\t0\t1\tload_40active\t0\tDisabled\n";
		let (doc, _) = Document::parse(src).unwrap();
		let ports = [(5, "primary", "load_40active"), (4, "action", "load@active")];
		let actions = doc.region(3, true, Some(&ports)).unwrap();
		assert!(actions.contains("C_load_40active = 4,") && actions.contains("C_load_5f40active = 5,"));
		assert!(actions.contains("enabled: false") && !actions.contains("Other"));
		let mut reordered = doc.clone();
		reordered.nodes.swap(3, 4);
		let swapped = reordered.region(3, true, Some(&ports)).unwrap();
		assert!(swapped.contains("C_load_40active = 4,") && swapped.contains("C_load_5f40active = 5,"));
		assert!(doc.region(3, true, Some(&ports[..1])).is_err());
		assert!(doc.region(3, false, None).is_err());
		assert!(doc.region(1, true, None).is_err());
		assert!(doc.region(2, false, None).is_err());
		let form = doc.region(1, false, Some(&[(2, "check", "active")])).unwrap();
		assert!(form.contains("fn form()") && !form.contains("Load"));
	}
	#[test]
	fn panel_checks_and_rolls_back() {
		let src = "UNUIT\t3\t4\t3\n1\t0\tgroup\t1\t1\t0\t8\t0\t1\t\t0\tRoot\n2\t1\taction\t1\t1\t0\t8\t0\t1\tstart\t0\tStart\n3\t1\taction\t1\t1\t0\t8\t0\t1\tstop\t0\tStop\n";
		let mut host = Document::parse(src).unwrap().0;
		let new = src.replace("Start", "Launch");
		let part = |s: &str| Document::parse(s).unwrap().0;
		for bad in [new.replace("stop", "other"), new.replace("3\t1\taction", "3\t1\tprimary")] {
			assert!(mount(&mut host, 1, part(&bad)).is_err());
			assert_eq!(host.get(2).label, "Start");
		}
		mount(&mut host, 1, part(&new)).unwrap();
		assert_eq!(host.get(2).label, "Launch");
		let template = PanelDefinition::parse(&src.replace("Start", "${x}")).unwrap();
		for value in ["開始", "${literal}"] {
			template.apply(&mut host, 1, &[("x", value)]).unwrap();
			assert_eq!(host.get(2).label, value);
			assert_eq!(host.get(2).link, "start");
		}
		for args in [&[][..], &[("x", "a"), ("x", "b")], &[("x", "a"), ("y", "b")], &[("x", "a\nb")]] {
			assert!(template.apply(&mut host, 1, args).is_err());
		}
	}
	#[test]
	fn strict_ports() {
		let doc = "UNUIT\t3\t4\t3\n1\t0\tgroup\t1\t1\t0\t8\t0\t1\t\t0\tRoot\n2\t1\tcheck\t1\t1\t0\t8\t0\t1\tenabled\t0\tFlag\n3\t1\taction\t1\t1\t0\t8\t0\t1\tapply@enabled\t0\tApply\n";
		let ports = [(2, "check", "enabled"), (3, "action", "apply@enabled")];
		assert!(compile(doc, &ports).unwrap().contains("Control::checkbox"));
		for bad in [
			doc.replace("@enabled", "@other"),
			doc.replace("check", "text"),
			doc.replace("apply@enabled", ""),
			doc.replace("3\t1\taction", "2\t1\taction"),
		] {
			assert!(compile(&bad, &ports).is_err())
		}
		assert!(adapters(&ports, ("Settings", &[(2, "checked")])).unwrap().contains("model.checked"));
		for field in [&[(2, "x.y")][..], &[(2, "a"), (2, "b")], &[(3, "command")], &[(0, "bad")]] {
			assert!(adapters(&ports, ("Settings", field)).is_err());
		}
		assert!(compile(doc, &ports[..1]).is_err());
		assert!(compile(doc, &[ports[0], ports[0]]).is_err())
	}
}

include!("project.rs");
mod parts;
/// Expand keyed component instances before validating product routes and emitting Rust.
pub fn generate_live_binary_with_parts(path: impl AsRef<Path>, library: impl AsRef<Path>) -> Result<(), String> {
	let path = path.as_ref();
	let app = parts::compose(path, &project::read(library.as_ref(), true)?, true)?;
	write_project(&app, path, true, true)
}
/// Build a release host without embedding editable documents.
pub fn generate_binary_with_parts(path: impl AsRef<Path>, library: impl AsRef<Path>) -> Result<(), String> {
	let path = path.as_ref();
	let app = parts::compose(path, &project::read(library.as_ref(), true)?, true)?;
	write_project(&app, path, true, false)
}
/// Compile a whole application, with one sibling .unui per screen.
pub fn generate_application(path: impl AsRef<Path>) -> Result<(), String> {
	emit_project(path.as_ref(), false, false)
}
/// Generate the same session and typed commands with live design metadata.
/// For development only. Requires the live feature in the target.
pub fn generate_live_application(path: impl AsRef<Path>) -> Result<(), String> {
	emit_project(path.as_ref(), false, true)
}
/// Generate a crate-root entry point using the product's product() and configure() hooks.
pub fn generate_binary(path: impl AsRef<Path>) -> Result<(), String> {
	emit_project(path.as_ref(), true, false)
}
/// Development build only. Requires live on the target and embeds design data.
pub fn generate_live_binary(path: impl AsRef<Path>) -> Result<(), String> {
	emit_project(path.as_ref(), true, true)
}
fn emit_project(path: &Path, binary: bool, live: bool) -> Result<(), String> {
	let app = project::Project::load(path, true)?;
	write_project(&app, path, binary, live)
}
/// Replace the presentation of a single leaf panel while retaining the host's
/// control identities, actions, data, defaults and navigation.
pub fn generate_binary_with_panel(path: impl AsRef<Path>, module: &str, group: u32, panel: impl AsRef<Path>) -> Result<(), String> {
	let path = path.as_ref();
	let mut app = project::Project::load(path, true)?;
	let doc = &mut app.pages.iter_mut().find(|p| p.name == module).ok_or("unknown screen")?.document;
	let (part, _) = Document::parse(&project::read(panel.as_ref(), true)?).ok_or("invalid panel")?;
	mount(doc, group, part)?;
	app.check()?;
	write_project(&app, path, true, false)
}
/// Leaf layout with positional, kind-checked slots. Only presentation is imported.
pub struct PanelDefinition(Document);
pub struct PanelUse<'a> {
	pub template: &'a PanelDefinition,
	pub screen: &'a str,
	pub group: u32,
	pub args: &'a [(&'a str, &'a str)],
}
impl PanelDefinition {
	pub fn load(path: impl AsRef<Path>) -> Result<Self, String> {
		Self::parse(&project::read(path.as_ref(), true)?)
	}
	pub fn parse(source: &str) -> Result<Self, String> {
		let (doc, _) = Document::parse(source).ok_or("invalid component")?;
		let root = doc
			.nodes
			.iter()
			.find(|n| n.group == 0 && n.kind == Group && n.link.is_empty())
			.ok_or("missing component root")?;
		if doc.nodes.iter().any(|n| n.id != root.id && (n.group != root.id || n.kind == Group)) {
			return Err("expected one leaf".into());
		}
		Ok(Self(doc))
	}
	fn apply(&self, doc: &mut Document, group: u32, args: &[(&str, &str)]) -> Result<(), String> {
		let mut unused = std::collections::BTreeSet::new();
		for &(name, value) in args {
			if !valid_name(name) || !unused.insert(name) || value.contains(char::is_control) || value.len() > MAX_LABEL {
				return Err(format!("invalid or duplicate argument {name}"));
			}
		}
		let mut render = |mut s: &str| -> Result<String, String> {
			let mut out = String::new();
			while let Some((a, b)) = s.split_once("${") {
				let (key, rest) = b.split_once('}').ok_or("unterminated parameter")?;
				let value = args.iter().find(|p| p.0 == key).ok_or_else(|| format!("missing argument {key}"))?.1;
				unused.remove(key);
				out.push_str(a);
				out.push_str(value);
				s = rest;
				if out.len() > MAX_LABEL {
					return Err("expanded label too long".into());
				}
			}
			out.push_str(s);
			if out.len() > MAX_LABEL {
				return Err("expanded label too long".into());
			}
			Ok(out)
		};
		let root = self.0.nodes.iter().find(|n| n.group == 0).unwrap();
		let mut part = doc.clone();
		part.nodes.retain(|n| n.id == group || n.group == group);
		let dest = part
			.nodes
			.iter_mut()
			.find(|n| n.id == group && n.kind == Group)
			.ok_or("unknown group")?;
		dest.group = 0;
		dest.label = render(&root.label)?;
		dest.value = root.value;
		dest.gap = root.gap;
		dest.preset = root.preset;
		let mut slots = self.0.children(root.id);
		for n in part.nodes.iter_mut().filter(|n| n.group == group) {
			let slot = slots.next().ok_or("missing component slot")?;
			if slot.kind != n.kind {
				return Err(format!("slot kind mismatch #{}", n.id));
			}
			n.span = slot.span;
			if matches!(n.kind, Action | Primary) {
				n.label = render(&slot.label)?;
			}
			n.input_label = render(&slot.input_label)?;
		}
		if slots.next().is_some() || !unused.is_empty() {
			return Err(format!("extra slots or unused arguments {unused:?}"));
		}
		mount(doc, group, part)
	}
}
/// Expand components before emitting Rust. No runtime template engine.
pub fn generate_binary_with_panels(path: impl AsRef<Path>, uses: &[PanelUse<'_>]) -> Result<(), String> {
	let path = path.as_ref();
	let mut app = project::Project::load(path, true)?;
	let mut seen = std::collections::BTreeSet::new();
	for u in uses {
		if !seen.insert((u.screen, u.group)) {
			return Err("duplicate mount".into());
		}
		let doc = &mut app.pages.iter_mut().find(|p| p.name == u.screen).ok_or("unknown screen")?.document;
		u.template
			.apply(doc, u.group, u.args)
			.map_err(|e| format!("{} #{} {e}", u.screen, u.group))?;
	}
	app.check()?;
	write_project(&app, path, true, false)
}
fn mount(doc: &mut Document, group: u32, part: Document) -> Result<(), String> {
	let root = part
		.nodes
		.iter()
		.find(|n| n.group == 0 && n.id == group && n.kind == Group && n.link.is_empty())
		.ok_or("expected a matching leaf panel")?;
	if part.nodes.iter().any(|n| n.id != group && (n.group != group || n.kind == Group))
		|| doc.nodes.iter().any(|n| n.group == group && n.kind == Group)
	{
		return Err("panel must be a leaf".into());
	}
	let mut next = doc.clone();
	let slot = next
		.nodes
		.iter_mut()
		.find(|n| n.kind == Group && n.id == group && n.link.is_empty())
		.ok_or("unknown or reserved panel")?;
	slot.label.clone_from(&root.label);
	slot.value = root.value;
	slot.gap = root.gap;
	slot.preset = root.preset;
	if doc.children(group).count() != part.children(group).count() {
		return Err("panel control count changed".into());
	}
	for (old, new) in next.nodes.iter_mut().filter(|n| n.group == group).zip(part.children(group)) {
		if matches!(old.kind, Action | Primary) {
			old.label.clone_from(&new.label);
		}
		old.input_label.clone_from(&new.input_label);
		old.span = new.span;
		if old != new {
			return Err(format!("#{}: incompatible panel control", old.id));
		}
	}
	*doc = next;
	Ok(())
}
fn write_project(app: &project::Project, path: &Path, binary: bool, live: bool) -> Result<(), String> {
	// Cargo sets PROFILE in build scripts, including custom profiles inheriting release.
	if live && std::env::var_os("PROFILE").as_deref() == Some(std::ffi::OsStr::new("release")) {
		return Err("live Workbench generation is disabled for release builds; use the non-live generator".into());
	}
	let mut rust = if live { app.render(Some(path))? } else { app.rust()? };
	if binary {
		writeln!(
			rust,
			"fn main()->unuit_shell::Result<()>{{{}::run(product()?,configure)?;Ok(())}}",
			app.name
		)
		.unwrap();
	}

	let root = std::env::var_os("OUT_DIR").ok_or("missing Cargo OUT_DIR")?;
	let path = Path::new(&root).join(format!("{}.rs", app.name));
	if std::fs::read(&path).ok().as_deref() != Some(rust.as_bytes()) {
		std::fs::write(path, rust).map_err(|e| e.to_string())?;
	}
	Ok(())
}

#[cfg(feature = "live")]
#[derive(Clone, Copy, Debug)]
pub struct ColumnsSpec {
	pub count: u8,
	pub gap: f32,
	pub tracks: [Track; 3],
}
#[cfg(feature = "live")]
pub struct LiveDesign(Document, pub u64, pub std::sync::Arc<u32>, std::sync::Arc<Vec<Id>>);
#[cfg(feature = "live")]
pub struct PanelEdit {
	pub id: Id,
	pub title: String,
	pub weight: u8,
	pub form: bool,
	pub tabs: bool,
	pub rule: Option<SplitRule>,
}
#[cfg(feature = "live")]
pub struct Patch {
	pub created: Vec<PanelEdit>,
	pub removed: Vec<Id>,
	pub destinations: Vec<(Id, String)>,
	pub models: Vec<(Id, Id)>,
	pub events: Vec<(Id, String)>,
	pub retarget: Vec<(Id, Id, Id)>,
	pub transfers: Vec<(Id, Id, Id)>, // control, old pane, new pane
	pub group_order: Vec<(Id, Id)>,
	pub groups: Vec<GroupEdit>,
	pub controls: Vec<ControlEdit>,
	pub next: LiveDesign,
	pub shapes: Vec<Shape>,
}
#[cfg(feature = "live")]
#[cfg_attr(not(feature = "repeat"), allow(dead_code))]
pub struct Shape {
	pub parent: Id,
	pub order: Vec<Id>,
	pub added: Vec<(Id, bool, String, u8)>,
}
#[cfg(feature = "live")]
pub struct GroupEdit {
	pub id: Id,
	pub grow: u8,
	pub label: String,
	pub rule: Option<SplitRule>,
	pub columns: Option<ColumnsSpec>,
}
#[cfg(feature = "live")]
pub struct ControlEdit {
	pub id: Id,
	pub parent: Id,
	pub action: Option<String>,
	pub input_label: Option<String>,
	pub span: u8,
}
#[cfg(feature = "live")]
impl LiveDesign {
	pub fn parse(source: &str) -> Result<Self, String> {
		Document::parse(source)
			.map(|(d, _)| {
				static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
				let ids = d.nodes.iter().map(|n| n.id).collect();
				Self(
					d,
					0,
					std::sync::Arc::new(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)),
					std::sync::Arc::new(ids),
				)
			})
			.ok_or_else(|| "invalid design".into())
	}
	pub fn contains(&self, id: u32) -> bool {
		self.0.nodes.iter().any(|n| n.id == id)
	}
	pub fn prepare(&self, source: &str) -> Result<Patch, String> {
		let mut next = Self::parse(source)?;
		next.2 = self.2.clone();
		next.3 = self.3.clone();
		let mut shapes = vec![];
		let before = &self.0.nodes;
		let after = &next.0.nodes;
		let mut transfers = Vec::new();
		let topology = |nodes: &[Node]| {
			nodes
				.iter()
				.filter(|n| n.kind == Group)
				.map(|n| (n.id, n.group))
				.collect::<Vec<_>>()
		};
		let old = topology(before);
		let new = topology(after);
		let removed: Vec<_> = old.iter().filter(|g| !next.contains(g.0)).map(|g| g.0).collect();
		let mut created = vec![];
		let mut retarget = vec![];
		let mut destinations = vec![];
		let mut models = vec![];
		let mut events = vec![];
		if self.3.iter().any(|id| !next.contains(*id)) {
			return Err("compiled node removed".into());
		}
		for n in after.iter().filter(|n| n.kind == Group) {
			let count = new.iter().filter(|g| g.1 == n.id).count();
			let form = after.iter().any(|v| v.group == n.id && v.kind != Group);
			if let Some(&(_, parent)) = old.iter().find(|g| g.0 == n.id) {
				let fixed = |p| {
					before
						.iter()
						.chain(after)
						.any(|g| g.id == p && (matches!(SplitRule::parse(&g.link), Some(SplitRule::Fold(_)))))
				};
				if (count != old.iter().filter(|g| g.1 == n.id).count() && (n.link != "tabs" || count < 2 || form))
					|| (parent != n.group && (fixed(parent) || fixed(n.group)))
				{
					return Err("compiled split or tab changed".into());
				}
			} else {
				if self.contains(n.id)
					|| n.value != 1
					|| n.wiring != Wiring::default()
					|| !matches!(
						(n.link.as_str(), count, form),
						("", 0, true) | ("split-x" | "split-y", 2, false) | ("tabs", 2.., false)
					) {
					return Err("only plain panels, tabs and binary splits may be created live".into());
				}
				created.push(PanelEdit {
					id: n.id,
					title: n.label.clone(),
					weight: n.grow,
					tabs: n.link == "tabs",
					form,
					rule: SplitRule::parse(&n.link),
				});
			}
		}
		let group_order = if old == new { Vec::new() } else { new };
		for (parent, _) in topology(after) {
			let order = |nodes: &[Node]| {
				nodes
					.iter()
					.filter(|n| n.group == parent && n.kind != Group)
					.map(|n| n.id)
					.collect::<Vec<_>>()
			};
			let ids = order(after);
			if ids == order(before) {
				continue;
			}
			if !cfg!(feature = "repeat") && ids.iter().any(|id| !self.contains(*id)) {
				return Err("structural edit requires repeat".into());
			}
			let mut added = vec![];
			for n in after
				.iter()
				.filter(|n| n.group == parent && n.kind != Group && !self.contains(n.id))
			{
				if !n.link.is_empty() || n.wiring != Wiring::default() || !n.enabled || n.value != 0 || !n.rows.is_empty() {
					return Err("only unbound empty controls can be added".into());
				}
				let c = match n.kind {
					Check => (n.id, false, n.label.clone(), n.span),
					Text if n.label.is_empty() => (n.id, true, n.input_label.clone(), n.span),
					_ => return Err("only local text and check slots can be added".into()),
				};
				added.push(c);
			}
			shapes.push(Shape { parent, order: ids, added })
		}
		let mut groups = vec![];
		let mut controls = vec![];
		for n in after {
			let Some(old) = before.iter().find(|o| o.id == n.id) else {
				continue;
			};
			if old == n {
				continue;
			}
			let mut check = old.clone();
			if old.wiring.destination != n.wiring.destination {
				if !matches!(n.kind, Action | Primary)
					|| n.link.contains('@')
					|| !old.wiring.destination.is_empty() && !n.wiring.destination.is_empty()
				{
					return Err("only new parameterless navigation previews are supported".into());
				}
				check.wiring.destination.clone_from(&n.wiring.destination);
				destinations.push((n.id, n.wiring.destination.clone()));
			}
			if old.wiring.member != n.wiring.member {
				let peer = before
					.iter()
					.find(|o| o.wiring.member == n.wiring.member && self.0.model_pair(old, o))
					.ok_or("invalid model pair")?;
				if !after.iter().any(|v| v.id == peer.id && v.wiring.member == old.wiring.member) {
					return Err("model swap requires both endpoints".into());
				}
				if n.id < peer.id {
					models.push((n.id, peer.id))
				}
				check.wiring.member.clone_from(&n.wiring.member)
			}
			if old.wiring.watch != n.wiring.watch {
				let keys = |s: &str| {
					s.split(',')
						.filter(|v| !v.is_empty())
						.map(str::to_owned)
						.collect::<std::collections::BTreeSet<_>>()
				};
				if !matches!(n.kind, Action | Primary | Check | Slider | Numeric | Group)
					|| (n.kind == Group && !n.link.starts_with("view:"))
					|| keys(&n.wiring.watch).symmetric_difference(&keys(&old.wiring.watch)).any(|k| {
						self.0
							.target(k)
							.is_none_or(|t| t.id == n.id || !matches!(t.kind, Check | Slider | Numeric | List | Radio))
					}) {
					return Err(format!("#{}: invalid event source", n.id));
				}
				events.push((n.id, n.wiring.watch.clone()));
				check.wiring.watch.clone_from(&n.wiring.watch)
			}
			if n.link != old.link
				&& let Some((prefix, source)) = self.0.edge(old)
			{
				let (new_prefix, target) = next.0.edge(n).ok_or("invalid binding")?;
				if prefix != new_prefix || !self.0.can_connect(old, target) || !self.3.contains(&target.id) {
					return Err(format!("#{}: incompatible binding", n.id));
				}
				retarget.push((n.id, source.id, target.id));
				check.link.clone_from(&n.link)
			}
			if old.kind == Group {
				check.group = n.group;
				check.label.clone_from(&n.label);
				check.grow = n.grow;
				check.gap = n.gap;
				check.value = n.value;
				check.preset = n.preset;
				if SplitRule::parse(&old.link).is_some() && SplitRule::parse(&n.link).is_some() {
					check.link.clone_from(&n.link);
				}
			} else {
				if old.group != n.group {
					transfers.push((n.id, old.group, n.group));
					check.group = n.group;
				}
				check.span = n.span;
				if !old.kind.default_label().is_empty() {
					check.input_label.clone_from(&n.input_label);
				}
				if matches!(old.kind, Primary | Action | Check) {
					check.label.clone_from(&n.label)
				}
			}
			if check != *n {
				return Err(format!("#{}: incompatible control, value or binding; rebuild required", old.id));
			}
			if n.kind == Group {
				let columns = if (old.value, old.gap, old.preset) == (n.value, n.gap, n.preset) {
					None
				} else {
					let [a, b, c] = n.tracks();
					let gap = f32::from(n.gap);
					let check_track = |mut t: Track| {
						if t.min < 56. {
							t.min = 56.;
							t.preferred = t.preferred.max(56.);
						}
						t
					};
					let valid = match n.value {
						1 => Ok(()),
						2 => unuit::area(0., 0., f32::MAX, 1.)
							.row(gap, [a, b])
							.and_then(|_| unuit::area(0., 0., f32::MAX, 1.).row(gap, [a, b].map(check_track)))
							.map(|_| ()),
						3 => unuit::area(0., 0., f32::MAX, 1.)
							.row(gap, [a, b, c])
							.and_then(|_| unuit::area(0., 0., f32::MAX, 1.).row(gap, [a, b, c].map(check_track)))
							.map(|_| ()),
						_ => return Err("invalid columns".into()),
					};
					valid.map_err(|_| "invalid tracks")?;
					Some(ColumnsSpec {
						count: n.value as u8,
						gap,
						tracks: [a, b, c],
					})
				};
				groups.push(GroupEdit {
					rule: SplitRule::parse(&n.link),
					id: n.id,
					grow: n.grow,
					label: n.label.clone(),
					columns,
				});
			} else {
				controls.push(ControlEdit {
					id: n.id,
					parent: n.group,
					input_label: (old.input_label != n.input_label).then(|| n.input_label.clone()),
					action: (old.label != n.label).then(|| n.label.clone()),
					span: n.span,
				});
			}
		}
		Ok(Patch {
			destinations,
			models,
			events,
			created,
			removed,
			retarget,
			transfers,
			group_order,
			groups,
			controls,
			next,
			shapes,
		})
	}
}

/// Validate all projected fields, or just one screen, against an explicit
/// product interface. Generated Rust still type-checks the actual struct.
pub fn check_model(app: impl AsRef<Path>, model: impl AsRef<Path>, only: Option<&str>) -> Result<(), String> {
	let g = project::Project::load(app.as_ref(), true)?;
	g.check_model(&project::read(model.as_ref(), true)?, only)
}
/// Mount a single reviewed screen inside an existing Session. No main or
/// dispatcher is emitted. The host owns command execution and navigation.
pub fn generate_component(path: impl AsRef<Path>, module: &str, contract: impl AsRef<Path>) -> Result<(), String> {
	let g = project::Project::load(path.as_ref(), true)?;
	let rust = g.component(module)?;
	g.compare_contract(&project::read(contract.as_ref(), true)?, Some(module))?;
	let out = std::env::var_os("OUT_DIR").ok_or("missing Cargo OUT_DIR")?;
	let file = Path::new(&out).join(format!("{module}.rs"));
	if std::fs::read(&file).ok().as_deref() != Some(rust.as_bytes()) {
		std::fs::write(file, rust).map_err(|e| e.to_string())?
	}
	Ok(())
}

#[cfg(all(test, feature = "live"))]
mod live_tests {
	use super::*;
	#[test]
	fn reparent_slots_without_changing_the_compiled_host() {
		let mut source = String::from("UNUIT\t3\t8\t7\n");
		for (id, parent, mode) in [
			(1, 0, "split-x"),
			(2, 1, "split-y"),
			(3, 1, "split-y"),
			(4, 2, ""),
			(5, 2, ""),
			(6, 3, ""),
			(7, 3, ""),
		] {
			source += &format!("{id}\t{parent}\tgroup\t1\t1\t0\t8\t0\t1\t{mode}\t0\tPanel\n");
		}
		let live = LiveDesign::parse(&source).unwrap();
		let moved = source.replace("4\t2\tgroup", "4\t3\tgroup");
		assert!(live.prepare(&moved).is_err());
		let paired = moved.replace("7\t3\tgroup", "7\t2\tgroup");
		let patch = live.prepare(&paired).unwrap();
		assert!(patch.group_order.contains(&(4, 3)));
		assert!(patch.next.prepare(&source).unwrap().group_order.contains(&(4, 2)));
		let tabs = source.replace("split-y", "tabs");
		assert!(
			LiveDesign::parse(&tabs)
				.unwrap()
				.prepare(&paired.replace("split-y", "tabs"))
				.is_ok()
		);
	}
	#[test]
	fn checked_patch_is_value_free_and_reversible() {
		let src = "UNUIT\t3\t4\t3\n1\t0\tgroup\t1\t1\t0\t8\t0\t1\t\t0\tRoot\n2\t1\tcheck\t1\t1\t0\t8\t0\t1\tenabled\t0\tFlag\n3\t1\taction\t1\t1\t0\t8\t0\t1\tapply@enabled\t0\tApply\n";
		let live = LiveDesign::parse(src).unwrap();
		let rev = src.replace("Root", "New").replace("group\t1", "group\t2").replace("Apply", "Save");
		let change = live.prepare(&rev).unwrap();
		assert!(std::sync::Arc::ptr_eq(&live.2, &change.next.2));
		assert!(!std::sync::Arc::ptr_eq(&live.2, &LiveDesign::parse(src).unwrap().2));
		assert_eq!((change.groups.len(), change.controls.len()), (1, 1));
		assert!(change.groups[0].columns.is_some());
		let caption = rev.replace("Flag", "Visible");
		assert_eq!(live.prepare(&caption).unwrap().controls[0].action.as_deref(), Some("Visible"));
		let bad = rev.replace("enabled\t0\tFlag", "enabled\t1\tsecret-draft");
		assert!(!live.prepare(&bad).err().unwrap().contains("secret-draft"));
		assert!(live.prepare(&rev.replace("apply@", "write@")).is_err());
		assert!(live.prepare(src).unwrap().groups.is_empty());
		assert_eq!(change.next.prepare(src).unwrap().controls.len(), 1);
	}
}
