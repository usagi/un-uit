//! Retained pages on a single event loop. Window IDs, page IDs and row IDs
//! have distinct scopes. Workers reply to a specific window lifetime.
pub mod dock_ui;
mod docking;
pub mod layers;
mod panes;
mod view_input;
pub use view_input::{ViewInput, ViewKey};
pub mod screen;
pub mod spaces;
use super::*;
use layers::{Composition, Layer, Layout};
use std::sync::mpsc;
use unuit_ui::{Choice, Severity};
use winit::{
	event::{ElementState, MouseButton},
	keyboard::{Key, NamedKey},
};

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Effect<K> {
	Keep,
	/// Compare declared region revisions and geometry on each visible composed page.
	Changed,
	Redraw,
	Refresh,
	Push(K),
	Back,
	Open(K),
	/// Present a live auxiliary screen in the main window, or release it.
	Join,
	Detach,
	/// Dismiss an auxiliary window, including a passive preview.
	Dismiss(K),
	Close,
	Quit,
}
#[non_exhaustive]
pub enum Signal<K, M> {
	/// Once per window lifetime, before the first paint. Capture ReplyTo for workers.
	Opened,
	Input(Outcome<K>),
	Message(M),
	CloseRequested,
	Escape,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Address<K> {
	window: K,
	generation: u64,
}
pub struct ReplyTo<K, M> {
	pane: Option<K>,
	address: Address<K>,
	send: mpsc::Sender<(Address<K>, M)>,
	wake: Wake,
}
impl<K: Copy, M> Clone for ReplyTo<K, M> {
	fn clone(&self) -> Self {
		Self {
			pane: self.pane,
			address: self.address,
			send: self.send.clone(),
			wake: self.wake.clone(),
		}
	}
}
impl<K: Copy, M> ReplyTo<K, M> {
	/// Source pane of this input. None for root and window signals.
	pub fn pane(&self) -> Option<K> {
		self.pane
	}
	/// Current logical visibility state of the primary window.
	pub fn is_visible(&self) -> bool {
		self.wake.is_visible()
	}
	/// Enable or disable automatic hiding on `WindowEvent::Focused(false)` for
	/// the primary window at runtime (for example, toggling a pinned window state).
	pub fn set_hide_on_blur(&self, enabled: bool) {
		self.wake.set_hide_on_blur(enabled);
	}
	/// Current `hide_on_blur` setting for the primary window.
	pub fn hide_on_blur(&self) -> bool {
		self.wake.hide_on_blur()
	}
	/// True means queued. Delivery also requires that the original window is still open.
	pub fn post(&self, value: M) -> bool {
		self.send.send((self.address, value)).is_ok() && self.wake.wake()
	}
	/// Queue a message and request that the primary window be unminimized, shown, and focused.
	pub fn show(&self, value: M) -> bool {
		self.send.send((self.address, value)).is_ok() && self.wake.show()
	}
	/// Queue a message and request that the primary window be moved to `outer_position`
	/// (physical pixels), unminimized, shown, and focused.
	pub fn show_at(&self, outer_position: (i32, i32), value: M) -> bool {
		self.send.send((self.address, value)).is_ok() && self.wake.show_at(outer_position)
	}
	/// Queue a message and request that the primary window be hidden cleanly.
	pub fn hide(&self, value: M) -> bool {
		self.send.send((self.address, value)).is_ok() && self.wake.hide()
	}
	/// Queue a message and request that the primary window be unminimized, shown, and focused.
	pub fn bring_to_front(&self, value: M) -> bool {
		self.send.send((self.address, value)).is_ok() && self.wake.bring_to_front()
	}
}
type Rows<S, K> = fn(&S, &Form<K>) -> Vec<Choice<K>>;
type Draw<S, K> = fn(&S, &Form<K>, Bounds, &mut Canvas<'_>) -> Result<()>;
type HitTest<S, K> = fn(&S, &Form<K>, Bounds, f32, f32) -> Option<K>;
struct Side<S, K> {
	width: f32,
	height: f32,
	draw: Draw<S, K>,
	hit: Option<HitTest<S, K>>,
}
struct Scope<S, K> {
	key: fn(&S) -> Option<K>,
	build: fn(&S) -> Form<K>,
	current: Option<Option<K>>,
}
/// Absolute cursor position and the clipped plot at gesture start.
/// Snapshot the model transform on press when the gesture moves the plot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scrub {
	pub bounds: Bounds,
	pub x: f32,
	pub y: f32,
	pub pressed: bool,
}
type TrackValue<S> = fn(&mut S, Scrub);
type SampleFn<S, K, M> = fn(&mut S, (K, K), K, Scrub) -> Option<M>;
enum Tracker<S> {
	Plain(TrackValue<S>),
	Keyed,
}
type Preview<S, K> = fn(&S, Bounds, Scrub) -> Option<Layer<K>>;
struct Handle<S, K> {
	id: K,
	preview: Preview<S, K>,
	commit: TrackValue<S>,
}
type PaneBuilder<S, K> = fn(&S) -> Vec<(K, Form<K>)>;
struct PaneScope<S, K> {
	revision: fn(&S) -> u64,
	build: PaneBuilder<S, K>,
	current: Option<u64>,
}
#[cfg(feature = "live")]
type ProbeFn<S, K> = fn(&S, (K, K), Layer<K>, f32, f32) -> Option<(u32, screen::Probe)>;
pub struct Page<S, K> {
	#[cfg(feature = "live")]
	probe: Option<ProbeFn<S, K>>,
	input: Option<Box<view_input::Route<S, K>>>,
	pane_scope: Option<PaneScope<S, K>>,
	handles: Vec<Handle<S, K>>,
	scrubs: Vec<(K, Tracker<S>)>,
	scope: Option<Scope<S, K>>,
	id: K,
	form: Form<K>,
	panes: panes::Deck<K>,
	lists: Vec<(K, Rows<S, K>)>,
	side: Option<Side<S, K>>,
	composition: Option<Composition<S, K>>,
	links: Vec<(K, Effect<K>)>,
	tabs: Vec<K>,
}
impl<S, K: Copy + Eq + std::fmt::Debug> Page<S, K> {
	// Logical field focus does not capture the pointer. Route::dispatch
	// already limits keyboard input to the view that owns focus.
	fn view_blocked(&mut self) -> bool {
		if self.panes.active_mut(&mut self.form).recording().is_some() {
			return true;
		}
		self.form.composing() || unuit_ui::__shell::sliding(&self.form).is_some() || self.panes.busy()
	}
	pub fn new(id: K, form: Form<K>) -> Self {
		Self {
			id,
			form,
			lists: vec![],
			scrubs: vec![],
			#[cfg(feature = "live")]
			probe: None,
			input: None,
			pane_scope: None,
			handles: vec![],
			panes: panes::Deck::default(),
			scope: None,
			side: None,
			composition: None,
			links: vec![],
			tabs: vec![],
		}
	}
	/// Receive input for interactive layers. Return true after visual changes;
	/// also bump the corresponding paint revision. Coordinates are logical and relative to the full layer.
	pub fn view_input(mut self, handler: fn(&mut S, K, Bounds, ViewInput) -> bool) -> Self {
		self.input = Some(Box::new(view_input::Route::new(handler)));
		self
	}
	/// Bind a scrollable standard form to the layer of the same ID.
	/// Tab order is the root followed by registration order, independent of z order.
	/// Keep action IDs unique across the page. Hidden layers retain their drafts.
	pub fn pane(mut self, id: K, form: Form<K>) -> Self {
		self.panes.push(id, form);
		self
	}
	/// Track a continuous value without taking keyboard focus. Coordinates
	/// are absolute logical positions and may leave the clipped layer during
	/// a drag. Each sample schedules Changed. Use actions for discrete commands.
	pub fn scrub(mut self, id: K, change: TrackValue<S>) -> Self {
		self.scrubs.push((id, Tracker::Plain(change)));
		self
	}
	/// A dock handle previews a passive overlay while dragging. Return None
	/// for invalid destinations. Only release over a valid target commits.
	/// Escape, focus loss, resize or leaving the window discard the preview.
	pub fn dock_handle(mut self, id: K, preview: Preview<S, K>, commit: TrackValue<S>) -> Self {
		self.handles.push(Handle { id, preview, commit });
		self.scrub(id, |_, _| {})
	}
	/// Populate an existing list at startup and on Refresh. Use variable_list
	/// to retain a pixel scroll anchor across insertions.
	pub fn rows(mut self, id: K, source: Rows<S, K>) -> Self {
		self.lists.push((id, source));
		self
	}
	/// Rebuild a details form on entry only when its target changes.
	/// Store drafts per target in the model via Input before leaving.
	pub fn scoped(mut self, key: fn(&S) -> Option<K>, build: fn(&S) -> Form<K>) -> Self {
		self.scope = Some(Scope { key, build, current: None });
		self
	}
	/// Generate a composed page's panes on entry. The same revision retains
	/// the previous forms, edits and scroll offsets. Owns the entire pane set.
	pub fn scoped_panes(mut self, revision: fn(&S) -> u64, build: PaneBuilder<S, K>) -> Self {
		self.pane_scope = Some(PaneScope {
			revision,
			build,
			current: None,
		});
		self
	}
	fn enter(&mut self, s: &S, style: PanelStyle<K>) -> Result<()> {
		if let Some(scope) = &mut self.pane_scope {
			let rev = (scope.revision)(s);
			if scope.current != Some(rev) {
				if scope.current.is_none() && !self.panes.is_empty() {
					return Err("scoped panes cannot replace static panes".into());
				}
				let mut deck = panes::Deck::default();
				for (id, form) in (scope.build)(s) {
					if self.scrubs.iter().any(|(k, _)| *k == id) {
						return Err("scoped pane conflicts with scrub".into());
					}
					deck.push(id, form)
				}
				deck.prepare(style, self.composition.is_some())?;
				self.panes = deck;
				scope.current = Some(rev);
			}
		}
		if let Some(scope) = &mut self.scope {
			let key = (scope.key)(s);
			if scope.current != Some(key) {
				self.form = (scope.build)(s);
				scope.current = Some(key);
				self.refresh(s)?;
			}
		}
		Ok(())
	}
	/// Reserve action IDs for custom tab headers. Deliver Activate after a
	/// matched press/release without requiring a duplicate root form button.
	/// Existing controls always retain their own enabled and activation rules.
	pub fn tab_actions(mut self, ids: impl IntoIterator<Item = K>) -> Self {
		self.tabs.extend(ids);
		self
	}
	fn standalone_tab(&self, id: K) -> bool {
		self.tabs.contains(&id) && unuit_ui::__shell::index(&self.form, id).is_none()
	}
	fn activate_layer(&mut self, id: K) -> Outcome<K> {
		if self.standalone_tab(id) {
			Outcome::Activate(id)
		} else {
			self.form.activate(id)
		}
	}

