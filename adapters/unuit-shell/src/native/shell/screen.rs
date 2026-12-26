//! Host for Rust exported by the Workbench. The optional live feature enables checked layout changes.
use super::{
	Desktop, Effect, Form, Layer, Layout, Mode, Options, Outcome, Page, PanelStyle, ReplyTo, Result, Scrub, Signal, Tracker, WindowSpec,
	panes,
};
use std::collections::BTreeMap;
use unuit::Bounds;
use unuit_ui::{software::Canvas, standard::Surface};

#[cfg(feature = "live")]
mod preview;
mod session;
#[cfg(feature = "live")]
pub use preview::{FlowEdit, FlowLink, ProjectLink, RasterCache, WorkbenchLink};
/// Last painted geometry in logical units. No text or model data.
#[cfg(feature = "live")]
#[derive(Debug, Clone, Copy)]
pub struct Inspection {
	/// Process-local screen identity. Zero for screens without a live design.
	pub instance: u32,
	/// Identity of the hit map from the last successful pane paint.
	pub generation: u64,
	pub site: Site,
	pub id: u32,
	pub group: u32,
	pub frame: Bounds,
	pub bounds: Bounds,
	pub text: Option<Bounds>,
	pub columns: usize,
	pub offset: f32,
	pub scale: f32,
	pub focused: bool,
	pub enabled: bool,
	pub damage: Option<Bounds>,
}
#[cfg(feature = "live")]
impl Ui<'_> {
	pub fn inspect_control(&self, id: u32) -> Option<Inspection> {
		self.deck.inspection(id, self.site, self.design.as_ref().map_or(0, |d| *d.2))
	}
}
pub use session::{Completion, Data, Dependency, Destination, DialogError, EditDialog, Request, Requests, Session, Site, Window};
#[cfg(feature = "data")]
pub use session::{TableRow, TreeRow};
type Id = u32;
type Name = &'static str;
const HEADER: Id = 1_000_000_000;
const TAB: Id = 2 * HEADER;
const SMALL: Id = 3 * HEADER;

/// Scalar snapshots only. Text stays in the retained form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Value {
	Row(Id),
	Number(i64),
	Flag(bool),
}
pub enum Event<M> {
	Opened,
	Message(M),
	Changed {
		id: Id,
		key: Option<Name>,
		outcome: Outcome<Id>,
	},
	Command {
		id: Id,
		name: Name,
		target: Option<Value>,
	},
	/// Target absent, invalid, or not selected. Never converted to an untargeted command.
	Blocked(Id),
	Tab {
		group: Id,
		active: Id,
	},
	Escape,
	CloseRequested,
}
#[derive(Clone, Copy)]
pub struct View {
	pub site: Site,
	pub id: Id,
	pub key: Name,
	pub value: Option<Value>,
	pub bounds: Bounds,
}
impl View {
	/// Resolve a custom view from a generated page's SITE and LINKS.
	/// Only explicit scalar samples are accepted. The frame starts at (0,0).
	pub fn from_links(site: Site, id: Id, links: &[(Id, Name, Name)], size: [f32; 2], value: Option<Value>) -> Result<Self> {
		if !size.iter().all(|v| v.is_finite() && *v > 0.) {
			return Err("invalid preview extent".into());
		}
		let key = links
			.iter()
			.find(|(n, k, _)| *n == id && *k == "group")
			.and_then(|(_, _, s)| s.strip_prefix("view:"))
			.ok_or("unknown custom view")?;
		let kind = links
			.iter()
			.find(|(_, k, s)| *k != "group" && !matches!(*k, "action" | "primary") && *s == key)
			.map(|l| l.1)
			.ok_or("unknown view binding")?;
		if let Some(v) = value {
			let valid = match kind {
				"check" => matches!(v, Value::Flag(_)),
				"number" | "slider" => matches!(v, Value::Number(_)),
				"text" | "search" | "caption" => false,
				"radio" | "list" | "path" | "table" | "tree" => matches!(v, Value::Row(_)),
				_ => false,
			};
			if !valid {
				return Err("wrong view sample type".into());
			}
		}
		Ok(Self {
			site,
			id,
			key,
			value,
			bounds: unuit::area(0., 0., size[0], size[1]),
		})
	}
	/// Logical content rectangle shared by editor placement and product hit testing.
	pub fn content_bounds(b: Bounds) -> Bounds {
		b.local(10., 34., b.w - 20., b.h - 44.)
	}
	/// Coordinates are absolute logical units. The callback receives local units.
	pub fn dispatch<A: Application>(&self, app: &mut A, x: f32, y: f32, press: bool) -> (bool, Option<A::Message>) {
		if !A::TRACK_VIEWS || !self.bounds.contains(x, y) {
			return (false, None);
		}
		app.sample_message(self, x - self.bounds.x, y - self.bounds.y, press)
	}
	/// Reuse the product renderer on an existing surface and restore its clip.
	pub fn paint_on<A: Application>(&self, app: &A, canvas: &mut Canvas<'_>) -> Result<bool> {
		canvas
			.clipped(self.bounds, |c| app.paint(self, c))
			.map_err(|e| format!("clip: {e:?}"))?
	}
	pub fn inspect<A: Application>(&self, app: &A, x: f32, y: f32) -> Option<Probe> {
		if !self.bounds.contains(x, y) {
			return None;
		}
		let mut hit = app.probe(self, x, y)?;
		let b = hit.bounds;
		if hit.token == 0 || ![b.x, b.y, b.w, b.h, b.right(), b.bottom()].into_iter().all(f32::is_finite) || !b.contains(x, y) {
			return None;
		}
		hit.bounds = Layer::new(self.id, b, 0).within(self.bounds).visible();
		Some(hit)
	}
}
/// Caller-supplied, isolated model and font cache for a custom view. Use only
/// test data and side-effect-free callbacks. No event loop or command dispatch.
/// For a ProjectLink request authorize the complete site, id and key first.
pub struct ViewPreview<A> {
	pub fixture: A,
	fonts: unuit_ui::software::Fonts,
}
impl<A: Application> ViewPreview<A> {
	pub fn new(fixture: A, presentation: Option<unuit_ui::standard::Presentation<'_>>) -> Result<Self> {
		let fonts = fixture.project_fonts(presentation)?;
		Ok(Self { fixture, fonts })
	}
	/// Use the same logical view as dispatch and inspect. Scale is physical pixels per DIP.
	pub fn paint(&mut self, view: &View, width: usize, pixels: &mut [u32], scale: f32) -> Result<bool> {
		let mut canvas = Canvas::new(pixels, width, scale, &mut self.fonts).map_err(|e| format!("preview surface: {e:?}"))?;
		view.paint_on(&self.fixture, &mut canvas)
	}
	pub fn sample(&mut self, view: &View, x: f32, y: f32, press: bool) -> (bool, Option<A::Message>) {
		view.dispatch(&mut self.fixture, x, y, press)
	}
	pub fn inspect(&self, view: &View, x: f32, y: f32) -> Option<Probe> {
		view.inspect(&self.fixture, x, y)
	}
}
/// Opt-in anonymous geometry only. Never use model IDs or payloads as tokens.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Probe {
	pub token: u32,
	pub kind: ProbeKind,
	pub bounds: Bounds,
}
#[derive(Debug, Clone, Copy, PartialEq)]
#[repr(u32)]
pub enum ProbeKind {
	Text = 1,
	Mark,
	Control,
	Panel,
}
pub trait Application: Sized {
	/// Pure hit test in the same logical coordinates as paint. Default is private.
	fn probe(&self, _view: &View, _x: f32, _y: f32) -> Option<Probe> {
		None
	}