	pub fn on(mut self, action: K, effect: Effect<K>) -> Self {
		self.links.push((action, effect));
		self
	}
	/// Place the standard form and any number of clipped views in the
	/// content rectangle. Options.width and height specify its minimum size.
	/// Changing a revision must account for every visible model change.
	pub fn compose(
		mut self,
		height: f32,
		arrange: fn(&S, Bounds) -> Layout<K>,
		draw: fn(&S, Layer<K>, &mut Canvas<'_>) -> Result<()>,
	) -> Self {
		self.composition = Some(Composition {
			height,
			renderer: layers::Renderer::Plain(arrange, draw),
		});
		self
	}
	/// Like [Self::compose], but accepts captures and fallible layout. The two
	/// callbacks are boxed once at registration, never per frame.
	pub fn compose_with(
		mut self,
		height: f32,
		arrange: impl Fn(&S, Bounds) -> Result<Layout<K>> + 'static,
		draw: impl Fn(&S, Layer<K>, &mut Canvas<'_>) -> Result<()> + 'static,
	) -> Self {
		self.composition = Some(Composition {
			height,
			renderer: layers::Renderer::Captured(Box::new(arrange), Box::new(draw)),
		});
		self
	}
	/// Register forms once in tab order. The model supplies the center revision
	/// and optional folded pane to display instead. Use [Self::compose_with]
	/// with [layers::StageLayout::arrange] for custom overlays and hit testing.
	/// The root dock must stay visible. Set Options.width and height large
	/// enough for the root, the minimum center, and any compact docks.
	///
	/// ```no_run
	/// use unuit::layout::{Dock,Edge};
	/// use unuit_shell::{self as native, shell::{Page,layers::{StageLayout,StagePane}}};
	/// use unuit_ui::{Action,Form,Input,standard::Surface};
	/// fn page() -> native::Result<Page<bool,u32>> {
	///     let root = Form::build([Input::new(1,"Search").build()])?;
	///     let actions = Form::build([Action::new(2,"Apply").build()])?;
	///     let side = StagePane::new(10, actions, Dock::new(Edge::Right,220.,260.).collapse(1,0.))
	///         .compact(Dock::fixed(Edge::Bottom,72.));
	///     let stage = StageLayout { root: Dock::fixed(Edge::Top,100.), center: 20, minimum: [300.,180.] };
	///     let colors = [0x313857,0x357557];
	///     Ok(Page::new(0,root).stage(380.,stage,[side],|saved:&bool| (*saved as u64,None),
	///         move |saved,layer,c| { c.rect(layer.bounds,8.,colors[*saved as usize],0.); Ok(()) }))
	/// }
	/// ```
	pub fn stage<const N: usize>(
		mut self,
		height: f32,
		stage: layers::StageLayout<K>,
		panes: [layers::StagePane<K>; N],
		state: impl Fn(&S) -> (u64, Option<K>) + 'static,
		draw: impl Fn(&S, Layer<K>, &mut Canvas<'_>) -> Result<()> + 'static,
	) -> Self
	where
		K: 'static,
	{
		let slots = panes.each_ref().map(|p| (p.id, p.dock, p.compact));
		for p in panes {
			self = self.pane(p.id, p.form)
		}
		self.compose_with(
			height,
			move |s, b| {
				let (revision, open) = state(s);
				stage.arrange(b, slots, revision, open)
			},
			draw,
		)
	}
	/// Right pane in logical units. Hit tests return the ID of an enabled
	/// form action, so keyboard and pointer dispatch share the same path.
	pub fn view(mut self, width: f32, height: f32, draw: Draw<S, K>, hit: Option<HitTest<S, K>>) -> Self {
		self.side = Some(Side { width, height, draw, hit });
		self
	}
	fn refresh(&mut self, s: &S) -> Result<()> {
		for &(id, source) in &self.lists {
			let rows = source(s, &self.form);
			self.form.replace_choices(id, rows).map_err(|e| format!("list {id:?}: {e:?}"))?;
		}
		Ok(())
	}
}
#[derive(Default)]
struct Pointer<K> {
	at: Option<(f32, f32)>,
	press: Option<K>,
}
impl<K: Copy + Eq> Pointer<K> {
	fn button(&mut self, down: bool, hit: Option<K>) -> Option<K> {
		if down {
			self.press = hit;
			None
		} else {
			self.press.take().filter(|k| Some(*k) == hit)
		}
	}
}
struct Presentation {
	output: Option<Output>,
	shown: bool,
	committed: bool,
	focused_since_show: bool,
	last_logical_size: Option<LogicalSize<f64>>,
	pending_position: Option<(i32, i32)>,
	occluded: bool,
	visibility_changed: Option<VisibilityHook>,
}
impl Presentation {
	fn new(shown: bool, visibility_changed: Option<VisibilityHook>) -> Self {
		Self {
			output: None,
			shown,
			committed: shown,
			focused_since_show: false,
			last_logical_size: None,
			pending_position: None,
			occluded: false,
			visibility_changed,
		}
	}
	fn commit_shown(&mut self, shown: bool, flag: Option<&AtomicBool>) {
		self.shown = shown;
		if let Some(flag) = flag {
			flag.store(shown, Ordering::Release);
		}
		let prev = self.committed;
		if prev != shown {
			self.committed = shown;
			notify_visibility_transition(&mut self.visibility_changed, prev, shown);
		}
	}
	fn reset_transient(&mut self) {
		self.focused_since_show = false;
		self.pending_position = None;
	}
	fn retire_reset(&mut self, next_initial_shown: bool, flag: Option<&AtomicBool>) {
		self.commit_shown(false, flag);
		self.shown = next_initial_shown;
		self.reset_transient();
		self.last_logical_size = None;
	}
	fn transfer_from(&mut self, src: &mut Self, reset_src_shown: Option<bool>, dst_flag: Option<&AtomicBool>) {
		let next = src.shown;
		self.focused_since_show = src.focused_since_show;
		self.last_logical_size = src.last_logical_size;
		self.pending_position = src.pending_position;
		src.reset_transient();
		if let Some(shown) = reset_src_shown {
			src.shown = shown;
			src.last_logical_size = None;
		}
		self.commit_shown(next, dst_flag);
	}
}
fn same_panel_style<K: Copy + Eq>(a: &PanelStyle<K>, b: &PanelStyle<K>) -> bool {
	let (fa, fb) = (&a.field, &b.field);
	let (ca, cb) = (&fa.colors, &fb.colors);
	let (ra, rb) = (&fa.rows, &fb.rows);
	a.primary == b.primary
		&& a.on_primary == b.on_primary
		&& ca.fill == cb.fill
		&& ca.border == cb.border
		&& ca.text == cb.text
		&& ca.muted == cb.muted
		&& ca.focus == cb.focus
		&& ca.selection == cb.selection
		&& ca.error == cb.error
		&& ca.alert == cb.alert
		&& ra.label_height.to_bits() == rb.label_height.to_bits()
		&& ra.input_height.to_bits() == rb.input_height.to_bits()
		&& ra.feedback == rb.feedback
		&& ra.gap.to_bits() == rb.gap.to_bits()
		&& ra.row_gap.to_bits() == rb.row_gap.to_bits()
		&& ra.leading.to_bits() == rb.leading.to_bits()
		&& ra.trailing.to_bits() == rb.trailing.to_bits()
		&& ra.min_text.to_bits() == rb.min_text.to_bits()
		&& fa.radius.to_bits() == fb.radius.to_bits()
		&& fa.inset_left.to_bits() == fb.inset_left.to_bits()
		&& fa.inset_right.to_bits() == fb.inset_right.to_bits()
		&& fa.size.to_bits() == fb.size.to_bits()
		&& fa.line_height.to_bits() == fb.line_height.to_bits()
		&& fa.show_caret == fb.show_caret
		&& fa.outline == fb.outline
}
type StyleSource<S, K> = fn(&S) -> (PanelStyle<K>, u32);
pub struct WindowSpec<S, K> {
	joined: bool,
	satellite: Option<docking::Satellite<S, K>>,
	id: K,
	options: Options<K>,
	style_source: Option<StyleSource<S, K>>,
	hide_on_blur_source: Option<fn(&S) -> bool>,
	pages: Vec<Page<S, K>>,
	path: Vec<usize>,
	host: Host<K>,
	generation: u64,
	visible: bool,
	present: Presentation,
	notified: bool,
	dirty: bool,
	frames: u64,
	pointer: Pointer<K>,
	#[cfg(windows)]
	last_client: Option<winit::dpi::PhysicalPosition<f64>>,
	scrubbing: Option<(K, Bounds)>,
	layers: layers::State<K>,
	passive: bool,
}
impl<S, K: Copy + Eq + std::fmt::Debug> WindowSpec<S, K> {
	pub fn new(id: K, mut options: Options<K>, home: Page<S, K>) -> Self {
		let window_shown = options.attributes.visible;
		let visibility_changed = options.visibility_changed.take();
		let mut host = Host::default();
		host.router.style = options.style;
		Self {
			id,
			options,
			style_source: None,
			hide_on_blur_source: None,
			pages: vec![home],
			joined: false,
			satellite: None,
			path: vec![0],
			host,
			generation: 0,
			visible: false,
			present: Presentation::new(window_shown, visibility_changed),
			notified: false,
			dirty: true,
			frames: 0,
			layers: layers::State::default(),
			pointer: Pointer { at: None, press: None },
			#[cfg(windows)]
			last_client: None,
			scrubbing: None,
			passive: false,
		}
	}
	pub fn page(mut self, page: Page<S, K>) -> Self {
		self.pages.push(page);
		self
	}
	/// Ask the OS for an inactive, click-through window. Fail on a rejected
	/// hit-test request instead of silently using an interactive fallback.
	pub fn passive(mut self) -> Self {
		self.passive = true;
		self.present.shown = false;
		self.present.committed = false;
		self.options.attributes = self.options.attributes.with_active(false).with_visible(false);
		self
	}
	/// Derive `(PanelStyle, background)` from the desktop model at startup and
	/// after each hook call, automatically repainting when theme values change.
	pub fn dynamic_style(mut self, source: fn(&S) -> (PanelStyle<K>, u32)) -> Self {
		self.style_source = Some(source);
		self
	}
	/// Derive `hide_on_blur` from the desktop model at startup and after each hook
	/// call (for example, toggling a pinned window state). Takes precedence over
	/// [`ReplyTo::set_hide_on_blur`] while configured.
	pub fn dynamic_hide_on_blur(mut self, source: fn(&S) -> bool) -> Self {
		self.hide_on_blur_source = Some(source);
		self
	}
	fn sync_dynamic(&mut self, model: &S, primary_hide_on_blur: Option<&AtomicBool>) {
		if let Some(f) = self.hide_on_blur_source {
			let next = f(model);
			self.options.hide_on_blur = next;
			if let Some(flag) = primary_hide_on_blur {
				flag.store(next, Ordering::Release);
			}
		} else if let Some(flag) = primary_hide_on_blur {
			self.options.hide_on_blur = flag.load(Ordering::Acquire);
		}
		if let Some(f) = self.style_source {
			let (next_style, next_bg) = f(model);
			if !same_panel_style(&self.options.style, &next_style) || self.options.background != next_bg {
				self.options.style = next_style;
				self.options.background = next_bg;
				self.host.router.invalidate();
				self.host.router.style = next_style;
				for p in &mut self.pages {
					p.panes.set_style(next_style);
				}
				self.redraw();
			}
		}
	}
	pub(super) fn is_displayed(&self) -> bool {
		self.visible && self.present.shown && !self.present.occluded && self.present.output.is_some()
	}
	fn index(&self) -> usize {
		*self.path.last().unwrap()
	}
	fn address(&self) -> Address<K> {
		Address {
			window: self.id,
			generation: self.generation,
		}
	}
	#[cfg(test)]
	fn set_window_shown(&mut self, shown: bool) {
		self.present.commit_shown(shown, None);
	}
	fn retire(&mut self, flag: Option<&AtomicBool>) -> Result<()> {
		self.hide();
		self.present.retire_reset(self.options.attributes.visible && !self.passive, flag);
		self.notified = false;
		self.generation = self.generation.checked_add(1).ok_or("window generation exhausted")?;
		Ok(())
	}
	fn arrange(&mut self, s: &S) -> Result<()> {
		let Some(o) = &self.present.output else { return Ok(()) };
		self.options.extension.sync(&o.window);
		let Some(comp) = &self.pages[self.index()].composition else {
			return Ok(());
		};
		let z = o.window.scale_factor() as f32;
		let size = o.window.inner_size();
		let pad = self.options.margin as f32;
		let viewport = area(
			pad,
			pad,
			(size.width as f32 / z - 2. * pad).max(self.options.width as f32),
			(size.height as f32 / z - 2. * pad).max(comp.height),
		);
		let mut next = match &comp.renderer {
			layers::Renderer::Captured(f, _) => f(s, viewport)?,
			layers::Renderer::Plain(f, _) => f(s, viewport),
			layers::Renderer::Scoped(f, _) => f(s, (self.id, self.pages[self.index()].id), viewport),
		};
		let j = self.index();
		let page = &mut self.pages[j];
		for layer in next.layers.iter().filter(|l| l.input.is_some()) {
			if page.input.is_none()
				|| layer.passive
				|| layer.action.is_some()
				|| page.panes.contains(layer.id)
				|| page.scrubs.iter().any(|p| p.0 == layer.id)
				|| next.layers.iter().filter(|p| p.id == layer.id).count() != 1
			{
				return Err("ambiguous interactive layer".into());
			}
		}
		for (id, _) in &page.scrubs {
			let mut matches = next.layers.iter().filter(|v| v.id == *id);
			if let Some(v) = matches.next()
				&& (v.passive || v.action.is_some() || matches.next().is_some())
			{
				return Err("ambiguous scrub layer".into());
			}
		}
		if self
			.scrubbing
			.is_some_and(|(id, b)| !next.layers.iter().any(|v| v.id == id && v.visible() == b))
		{
			self.scrubbing = None;
		}
		if let Some((id, bounds)) = self.scrubbing
			&& let Some((x, y)) = self.pointer.at
			&& let Some(h) = page.handles.iter().find(|h| h.id == id)
			&& let Some(layer) = (h.preview)(
				s,
				viewport,
				Scrub {
					bounds,
					x,
					y,
					pressed: false,
				},
			) {
			if next.layers.iter().any(|v| v.id == layer.id) || page.panes.contains(layer.id) {
				return Err("duplicate dock preview ID".into());
			}
			next.layers.push(layer.pass_through());
		}
		if page.panes.arrange(&mut next, &mut page.form, &o.window)? {
			self.layers.cache.invalidate_form();
			self.dirty = true;
		}
		if let Some(old) = &self.layers.layout {
			// A live value may change on every drag step. Only a geometry
			// change invalidates the captured pointer.
			if old.form != next.form {
				self.host.router.invalidate();
			}
			self.dirty |= old.form != next.form || old.form_revision != next.form_revision;
		}
		if self.layers.update(next, viewport) && self.present.shown && !self.present.occluded && o.window.is_minimized() != Some(true) {
			o.window.request_redraw()
		}
		Ok(())
	}
	fn invalidate(&mut self) {
		self.scrubbing = None;
		self.layers = layers::State::default();
		self.pointer.press = None;
		self.host.router.invalidate();
		self.redraw()
	}
	fn redraw(&mut self) {
		self.layers.cache.reset();
		self.dirty = true;
		if let Some(o) = &self.present.output
			&& self.present.shown
			&& !self.present.occluded
			&& o.window.is_minimized() != Some(true)
		{
			o.window.request_redraw()
		}
	}
	fn moving_blocked(&self) -> bool {
		let p = &self.pages[self.index()];
		p.form.composing() || p.panes.composing() || self.passive || self.satellite.is_some()
	}
	fn rebind(&mut self, output: Option<Output>) -> Option<Output> {
		let j = self.index();
		let p = &mut self.pages[j];
		p.panes.suspend(self.present.output.as_ref().map(|o| o.window.as_ref()));
		p.form.set_active(false);
		if let Some(o) = &self.present.output {
			o.window.set_ime_allowed(false);
		}
		self.host = Host::default();
		self.host.router.style = self.options.style;
		let old = std::mem::replace(&mut self.present.output, output);
		p.panes
			.resume(&mut p.form, self.present.output.as_ref().is_some_and(|o| o.window.has_focus()));
		if let Some(o) = &self.present.output {
			self.host.sync_ime(&p.form, &o.window);
			p.panes.sync(&o.window);
		}
		self.present.occluded = false;
		self.pointer.at = None;
		#[cfg(windows)]
		{
			self.last_client = None;
		}
		self.invalidate();
		old
	}
	fn navigate(&mut self, model: &S, next: Option<K>) -> Result<()> {
		let old = self.index();
		if self.pages[old].form.composing() || self.pages[old].panes.composing() {
			return Ok(());
		}
		if let Some(id) = next {
			let i = self
				.pages
				.iter()
				.position(|p| p.id == id)
				.ok_or_else(|| format!("unknown page {id:?}"))?;
			if i == old {
				return Ok(());
			}
			if let Some(pos) = self.path.iter().position(|&v| v == i) {
				self.path.truncate(pos + 1)
			} else {
				self.path.push(i)
			}
		} else if self.path.len() > 1 {
			self.path.pop();
		} else {
			return Ok(());
		}
		let i = self.index();
		// Scoped screens must not receive a worker reply meant for a prior
		// page, even after a round trip to the same page ID.
		if matches!(
			self.pages[old].composition.as_ref().map(|c| &c.renderer),
			Some(layers::Renderer::Scoped(..))
		) {
			self.generation = self.generation.checked_add(1).ok_or("page generation exhausted")?;
		}
		let was_pane = self.pages[old]
			.panes
			.suspend(self.present.output.as_ref().map(|o| o.window.as_ref()));
		let active = self.pages[old].form.is_active() || was_pane;
		self.pages[old].form.set_active(false);
		self.pages[i].enter(model, self.options.style)?;
		let page = &mut self.pages[i];
		page.panes.resume(&mut page.form, active);
		self.host = Host::default();
		self.host.router.style = self.options.style;
		self.invalidate();
		if let Some(o) = &self.present.output {
			self.host.sync_ime(&self.pages[i].form, &o.window)
		}
		Ok(())
	}
	fn hide(&mut self) {
		self.visible = false;
		self.present.output = None;
		let i = self.index();
		self.pages[i].form.set_active(false);
		self.pages[i].panes.suspend(None);
		self.pointer.at = None;
		#[cfg(windows)]
		{
			self.last_client = None;
		}
		self.host = Host::default();
		self.host.router.style = self.options.style;
		self.invalidate();
	}
	fn pointer(&mut self, s: &S, event: &WindowEvent) -> Option<K> {
		let page = &self.pages[self.index()];
		let side = page.side.as_ref();
		let window = &self.present.output.as_ref()?.window;
		let z = window.scale_factor() as f32;
		match event {
			WindowEvent::CursorMoved { position, .. } => {
				#[cfg(windows)]
				{
					self.last_client = Some(*position);
				}
				self.pointer.at = Some((position.x as f32 / z, position.y as f32 / z));
			}
			// Winit 0.30 on Windows deduplicates WM_MOUSEMOVE across leave/enter.
			// Recover only a position, never the previous press or hit target.
			#[cfg(windows)]
			WindowEvent::CursorEntered { .. } => {
				self.pointer.at = self.last_client.map(|p| (p.x as f32 / z, p.y as f32 / z));
			}
			WindowEvent::MouseInput {
				button: MouseButton::Left,
				state,
				..
			} => {
				if page.composition.is_some() {
					let allowed =
						|id| (page.form.enabled(id) || page.standalone_tab(id)) && page.form.is_active() && !page.form.composing();
					let click = self.layers.button(self.pointer.at, *state == ElementState::Pressed);
					if self.layers.press.is_some_and(|(_, id, _)| !allowed(id)) {
						self.layers.press = None;
					}
					return click.filter(|&id| allowed(id));
				}
				let side = side?;
				let hit = side.hit?;
				let size = window.inner_size();
				let pad = self.options.margin as f32;
				let b = area(
					size.width as f32 / z - pad - side.width,
					pad,
					side.width,
					size.height as f32 / z - 2. * pad,
				);
				let id = self
					.pointer
					.at
					.filter(|&(x, y)| b.contains(x, y))
					.and_then(|(x, y)| hit(s, &page.form, b, x, y))
					.filter(|&id| page.form.enabled(id) && page.form.is_active() && !page.form.composing());
				return self.pointer.button(*state == ElementState::Pressed, id);
			}
			WindowEvent::CursorLeft { .. }
			| WindowEvent::Focused(false)
			| WindowEvent::Resized(_)
			| WindowEvent::ScaleFactorChanged { .. }
			| WindowEvent::Occluded(true) => {
				if !cfg!(windows) || !matches!(event, WindowEvent::Resized(_)) {
					self.pointer.at = None;
				}
				self.scrubbing = None;
				self.layers.press = None;
				self.pointer.press = None
			}
			_ => (),
		}
		None
	}
}
type PaneOwner<S, K> = fn(&S, K) -> K;
pub struct Desktop<S, K> {
	#[cfg(feature = "live")]
	capture: Option<Capture<S, K>>,
	model: S,
	windows: Vec<WindowSpec<S, K>>,
	fonts: Option<Fonts>,
	dock: Option<dock_ui::Host<S, K>>,
	movable: Vec<(K, PaneOwner<S, K>)>,
}

#[cfg(feature = "live")]
type Capture<S, K> = Box<dyn FnMut(&S, &mut [WindowSpec<S, K>], Option<(K, K)>) -> Result<()>>;

#[cfg(feature = "live")]
impl<S> Desktop<S, u32> {
	/// Observe visible interactive windows on the event loop. The callback
	/// receives the originating activation before navigation, then changed states.
	/// Passive windows are omitted. Gate MAX-1 encodes lifetime (running) or
	/// retirement (disabled). MAX-2 and MAX-3 identify modal and pane scopes.
	/// Supply only test-safe IDs. Use the model to add product guards if needed.
	pub fn observe(mut self, mut emit: impl FnMut(&S, Option<u32>, unuit_workbench::observe::Snapshot) -> Result<()> + 'static) -> Self {
		use unuit_workbench::observe::{Gate, Snapshot};
		let mut previous = std::collections::BTreeMap::<u32, Snapshot>::new();
		self.capture = Some(Box::new(move |model, windows, action| {
			for w in windows {
				if w.passive {
					continue;
				}
				let id = w.id;
				let epoch = u32::try_from(w.generation)?;
				let j = w.index();
				let p = &mut w.pages[j];
				let state = if w.visible && w.present.shown {
					let pane = p.panes.id();
					let modal = w.host.top().map(|m| m.id);
					let form = w.host.active(p.panes.active_mut(&mut p.form));
					let mut frame = form.observation(id, p.id, modal.or(pane).unwrap_or(0))?;
					if frame.gates.iter().any(|(k, _)| (u32::MAX - 3..u32::MAX).contains(k)) {
						return Err("reserved desktop observation ID".into());
					}
					frame.gates.push((u32::MAX - 1, Gate::Running(epoch)));
					if let Some(k) = modal {
						frame.gates.push((u32::MAX - 2, Gate::Running(k)));
					} else if let Some(k) = pane {
						frame.gates.push((u32::MAX - 3, Gate::Running(k)));
					}
					frame.gates.sort_unstable_by_key(|e| e.0);
					frame
				} else {
					if !previous.contains_key(&id) {
						continue;
					}
					Snapshot {
						window: id,
						page: p.id,
						focus: None,
						gates: vec![(u32::MAX - 1, Gate::Disabled(epoch))],
					}
				};
				let stimulus = action.filter(|(win, _)| *win == id).map(|(_, key)| key);
				if stimulus.is_some() || previous.get(&id) != Some(&state) {
					emit(model, stimulus, state.clone())?;
					previous.insert(id, state);
				}
			}
			Ok(())
		}));
		self
	}
}
impl<S, K: Copy + Eq + std::fmt::Debug> Desktop<S, K> {
	pub fn new(model: S, main: WindowSpec<S, K>) -> Self {
		Self {
			model,
			windows: vec![main],
			fonts: None,
			dock: None,
			movable: vec![],
			#[cfg(feature = "live")]
			capture: None,
		}
	}
	pub fn with_fonts(mut self, fonts: Fonts) -> Self {
		self.fonts = Some(fonts);
		self
	}
	pub fn window(mut self, child: WindowSpec<S, K>) -> Self {
		self.windows.push(child);
		self
	}
	// Move only the presentation surface. Routing identity, pending replies,
	// draft fields, undo buffers and the page stack stay on the logical window.
	fn transfer_screen(&mut self, i: usize, join: bool, primary_flag: Option<&AtomicBool>) -> bool {
		if i == 0 || i >= self.windows.len() || self.windows.iter().enumerate().any(|(j, w)| j != i && w.joined) {
			return false;
		}
		let (head, tail) = self.windows.split_at_mut(i);
		let main = &mut head[0];
		let child = &mut tail[0];
		if child.joined == join || !child.visible || main.moving_blocked() || child.moving_blocked() {
			return false;
		}
		if join {
			if !main.present.shown || !child.present.shown || main.present.output.is_none() || child.present.output.is_none() {
				return false;
			}
			let out = main.rebind(None);
			child.rebind(out);
			child.present.transfer_from(&mut main.present, None, primary_flag);
		} else {
			let out = child.rebind(None);
			main.rebind(out);
			main.present.transfer_from(&mut child.present, Some(!child.passive), primary_flag);
		}
		child.joined = join;
		true
	}
	fn target(&self, addr: Address<K>) -> Option<usize> {
		self.windows.iter().position(|w| w.visible && w.address() == addr)
	}
	fn prepare(&mut self) -> Result<()> {
		let ids: Vec<_> = self.windows.iter().map(|w| w.id).collect();
		for (i, w) in self.windows.iter_mut().enumerate() {
			if ids[..i].contains(&w.id) {
				return Err(format!("duplicate window {:?}", w.id).into());
			}
			w.sync_dynamic(&self.model, None);
			let pages: Vec<_> = w.pages.iter().map(|p| p.id).collect();
			for (j, p) in w.pages.iter_mut().enumerate() {
				p.panes.prepare(w.options.style, p.composition.is_some())?;
				for (i, id) in p.tabs.iter().enumerate() {
					if p.composition.is_none() || unuit_ui::__shell::index(&p.form, *id).is_some() || p.tabs[..i].contains(id) {
						return Err("tab actions must have unique IDs outside the root form".into());
					}
				}
				for (i, (id, _)) in p.scrubs.iter().enumerate() {
					if p.composition.is_none() || p.panes.contains(*id) || p.scrubs[..i].iter().any(|(k, _)| k == id) {
						return Err("scrub requires a unique custom layer".into());
					}
				}
				if p.composition
					.as_ref()
					.is_some_and(|v| p.side.is_some() || !v.height.is_finite() || v.height <= 0.)
					|| pages[..j].contains(&p.id)
					|| p.side
						.as_ref()
						.is_some_and(|v| !v.width.is_finite() || v.width <= 0. || !v.height.is_finite() || v.height < 0.)
				{
					return Err(format!("invalid page {:?}", p.id).into());
				}
				for (n, (id, _)) in p.lists.iter().enumerate() {
					if p.lists[..n].iter().any(|(k, _)| k == id) {
						return Err(format!("duplicate list {id:?}").into());
					}
				}
				for (n, (id, e)) in p.links.iter().enumerate() {
					if p.links[..n].iter().any(|(k, _)| k == id)
						|| match e {
							Effect::Open(k) => !ids.contains(k),
							Effect::Dismiss(k) => !ids[1..].contains(k),
							Effect::Push(k) => !pages.contains(k),
							_ => false,
						} {
						return Err(format!("invalid route {id:?}").into());
					}
				}
				if p.scope.is_some() || p.pane_scope.is_some() {
					p.enter(&self.model, w.options.style)?
				} else {
					p.refresh(&self.model)?
				}
			}
		}
		self.check_satellites()?;
		self.windows[0].visible = true;
		Ok(())
	}
	pub fn run<M: 'static>(self, mut hook: impl FnMut(&mut S, K, K, &mut Form<K>, Signal<K, M>, ReplyTo<K, M>) -> Effect<K>) -> Result<S> {
		self.run_with_root(move |state, window, page, form, signal, reply| (hook(state, window, page, form, signal, reply), None))
	}
	/// As run, with an optional atomic replacement for the root toolbar.
	/// Returning a replacement cancels the old input route before repainting.
	/// Retained panes (including their drafts) are unaffected. Hosts must check
	/// for pending edits before replacing an editable root.
	pub fn run_with_root<M: 'static>(
		self,
		mut hook: impl FnMut(&mut S, K, K, &mut Form<K>, Signal<K, M>, ReplyTo<K, M>) -> (Effect<K>, Option<Form<K>>),
	) -> Result<S> {
		self.run_page(
			|_, _, _, _| None,
			|desktop, i, s, reply| {
				let state = &mut desktop.model;
				let w = &mut desktop.windows[i];
				let window = w.id;
				let j = w.index();
				let p = &mut w.pages[j];
				let form = if matches!(s, Signal::Input(_)) {
					p.panes.active_mut(&mut p.form)
				} else {
					&mut p.form
				};
				let (effect, next) = hook(state, window, p.id, form, s, reply);
				if let Some(mut next) = next {
					let focus = p.form.focus();
					next.set_active(p.form.is_active());
					if let Some(id) = focus {
						next.focus_on(id);
					}
					p.form = next;
					w.invalidate();
				}
				Ok(effect)
			},
		)
	}
	fn run_page<M: 'static>(
		mut self,
		sample: SampleFn<S, K, M>,
		hook: impl FnMut(&mut Desktop<S, K>, usize, Signal<K, M>, ReplyTo<K, M>) -> Result<Effect<K>>,
	) -> Result<S> {
		self.prepare()?;
		let events = EventLoop::new()?;
		events.set_control_flow(ControlFlow::Wait);
		let (send, recv) = mpsc::channel();
		let initial_vis = self.windows.first().is_some_and(|w| w.present.shown);
		let initial_hide_on_blur = self.windows.first().is_some_and(|w| w.options.hide_on_blur);
		let wake = Wake::new(events.create_proxy(), initial_vis, initial_hide_on_blur);
		let fonts = match self.fonts.take() {
			Some(f) => f,
			None => Fonts::system()?,
		};
		let mut runner = Runner {
			sample,
			desktop: self,
			hook,
			send,
			recv,
			wake,
			fonts,
			clip: SystemClipboard::default(),
			error: None,
			resumed: false,
			wayland: false,
		};
		events.run_app(&mut runner)?;
		if let Some(e) = runner.error {
			return Err(e);
		}
		Ok(runner.desktop.model)
	}
}
struct Runner<S, K, M, F> {
	sample: SampleFn<S, K, M>,
	desktop: Desktop<S, K>,
	hook: F,
	send: mpsc::Sender<(Address<K>, M)>,
	recv: mpsc::Receiver<(Address<K>, M)>,
	wake: Wake,
	fonts: Fonts,
	clip: SystemClipboard,
	error: Option<Box<dyn std::error::Error>>,
	resumed: bool,
	wayland: bool,
}

fn should_reopen_window_on_effect_open(visible: bool, has_output: bool, is_suspended_main: bool, resumed: bool) -> bool {
	visible && !has_output && !is_suspended_main && resumed
}

impl<S, K: Copy + Eq + std::fmt::Debug, M, F: FnMut(&mut Desktop<S, K>, usize, Signal<K, M>, ReplyTo<K, M>) -> Result<Effect<K>>>
	Runner<S, K, M, F>
{
	fn primary_index(&self) -> usize {
		self.desktop.windows.iter().position(|c| c.joined).unwrap_or(0)
	}
	fn sync_primary_visibility(&self) {
		let idx = self.primary_index();
		let shown = self.desktop.windows.get(idx).is_some_and(|w| w.present.shown);
		self.wake.visible.store(shown, Ordering::Release);
	}
	fn sync_primary_hide_on_blur(&self) {
		let idx = self.primary_index();
		if let Some(w) = self.desktop.windows.get(idx) {
			self.wake.hide_on_blur.store(w.options.hide_on_blur, Ordering::Release);
		}
	}
	fn sync_dynamic(&mut self) {
		let primary_idx = self.primary_index();
		let model = &self.desktop.model;
		for (idx, w) in self.desktop.windows.iter_mut().enumerate() {
			let flag = (idx == primary_idx).then_some(self.wake.hide_on_blur.as_ref());
			w.sync_dynamic(model, flag);
		}
	}
	fn restore_window_focus(&mut self, i: usize) {
		let w = &mut self.desktop.windows[i];
		if let Some(out) = &w.present.output {
			let focused = out.window.has_focus();
			w.present.focused_since_show = focused;
			let j = w.index();
			let page = &mut w.pages[j];
			let view_focused = page.input.as_ref().is_some_and(|r| r.focused());
			page.panes.resume(&mut page.form, focused && !view_focused);
			w.host.sync_ime(&page.form, &out.window);
			page.panes.sync(&out.window);
		}
	}
	fn drive(&mut self, events: &ActiveEventLoop, i: usize, event: Option<WindowEvent>) -> Result<()> {
		let primary_idx = self.primary_index();
		if matches!(event, Some(WindowEvent::Focused(true))) && self.desktop.windows[i].present.shown {
			self.desktop.windows[i].present.focused_since_show = true;
		}
		if !self.desktop.windows[i].present.shown
			&& let Some(ev) = event.as_ref()
			&& !should_process_hidden_event(ev)
		{
			return Ok(());
		}
		if let Some(ev) = event.as_ref()
			&& let Some(consume) = self.desktop.route_dock(i, ev)
		{
			self.reconcile(events)?;
			for win in &mut self.desktop.windows {
				if win.visible {
					win.arrange(&self.desktop.model)?
				}
			}
			if consume {
				return Ok(());
			}
		}
		let w = &mut self.desktop.windows[i];
		let model = &self.desktop.model;
		if w.layers.layout.is_none() || matches!(event, Some(WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. })) {
			w.arrange(model)?;
		}
		let mouse = matches!(event, Some(WindowEvent::MouseInput { .. }));
		if let Some((id, bounds)) = w.scrubbing
			&& let Some(h) = w.pages[w.index()].handles.iter().find(|h| h.id == id)
		{
			let escape = matches!(&event,Some(WindowEvent::KeyboardInput{event,..}) if event.state.is_pressed()&&event.logical_key==Key::Named(NamedKey::Escape));
			let release = matches!(
				event,
				Some(WindowEvent::MouseInput {
					button: MouseButton::Left,
					state: ElementState::Released,
					..
				})
			);
			if escape
				|| release
				|| matches!(
					event,
					Some(
						WindowEvent::CursorLeft { .. }
							| WindowEvent::Focused(false)
							| WindowEvent::Occluded(true)
							| WindowEvent::Resized(_)
							| WindowEvent::ScaleFactorChanged { .. }
					)
				) {
				w.scrubbing = None;
				if release && let Some((x, y)) = w.pointer.at {
					let sample = Scrub {
						bounds,
						x,
						y,
						pressed: false,
					};
					if (h.preview)(model, w.layers.viewport, sample).is_some() {
						(h.commit)(&mut self.desktop.model, sample);
						self.reconcile(events)?;
						for o in &mut self.desktop.windows {
							if o.visible {
								o.arrange(&self.desktop.model)?
							}
						}
						return Ok(());
					}
				}
				w.arrange(model)?;
				if escape || release {
					return Ok(());
				}
			}
		}
		if !mouse && let Some(e) = &event {
			w.pointer(model, e);
		}
		let j = w.index();
		let page = &mut w.pages[j];
		#[cfg(feature = "live")]
		if let (Some(e), Some(layout)) = (&event, &w.layers.layout)
			&& page
				.panes
				.picking(e, layout, w.pointer.at, |l, x, y| page.probe?(model, (w.id, page.id), l, x, y))
		{
			return Ok(());
		}
		if let (Some(e), Some(layout)) = (&event, &w.layers.layout)
			&& page.input.is_some()
		{
			let blocked = page.view_blocked() || w.scrubbing.is_some() || w.layers.press.is_some();
			let route = page.input.as_mut().unwrap();
			let focused = w.present.output.as_ref().is_some_and(|o| o.window.has_focus());
			let was = route.focused();
			let mods = w.host.router.modifiers();
			let (consume, changed) = if !blocked
				&& focused
				&& matches!(e,WindowEvent::KeyboardInput{event:k,is_synthetic:false,..} if k.state.is_pressed() && k.logical_key==Key::Named(NamedKey::Tab))
				&& (mods - winit::keyboard::ModifiersState::SHIFT).is_empty()
			{
				let reverse = mods.shift_key();
				route.tab(&mut self.desktop.model, layout, reverse, page.panes.view_edge(&page.form, reverse))
			} else {
				route.dispatch(&mut self.desktop.model, layout, w.pointer.at, e, focused, blocked)
			};
			if was != route.focused() {
				page.panes.resume(&mut page.form, focused && !route.focused());
				if let Some(output) = &w.present.output {
					w.host.sync_ime(&page.form, &output.window);
					page.panes.sync(&output.window)
				}
				w.redraw()
			}
			if changed {
				w.arrange(&self.desktop.model)?;
			}
			if consume {
				return Ok(());
			}
		}
		let model = &self.desktop.model;
		let page = &mut w.pages[j];
		if !page.scrubs.is_empty()
			&& let Some(l) = &w.layers.layout
			&& let Some((x, y)) = w.pointer.at
		{
			match &event {
				Some(WindowEvent::MouseInput {
					button: MouseButton::Left,
					state: ElementState::Pressed,
					..
				}) if w.present.output.as_ref().is_some_and(|o| o.window.has_focus())
					&& !page.form.composing()
					&& !page.panes.composing() =>
				{
					w.scrubbing = l
						.top(x, y)
						.filter(|v| page.scrubs.iter().any(|(id, _)| *id == v.id))
						.map(|v| (v.id, v.visible()));
				}
				Some(WindowEvent::MouseInput {
					button: MouseButton::Left,
					state: ElementState::Released,
					..
				}) if w.scrubbing.take().is_some() => return Ok(()),
				_ => {}
			}
			if let Some((id, b)) = w.scrubbing
				&& matches!(
					event,
					Some(
						WindowEvent::CursorMoved { .. }
							| WindowEvent::MouseInput {
								button: MouseButton::Left,
								..
							}
					)
				) {
				if b.contains(x, y) && l.top(x, y).is_none_or(|v| v.id != id) {
					return Ok(());
				}
				if let Some((_, change)) = page.scrubs.iter().find(|(k, _)| *k == id) {
					let sample = Scrub {
						bounds: b,
						x,
						y,
						pressed: mouse,
					};
					match change {
						Tracker::Plain(f) => f(&mut self.desktop.model, sample),
						Tracker::Keyed => {
							if let Some(message) = (self.sample)(&mut self.desktop.model, (w.id, page.id), id, sample) {
								return self.react(events, i, Signal::Message(message));
							}
						}
					}
					for w in &mut self.desktop.windows {
						if w.visible {
							w.arrange(&self.desktop.model)?
						}
					}
					return Ok(());
				}
			}
		}
		if let (Some(e), Some(o), Some(layout)) = (&event, &w.present.output, &mut w.layers.layout)
			&& !page.panes.is_empty()
		{
			let result = page.panes.route(
				panes::Input {
					root: &mut page.form,
					host: &mut w.host,
					window: &o.window,
					clip: &mut self.clip,
					fonts: &mut self.fonts,
					at: w.pointer.at,
					layout,
					cache: &mut w.layers.cache,
				},
				e,
			)?;
			if let Some(out) = result {
				if !matches!(out, Outcome::Forward | Outcome::Consumed) {
					self.react(events, i, Signal::Input(out))?
				} else if matches!(out, Outcome::Forward)
					&& matches!(e,WindowEvent::KeyboardInput{event,is_synthetic:false,..} if event.logical_key==Key::Named(NamedKey::Escape)&&event.state.is_pressed()&&!event.repeat)
				{
					self.react(events, i, Signal::Escape)?
				}
				return Ok(());
			}
		}
		// Determine the root action only after resolving the pressed pane.
		let clicked = if mouse {
			event.as_ref().and_then(|e| w.pointer(model, e))
		} else {
			None
		};
		let mut signal = (event.is_none() && !w.notified).then_some(Signal::Opened);
		let page = &mut w.pages[j];
		let draw = |f: &Form<K>, b: Bounds, c: &mut Canvas<'_>| (page.side.as_ref().unwrap().draw)(model, f, b, c);
		let mut draw_layer = |v: Layer<K>, c: &mut Canvas<'_>| {
			if page.panes.paint(v, c)? {
				return Ok(());
			}
			match &page.composition.as_ref().unwrap().renderer {
				layers::Renderer::Captured(_, f) => f(model, v, c),
				layers::Renderer::Plain(_, f) => f(model, v, c),
				layers::Renderer::Scoped(_, f) => f(model, (w.id, page.id), v, c),
			}
		};
		let was_shown = w.present.shown;
		let visible_flag = if i == primary_idx {
			self.wake.visible.clone()
		} else {
			Arc::new(AtomicBool::new(w.present.shown))
		};
		if i == primary_idx && w.hide_on_blur_source.is_none() {
			w.options.hide_on_blur = self.wake.hide_on_blur.load(Ordering::Acquire);
		}
		let hide_on_blur_flag = if i == primary_idx {
			self.wake.hide_on_blur.clone()
		} else {
			Arc::new(AtomicBool::new(w.options.hide_on_blur))
		};
		let mut driver = App {
			mount: page.composition.as_ref().map(|comp| layers::Mount {
				height: comp.height,
				state: &mut w.layers,
				draw: &mut draw_layer,
			}),
			router: &mut w.host,
			options: &w.options,
			form: &mut page.form,
			fonts: &mut self.fonts,
			clip: &mut self.clip,
			output: w.present.output.take(),
			pending: self.wake.pending.clone(),
			visibility: self.wake.visibility.clone(),
			visible_flag,
			hide_on_blur_flag,
			shown: w.present.shown,
			committed_shown: w.present.committed,
			focused_since_show: w.present.focused_since_show,
			wayland: self.wayland,
			resumed: self.resumed,
			last_logical_size: w.present.last_logical_size,
			suppressed_destroy: None,
			pending_position: w.present.pending_position,
			dirty: w.dirty,
			occluded: w.present.occluded,
			error: None,
			placement: PlacementTracker::default(),
			placement_exit: None,
			visibility_changed: None,
			finished: Finished {
				value: None,
				frames: w.frames,
				placement: None,
			},
			side: page.side.as_ref().map(|p| (p.width, p.height, &draw as &PaintSide<'_, K>)),
			hook: |f: &mut Form<K>, _: &mut Host<K>, e: Event<'_, K>| -> Response<()> {
				match e {
					Event::Input(out) => signal = Some(Signal::Input(out)),
					Event::CloseRequested => signal = Some(Signal::CloseRequested),
					Event::Shortcut(k, m) if m.is_empty() && k.logical_key == Key::Named(NamedKey::Escape) => signal = Some(Signal::Escape),
					Event::Rejected(_) => {
						f.notice(Severity::Error, "Input rejected");
						return Response::Redraw;
					}
					_ => (),
				}
				Response::Keep
			},
		};
		let opened = event.is_none();
		if let Some(event) = event {
			driver.dispatch(events, event)?
		} else {
			driver.open(events)?;
			w.notified = true;
			if w.passive {
				{
					let window = &driver.output.as_ref().unwrap().window;
					window.set_cursor_hittest(false)?;
					window.set_visible(true);
					window.request_redraw();
				}
				driver.set_shown(true);
			}
		}
		let output = driver.output.take();
		let shown = driver.shown;
		let focused_since_show = driver.focused_since_show;
		let last_logical_size = driver.last_logical_size;
		let pending_position = driver.pending_position;
		let dirty = driver.dirty;
		let occluded = driver.occluded;
		let frames = driver.finished.frames;
		drop(driver);
		w.present.focused_since_show = focused_since_show;
		w.present.last_logical_size = last_logical_size;
		w.present.pending_position = pending_position;
		w.dirty = dirty;
		w.present.occluded = occluded;
		w.frames = frames;
		w.present.output = output;
		let primary_flag = (i == primary_idx).then_some(self.wake.visible.as_ref());
		w.present.commit_shown(shown, primary_flag);
		let just_hidden = was_shown && !w.present.shown;
		if just_hidden {
			page.panes.suspend(w.present.output.as_ref().map(|o| o.window.as_ref()));
		}
		if let Some(o) = &w.present.output {
			page.panes.sync(&o.window);
		}
		if let Some(id) = clicked {
			signal = Some(Signal::Input(page.activate_layer(id)));
			w.layers.cache.invalidate_form();
			w.dirty = true;
			if w.present.shown
				&& let Some(o) = &w.present.output
			{
				o.window.request_redraw()
			}
		}
		if just_hidden {
			let (model, windows) = (&mut self.desktop.model, &mut self.desktop.windows);
			let w = &mut windows[i];
			let idx = w.index();
			if let Some(input) = &mut w.pages[idx].input {
				input.reset(model);
			}
			self.desktop.cancel_dock(i);
			#[cfg(feature = "expressive")]
			self.fonts.shrink_scratch();
		}
		if opened {
			self.restore_window_focus(i);
			self.desktop.windows[i].arrange(&self.desktop.model)?;
		}
		if let Some(s) = signal {
			self.react(events, i, s)?
		}
		Ok(())
	}
	fn react(&mut self, events: &ActiveEventLoop, i: usize, s: Signal<K, M>) -> Result<()> {
		#[cfg(feature = "live")]
		if let Signal::Input(Outcome::Activate(k)) = &s
			&& let Some(capture) = &mut self.desktop.capture
		{
			let id = self.desktop.windows[i].id;
			capture(&self.desktop.model, &mut self.desktop.windows, Some((id, *k)))?;
		}
		let w = &mut self.desktop.windows[i];
		let reply = ReplyTo {
			pane: if matches!(s, Signal::Input(_)) {
				w.pages[w.index()].panes.id()
			} else {
				None
			},
			address: w.address(),
			send: self.send.clone(),
			wake: self.wake.clone(),
		};
		let j = w.index();
		let p = &mut w.pages[j];
		let link = match &s {
			Signal::Input(Outcome::Activate(k)) => p.links.iter().find(|l| l.0 == *k).map(|l| l.1),
			_ => None,
		};
		let effect = match link {
			Some(e) => e,
			None => (self.hook)(&mut self.desktop, i, s, reply)?,
		};
		self.sync_dynamic();
		let w = &mut self.desktop.windows[i];
		if !matches!(effect, Effect::Keep | Effect::Changed | Effect::Redraw)
			&& let Some(input) = &mut w.pages[j].input
		{
			input.reset(&mut self.desktop.model);
		}
		match effect {
			Effect::Keep => (),
			Effect::Changed => {
				self.reconcile(events)?;
				for w in &mut self.desktop.windows {
					if w.visible {
						w.arrange(&self.desktop.model)?;
					}
				}
			}
			Effect::Redraw => {
				self.reconcile(events)?;
				for w in &mut self.desktop.windows {
					if w.visible {
						w.arrange(&self.desktop.model)?;
						w.redraw()
					}
				}
			}
			Effect::Refresh => {
				self.reconcile(events)?;
				for w in &mut self.desktop.windows {
					for p in &mut w.pages {
						p.refresh(&self.desktop.model)?
					}
					w.invalidate()
				}
			}
			Effect::Join | Effect::Detach => {
				let join = matches!(effect, Effect::Join);
				if self.desktop.transfer_screen(i, join, Some(&self.wake.visible)) && !join && self.resumed {
					self.drive(events, i, None)?
				}
				self.sync_primary_visibility();
				self.sync_primary_hide_on_blur();
				for w in &mut self.desktop.windows {
					if w.visible {
						w.arrange(&self.desktop.model)?
					}
				}
			}
			Effect::Push(k) => w.navigate(&self.desktop.model, Some(k))?,
			Effect::Back => w.navigate(&self.desktop.model, None)?,
			Effect::Open(k) => {
				let raw_index = self
					.desktop
					.windows
					.iter()
					.position(|w| w.id == k)
					.ok_or_else(|| format!("unknown window {k:?}"))?;
				let index = if raw_index == 0 {
					self.desktop.windows.iter().position(|c| c.joined).unwrap_or(0)
				} else {
					raw_index
				};
				let primary_idx = self.primary_index();
				let is_suspended_main = index == 0 && self.desktop.windows.iter().any(|c| c.joined);
				let child = &mut self.desktop.windows[index];
				if child.satellite.is_some() {
					return Err("open a satellite via its model".into());
				}
				if !child.visible {
					let j = child.index();
					child.pages[j].enter(&self.desktop.model, child.options.style)?;
					child.visible = true;
					let prev_shown = child.present.shown;
					let target_shown = !child.passive;
					child.present.shown = target_shown;
					if self.resumed
						&& let Err(err) = self.drive(events, index, None)
					{
						self.desktop.windows[index].present.shown = prev_shown;
						return Err(err);
					}
				} else if should_reopen_window_on_effect_open(
					child.visible,
					child.present.output.is_some(),
					is_suspended_main,
					self.resumed,
				) {
					let prev_shown = child.present.shown;
					child.present.shown = !child.passive;
					if let Err(err) = self.drive(events, index, None) {
						self.desktop.windows[index].present.shown = prev_shown;
						return Err(err);
					}
				} else if !child.passive && child.present.output.is_some() {
					if !child.present.shown {
						let primary_flag = (index == primary_idx).then_some(self.wake.visible.as_ref());
						child.present.commit_shown(true, primary_flag);
						let o = child.present.output.as_ref().unwrap();
						o.window.set_minimized(false);
						o.window.set_visible(true);
						child.layers.cache.reset();
						child.dirty = true;
						o.window.request_redraw();
					}
					child.present.output.as_ref().unwrap().window.focus_window();
					self.restore_window_focus(index);
					self.desktop.windows[index].arrange(&self.desktop.model)?;
				}
				self.sync_primary_visibility();
			}
			Effect::Close if i == 0 => events.exit(),
			Effect::Dismiss(_) | Effect::Close => {
				let idx = if let Effect::Dismiss(k) = effect {
					self.desktop.windows.iter().position(|o| o.id == k).ok_or("unknown child")?
				} else {
					i
				};
				if self.desktop.windows[idx].joined && !self.desktop.transfer_screen(idx, false, Some(&self.wake.visible)) {
					return Ok(());
				}
				let primary_idx = self.primary_index();
				let target_idx = if let Effect::Dismiss(k) = effect {
					self.desktop.windows[1..]
						.iter()
						.position(|o| o.id == k)
						.map(|p| p + 1)
						.ok_or_else(|| format!("unknown child {k:?}"))?
				} else {
					i
				};
				let primary_flag = (target_idx == primary_idx).then_some(self.wake.visible.as_ref());
				let target = &mut self.desktop.windows[target_idx];
				if target.satellite.is_some() {
					target.forget(&mut self.desktop.model);
					self.reconcile(events)?
				} else if target.visible {
					target.retire(primary_flag)?;
				}
				for other in &mut self.desktop.windows {
					if other.visible {
						other.redraw()
					}
				}
				self.sync_primary_visibility();
			}
			Effect::Quit => events.exit(),
		}
		#[cfg(feature = "live")]
		if let Some(capture) = &mut self.desktop.capture {
			capture(&self.desktop.model, &mut self.desktop.windows, None)?;
		}
		Ok(())
	}
	fn fail(&mut self, e: &ActiveEventLoop, err: Box<dyn std::error::Error>) {
		self.error = Some(unwrap_window_created_error(err));
		e.exit()
	}
}
impl<S, K: Copy + Eq + std::fmt::Debug, M, F: FnMut(&mut Desktop<S, K>, usize, Signal<K, M>, ReplyTo<K, M>) -> Result<Effect<K>>>
	ApplicationHandler for Runner<S, K, M, F>
{
	fn resumed(&mut self, e: &ActiveEventLoop) {
		self.resumed = true;
		self.wayland = is_wayland_display(e);
		if let Err(err) = self.reconcile(e) {
			self.fail(e, err);
			return;
		}
		let any_joined = self.desktop.windows.iter().any(|c| c.joined);
		for i in 0..self.desktop.windows.len() {
			let w = &self.desktop.windows[i];
			if !w.visible || (i == 0 && any_joined) || w.present.output.is_some() {
				continue;
			}
			if self.wayland && !w.present.shown && !w.passive {
				// Defer native surface creation on Wayland, but still deliver Opened
				// once so resident apps capture ReplyTo before showing the window.
				if !w.notified {
					self.desktop.windows[i].notified = true;
					if let Err(err) = self.react(e, i, Signal::Opened) {
						self.fail(e, err);
						return;
					}
				}
				continue;
			}
			if let Err(err) = self.drive(e, i, None) {
				self.fail(e, err);
				return;
			}
		}
		self.sync_primary_visibility();
	}
	fn suspended(&mut self, _: &ActiveEventLoop) {
		self.resumed = false;
		for w in &mut self.desktop.windows {
			if w.visible {
				w.hide();
				w.visible = true
			}
		}
	}
	fn user_event(&mut self, e: &ActiveEventLoop, _: ()) {
		self.wake.pending.swap(false, Ordering::AcqRel);
		let target = self.primary_index();
		match self.wake.take_visibility() {
			Some(cmd @ VisibilityCmd::Show { position }) => {
				let action = plan_visibility_cmd(
					cmd,
					self.desktop.windows[target].present.output.is_some(),
					self.resumed,
					self.wayland,
				);
				match action {
					VisibilityAction::ShowExisting { position } => {
						let w = &mut self.desktop.windows[target];
						w.present.commit_shown(true, Some(&self.wake.visible));
						let out = w.present.output.as_ref().unwrap();
						if let Some((x, y)) = position {
							out.window.set_outer_position(PhysicalPosition::new(x, y));
						}
						out.window.set_minimized(false);
						out.window.set_visible(true);
						out.window.focus_window();
						w.layers.cache.reset();
						w.dirty = true;
						out.window.request_redraw();
						self.restore_window_focus(target);
						if let Err(err) = self.desktop.windows[target].arrange(&self.desktop.model) {
							self.fail(e, err);
							return;
						}
					}
					VisibilityAction::CreateWindow => {
						let w = &mut self.desktop.windows[target];
						let prev_shown = w.present.shown;
						w.present.pending_position = position;
						w.present.shown = true;
						if w.visible
							&& let Err(err) = self.drive(e, target, None)
						{
							self.desktop.windows[target].present.shown = prev_shown;
							self.fail(e, err);
							return;
						}
					}
					_ => {
						let w = &mut self.desktop.windows[target];
						w.present.pending_position = position;
						w.present.shown = true;
					}
				}
				self.sync_primary_visibility();
			}
			Some(VisibilityCmd::Hide) => {
				self.desktop.cancel_dock(target);
				let idx = self.desktop.windows[target].index();
				let (model, windows) = (&mut self.desktop.model, &mut self.desktop.windows);
				let w = &mut windows[target];
				w.present.commit_shown(false, Some(&self.wake.visible));
				w.present.reset_transient();
				w.scrubbing = None;
				w.pointer.at = None;
				w.pointer.press = None;
				w.layers.press = None;
				w.host.dismiss_popup();
				if let Some(input) = &mut w.pages[idx].input {
					input.reset(model);
				}
				w.pages[idx].panes.suspend(w.present.output.as_ref().map(|o| o.window.as_ref()));
				w.pages[idx].form.set_active(false);
				w.host.router.invalidate();
				w.layers.cache.reset();
				w.dirty = true;
				if let Some(out) = &w.present.output {
					w.host.sync_ime(&w.pages[idx].form, &out.window);
					let action = plan_visibility_cmd(VisibilityCmd::Hide, true, self.resumed, self.wayland);
					let size = out.window.inner_size();
					if size.width > 0 && size.height > 0 {
						w.present.last_logical_size = Some(size.to_logical::<f64>(out.window.scale_factor()));
					}
					match action {
						VisibilityAction::DestroyWayland => w.present.output = None,
						VisibilityAction::HideExisting => out.window.set_visible(false),
						_ => {}
					}
				}
				#[cfg(feature = "expressive")]
				self.fonts.shrink_scratch();
				self.sync_primary_visibility();
			}
			None => {}
		}
		for _ in 0..64 {
			let Ok((addr, msg)) = self.recv.try_recv() else { return };
			if let Some(i) = self.desktop.target(addr)
				&& let Err(err) = self.react(e, i, Signal::Message(msg))
			{
				self.fail(e, err);
				return;
			}
			if e.exiting() {
				return;
			}
		}
		self.wake.wake();
	}
	fn window_event(&mut self, e: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
		if e.exiting() {
			return;
		}
		let Some(i) = self
			.desktop
			.windows
			.iter()
			.position(|w| w.present.output.as_ref().is_some_and(|o| o.window.id() == id))
		else {
			return;
		};
		if matches!(
			event,
			WindowEvent::Resized(_) | WindowEvent::Moved(_) | WindowEvent::ScaleFactorChanged { .. }
		) {
			self.desktop.windows[i].remember(&mut self.desktop.model);
		}
		if matches!(event, WindowEvent::Destroyed) {
			let primary_flag = (i == self.primary_index()).then_some(self.wake.visible.as_ref());
			let w = &mut self.desktop.windows[i];
			if w.satellite.is_some() {
				w.forget(&mut self.desktop.model);
				if let Err(err) = self.reconcile(e) {
					self.fail(e, err)
				}
				return;
			}
			if let Err(err) = w.retire(primary_flag) {
				self.fail(e, err);
				return;
			}
			if i == 0 {
				e.exit()
			}
			return;
		}
		if let Err(err) = self.drive(e, i, Some(event)) {
			self.fail(e, err)
		}
	}
	#[cfg(feature = "data")]
	fn about_to_wait(&mut self, e: &ActiveEventLoop) {
		#[cfg(feature = "live")]
		if let Some(capture) = &mut self.desktop.capture
			&& let Err(err) = capture(&self.desktop.model, &mut self.desktop.windows, None)
		{
			return self.fail(e, err);
		}
		let mut next = None;
		for w in &mut self.desktop.windows {
			// An effect other than Changed does not arrange the page.
			if w.present.output.as_ref().is_some_and(|o| w.options.extension.sync(&o.window)) {
				w.redraw();
				if let Err(err) = w.arrange(&self.desktop.model) {
					return self.fail(e, err);
				}
			}
			if !w.visible || !w.present.shown || w.present.occluded {
				continue;
			}
			let i = w.index();
			if unuit_ui::__shell::scroll_drag(&mut w.host, &mut w.pages[i].form) {
				w.redraw()
			}
			if let Some(t) = w.host.router.scroll_deadline() {
				next = Some(next.map_or(t, |v: std::time::Instant| v.min(t)))
			}
		}
		e.set_control_flow(next.map_or(ControlFlow::Wait, ControlFlow::WaitUntil))
	}
}

#[cfg(test)]
mod tests {
	#[test]
	fn tab_commands_never_override_controls() {
		let mut f = Form::new([unuit_ui::Control::button(2u32)]).unwrap();
		f.set_enabled(2, false);
		let mut p = Page::<(), u32>::new(1, f).tab_actions([2, 3]);
		assert!(matches!(p.activate_layer(3), Outcome::Activate(3)));
		assert!(matches!(p.activate_layer(2), Outcome::Consumed));
		assert!(matches!(p.activate_layer(4), Outcome::Consumed));
	}

	use super::*;
	use unuit_ui::{Control, Input, Key};
	fn page(id: u32) -> Page<u32, u32> {
		Page::new(id, Form::new([Input::new(1, "Name").history(8).build()]).unwrap())
	}
	fn window(id: u32) -> WindowSpec<u32, u32> {
		WindowSpec::new(id, Options::new("Example", 320), page(1))
	}
	#[test]
	fn scoped_panes_follow_revision_and_reject_duplicate_ids() {
		let mut p = page(1).compose(200., |_, b| Layout::new(b, 0, []), |_, _, _| Ok(())).scoped_panes(
			|s| *s as u64,
			|s| {
				let build = || (*s, Form::new([Control::button(9)]).unwrap());
				if *s == 3 { vec![build(), build()] } else { vec![build()] }
			},
		);
		p.enter(&1, PanelStyle::default()).unwrap();
		assert!(p.panes.contains(1));
		p.enter(&2, PanelStyle::default()).unwrap();
		assert!(p.panes.contains(2) && !p.panes.contains(1));
		assert!(p.enter(&3, PanelStyle::default()).is_err());
		assert!(p.panes.contains(2));
	}
	#[test]
	fn no_cross_delivery_after_close_or_suspend() {
		let mut d = Desktop::new(0, window(10)).window(window(11));
		d.prepare().unwrap();
		let addr = d.windows[1].address();
		assert_eq!(d.target(addr), None);
		d.windows[1].visible = true;
		assert_eq!(d.target(addr), Some(1));
		d.windows[1].hide();
		d.windows[1].visible = true;
		assert_eq!(d.target(addr), Some(1));
		d.windows[1].retire(None).unwrap();
		d.windows[1].visible = true;
		assert_eq!(d.target(addr), None);
		assert_eq!(d.target(d.windows[1].address()), Some(1));
	}
	#[test]
	fn reject_ambiguous_graph() {
		assert!(Desktop::new(0, window(10)).window(window(10)).prepare().is_err());
		assert!(Desktop::new(0, window(10).page(page(1))).prepare().is_err());
		assert!(Desktop::new(0, window(10).page(page(2).on(4, Effect::Push(3)))).prepare().is_err());
		assert!(
			Desktop::new(0, window(10).page(page(2).on(4, Effect::Dismiss(10))))
				.prepare()
				.is_err()
		);
	}
	#[test]
	fn back_restores_focus_and_scoped_history() {
		let mut w = window(10).page(page(2).scoped(|m| Some(*m), |_| page(2).form));
		let f = &mut w.pages[0].form;
		f.focus_on(1);
		f.field_mut(1).unwrap().insert("検索").unwrap();
		w.navigate(&5, Some(2)).unwrap();
		w.pages[1].form.field_mut(1).unwrap().insert("note").unwrap();
		w.navigate(&5, None).unwrap();
		assert_eq!(w.pages[0].form.focus(), Some(1));
		assert_eq!(w.pages[0].form.field(1).unwrap().value(), "検索");
		w.navigate(&5, Some(2)).unwrap();
		assert!(w.pages[1].form.field(1).unwrap().can_undo());
		w.navigate(&6, Some(1)).unwrap();
		assert_eq!(w.path, vec![0]);
		w.navigate(&6, Some(2)).unwrap();
		assert_eq!(w.pages[1].form.field(1).unwrap().value(), "");
	}
	#[test]
	fn refresh_preserves_candidate_and_cancels_capture() {
		let c = Control::list(1, [Choice::new(10, "old")], Some(10), 3).unwrap();
		let mut p = Page::new(1, Form::new([c]).unwrap()).rows(1, |n, _| (*n..15).map(|i| Choice::new(i, "same")).collect());
		p.refresh(&10).unwrap();
		p.form.focus_on(1);
		p.form.key(Key::Down, false, false);
		let mut w = WindowSpec::new(1, Options::new("Example", 320), p);
		w.pointer.button(true, Some(5));
		w.pages[0].refresh(&9).unwrap();
		w.invalidate();
		assert_eq!(w.pointer.button(false, Some(5)), None);
		let f = &w.pages[0].form;
		assert_eq!(f.selected(1), Some(10));
		assert_eq!(f.candidate(1), Some(11));
		w.pages[0].refresh(&11).unwrap();
		assert_eq!(w.pages[0].form.selected(1), None);
	}