	type Message: 'static;
	/// Called once before the shell starts measuring controls.
	fn fonts(&self) -> Result<unuit_ui::software::Fonts> {
		Ok(unuit_ui::software::Fonts::system()?)
	}
	/// Shared by generated windows and explicitly constructed preview fixtures.
	/// Override this hook for product-specific font priority or substitutions.
	fn project_fonts(&self, presentation: Option<unuit_ui::standard::Presentation<'_>>) -> Result<unuit_ui::software::Fonts> {
		let mut fonts = self.fonts()?;
		if let Some(p) = presentation {
			p.apply_fonts(&mut fonts)?;
		}
		Ok(fonts)
	}
	/// Enable indexed projection. Name any additional inputs to commands,
	/// computed fields and views in dependencies, and mark external changes.
	const DIFFERENTIAL: bool = false;
	fn dependencies(_site: Site, _output: Dependency) -> &'static [&'static str] {
		&[]
	}
	/// Extra inputs supplied by the application generator.
	fn declared_dependencies(_site: Site, _output: Dependency) -> &'static [&'static str] {
		&[]
	}
	/// Opt in to automatic model synchronization by returning Some. The model
	/// remains authoritative, including after a rejected edit.
	fn read(&self, _site: Site, _key: &str) -> Option<Data<'_>> {
		None
	}
	/// Called once per committed field change, never by a model projection.
	fn write(&mut self, _site: Site, _key: &str, _value: Data<'_>) -> Result<()> {
		Err("binding has no writer".into())
	}
	/// Opt in to a declarative navigation handler on a specific development button.
	/// The destination is checked again on activation. No product command is run.
	fn allow_preview_navigation(&self, _site: Site, _id: Id, _to: Destination) -> bool {
		false
	}
	/// Override a named action's availability across pages and windows.
	/// Check the actual target again in the command handler.
	fn command_enabled(&self, _site: Site, _id: Id, _name: &str) -> Option<bool> {
		None
	}
	/// Bump when custom content depends on more than its bound scalar.
	fn view_revision(&self, _site: Site, _key: &str) -> u64 {
		0
	}
	/// Opt into primary press and drag samples in custom views. The view retains
	/// no capture after release. Never start a command from a drag sample.
	const TRACK_VIEWS: bool = false;
	/// Local logical coordinates. Return true if this view needs repainting.
	fn sample(&mut self, _view: &View, _x: f32, _y: f32, _press: bool) -> bool {
		false
	}
	/// If present, deliver Event::Message immediately on this page with a fresh ReplyTo.
	/// The default preserves sample() and its repaint-only fast path.
	fn sample_message(&mut self, view: &View, x: f32, y: f32, press: bool) -> (bool, Option<Self::Message>) {
		(self.sample(view, x, y, press), None)
	}
	/// Return an error to stop the host. Handle recoverable failures in the product.
	fn event(&mut self, event: Event<Self::Message>, ui: &mut Ui<'_>, _reply: ReplyTo<Id, Self::Message>) -> Result<()> {
		match event {
			Event::CloseRequested => ui.close(),
			Event::Escape => ui.back(),
			_ => (),
		}
		Ok(())
	}
	/// Return true when custom content has been painted. The host clips to the view.
	fn paint(&self, _view: &View, _canvas: &mut Canvas<'_>) -> Result<bool> {
		Ok(false)
	}
}
#[derive(Clone, Copy)]
struct Binding {
	id: Id,
	group: Id,
	key: Name,
}
struct Route {
	id: Id,
	group: Id,
	name: Name,
	target: Option<Binding>,
}
#[derive(Default)]
struct Registry {
	#[cfg(feature = "live")]
	projections: Vec<(Id, Name)>,
	#[cfg(feature = "live")]
	events: Vec<(Id, String)>,
	#[cfg(feature = "live")]
	navigation: Vec<(Id, Destination)>,
	bindings: Vec<Binding>,
	routes: Vec<Route>,
}
impl Registry {
	fn model(&self, b: Binding) -> Name {
		#[cfg(feature = "live")]
		if let Some((_, key)) = self.projections.iter().find(|e| e.0 == b.id) {
			return key;
		}
		b.key
	}
	fn find(&self, key: &str) -> Result<Binding> {
		self.bindings
			.iter()
			.find(|b| b.key == key)
			.copied()
			.ok_or_else(|| format!("unknown binding {key}").into())
	}
}
#[cfg(feature = "repeat")]
impl Ui<'_> {
	/// Project a keyed collection into a dedicated, initially unbound leaf form.
	/// Pass the full snapshot including conditionally hidden items.
	pub fn repeat(&mut self, group: Id, items: impl IntoIterator<Item = unuit_ui::Item>) -> Result<bool> {
		Ok(self.repeat_window(group, items, 0..usize::MAX)?.0)
	}
	/// Materialize the requested interval of expanded preorder rows. Returns (changed,total).
	pub fn repeat_window(
		&mut self,
		group: Id,
		items: impl IntoIterator<Item = unuit_ui::Item>,
		range: std::ops::Range<usize>,
	) -> Result<(bool, usize)> {
		if self.registry.bindings.iter().any(|b| b.group == group)
			|| self.registry.routes.iter().any(|r| r.group == group && r.target.is_some())
		{
			return Err("repeat requires local fields and untargeted actions".into());
		}
		let mut rows: Vec<_> = items.into_iter().take(4097).collect();
		let count = unuit_ui::__shell::project_items(&mut rows, range)?;
		let f = self.deck.get(group).ok_or("unknown repeat pane")?;
		if unuit_ui::__shell::same_items(f, &rows) {
			return Ok((false, count));
		}
		if f.composing() {
			return Err("finish composition before replacing items".into());
		}
		unuit_ui::__shell::repeat(self.deck.edit(group).unwrap(), group, rows, &mut self.changes.next_instance)?;
		Ok((true, count))
	}
	/// Resolve a Changed event (including Activate) to its item and prototype ID.
	pub fn instance(&self, id: Id) -> Option<unuit_ui::Instance> {
		self.deck.instance(id)
	}
	/// Query the press before model replacement invalidates the hit map.
	pub fn pressed_instance(&self, group: Id) -> Option<unuit_ui::Instance> {
		self.deck.pressed_instance(group)
	}
	pub fn item_form(&self, group: Id) -> Option<&Form<Id>> {
		self.deck.get(group)
	}
}
/// Temporary access to the live panes. Update a control through edit, never a
/// second model copy of the form. Do not remove controls or change IDs.
pub struct Ui<'a> {
	#[cfg(feature = "live")]
	groups: &'a mut Vec<Group>,
	#[cfg(feature = "live")]
	design: &'a mut Option<unuit_workbench::codegen::LiveDesign>,
	changes: &'a mut session::Changes,
	deck: &'a mut panes::Deck<Id>,
	registry: &'a mut Registry,
	views: &'a mut [Slot],
	site: Site,
	effect: Effect<Id>,
}
impl Ui<'_> {
	/// Signal a product-side change. Repeated signals coalesce per event.
	pub fn changed(&mut self, key: Name) {
		self.changes.mark(key)
	}
	pub fn resync(&mut self) {
		self.changes.all = true
	}
	pub fn quit(&mut self) {
		self.effect = Effect::Quit
	}
	pub fn site(&self) -> Site {
		self.site
	}
	pub fn push(&mut self, id: Id) {
		self.effect = Effect::Push(id)
	}
	pub fn back(&mut self) {
		self.effect = Effect::Back
	}
	pub fn open(&mut self, id: Id) {
		self.effect = Effect::Open(id)
	}
	/// Display this auxiliary screen in the main surface. Refused during composition.
	pub fn join_main(&mut self) {
		self.effect = Effect::Join
	}
	/// Restore the main screen and give this screen its own native window.
	pub fn detach(&mut self) {
		self.effect = Effect::Detach
	}
	pub fn close(&mut self) {
		self.effect = Effect::Close
	}
	pub fn dismiss(&mut self, id: Id) {
		self.effect = Effect::Dismiss(id)
	}
	pub fn field(&self, key: &str) -> Result<(&Form<Id>, Id)> {
		let b = self.registry.find(key)?;
		Ok((self.deck.get(b.group).ok_or("missing pane")?, b.id))
	}
	pub fn edit(&mut self, key: &str) -> Result<(&mut Form<Id>, Id)> {
		let b = self.registry.find(key)?;
		self.changed(b.key);
		self.invalidate(key);
		Ok((self.deck.edit(b.group).ok_or("missing pane")?, b.id))
	}
	/// Project a flag without focus transfer or synthetic input. Keep any bound
	/// product model in sync. A disabled or composing field remains untouched.
	pub fn set_flag(&mut self, key: &str, on: bool) -> Result<bool> {
		let (form, id) = self.field(key)?;
		if form.composing() || !form.enabled(id) || form.checked(id) == Some(on) {
			return Ok(false);
		}
		if form.checked(id).is_none() {
			return Err("expected a checkbox binding".into());
		}
		let (form, id) = self.edit(key)?;
		Ok(unuit_ui::__shell::load_flag(form, id, on))
	}
	/// Set a single selection by stable ID without synthesizing pointer input,
	/// changing keyboard ownership or emitting a second product command.
	/// The application owns the corresponding model value, when bound.
	pub fn select(&mut self, key: &str, row: Option<Id>) -> Result<bool> {
		let (form, id) = self.field(key)?;
		if form.composing() || !form.enabled(id) {
			return Ok(false);
		}
		#[cfg(feature = "data")]
		if form.editing(id).is_some() {
			return Ok(false);
		}
		let (form, id) = self.edit(key)?;
		Ok(unuit_ui::__shell::load_row(form, id, row))
	}
	/// Content-only changes with unchanged order and metrics. Structural
	/// changes and height changes must use edit() to invalidate the pane.
	#[cfg(feature = "data")]
	pub fn update_rows(&mut self, key: &str, rows: &[Id]) -> Result<()> {
		let b = self.registry.find(key)?;
		self.deck.update_rows(b.group, b.id, rows)
	}
	pub fn enable(&mut self, id: Id, enabled: bool) -> Result<()> {
		let r = self.registry.routes.iter().find(|r| r.id == id).ok_or("unknown button")?;
		self.deck.edit(r.group).ok_or("missing button pane")?.set_enabled(id, enabled);
		Ok(())
	}
	/// Request a repaint of product-owned content without touching input state.
	pub fn invalidate(&mut self, key: &str) {
		for v in self.views.iter_mut().filter(|v| v.binding.key == key) {
			v.revision = v.revision.wrapping_add(1)
		}
	}
}
impl Binding {
	fn value(self, deck: &panes::Deck<Id>, strict: bool) -> Option<Value> {
		let f = deck.get(self.group)?;
		if let Some(n) = f.number(self.id) {
			let draft = f.field(self.id)?.value();
			return Some(Value::Number(if strict { n.parse(draft).ok()? } else { n.display_value(draft) }));
		}
		f.checked(self.id).map(Value::Flag).or_else(|| f.selected(self.id).map(Value::Row))
	}
}
impl Slot {
	fn sync(&mut self, deck: &panes::Deck<Id>, revision: u64) {
		let value = self.binding.value(deck, false);
		if self.model_revision != revision || self.value != value {
			self.value = value;
			self.model_revision = revision;
			self.revision = self.revision.wrapping_add(1);
		}
	}
}
struct Slot {
	id: Id,
	binding: Binding,
	revision: u64,
	model_revision: u64,
	value: Option<Value>,
}
#[derive(Clone, Copy, PartialEq)]
enum Flow {
	Horizontal(unuit_ui::SplitRule),
	Vertical,
	Tabs,
	Leaf,
}
struct Group {
	form: bool,
	id: Id,
	parent: Id,
	title: Name,
	#[cfg(feature = "live")]
	caption: Option<String>,
	#[cfg(feature = "live")]
	display_index: usize,
	#[cfg(feature = "live")]
	stamp: u64,
	weight: f32,
	flow: Flow,
	active: Id,
}
impl Group {
	fn title(&self) -> &str {
		#[cfg(feature = "live")]
		if let Some(v) = &self.caption {
			return v;
		}
		self.title
	}
	fn layer(&self, layer: Layer<Id>) -> Layer<Id> {
		#[cfg(feature = "live")]
		{
			let mut layer = layer;
			layer.local = self.stamp;
			layer
		}
		#[cfg(not(feature = "live"))]
		{
			layer
		}
	}
}
struct Plan {
	#[cfg(feature = "live")]
	design: Option<unuit_workbench::codegen::LiveDesign>,
	groups: Vec<Group>,
	registry: Registry,
	views: Vec<Slot>,
}
/// An already compiled screen. Use the four exports of the same generated module.
pub struct Screen {
	plan: Plan,
	forms: Vec<Form<Id>>,
}
#[cfg(feature = "live")]
impl Ui<'_> {
	/// Reflow retained controls. Reject the complete revision before changing
	/// any pane if the connection contract or the input context changed.
	pub fn apply_design(&mut self, source: &str) -> std::result::Result<bool, String> {
		let seq = self
			.design_revision()
			.ok_or("screen was not built for live editing")?
			.checked_add(1)
			.ok_or("design revision exhausted")?;
		self.apply_revision(seq, source)
	}
	pub fn design_revision(&self) -> Option<u64> {
		self.design.as_ref().map(|d| d.1)
	}
	/// Use increasing per-screen sequence numbers for worker delivery. A
	/// rollback is a new revision containing an older layout.
	pub fn apply_revision(&mut self, seq: u64, source: &str) -> std::result::Result<bool, String> {
		let live = self.design.as_mut().ok_or("screen was not built for live editing")?;
		if seq <= live.1 {
			return Err("stale design revision".into());
		}
		let patch = live.prepare(source)?;
		let mut cursor = self.changes.next_instance;
		if !patch.destinations.is_empty() {
			return Err("navigation needs a workspace".into());
		}
		verify((self.groups, self.registry, self.views), self.deck, &patch, &mut cursor)?;
		self.changes.project = None;
		self.changes.reindex |= !patch.retarget.is_empty() || !patch.models.is_empty() || !patch.events.is_empty();
		Ok(commit(
			(self.groups, self.registry),
			self.views,
			self.deck,
			live,
			patch,
			seq,
			&mut self.changes.next_instance,
		))
	}
}
#[cfg(feature = "live")]
fn verify(
	(groups, registry, views): (&[Group], &Registry, &[Slot]),
	deck: &panes::Deck<Id>,
	patch: &unuit_workbench::codegen::Patch,
	_cursor: &mut Id,
) -> std::result::Result<(), String> {
	if patch.group_order.is_empty() && patch.groups.is_empty() && patch.controls.is_empty() && patch.shapes.is_empty() {
		return Ok(());
	}
	if deck.blocks_reload() {
		return Err("finish composition or pointer input before reloading".into());
	}
	if !patch.group_order.is_empty()
		&& (groups.len() + patch.created.len() != patch.group_order.len() + patch.removed.len()
			|| groups
				.iter()
				.any(|g| !patch.removed.contains(&g.id) && !patch.group_order.iter().any(|p| p.0 == g.id))
			|| patch
				.created
				.iter()
				.any(|n| deck.get(n.id).is_some() || groups.iter().any(|g| g.id == n.id)))
	{
		return Err("different compiled groups".into());
	}
	for &(a, b) in &patch.models {
		for id in [a, b] {
			let owner = registry.bindings.iter().find(|v| v.id == id).ok_or("unbound model")?;
			let f = deck.get(owner.group).ok_or("missing model form")?;
			if f.checked(id).is_none()
				&& f.number(id)
					.is_none_or(|n| matches!(n.change(), unuit_ui::NumberChange::Draft | unuit_ui::NumberChange::Sliding(_)))
			{
				return Err(format!("#{id}: finish editing before changing model"));
			}
		}
	}
	for &(id, old, to) in &patch.retarget {
		let bound = views
			.iter()
			.find(|v| v.id == id)
			.map(|v| v.binding)
			.or_else(|| registry.routes.iter().find(|r| r.id == id)?.target);
		let b = registry.bindings.iter().find(|b| b.id == to).ok_or("missing target")?;
		if bound.is_none_or(|v| v.id != old)
			|| deck
				.get(b.group)
				.is_none_or(|f| unuit_ui::__shell::index(f, to).is_none() || f.field(to).is_some() && f.number(to).is_none())
		{
			return Err(format!("#{id}: rejected connection"));
		}
	}
	for &(id, from, _) in &patch.transfers {
		if deck
			.get(from)
			.is_none_or(|f| !unuit_ui::__shell::movable(f) || unuit_ui::__shell::index(f, id).is_none())
		{
			return Err("invalid source".into());
		}
	}
	for id in &patch.removed {
		if let Some(f) = deck.get(*id)
			&& unuit_ui::__shell::screen_ids(f).any(|k| !patch.transfers.iter().any(|m| m.0 == k && m.1 == *id))
		{
			return Err("panel still contains controls".into());
		}
	}
	for shape in &patch.shapes {
		if let Some(panel) = patch.created.iter().find(|n| n.id == shape.parent) {
			if !panel.form
				|| shape
					.order
					.iter()
					.any(|id| !patch.transfers.iter().any(|m| m.0 == *id && m.2 == panel.id))
			{
				return Err("new panel requires existing controls".into());
			}
			continue;
		}
		let f = deck.get(shape.parent).ok_or("missing pane")?;
		if patch.transfers.iter().any(|&(_, a, b)| a == shape.parent || b == shape.parent) {
			if !unuit_ui::__shell::movable(f) || shape.order.is_empty() {
				return Err("move requires retained, independent forms".into());
			}
			let mut expected = unuit_ui::__shell::screen_ids(f).collect::<Vec<_>>();
			for &(id, from, to) in &patch.transfers {
				if from == shape.parent {
					if unuit_ui::__shell::index(f, id).is_none() {
						return Err("missing source control".into());
					}
					expected.retain(|&v| v != id)
				}
				if to == shape.parent {
					expected.push(id)
				}
			}
			if expected.len() != shape.order.len() || expected.iter().any(|id| !shape.order.contains(id)) {
				return Err("incompatible form topology".into());
			}
		} else {
			#[cfg(not(feature = "repeat"))]
			f.validate_order(&shape.order)?;
			#[cfg(feature = "repeat")]
			unuit_ui::__shell::check_shape(f, shape, _cursor)?;
		}
	}
	for change in &patch.groups {
		let g = groups.iter().find(|v| v.id == change.id).ok_or("unknown group")?;
		if g.form && deck.get(g.id).is_none() {
			return Err("missing form".into());
		}
	}
	for c in &patch.controls {
		let parent = patch.transfers.iter().find(|m| m.0 == c.id).map_or(c.parent, |m| m.1);
		let f = deck.get(parent).ok_or("missing pane")?;
		#[cfg(feature = "repeat")]
		let f = unuit_ui::__shell::prototype(f);
		if c.input_label.is_some() && !unuit_ui::__shell::has_spec(f, c.id)
			|| unuit_ui::__shell::index(f, c.id).is_none()
			|| c.action.is_some()
				&& !matches!(
					f.describe(c.id),
					Some(unuit_ui::Description::Action { .. } | unuit_ui::Description::Checkbox(_))
				) {
			return Err("control shape changed".into());
		}
	}
	Ok(())
}
#[cfg(feature = "live")]
fn commit(
	(groups, registry): (&mut Vec<Group>, &mut Registry),
	views: &mut [Slot],
	deck: &mut panes::Deck<Id>,
	live: &mut unuit_workbench::codegen::LiveDesign,
	patch: unuit_workbench::codegen::Patch,
	seq: u64,
	_next: &mut Id,
) -> bool {
	let changed = !patch.group_order.is_empty() || !patch.groups.is_empty() || !patch.controls.is_empty() || !patch.shapes.is_empty();
	if changed {
		deck.cancel_slides();
		for panel in &patch.created {
			if panel.form {
				deck.add_live(panel.id)
			}
			groups.push(Group {
				id: panel.id,
				form: panel.form,
				parent: 0,
				title: "",
				caption: Some(panel.title.clone()),
				display_index: groups.len(),
				stamp: 0,
				weight: f32::from(panel.weight.max(1)),
				flow: if panel.tabs {
					Flow::Tabs
				} else if panel.form {
					Flow::Leaf
				} else {
					panel.rule.map_or(Flow::Vertical, Flow::Horizontal)
				},
				active: patch.group_order.iter().find(|v| v.1 == panel.id).map_or(0, |v| v.0),
			});
		}
		deck.relocate(&patch.transfers);
		if !patch.removed.is_empty() {
			groups.retain(|g| !patch.removed.contains(&g.id));
			deck.remove_live(&patch.removed)
		}
		for (a, b) in patch.models {
			let find = |id| registry.model(*registry.bindings.iter().find(|v| v.id == id).unwrap());
			let pair = [(a, find(b)), (b, find(a))];
			registry.projections.retain(|p| p.0 != a && p.0 != b);
			registry.projections.extend(pair)
		}
		for event in patch.events {
			registry.events.retain(|p| p.0 != event.0);
			registry.events.push(event)
		}
		for &(id, _, to) in &patch.retarget {
			let binding = *registry.bindings.iter().find(|b| b.id == to).unwrap();
			if let Some(r) = registry.routes.iter_mut().find(|r| r.id == id) {
				r.target = Some(binding)
			}
			if let Some(v) = views.iter_mut().find(|v| v.id == id) {
				v.binding = binding;
				v.value = None;
				v.revision = v.revision.wrapping_add(1)
			}
		}
		let relocate = |id, group: &mut Id| {
			if let Some(m) = patch.transfers.iter().find(|m| m.0 == id) {
				*group = m.2
			}
		};
		for b in &mut registry.bindings {
			relocate(b.id, &mut b.group)
		}
		for r in &mut registry.routes {
			relocate(r.id, &mut r.group);
			if let Some(t) = &mut r.target {
				relocate(t.id, &mut t.group)
			}
		}
		for v in views {
			relocate(v.binding.id, &mut v.binding.group);
			v.sync(deck, v.model_revision)
		}
	}
	// Remap fixed parent slots for placement only. Tab actions use stable group IDs even when a sibling is removed.
	if !patch.group_order.is_empty() {
		for g in groups.iter_mut() {
			g.parent = patch.group_order.iter().find(|v| v.0 == g.id).unwrap().1
		}
		for i in 0..groups.len() {
			if groups[i].flow == Flow::Tabs && !patch.group_order.contains(&(groups[i].active, groups[i].id)) {
				groups[i].active = patch.group_order.iter().find(|v| v.1 == groups[i].id).unwrap().0;
			}
			let parent = groups[i].parent;
			let rank = groups[..i].iter().filter(|g| g.parent == parent).count();
			let id = patch.group_order.iter().filter(|p| p.1 == parent).nth(rank).unwrap().0;
			groups[i].display_index = groups.iter().position(|g| g.id == id).unwrap();
			groups[i].stamp = groups[i].stamp.wrapping_add(1);
		}
	}
	#[cfg(not(feature = "repeat"))]
	for shape in patch.shapes {
		deck.edit(shape.parent).unwrap().reorder_controls(&shape.order)
	}
	for change in patch.groups {
		let g = groups.iter_mut().find(|g| g.id == change.id).unwrap();
		if g.title() != change.label {
			g.caption = Some(change.label);
			g.stamp = g.stamp.wrapping_add(1)
		}
		if let Some(rule) = change.rule {
			g.flow = Flow::Horizontal(rule)
		}
		g.weight = f32::from(change.grow.max(1));
		if g.form
			&& let Some(cols) = change.columns
		{
			let mut f = Form::<Id>::new([]).unwrap();
			let _ = match cols.count {
				1 => Ok(()),
				2 => f.columns(cols.gap, [cols.tracks[0], cols.tracks[1]]),
				3 => f.columns(cols.gap, cols.tracks),
				_ => Ok(()),
			};
			unuit_ui::__shell::adopt_columns(deck.edit(g.id).unwrap(), f)
		}
	}
	#[cfg(feature = "repeat")]
	{
		let mut dirty = std::collections::BTreeSet::new();
		for shape in patch.shapes {
			dirty.insert(shape.parent);
			unuit_ui::__shell::migrate_slots(deck.edit(shape.parent).unwrap(), shape, _next);
		}
		for c in patch.controls {
			dirty.insert(c.parent);
			unuit_ui::__shell::apply_slot(deck.edit(c.parent).unwrap(), c);
		}
		for group in dirty {
			unuit_ui::__shell::refresh_instances(deck.edit(group).unwrap())
		}
	}
	#[cfg(not(feature = "repeat"))]
	for c in patch.controls {
		let f = deck.edit(c.parent).unwrap();
		if let Some(label) = c.input_label {
			f.live_label(c.id, label);
		}
		if let Some(label) = c.action {
			f.live_caption(c.id, label);
		}
		f.live_span(c.id, c.span);
	}
	*live = patch.next;
	live.1 = seq;
	changed
}
impl Screen {
	#[cfg(feature = "live")]
	pub fn with_design(mut self, source: &str) -> Result<Self> {
		self.plan.design = Some(unuit_workbench::codegen::LiveDesign::parse(source)?);
		Ok(self)
	}