	#[test]
	fn passive_and_retire_maintain_window_shown() {
		let p = window(1).passive();
		assert!(!p.present.shown);
		assert!(!p.options.attributes.visible);

		let mut w = window(2);
		assert!(w.present.shown);
		assert_eq!(w.present.last_logical_size, None);
		w.present.shown = false;
		w.present.pending_position = Some((10, 20));
		w.present.last_logical_size = Some(LogicalSize::new(640., 480.));
		w.retire(None).unwrap();
		assert!(w.present.shown);
		assert_eq!(w.present.pending_position, None);
		assert_eq!(w.present.last_logical_size, None);
	}

	#[test]
	fn desktop_effect_open_allows_reopening_joined_hidden_window() {
		// Joined child with output == None (e.g. hidden on Wayland) must reopen.
		assert!(should_reopen_window_on_effect_open(true, false, false, true));
		// Suspended main window while a child is joined must NOT open a duplicate window.
		assert!(!should_reopen_window_on_effect_open(true, false, true, true));
		// Existing output or not-yet-resumed loop does not recreate.
		assert!(!should_reopen_window_on_effect_open(true, true, false, true));
		assert!(!should_reopen_window_on_effect_open(true, false, false, false));
		assert!(!should_reopen_window_on_effect_open(false, false, false, true));
	}

	#[test]
	fn desktop_hide_resets_custom_view_input_and_cancels_dock() {
		use super::dock_ui::DockEvent;
		use std::sync::{Arc, Mutex};
		type Events = Arc<Mutex<Vec<ViewInput>>>;
		fn view_handler(m: &mut Events, _id: u32, _b: Bounds, e: ViewInput) -> bool {
			m.lock().unwrap().push(e);
			true
		}
		fn dock_handler(_m: &mut Events, _id: u32, _b: Bounds, e: DockEvent) -> bool {
			matches!(e, DockEvent::Pointer { .. })
		}
		let events = Events::default();
		let p = Page::new(1, Form::new([Control::button(1)]).unwrap()).view_input(view_handler);
		let mut d = Desktop::new(events.clone(), WindowSpec::new(10, Options::new("Main", 320), p)).dock_events(dock_handler);
		d.prepare().unwrap();
		let layout = Layout {
			form: area(0., 0., 100., 100.),
			form_revision: 0,
			layers: vec![Layer::new(99, area(0., 0., 200., 200.), 1).interactive(1)],
		};
		// Test Route::reset directly (keep #![forbid(unsafe_code)]).
		let mut route = view_input::Route::new(view_handler);
		let (_, _) = route.tab(&mut d.model, &layout, false, true);
		assert!(route.focused());
		assert!(route.reset(&mut d.model));
		assert!(!route.focused());
		assert!(events.lock().unwrap().contains(&ViewInput::Focus(false)));
		// Test cancel_dock clears active capture and last pointer.
		d.seed_dock_capture(0, (10., 20.));
		assert!(d.has_dock_state());
		d.cancel_dock(0);
		assert!(!d.has_dock_state());
	}