	fn structure(
		groups: &[(Id, Id, Name)],
		grow: &[u8],
		links: &[(Id, &str, &str)],
		forms: &[Form<Id>],
	) -> Result<(Plan, BTreeMap<Id, Id>)> {
		let n = forms.len();
		if n == 0 || n > 128 || groups.len() != n || grow.len() != n {
			return Err("inconsistent group count".into());
		}
		let mut plan = Plan {
			#[cfg(feature = "live")]
			design: None,
			groups: vec![],
			registry: Registry::default(),
			views: vec![],
		};
		let mut ids = BTreeMap::new();
		for (i, &(id, parent, title)) in groups.iter().enumerate() {
			if id == 0 || id >= HEADER || ids.insert(id, 0).is_some() || parent != 0 && !plan.groups.iter().any(|g| g.id == parent) {
				return Err(format!("invalid group {id}").into());
			}
			for k in unuit_ui::__shell::screen_ids(&forms[i]) {
				if k == 0 || k >= HEADER || ids.insert(k, id).is_some() {
					return Err(format!("duplicate or reserved control {k}").into());
				}
			}
			let children = groups.iter().filter(|c| c.1 == id).count();
			let mode = links.iter().find(|l| l.0 == id).map_or("", |l| l.2);
			let flow = if let Some(rule) = unuit_ui::SplitRule::parse(mode) {
				if matches!(rule, unuit_ui::SplitRule::Fold(_))
					&& (children != 2
						|| !groups
							.iter()
							.find(|v| v.1 == id)
							.is_some_and(|child| links.iter().any(|l| l.0 == child.0 && l.2.starts_with("view:"))))
				{
					return Err("fold requires a leading view and a body".into());
				}
				Flow::Horizontal(rule)
			} else {
				match mode {
					"split-y" => Flow::Vertical,
					"tabs" => Flow::Tabs,
					"" if children > 0 => Flow::Vertical,
					"" => Flow::Leaf,
					v if v.starts_with("view:") => Flow::Leaf,
					_ => return Err(format!("unknown layout {mode}").into()),
				}
			};
			if (!mode.is_empty() && unuit_ui::__shell::screen_ids(&forms[i]).next().is_some())
				|| (flow == Flow::Leaf && children != 0)
				|| (flow != Flow::Leaf && !mode.is_empty() && children < 2)
			{
				return Err(format!("invalid children for group {id}").into());
			}
			plan.groups.push(Group {
				form: unuit_ui::__shell::screen_ids(&forms[i]).next().is_some(),
				id,
				parent,
				#[cfg(feature = "live")]
				caption: None,
				#[cfg(feature = "live")]
				display_index: i,
				#[cfg(feature = "live")]
				stamp: 0,
				title,
				flow,
				active: groups.iter().find(|g| g.1 == id).map_or(0, |g| g.0),
				weight: f32::from(grow[i].max(1)),
			});
		}

		Ok((plan, ids))
	}
	/// Compute the same logical rectangles used by the runtime, without installing
	/// bindings, creating windows or executing application code.
	pub fn measure_layout(
		groups: &[(Id, Id, Name)],
		grow: &[u8],
		links: &[(Id, &str, &str)],
		forms: &[Form<Id>],
		tabs: &[(Id, Id)],
		bounds: Bounds,
	) -> Result<Vec<(Id, ScreenPart, Bounds)>> {
		let (mut plan, _) = Self::structure(groups, grow, links, forms)?;
		for &(parent, id) in tabs {
			if plan.groups.iter().any(|g| g.id == id && g.parent == parent)
				&& let Some(t) = plan.groups.iter_mut().find(|g| g.id == parent && g.flow == Flow::Tabs)
			{
				t.active = id
			}
		}
		let mut layers = vec![];
		plan.place(None, bounds.local(0., 0., bounds.w, bounds.h - 1.), &mut layers)
			.map_err(|e| format!("panel #{} needs at least {:.0} DIP", e.group, e.required_width))?;
		Ok(layers
			.into_iter()
			.map(|v| {
				let (id, part) = if v.id >= TAB {
					let id = v.id - TAB;
					(id, ScreenPart::Tab(v.revision == u64::from(id)))
				} else if v.id >= HEADER {
					(v.id - HEADER, ScreenPart::Panel)
				} else {
					(v.id, ScreenPart::Form)
				};
				(id, part, v.bounds)
			})
			.collect())
	}
	pub fn new<const N: usize>(groups: &[(Id, Id, Name)], grow: &[u8], links: &[(Id, Name, Name)], forms: [Form<Id>; N]) -> Result<Self> {
		let (mut plan, ids) = Self::structure(groups, grow, links, &forms)?;
		for (i, &(id, kind, key)) in links.iter().enumerate() {
			let group = *ids.get(&id).ok_or("unknown link ID")?;
			if (group == 0) != (kind == "group") || key.is_empty() || links[..i].iter().any(|l| l.0 == id) {
				return Err(format!("invalid link {id}").into());
			}
			if !matches!(kind, "group" | "primary" | "action") {
				if plan.registry.bindings.iter().any(|b| b.key == key) {
					return Err(format!("duplicate binding {key}").into());
				}
				plan.registry.bindings.push(Binding { id, group, key })
			}
		}
		for &(id, kind, key) in links {
			if kind == "group" {
				if let Some(k) = key.strip_prefix("view:") {
					plan.views.push(Slot {
						id,
						binding: plan.registry.find(k)?,
						revision: 0,
						model_revision: 0,
						value: None,
					})
				}
			} else if matches!(kind, "primary" | "action") {
				let (name, target) = if let Some((name, k)) = key.split_once('@') {
					let b = plan.registry.find(k)?;
					if links.iter().any(|l| l.0 == b.id && matches!(l.1, "text" | "search" | "caption")) {
						return Err("text cannot be a command target".into());
					}
					(name, Some(b))
				} else {
					(key, None)
				};
				plan.registry.routes.push(Route {
					id,
					group: ids[&id],
					name,
					target,
				})
			}
		}
		Ok(Self { plan, forms: forms.into() })
	}
	pub fn run<A: Application>(self, options: Options<Id>, min_height: f32, app: A) -> Result<A> {
		Session::new(Window::new(1, options, 1, min_height, self)).run(app)
	}
	fn mount<A: Application>(self, style: PanelStyle<Id>, height: f32, id: Id) -> Mounted<A> {
		let state = Panel { plan: self.plan, style };
		let mut page = Page::new(id, Form::new([]).unwrap());
		#[cfg(feature = "live")]
		{
			page.probe = Some(|s: &State<A>, site, l, x, y| {
				let id = l.id.checked_sub(HEADER)?;
				let slot = s
					.panels
					.get(&site)?
					.plan
					.views
					.iter()
					.find(|v| v.id == id && v.revision == l.revision)?;
				let bounds = view_bounds(l.bounds);
				if !bounds.contains(x, y) {
					return None;
				}
				let v = View {
					site,
					id,
					key: slot.binding.key,
					value: slot.value,
					bounds,
				};
				let mut hit = v.inspect(&s.app, x, y)?;
				hit.bounds = Layer::new(id, hit.bounds, 0).within(l.visible()).visible();
				Some((id, hit))
			});
		}
		page.composition = Some(super::layers::Composition {
			height,
			renderer: super::layers::Renderer::Scoped(|s: &State<A>, site, b| layout(&s.panels[&site], b), draw::<A>),
		});
		for (g, f) in state.plan.groups.iter().zip(self.forms) {
			if unuit_ui::__shell::screen_ids(&f).next().is_some() {
				page = page.pane(g.id, f)
			}
		}
		let tabs = state.plan.tab_ids();
		page = page.tab_actions(tabs);
		if A::TRACK_VIEWS {
			for slot in &state.plan.views {
				page.scrubs.push((HEADER + slot.id, Tracker::Keyed))
			}
		}
		(state, page)
	}
}
type Mounted<A> = (Panel, Page<State<A>, Id>);
fn view_bounds(b: Bounds) -> Bounds {
	View::content_bounds(b)
}
fn sample<A: Application>(s: &mut State<A>, site: Site, layer: Id, input: Scrub) -> Option<A::Message> {
	let slot = s
		.panels
		.get_mut(&site)
		.unwrap()
		.plan
		.views
		.iter_mut()
		.find(|v| v.id + HEADER == layer)?;
	let bounds = view_bounds(input.bounds);
	let view = View {
		site,
		id: slot.id,
		key: slot.binding.key,
		value: slot.value,
		bounds,
	};
	let (changed, msg) = view.dispatch(&mut s.app, input.x, input.y, input.pressed);
	if changed {
		slot.revision = slot.revision.wrapping_add(1)
	}
	msg
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScreenPart {
	Tab(bool),
	Panel,
	Form,
}
struct Panel {
	plan: Plan,
	style: PanelStyle<Id>,
}
struct State<A> {
	changes: session::Changes,
	app: A,
	panels: BTreeMap<Site, Panel>,
}

/// First undersized panel in the active split hierarchy, in logical units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PanelShortage {
	pub group: u32,
	pub available: Bounds,
	pub required_width: f32,
	pub required_height: f32,
}
impl PanelShortage {
	pub fn check(group: u32, b: Bounds, tabs: usize) -> std::result::Result<(), Self> {
		let w = 120_f32.max(tabs as f32 * 52.);
		if b.w >= w && b.h >= 96. && b.w.is_finite() && b.h.is_finite() {
			Ok(())
		} else {
			Err(Self {
				group,
				available: b,
				required_width: w,
				required_height: 96.,
			})
		}
	}
}
impl std::fmt::Display for PanelShortage {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		write!(
			f,
			"#{}  必要 {:.0}×{:.0} dip  /  割当 {:.0}×{:.0}",
			self.group,
			self.required_width,
			self.required_height,
			self.available.w.max(0.).floor(),
			self.available.h.max(0.).floor()
		)
	}
}
impl Screen {
	/// Check the content rectangle after window margins, before presentation.
	pub fn check_layout(&self, b: Bounds) -> std::result::Result<(), PanelShortage> {
		self.plan.place(None, b.local(0., 0., b.w, b.h - 1.), &mut vec![])
	}
}
impl Plan {
	fn tab_ids(&self) -> impl Iterator<Item = Id> + '_ {
		self.groups
			.iter()
			.filter(|g| self.groups.iter().any(|p| p.id == g.parent && p.flow == Flow::Tabs))
			.map(|g| TAB + g.id)
	}
	fn route<M>(&mut self, deck: &panes::Deck<Id>, s: Signal<Id, M>) -> Option<Event<M>> {
		let outcome = match s {
			Signal::Opened => return Some(Event::Opened),
			Signal::CloseRequested => return Some(Event::CloseRequested),
			Signal::Message(m) => return Some(Event::Message(m)),
			Signal::Escape => return Some(Event::Escape),
			Signal::Input(o) => o,
		};
		let id = match outcome {
			Outcome::Changed(i) | Outcome::Submit(i) | Outcome::Toggled(i, _) | Outcome::Activate(i) | Outcome::Focus(Some(i)) => i,
			Outcome::Decided { list, .. } => list,
			_ => return None,
		};
		if let Outcome::Activate(_) = outcome {
			if (TAB..SMALL).contains(&id) {
				let g = self.groups.iter().find(|g| g.id == id - TAB)?;
				let (parent, active) = (g.parent, g.id);
				let p = self.groups.iter_mut().find(|p| p.id == parent && p.flow == Flow::Tabs)?;
				if p.active == active {
					return None;
				}
				p.active = active;
				return Some(Event::Tab { group: parent, active });
			}
			if let Some(r) = self.registry.routes.iter().find(|r| r.id == id) {
				if !deck.get(r.group)?.enabled(id) {
					return Some(Event::Blocked(id));
				}
				let target = match r.target {
					Some(b) => match b.value(deck, true) {
						Some(v) => Some(v),
						None => return Some(Event::Blocked(id)),
					},
					None => None,
				};
				return Some(Event::Command { id, name: r.name, target });
			}
		}
		let key = self.registry.bindings.iter().find(|b| b.id == id).map(|b| b.key);
		Some(Event::Changed { id, key, outcome })
	}
	fn place(&self, parent: Option<&Group>, b: Bounds, layers: &mut Vec<Layer<Id>>) -> std::result::Result<(), PanelShortage> {
		let id = parent.map_or(0, |g| g.id);
		let flow = parent.map_or(Flow::Vertical, |g| g.flow);
		let children = self.groups.iter().enumerate().filter(|(_, g)| g.parent == id);
		#[cfg(feature = "live")]
		let children = children.map(|(_, g)| (g.display_index, &self.groups[g.display_index]));
		let mut children = children;
		let count = children.clone().count();
		PanelShortage::check(id, b, if flow == Flow::Tabs { count } else { 0 })?;
		if let Some(p) = parent.filter(|g| g.flow == Flow::Tabs) {
			let w = b.w / count as f32;

			for (i, (_, g)) in children.enumerate() {
				let key = TAB + g.id;
				layers.push(g.layer(Layer::new(key, b.local(i as f32 * w, 0., w - 4., 36.), p.active as u64).action(key)));
				if g.id == p.active {
					self.place(Some(g), b.local(0., 42., b.w, b.h - 42.), layers)?;
				}
			}
			return Ok(());
		}
		let own = parent.is_some_and(|g| g.form || flow == Flow::Leaf);
		let total = children.clone().map(|(_, g)| g.weight).sum::<f32>() + if own { 1. } else { 0. };
		let x = if let Flow::Horizontal(rule) = flow {
			if rule.folded(b.w) {
				return self.place(Some(children.nth(1).unwrap().1), b, layers);
			}
			!rule.stacked(b.w)
		} else {
			false
		};
		let unit = if x { b.w } else { b.h } / total;
		let mut offset = 0.;
		if own {
			let rect = b.local(0., 0., b.w, unit - if count > 0 { 6. } else { 0. });
			PanelShortage::check(id, rect, 0)?;
			let revision = self.views.iter().find(|v| v.id == id).map_or(0, |v| v.revision);
			layers.push(parent.unwrap().layer(Layer::new(HEADER + id, rect, revision)));
			if parent.unwrap().form {
				layers.push(Layer::new(id, rect.local(10., 34., rect.w - 20., rect.h - 40.), 0))
			}
			offset = unit
		}
		for (_, g) in children {
			let size = unit * g.weight;
			let rect = if x {
				b.local(offset, 0., size - 6., b.h)
			} else {
				b.local(0., offset, b.w, size - 6.)
			};
			self.place(Some(g), rect, layers)?;
			offset += size
		}
		Ok(())
	}
}
fn layout(s: &Panel, b: Bounds) -> Layout<Id> {
	let mut layers = Vec::new();
	let content = b.local(0., 0., b.w, b.h - 1.);
	if s.plan.place(None, content, &mut layers).is_err() {
		layers.clear();
		layers.push(Layer::new(SMALL, content, 0))
	}
	Layout::new(b.local(0., b.h - 1., b.w, 1.), 0, layers)
}
fn label(c: &mut Canvas<'_>, b: Bounds, t: &str, size: f32, color: u32) -> Result<()> {
	let run = c
		.prepare(t, size, b.h, Mode::End(b.w))
		.map_err(|e| format!("screen label: {e:?}"))?;
	c.text(b, &run, color, 0.);
	Ok(())
}
fn draw<A: Application>(state: &State<A>, site: Site, l: Layer<Id>, c: &mut Canvas<'_>) -> Result<()> {
	let b = l.bounds;
	let s = &state.panels[&site];
	let colors = s.style.field.colors;
	if l.id == SMALL {
		let msg = s
			.plan
			.place(None, b, &mut vec![])
			.err()
			.map_or_else(|| "領域不足".into(), |e| e.to_string());
		return label(c, b, &msg, 16., colors.text);
	}
	if l.id >= TAB {
		let g = s.plan.groups.iter().find(|g| g.id == l.id - TAB).ok_or("missing tab")?;
		let active = l.revision == u64::from(g.id);
		c.rect(b, 6., if active { s.style.primary } else { colors.fill }, 0.);
		return label(
			c,
			b.local(12., 0., b.w - 16., b.h),
			g.title(),
			15.,
			if active { s.style.on_primary } else { colors.text },
		);
	}
	let id = l.id - HEADER;
	let g = s.plan.groups.iter().find(|g| g.id == id).ok_or("missing group")?;
	c.rect(b, 8., colors.fill, 0.);
	label(c, b.local(12., 3., b.w - 24., 28.), g.title(), 15., colors.muted)?;
	if let Some(v) = s.plan.views.iter().find(|v| v.id == id) {
		let bounds = view_bounds(b);
		let view = View {
			site,
			id,
			key: v.binding.key,
			value: v.value,
			bounds,
		};
		if !view.paint_on(&state.app, c)? {
			let text = match v.value {
				None => "—".into(),
				Some(Value::Row(i)) => format!("#{i}"),
				Some(Value::Number(i)) => i.to_string(),
				Some(Value::Flag(b)) => if b { "ON" } else { "OFF" }.into(),
			};
			label(c, bounds, &text, 20., colors.text)?
		}
	}
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;
	use unuit_ui::{Choice, Control, Number, Unit};
	struct App;
	impl Application for App {
		type Message = ();
		fn event(&mut self, _: Event<()>, _: &mut Ui<'_>, _: ReplyTo<Id, ()>) -> Result<()> {
			Ok(())
		}
	}
	fn empty() -> Form<Id> {
		Form::new([]).unwrap()
	}
	#[test]
	fn fixture_and_product_use_one_clipped_view() {
		struct Fixture;
		impl Application for Fixture {
			type Message = (f32, f32, bool);
			const TRACK_VIEWS: bool = true;
			fn fonts(&self) -> Result<unuit_ui::software::Fonts> {
				Ok(unuit_ui::software::Fonts::empty())
			}
			fn sample_message(&mut self, _: &View, x: f32, y: f32, press: bool) -> (bool, Option<Self::Message>) {
				(true, Some((x, y, press)))
			}
			fn probe(&self, _: &View, _: f32, _: f32) -> Option<Probe> {
				Some(Probe {
					token: 1,
					kind: ProbeKind::Mark,
					bounds: unuit::area(0., 0., 20., 20.),
				})
			}
			fn paint(&self, _: &View, c: &mut Canvas<'_>) -> Result<bool> {
				c.rect(unuit::area(0., 0., 20., 20.), 0., 0xffcc77, 0.);
				Ok(true)
			}
		}
		let links = [(1, "group", "view:visible"), (2, "check", "visible")];
		assert!(View::from_links((1, 1), 1, &links, [4., 4.], Some(Value::Row(2))).is_err());
		let mut v = View::from_links((1, 1), 1, &links, [4., 4.], Some(Value::Flag(true))).unwrap();
		v.bounds = unuit::area(2., 2., 4., 4.);
		let mut preview = ViewPreview::new(Fixture, None).unwrap();
		let mut pixels = [0; 144];
		assert!(preview.paint(&v, 12, &mut pixels, 1.5).unwrap());
		for (i, pixel) in pixels.iter().enumerate() {
			assert_eq!(
				*pixel,
				if (3..9).contains(&(i % 12)) && (3..9).contains(&(i / 12)) {
					0xffcc77
				} else {
					0
				}
			);
		}
		assert_eq!(preview.sample(&v, 3., 4., true), (true, Some((1., 2., true))));
		assert_eq!(preview.sample(&v, 6., 4., false), (false, None));
		assert_eq!(v.dispatch(&mut App, 3., 4., true), (false, None));
		assert_eq!(preview.inspect(&v, 4., 4.).unwrap().bounds, v.bounds);
		assert!(preview.inspect(&v, 6., 4.).is_none());
	}
	#[test]
	fn responsive_split_uses_local_width_and_protects_forms() {
		let make = |mode, first: &'static str| {
			Screen::new(
				&[(1, 0, "split"), (2, 1, "side"), (3, 1, "body")],
				&[1, 1, 3],
				&[(1, "group", mode), (4, "check", "item"), (2, "group", first)][..if first.is_empty() { 2 } else { 3 }],
				[empty(), empty(), Form::new([Control::checkbox(4, "item", false)]).unwrap()],
			)
		};
		let small = unuit::area(200., 0., 399., 560.);
		let edge = unuit::area(200., 0., 400., 560.);
		let stacked = make("stack:400", "").unwrap();
		assert!(stacked.check_layout(small).is_ok());
		assert!(stacked.check_layout(edge).is_err());
		assert!(make("fold:400", "").is_err());
		assert!(make("fold:400", "view:item").unwrap().check_layout(small).is_ok());
	}
	#[test]
	fn narrow_layout_reports_child() {
		let s = Screen::new(
			&[(1, 0, "split"), (2, 1, "left"), (3, 1, "right")],
			&[1, 1, 3],
			&[(1, "group", "split-x")],
			[empty(), empty(), empty()],
		)
		.unwrap();
		let e = s.check_layout(unuit::area(0., 0., 400., 300.)).unwrap_err();
		assert_eq!(e.group, 2);
		assert_eq!(e.available.w, 94.);
		assert_eq!(e.required_width, 120.);
		assert!(s.check_layout(unuit::area(0., 0., 504., 300.)).is_ok());
	}
	fn screen() -> Mounted<App> {
		Screen::new(
			&[(1, 0, "root"), (2, 1, "tabs"), (3, 2, "input"), (4, 2, "other"), (5, 1, "detail")],
			&[0, 2, 0, 0, 1],
			&[
				(1, "group", "split-x"),
				(2, "group", "tabs"),
				(5, "group", "view:gain"),
				(6, "number", "gain"),
				(7, "action", "use@gain"),
			],
			[
				empty(),
				empty(),
				Form::new([Control::number(
					6,
					"gain",
					Number::new(0, 200, 1, 132, Unit::new("%", 1, 0).unwrap()).unwrap(),
				)])
				.unwrap(),
				Form::new([Control::button(7)]).unwrap(),
				empty(),
			],
		)
		.unwrap()
		.mount::<App>(PanelStyle::default(), 480., 1)
	}
	#[cfg(feature = "live")]
	#[test]
	fn live_split_rebind_and_undo() {
		let src = "UNUIT\t3\t10\t7\n1\t0\tgroup\t1\t1\t0\t8\t0\t1\tsplit-x\t0\tRoot\n3\t1\tgroup\t1\t1\t0\t8\t0\t1\t\t0\tA\n6\t3\tslider\t132\t1\t0\t8\t0\t1\tgain\t0\t感度\n8\t3\taction\t1\t1\t0\t8\t0\t1\treset\t0\tReset\n4\t1\tgroup\t1\t1\t0\t8\t0\t1\t\t0\tB\n7\t4\taction\t1\t1\t0\t8\t0\t1\tuse@gain\t0\tUse\n9\t4\tnumber\t50\t1\t0\t8\t0\t1\theight\t0\t感度\n";
		let mut live = unuit_workbench::codegen::LiveDesign::parse(src).unwrap();
		let (mut s, mut page) = Screen::new(
			&[(1, 0, "Root"), (3, 1, "A"), (4, 1, "B")],
			&[1; 3],
			&[
				(1, "group", "split-x"),
				(6, "slider", "gain"),
				(8, "action", "reset"),
				(7, "action", "use@gain"),
				(9, "number", "height"),
			],
			[
				empty(),
				Form::new([
					Control::number(
						6,
						"gain",
						Number::new(0, 200, 1, 132, Unit::new("%", 1, 0).unwrap()).unwrap().slider(),
					),
					Control::button(8),
				])
				.unwrap(),
				Form::new([
					Control::button(7),
					Control::number(9, "height", Number::new(0, 100, 1, 50, Unit::new("%", 1, 0).unwrap()).unwrap()),
				])
				.unwrap(),
			],
		)
		.unwrap()
		.mount::<App>(PanelStyle::default(), 480., 1);
		let dst = src
			.replace("10\t7\n", "12\t9\n")
			.replace("4\t1\tgroup", "10\t1\tgroup\t1\t1\t0\t8\t0\t1\tsplit-y\t0\tStack\n4\t10\tgroup")
			.replace("6\t3\tslider", "6\t11\tslider")
			.replace("use@gain", "use@height")
			+ "11\t10\tgroup\t1\t1\t0\t8\t0\t1\t\t0\tNew\n";
		let d = &mut page.panes;
		let f = d.edit(3).unwrap().field_mut(6).unwrap();
		f.clear();
		f.insert("157").unwrap();
		let plan = &mut s.plan;
		for (seq, doc, owner, target) in [(1, dst.as_str(), 11, 9), (2, src, 3, 6)] {
			let patch = live.prepare(doc).unwrap();
			verify((&plan.groups, &plan.registry, &plan.views), d, &patch, &mut 0).unwrap();
			commit(
				(&mut plan.groups, &mut plan.registry),
				&mut plan.views,
				d,
				&mut live,
				patch,
				seq,
				&mut 0,
			);
			assert_eq!(plan.registry.routes[1].target.unwrap().id, target);
			assert_eq!(d.get(owner).unwrap().field(6).unwrap().value(), "157");
			assert_eq!(d.get(11).is_some(), seq == 1);
			plan.place(None, unuit::area(0., 0., 1000., 600.), &mut vec![]).unwrap();
		}
		let tabs = dst.replace("split-y", "tabs");
		let mut obsolete = None;
		for (seq, doc) in [(3, tabs.as_str()), (4, src)] {
			let patch = live.prepare(doc).unwrap();
			verify((&plan.groups, &plan.registry, &plan.views), d, &patch, &mut 0).unwrap();
			commit(
				(&mut plan.groups, &mut plan.registry),
				&mut plan.views,
				d,
				&mut live,
				patch,
				seq,
				&mut 0,
			);
			let ids = plan.tab_ids().collect::<Vec<_>>();
			let click = |id| Signal::<_, ()>::Input(Outcome::Activate(id));
			if seq == 3 {
				assert_eq!(ids.len(), 2);
				obsolete = Some(ids[1]);
				assert!(matches!(plan.route(d, click(ids[1])), Some(Event::Tab { group: 10, active: 11 })));
			} else {
				assert!(ids.is_empty());
				assert!(plan.route(d, click(obsolete.unwrap())).is_none());
			}
		}
		assert!(live.prepare(&src.replace("use@gain", "run@height")).is_err());
		let text = src
			.replace("number\t50", "text\t1")
			.replace("height\t0\t感度", "height\t0\tprivate draft");
		let untrusted = unuit_workbench::codegen::LiveDesign::parse(&text).unwrap();
		let error = untrusted.prepare(&text.replace("use@gain", "use@height")).err().unwrap();
		assert!(!error.contains("private draft"));
		assert_eq!(plan.registry.routes[1].target.unwrap().id, 6);
		assert_eq!(d.get(3).unwrap().field(6).unwrap().value(), "157");
	}
	#[cfg(feature = "live")]
	#[test]
	fn live_transfer_keeps_numeric_draft_and_rebinds_consumers() {
		let (mut s, mut page) = screen();
		let d = &mut page.panes;
		*d.edit(3).unwrap() = Form::new([
			Control::number(
				6,
				"gain",
				Number::new(0, 200, 1, 132, Unit::new("%", 1, 0).unwrap()).unwrap().slider(),
			),
			Control::button(8),
		])
		.unwrap();
		let field = d.edit(3).unwrap().field_mut(6).unwrap();
		field.clear();
		field.insert("157").unwrap();
		let src = "UNUIT\t3\t9\t5\n3\t0\tgroup\t1\t1\t0\t8\t0\t1\t\t0\tA\n6\t3\tslider\t132\t1\t0\t8\t0\t1\tgain\t0\t感度\n8\t3\taction\t1\t1\t0\t8\t0\t1\treset\t0\tReset\n4\t0\tgroup\t1\t1\t0\t8\t0\t1\t\t0\tB\n7\t4\taction\t1\t1\t0\t8\t0\t1\tuse@gain\t0\tUse\n";
		let mut live = unuit_workbench::codegen::LiveDesign::parse(src).unwrap();
		let dst = src.replace("6\t3\tslider", "6\t4\tslider");
		let plan = &mut s.plan;
		for (seq, doc, owner) in [(1, dst.as_str(), 4), (2, src, 3)] {
			let patch = live.prepare(doc).unwrap();
			verify((&plan.groups, &plan.registry, &plan.views), d, &patch, &mut 0).unwrap();
			commit(
				(&mut plan.groups, &mut plan.registry),
				&mut plan.views,
				d,
				&mut live,
				patch,
				seq,
				&mut 0,
			);
			assert_eq!(plan.registry.find("gain").unwrap().group, owner);
			assert_eq!(plan.registry.routes[0].target.unwrap().group, owner);
			assert_eq!(plan.views[0].binding.group, owner);
			assert_eq!(plan.views[0].value, Some(Value::Number(157)));
			assert_eq!(d.get(owner).unwrap().field(6).unwrap().value(), "157");
			assert_eq!(d.get(owner).unwrap().number(6).unwrap().value(), 132);
		}
	}
	#[cfg(feature = "live")]
	#[test]
	fn live_sibling_order_preserves_draft_and_tab_identity() {
		let (mut s, mut page) = screen();
		let d = &mut page.panes;
		let f = d.edit(3).unwrap();
		*f = Form::new([
			Control::text(6, unuit_ui::Field::new(unuit_ui::Editor::new("draft".into()).unwrap(), 16)),
			Control::button(8),
		])
		.unwrap();
		f.set_active(true);
		f.focus_on(6);
		let src = "UNUIT\t3\t9\t7\n1\t0\tgroup\t1\t1\t0\t8\t0\t1\tsplit-x\t0\troot\n2\t1\tgroup\t1\t1\t0\t8\t0\t1\ttabs\t0\ttabs\n3\t2\tgroup\t1\t1\t0\t8\t0\t1\t\t0\tinput\n6\t3\ttext\t1\t1\t0\t8\t0\t1\t\t0\t\n8\t3\taction\t1\t1\t0\t8\t0\t1\tsave\t0\tSave\n4\t2\tgroup\t1\t1\t0\t8\t0\t1\t\t0\tother\n5\t1\tgroup\t1\t1\t0\t8\t0\t1\t\t0\tdetail\n";
		let mut lines: Vec<_> = src.lines().collect();
		lines.swap(3, 6);
		lines.swap(4, 5);
		let new = lines.join("\n") + "\n";
		let mut live = unuit_workbench::codegen::LiveDesign::parse(src).unwrap();
		for (seq, doc, first, tab) in [(1, new.as_str(), 8, 3usize), (2, src, 6, 2)] {
			let patch = live.prepare(doc).unwrap();
			let plan = &mut s.plan;
			verify((&plan.groups, &plan.registry, &plan.views), d, &patch, &mut 0).unwrap();
			assert!(commit(
				(&mut plan.groups, &mut plan.registry),
				&mut plan.views,
				d,
				&mut live,
				patch,
				seq,
				&mut 0
			));
			assert_eq!(plan.groups[2].display_index, tab);
			assert_eq!(plan.groups[1].active, 3);
			let f = d.get(3).unwrap();
			assert_eq!(unuit_ui::__shell::screen_ids(f).next(), Some(first));
			assert_eq!(f.focus(), Some(6));
			assert_eq!(f.field(6).unwrap().value(), "draft");
		}
		// Wrap the active tab, then unwrap it. The remaining sibling keeps its original key.
		let nested = src
			.replace("9\t7\n", "11\t9\n")
			.replace("3\t2\tgroup", "9\t2\tgroup\t1\t1\t0\t8\t0\t1\tsplit-y\t0\twrap\n3\t9\tgroup")
			.replace("8\t3\taction", "8\t10\taction")
			+ "10\t9\tgroup\t1\t1\t0\t8\t0\t1\t\t0\tNew\n";
		for (seq, doc, active) in [(3, nested.as_str(), 9), (4, src, 3)] {
			let patch = live.prepare(doc).unwrap();
			let plan = &mut s.plan;
			verify((&plan.groups, &plan.registry, &plan.views), d, &patch, &mut 0).unwrap();
			commit(
				(&mut plan.groups, &mut plan.registry),
				&mut plan.views,
				d,
				&mut live,
				patch,
				seq,
				&mut 0,
			);
			assert_eq!(plan.groups[1].active, active);
			assert!(plan.tab_ids().any(|id| id == TAB + 4));
			assert_eq!(d.get(3).unwrap().field(6).unwrap().value(), "draft");
		}
	}
	#[cfg(feature = "live")]
	#[test]
	fn reflow_rolls_back_slider_and_view() {
		let (mut s, mut page) = screen();
		let d = &mut page.panes;
		let f = d.edit(3).unwrap();
		*f = Form::new([Control::number(
			6,
			"感度",
			Number::new(0, 200, 1, 132, Unit::new("%", 1, 0).unwrap()).unwrap().slider(),
		)])
		.unwrap();
		f.set_active(true);
		assert_eq!(f.preview_number(6, 0.75), Ok(150));
		s.plan.views[0].sync(d, 42);
		assert_eq!(s.plan.views[0].value, Some(Value::Number(150)));
		let src = "UNUIT\t3\t7\t2\n3\t0\tgroup\t1\t1\t0\t8\t0\t1\t\t0\tinput\n6\t3\tslider\t132\t1\t0\t8\t0\t1\tgain\t0\t感度\n";
		let mut live = unuit_workbench::codegen::LiveDesign::parse(src).unwrap();
		let patch = live.prepare(&src.replace("group\t1", "group\t2")).unwrap();
		let plan = &mut s.plan;
		verify((&plan.groups, &plan.registry, &plan.views), d, &patch, &mut 0).unwrap();
		assert!(commit(
			(&mut plan.groups, &mut plan.registry),
			&mut plan.views,
			d,
			&mut live,
			patch,
			1,
			&mut 0
		));
		assert_eq!(
			d.get(3).unwrap().number(6).unwrap().change(),
			unuit_ui::NumberChange::Cancelled(132)
		);
		assert_eq!(plan.views[0].value, Some(Value::Number(132)));
	}
	#[test]
	fn hidden_tab_resolves_live_draft_and_invalid_values_fail_closed() {
		let (mut s, mut page) = screen();
		let d = &mut page.panes;
		let wide = unuit::area(0., 0., 924., 480.);
		let l = layout(&s, wide);
		assert!(l.layers.iter().any(|l| l.id == 3));
		assert!(!l.layers.iter().any(|l| l.id == 4));
		assert_eq!(layout(&s, unuit::area(0., 0., 200., 480.)).layers[0].id, SMALL);
		let field = d.edit(3).unwrap().field_mut(6).unwrap();
		field.clear();
		field.insert("133").unwrap();
		s.plan.views[0].sync(d, 0);
		assert_eq!(s.plan.views[0].value, Some(Value::Number(133)));
		let revision = s.plan.views[0].revision;
		s.plan.views[0].sync(d, 0);
		assert_eq!(s.plan.views[0].revision, revision);
		let click = |id| Signal::<_, ()>::Input(Outcome::Activate(id));
		assert!(matches!(s.plan.route(d, click(TAB + 4)), Some(Event::Tab { active: 4, .. })));
		assert!(!layout(&s, wide).layers.iter().any(|l| l.id == 3));
		assert!(matches!(
			s.plan.route(d, click(7)),
			Some(Event::Command {
				name: "use",
				target: Some(Value::Number(133)),
				..
			})
		));
		d.edit(3).unwrap().field_mut(6).unwrap().clear();
		assert!(matches!(s.plan.route(d, click(7)), Some(Event::Blocked(7))));
	}
	#[test]
	fn reordered_and_removed_targets() {
		let list = Control::list(2, [Choice::new(71, "A"), Choice::new(85, "B")], Some(85), 2).unwrap();
		let (mut s, mut p) = Screen::new(
			&[(1, 0, "items")],
			&[1],
			&[(2, "list", "target"), (3, "primary", "open@target")],
			[Form::new([list, Control::button(3)]).unwrap()],
		)
		.unwrap()
		.mount::<App>(PanelStyle::default(), 300., 1);
		let d = &mut p.panes;
		let click = Signal::<_, ()>::Input(Outcome::Activate(3));
		d.edit(1)
			.unwrap()
			.replace_choices(2, [Choice::new(85, "B"), Choice::new(71, "A")])
			.unwrap();
		assert!(matches!(
			s.plan.route(d, click),
			Some(Event::Command {
				target: Some(Value::Row(85)),
				..
			})
		));
		d.edit(1).unwrap().replace_choices(2, [Choice::new(71, "A")]).unwrap();
		assert!(matches!(
			s.plan.route(d, Signal::<_, ()>::Input(Outcome::Activate(3))),
			Some(Event::Blocked(3))
		));
	}
	#[test]
	fn reject_broken_exports() {
		let groups = &[(1, 0, "a"), (2, 1, "b")];
		assert!(Screen::new(groups, &[1, 1], &[(1, "group", "tabs")], [empty(), empty()]).is_err());
		assert!(Screen::new(groups, &[1, 1], &[(2, "group", "view:missing")], [empty(), empty()]).is_err());
		assert!(Screen::new(groups, &[1, 1], &[], [empty(), Form::new([Control::button(1)]).unwrap()]).is_err());
		assert!(
			Screen::new(
				groups,
				&[1, 1],
				&[(3, "action", "bad@missing")],
				[empty(), Form::new([Control::button(3)]).unwrap()]
			)
			.is_err()
		);
	}
}