	#[test]
	fn desktop_transfer_screen_rejects_hidden_or_outputless_windows() {
		let mut d = Desktop::new(0, window(10)).window(window(11));
		d.prepare().unwrap();
		d.windows[0].visible = true;
		d.windows[1].visible = true;
		// Both lack Output -> Join must be rejected uniformly across backends.
		assert!(!d.transfer_screen(1, true, None));
		// Even with flags toggled, missing Output blocks Join.
		d.windows[0].present.shown = false;
		assert!(!d.transfer_screen(1, true, None));
	}

	#[test]
	fn desktop_hidden_close_requested_and_suspend_generation() {
		assert!(should_process_hidden_event(&WindowEvent::CloseRequested));
		assert!(should_process_hidden_event(&WindowEvent::Destroyed));
		let mut d = Desktop::new(0, window(10)).window(window(11));
		d.prepare().unwrap();
		d.windows[1].visible = true;
		let addr = d.windows[1].address();
		// Suspend (hide without retiring) preserves logical visibility & Address generation.
		d.windows[1].hide();
		d.windows[1].visible = true;
		assert_eq!(d.target(addr), Some(1));
		// Retire increments generation and resets last_logical_size.
		d.windows[1].present.last_logical_size = Some(LogicalSize::new(500., 400.));
		d.windows[1].retire(None).unwrap();
		assert_eq!(d.windows[1].present.last_logical_size, None);
		d.windows[1].visible = true;
		assert_eq!(d.target(addr), None);
		assert_eq!(d.target(d.windows[1].address()), Some(1));
	}

	#[test]
	fn desktop_window_visibility_hook_transitions_once() {
		use std::cell::RefCell;
		use std::rc::Rc;
		let log = Rc::new(RefCell::new(Vec::new()));
		let log_cb = log.clone();
		let mut opts = Options::new("Observed", 320).on_visibility_changed(move |v| log_cb.borrow_mut().push(v));
		opts.attributes = opts.attributes.with_visible(false);
		let mut w: WindowSpec<u32, u32> = WindowSpec::new(1, opts, page(10));
		assert!(!w.present.shown);
		assert!(log.borrow().is_empty());
		w.set_window_shown(false);
		w.set_window_shown(true);
		w.set_window_shown(true);
		w.set_window_shown(false);
		w.set_window_shown(false);
		assert_eq!(*log.borrow(), vec![true, false]);
	}

	#[test]
	fn desktop_visibility_commit_retire_passive_and_reentrant_flag() {
		use std::cell::RefCell;
		use std::rc::Rc;

		// 1. Passive child: Open -> retire -> Open produces [true, false, true] (no duplicate true).
		let passive_log = Rc::new(RefCell::new(Vec::new()));
		let cb = passive_log.clone();
		let opts = Options::new("Passive", 240).on_visibility_changed(move |v| cb.borrow_mut().push(v));
		let mut passive_w: WindowSpec<u32, u32> = WindowSpec::new(2, opts, page(20)).passive();
		assert!(!passive_w.present.shown);
		assert!(!passive_w.present.committed);
		passive_w.present.commit_shown(true, None);
		passive_w.present.commit_shown(true, None);
		passive_w.retire(None).unwrap();
		assert!(!passive_w.present.shown);
		assert!(!passive_w.present.committed);
		passive_w.present.commit_shown(true, None);
		assert_eq!(*passive_log.borrow(), vec![true, false, true]);

		// 2. Default visible child: retire fires [false] without spurious true; hidden retire stays quiet.
		let vis_log = Rc::new(RefCell::new(Vec::new()));
		let cb2 = vis_log.clone();
		let opts2 = Options::new("Child", 240).on_visibility_changed(move |v| cb2.borrow_mut().push(v));
		let mut child_w: WindowSpec<u32, u32> = WindowSpec::new(3, opts2, page(30));
		child_w.retire(None).unwrap();
		assert_eq!(*vis_log.borrow(), vec![false]);
		assert!(child_w.present.shown);
		assert!(!child_w.present.committed);
		child_w.present.commit_shown(true, None);
		assert_eq!(*vis_log.borrow(), vec![false, true]);
		child_w.present.commit_shown(false, None);
		child_w.retire(None).unwrap();
		assert_eq!(*vis_log.borrow(), vec![false, true, false]);
		assert!(!child_w.present.committed);

		// 3. Reentrant AtomicBool matches new state inside hook.
		let flag = Arc::new(AtomicBool::new(false));
		let flag_cb = flag.clone();
		let observed = Rc::new(RefCell::new(Vec::new()));
		let obs_cb = observed.clone();
		let mut opts3 = Options::new("Main", 240).on_visibility_changed(move |v| {
			obs_cb.borrow_mut().push((v, flag_cb.load(Ordering::Acquire)));
		});
		opts3.attributes = opts3.attributes.with_visible(false);
		let mut main_w: WindowSpec<u32, u32> = WindowSpec::new(1, opts3, page(10));
		main_w.present.commit_shown(true, Some(&flag));
		main_w.present.commit_shown(false, Some(&flag));
		assert_eq!(*observed.borrow(), vec![(true, true), (false, false)]);

		// 4. Hidden joined child Detach transfers false to main and keeps child.committed == false.
		let child_log = Rc::new(RefCell::new(Vec::new()));
		let cb4 = child_log.clone();
		let opts4 = Options::new("JoinedChild", 240).on_visibility_changed(move |v| cb4.borrow_mut().push(v));
		let mut joined_child: WindowSpec<u32, u32> = WindowSpec::new(4, opts4, page(40));
		joined_child.present.commit_shown(false, None);
		assert_eq!(*child_log.borrow(), vec![false]);
		let main_log = Rc::new(RefCell::new(Vec::new()));
		let cb5 = main_log.clone();
		let opts5 = Options::new("HostMain", 240).on_visibility_changed(move |v| cb5.borrow_mut().push(v));
		let mut host_main: WindowSpec<u32, u32> = WindowSpec::new(5, opts5, page(50));
		host_main.present.transfer_from(&mut joined_child.present, Some(true), Some(&flag));
		assert_eq!(*main_log.borrow(), vec![false]);
		assert!(!flag.load(Ordering::Acquire));
		assert!(joined_child.present.shown);
		assert!(!joined_child.present.committed);
		joined_child.present.commit_shown(true, None);
		assert_eq!(*child_log.borrow(), vec![false, true]);

		// 5. is_displayed() requires both logical visible and present.shown (plus output).
		assert!(!child_w.is_displayed());

		// 6. WindowCreatedError unwrap preserves concrete error type.
		#[derive(Debug)]
		struct CustomHookErr(u32);
		impl std::fmt::Display for CustomHookErr {
			fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
				write!(f, "hook err {}", self.0)
			}
		}
		impl std::error::Error for CustomHookErr {}
		let wrapped: Box<dyn std::error::Error> = Box::new(WindowCreatedError(Box::new(CustomHookErr(7))));
		let unwrapped = unwrap_window_created_error(wrapped);
		assert_eq!(unwrapped.downcast_ref::<CustomHookErr>().map(|e| e.0), Some(7));
	}

	#[test]
	fn layer_cache_reset_forces_full_repaint_after_reshow() {
		let mut fonts = Fonts::empty();
		let mut px = vec![0u32; 200 * 120];
		let mut cache = layers::Cache::<u32>::default();
		let layout_a = Layout::new(
			area(0., 0., 200., 30.),
			0,
			[
				Layer::new(1, area(0., 30., 100., 90.), 1),
				Layer::new(2, area(100., 30., 100., 90.), 1),
			],
		);
		let layout_b = Layout::new(
			area(0., 0., 200., 30.),
			0,
			[
				Layer::new(1, area(0., 30., 100., 90.), 2),
				Layer::new(2, area(100., 30., 100., 90.), 1),
			],
		);
		let mut c = Canvas::new(&mut px, 200, 1., &mut fonts).unwrap();
		let d0 = cache.paint(&mut c, &layout_a, 0x101010, 0, |_, _| Ok(()), |_, _| Ok(())).unwrap();
		assert!(cache.has_cached_frame());
		assert_eq!(d0.draws, 2);
		assert!(d0.form_painted);
		assert_eq!(d0.pixels(), 200 * 120);

		let d1 = cache.paint(&mut c, &layout_b, 0x101010, 1, |_, _| Ok(()), |_, _| Ok(())).unwrap();
		assert_eq!(d1.draws, 1);
		assert!(!d1.form_painted);
		assert!(d1.pixels() < 200 * 120);

		// Resetting on hide/reshow/un-occlude must repaint every layer and the form even when age == 1.
		cache.reset();
		let d2 = cache.paint(&mut c, &layout_b, 0x101010, 1, |_, _| Ok(()), |_, _| Ok(())).unwrap();
		assert_eq!(d2.draws, 2);
		assert!(d2.form_painted);
		assert_eq!(d2.pixels(), 200 * 120);
	}

	#[test]
	fn dynamic_style_and_hide_on_blur_update_window_and_panes() {
		fn model_style(dark: &u32) -> (PanelStyle<u32>, u32) {
			let mut style = PanelStyle::default();
			if *dark != 0 {
				style.field.colors.fill = 0x181c24;
				style.field.colors.text = 0xeef2f7;
				style.primary = 0x6fe4cc;
				(style, 0x10141c)
			} else {
				(style, 0xf2f5fa)
			}
		}
		fn model_hide(dark: &u32) -> bool {
			*dark != 0
		}
		let mut w: WindowSpec<u32, u32> = window(1).dynamic_style(model_style).dynamic_hide_on_blur(model_hide);
		let flag = Arc::new(AtomicBool::new(false));
		// Startup sync applies dark=0.
		w.sync_dynamic(&0, Some(&flag));
		assert_eq!(w.options.background, 0xf2f5fa);
		assert!(!w.options.hide_on_blur);
		assert!(!flag.load(Ordering::Acquire));

		// Seed a cached frame and verify unchanged sync is a no-op.
		let mut fonts = Fonts::empty();
		let mut px = vec![0u32; 40 * 40];
		let layout = Layout::new(area(0., 0., 40., 40.), 0, []);
		let mut c = Canvas::new(&mut px, 40, 1., &mut fonts).unwrap();
		w.layers
			.cache
			.paint(&mut c, &layout, 0xf2f5fa, 0, |_, _| Ok(()), |_, _| Ok(()))
			.unwrap();
		assert!(w.layers.cache.has_cached_frame());
		w.sync_dynamic(&0, Some(&flag));
		assert!(w.layers.cache.has_cached_frame());

		// Switching dark 0 -> 1 updates style, background, host router, hides-on-blur, and resets cache.
		w.sync_dynamic(&1, Some(&flag));
		assert_eq!(w.options.background, 0x10141c);
		assert_eq!(w.options.style.primary, 0x6fe4cc);
		assert_eq!(w.host.router.style.field.colors.fill, 0x181c24);
		assert!(w.options.hide_on_blur);
		assert!(flag.load(Ordering::Acquire));
		assert!(!w.layers.cache.has_cached_frame());

		// Without hide_on_blur_source, external atomic flag drives window hide_on_blur.
		let mut manual: WindowSpec<u32, u32> = window(2);
		let manual_flag = Arc::new(AtomicBool::new(true));
		manual.sync_dynamic(&0, Some(&manual_flag));
		assert!(manual.options.hide_on_blur);
		manual_flag.store(false, Ordering::Release);
		manual.sync_dynamic(&0, Some(&manual_flag));
		assert!(!manual.options.hide_on_blur);
	}
}
