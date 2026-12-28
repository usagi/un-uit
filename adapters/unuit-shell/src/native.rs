//! Single-window, event-driven CPU host. Run on the main thread once.
//! Applications with an event loop should embed routing::Router instead.
use softbuffer::Context;
use std::{
	rc::Rc,
	sync::{
		Arc, Mutex,
		atomic::{AtomicBool, Ordering},
	},
};
#[cfg(feature = "desktop")]
use unuit::Bounds;
use unuit::area;
use unuit_ui::{
	ClipboardError, Failure, Form, Outcome, PanelStyle, SystemClipboard,
	dialog::DialogHost,
	software::{Canvas, Fonts, Run},
};
#[cfg(feature = "desktop")]
use unuit_ui::{Mode, standard::Surface};
use winit::{
	application::ApplicationHandler,
	dpi::{LogicalSize, PhysicalPosition, PhysicalSize},
	event::{KeyEvent, WindowEvent},
	event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
	keyboard::ModifiersState,
	window::{Window, WindowAttributes, WindowId},
};
mod extension;
#[cfg(feature = "desktop")]
pub mod shell;
pub use extension::{WindowExtension, WindowSide};
#[cfg(feature = "stage")]
mod stage;
#[cfg(feature = "stage")]
pub use stage::{Cx, Post, Screen, run_screen};
#[cfg(feature = "desktop")]
type PaintSide<'a, K> = dyn Fn(&Form<K>, Bounds, &mut Canvas<'_>) -> Result<()> + 'a;
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Snapshot of the last non-minimized window geometry.
/// Position uses `Window::outer_position` (physical pixels) to avoid title-bar drift;
/// size uses `Window::inner_size` (physical pixels).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowPlacement {
	pub outer_position: Option<(i32, i32)>,
	pub inner_size: (u32, u32),
	pub scale_factor: f64,
}
type PlacementHook = Box<dyn FnMut(WindowPlacement)>;
type WindowCreatedHook = Box<dyn Fn(&Window) -> Result<()>>;
type VisibilityHook = Box<dyn FnMut(bool)>;

#[derive(Debug)]
pub(crate) struct WindowCreatedError(pub(crate) Box<dyn std::error::Error>);
impl std::fmt::Display for WindowCreatedError {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		std::fmt::Display::fmt(&self.0, f)
	}
}
impl std::error::Error for WindowCreatedError {
	fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
		self.0.source()
	}
}
pub(crate) fn unwrap_window_created_error(err: Box<dyn std::error::Error>) -> Box<dyn std::error::Error> {
	match err.downcast::<WindowCreatedError>() {
		Ok(wrapped) => wrapped.0,
		Err(other) => other,
	}
}

fn notify_visibility_transition(slot: &mut Option<VisibilityHook>, prev: bool, next: bool) {
	if prev == next {
		return;
	}
	if let Some(mut hook) = slot.take() {
		hook(next);
		if slot.is_none() {
			*slot = Some(hook);
		}
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VisibilityCmd {
	Show { position: Option<(i32, i32)> },
	Hide,
}

fn store_visibility_cmd(slot: &Mutex<Option<VisibilityCmd>>, cmd: VisibilityCmd) {
	*slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(cmd);
}

fn take_visibility_cmd(slot: &Mutex<Option<VisibilityCmd>>) -> Option<VisibilityCmd> {
	slot.lock().unwrap_or_else(|e| e.into_inner()).take()
}

#[derive(Default)]
struct PlacementTracker {
	last: Option<WindowPlacement>,
	emitted: bool,
}
impl PlacementTracker {
	fn reset_emission(&mut self) {
		self.emitted = false;
	}
	fn record(&mut self, minimized: Option<bool>, outer_position: Option<(i32, i32)>, inner_size: (u32, u32), scale_factor: f64) {
		if minimized == Some(true) || inner_size.0 == 0 || inner_size.1 == 0 || !scale_factor.is_finite() || scale_factor <= 0. {
			return;
		}
		self.last = Some(WindowPlacement {
			outer_position,
			inner_size,
			scale_factor,
		});
	}
	/// A window that opens anew is not extended, so leave the extension out.
	fn record_window(&mut self, window: &Window, extension: &WindowExtension) {
		let (scale, position) = (window.scale_factor(), window.outer_position().ok().map(|p| (p.x, p.y)));
		let (position, size) = extension.without(position, window.inner_size().into(), scale);
		self.record(window.is_minimized(), position, size, scale);
	}
	fn emit_once(&mut self, hook: &mut Option<PlacementHook>) -> Option<WindowPlacement> {
		let placement = self.last;
		if !self.emitted
			&& let Some(p) = placement
		{
			self.emitted = true;
			if let Some(callback) = hook.as_mut() {
				callback(p);
			}
		}
		placement
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VisibilityAction {
	None,
	ShowExisting { position: Option<(i32, i32)> },
	CreateWindow,
	HideExisting,
	DestroyWayland,
}

pub(crate) fn plan_visibility_cmd(cmd: VisibilityCmd, has_output: bool, resumed: bool, wayland: bool) -> VisibilityAction {
	match cmd {
		VisibilityCmd::Show { position } => {
			if has_output {
				VisibilityAction::ShowExisting { position }
			} else if resumed {
				VisibilityAction::CreateWindow
			} else {
				VisibilityAction::None
			}
		}
		VisibilityCmd::Hide => {
			if !has_output {
				VisibilityAction::None
			} else if wayland {
				VisibilityAction::DestroyWayland
			} else {
				VisibilityAction::HideExisting
			}
		}
	}
}

pub(crate) fn should_process_hidden_event(event: &WindowEvent) -> bool {
	matches!(
		event,
		WindowEvent::Resized(_)
			| WindowEvent::ScaleFactorChanged { .. }
			| WindowEvent::Focused(false)
			| WindowEvent::CloseRequested
			| WindowEvent::Destroyed
	)
}

fn should_hide_on_blur(hide_on_blur: bool, shown: bool, focused_since_show: bool) -> bool {
	hide_on_blur && shown && focused_since_show
}

#[cfg(target_os = "linux")]
pub(crate) fn is_wayland_display(events: &ActiveEventLoop) -> bool {
	use winit::raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
	events
		.display_handle()
		.is_ok_and(|h| matches!(h.as_raw(), RawDisplayHandle::Wayland(_)))
}
#[cfg(not(target_os = "linux"))]
pub(crate) fn is_wayland_display(_events: &ActiveEventLoop) -> bool {
	false
}

/// Whether enough of a title bar lies on some monitor (position, size) to drag it.
fn reachable((x, y): (i32, i32), width: u32, monitors: impl IntoIterator<Item = ((i32, i32), (u32, u32))>) -> bool {
	let (x, y, right) = (i64::from(x), i64::from(y), i64::from(x) + i64::from(width));
	monitors.into_iter().any(|((left, top), (w, h))| {
		let (left, top) = (i64::from(left), i64::from(top));
		let (end, bottom) = (left + i64::from(w), top + i64::from(h));
		right.min(end) - x.max(left) >= 80 && y >= top - 16 && y <= bottom - 40
	})
}

type ModalKeys<K> = fn(K, &winit::keyboard::Key, ModifiersState) -> bool;

pub struct Options<K> {
	modal_keys: Option<ModalKeys<K>>,
	pub attributes: WindowAttributes,
	/// Minimum content width, in logical pixels. Height follows the declarations.
	pub width: u32,
	pub margin: u32,
	pub background: u32,
	/// Optional observation hook after present. Receives the cumulative frame count.
	pub presented: Option<fn(u64)>,
	pub style: PanelStyle<K>,
	placement_exit: Option<PlacementHook>,
	hide_on_blur: bool,
	extension: WindowExtension,
	restore: Option<WindowPlacement>,
	window_created: Option<WindowCreatedHook>,
	visibility_changed: Option<VisibilityHook>,
}
impl<K> Options<K> {
	pub fn new(title: &str, width: u32) -> Self {
		Self {
			attributes: Window::default_attributes().with_title(title),
			width,
			margin: 20,
			background: 0xf2f5fa,
			presented: None,
			style: PanelStyle::default(),
			placement_exit: None,
			hide_on_blur: false,
			extension: WindowExtension::default(),
			restore: None,
			window_created: None,
			visibility_changed: None,
			modal_keys: None,
		}
	}
	/// Allow additional unhandled keys from the top dialog to reach
	/// Event::Shortcut. By default only plain Escape requests cancellation.
	/// Match the dialog ID before enabling dialog-specific navigation.
	pub fn modal_shortcuts(mut self, allow: ModalKeys<K>) -> Self {
		self.modal_keys = Some(allow);
		self
	}
	fn permits_modal(&self, id: K, key: &winit::keyboard::Key, mods: ModifiersState) -> bool {
		(mods.is_empty() && *key == winit::keyboard::Key::Named(winit::keyboard::NamedKey::Escape))
			|| self.modal_keys.is_some_and(|allow| allow(id, key, mods))
	}
	/// Register a callback invoked once on window exit or suspension with the last
	/// non-minimized window placement. Does not fire during interactive moves or resizes.
	/// Applies to single-window `run()` / `run_with()`; currently ignored on
	/// `shell::Desktop` windows.
	pub fn on_placement_exit(mut self, hook: impl FnMut(WindowPlacement) + 'static) -> Self {
		self.placement_exit = Some(Box::new(hook));
		self
	}
	/// Automatically hide the window on `WindowEvent::Focused(false)` without
	/// scheduling redraws. Designed for resident tray-popup windows.
	/// On Wayland (where `set_visible(false)` is a no-op), hides by cleanly
	/// destroying the native surface and recreating it on the next `show()` /
	/// `show_at()` while keeping the event loop resident.
	pub fn hide_on_blur(mut self, enabled: bool) -> Self {
		self.hide_on_blur = enabled;
		self
	}
	/// Open where the window was last time, as given to [`Self::on_placement_exit`]. The size
	/// follows the scale of the monitor. A position whose title bar would lie outside every
	/// monitor is left to the system. Applies to the same windows as that callback.
	pub fn restore(mut self, placement: Option<WindowPlacement>) -> Self {
		self.restore = placement;
		self
	}
	fn restored(&self, attr: WindowAttributes, events: &ActiveEventLoop) -> WindowAttributes {
		let Some(p) = self.restore else { return attr };
		let (w, h) = p.inner_size;
		if w == 0 || h == 0 || !p.scale_factor.is_finite() || p.scale_factor <= 0. {
			return attr;
		}
		let attr = attr.with_inner_size(PhysicalSize::new(w, h).to_logical::<f64>(p.scale_factor));
		let monitors = events.available_monitors().map(|m| (m.position().into(), m.size().into()));
		match p.outer_position.filter(|at| reachable(*at, w, monitors)) {
			Some((x, y)) => attr.with_position(PhysicalPosition::new(x, y)),
			None => attr,
		}
	}
	/// Let the application widen this window to the left or right while it is open.
	pub fn extension(mut self, extension: WindowExtension) -> Self {
		self.extension = extension;
		self
	}
	/// Register a callback invoked immediately after the native window is created
	/// and before the initial redraw. Provides safe access to `&winit::window::Window`
	/// (for example, OS-specific styling via `HasWindowHandle`) without leaving
	/// `#![forbid(unsafe_code)]` inside `unuit-shell`.
	/// Note: on Wayland, hiding destroys the native surface, so this hook runs
	/// again each time the window is recreated on `show()` / `show_at()`.
	pub fn on_window_created(mut self, hook: impl Fn(&Window) + 'static) -> Self {
		self.window_created = Some(Box::new(move |w| {
			hook(w);
			Ok(())
		}));
		self
	}
	/// Like [`Self::on_window_created`], but returns a `Result<()>` so initialization
	/// failures propagate out of `run()` / `Desktop::run()` without committing a
	/// visibility transition or leaving a half-configured surface active.
	pub fn try_on_window_created(mut self, hook: impl Fn(&Window) -> Result<()> + 'static) -> Self {
		self.window_created = Some(Box::new(hook));
		self
	}
	/// Register an observation hook invoked whenever the committed logical visibility
	/// state transitions (`false -> true` or `true -> false`). Does not fire for the
	/// initial state, duplicate requests, or failed window creation.
	pub fn on_visibility_changed(mut self, hook: impl FnMut(bool) + 'static) -> Self {
		self.visibility_changed = Some(Box::new(hook));
		self
	}
}
/// Publish changes in host-owned storage before notifying. Notifications coalesce.
#[derive(Clone)]
pub struct Wake {
	proxy: EventLoopProxy<()>,
	pending: Arc<AtomicBool>,
	visibility: Arc<Mutex<Option<VisibilityCmd>>>,
	visible: Arc<AtomicBool>,
	pub(crate) hide_on_blur: Arc<AtomicBool>,
}
impl Wake {
	#[cfg(any(feature = "desktop", feature = "stage"))]
	pub(crate) fn new(proxy: EventLoopProxy<()>, initially_visible: bool, hide_on_blur: bool) -> Self {
		Self {
			proxy,
			pending: Arc::new(AtomicBool::new(false)),
			visibility: Arc::new(Mutex::new(None)),
			visible: Arc::new(AtomicBool::new(initially_visible)),
			hide_on_blur: Arc::new(AtomicBool::new(hide_on_blur)),
		}
	}
	/// Current logical visibility state of the primary window (updated on
	/// `show`, `show_at`, `hide`, and `hide_on_blur`).
	pub fn is_visible(&self) -> bool {
		self.visible.load(Ordering::Acquire)
	}
	/// Enable or disable automatic hiding on `WindowEvent::Focused(false)` at runtime
	/// (for example, toggling a pinned window state).
	pub fn set_hide_on_blur(&self, enabled: bool) {
		self.hide_on_blur.store(enabled, Ordering::Release);
	}
	/// Current `hide_on_blur` setting for the primary window.
	pub fn hide_on_blur(&self) -> bool {
		self.hide_on_blur.load(Ordering::Acquire)
	}
	pub fn wake(&self) -> bool {
		if self.pending.swap(true, Ordering::AcqRel) {
			return true;
		}
		if self.proxy.send_event(()).is_ok() {
			true
		} else {
			self.pending.store(false, Ordering::Release);
			false
		}
	}
	/// Request that the window be unminimized, shown, focused, and redrawn.
	/// On Wayland, recreates the native surface if it was destroyed by `hide()`.
	/// Visibility commands coalesce (the last queued command wins).
	pub fn show(&self) -> bool {
		store_visibility_cmd(&self.visibility, VisibilityCmd::Show { position: None });
		self.wake()
	}
	/// Request that the window be moved to `outer_position` (physical pixels),
	/// unminimized, shown, focused, and redrawn. Visibility commands coalesce.
	/// Note: top-level placement is compositor-managed on Wayland.
	pub fn show_at(&self, outer_position: (i32, i32)) -> bool {
		store_visibility_cmd(
			&self.visibility,
			VisibilityCmd::Show {
				position: Some(outer_position),
			},
		);
		self.wake()
	}
	/// Request that the window be hidden cleanly, deactivating focus/IME and
	/// suppressing redraws until shown again. Visibility commands coalesce.
	/// On Wayland (where `set_visible(false)` is a no-op), unmaps by destroying
	/// the native surface while keeping the event loop resident.
	pub fn hide(&self) -> bool {
		store_visibility_cmd(&self.visibility, VisibilityCmd::Hide);
		self.wake()
	}
	/// Request that the existing window be unminimized, shown, focused, and refreshed.
	/// Designed for single-instance hosts restoring an already-open window on re-launch.
	pub fn bring_to_front(&self) -> bool {
		self.show()
	}
	#[cfg(feature = "desktop")]
	pub(crate) fn take_visibility(&self) -> Option<VisibilityCmd> {
		take_visibility_cmd(&self.visibility)
	}
}
#[non_exhaustive]
pub enum Event<'a, K> {
	Ready(Wake),
	Refresh,
	Input(Outcome<K>),
	Shortcut(&'a KeyEvent, ModifiersState),
	Rejected(Failure<ClipboardError>),
	CloseRequested,
}
/// Keep leaves the window open, including after a close request.
/// Use Redraw after changing the form outside a normal input event.
pub enum Response<R> {
	Keep,
	Redraw,
	Exit(R),
}
pub struct Finished<R> {
	pub value: Option<R>,
	pub frames: u64,
	pub placement: Option<WindowPlacement>,
}
pub type Host<K> = DialogHost<K, Arc<Run>>;
/// Single-window integration-test host. Each event, including wakeups, is
/// sampled after the application hook returns. Activate IDs are stimuli. The
/// hook may replace or clear the stimulus and update the page and scope.
/// Keep the fixture isolated: recording does not suppress business actions.
#[cfg(feature = "live")]
pub struct Observed<A> {
	pub window: u32,
	pub page: u32,
	pub scope: u32,
	pub action: Option<u32>,
	pub commands: unuit_ui::commands::Catalog<u32, A>,
}
#[cfg(feature = "live")]
impl<A> Observed<A> {
	pub fn new(window: u32, page: u32, scope: u32, commands: unuit_ui::commands::Catalog<u32, A>) -> Self {
		Self {
			window,
			page,
			scope,
			commands,
			action: None,
		}
	}
	/// Use a custom Form::observe_commands call to assign product reason codes.
	/// This convenience route retains states only. A failed sample aborts the run.
	pub fn run<R>(
		&mut self,
		observer: unuit_workbench::observe::Observer,
		options: Options<u32>,
		form: &mut Form<u32>,
		fonts: &mut Fonts,
		mut hook: impl FnMut(&mut Self, &mut Form<u32>, Event<'_, u32>) -> Response<R>,
	) -> Result<Finished<R>> {
		let mut link = observer;
		let result = run(options, form, fonts, |f, event| {
			self.action = if let Event::Input(Outcome::Activate(id)) = &event {
				Some(*id)
			} else {
				None
			};
			let response = hook(self, f, event);
			let sample = f
				.observe_commands(self.window, self.page, self.scope, &self.commands, |_| 0)
				.and_then(|s| link.sample(self.action, s));
			if let Err(e) = sample {
				return Response::Exit(Err(e));
			}
			match response {
				Response::Exit(value) => Response::Exit(Ok(value)),
				Response::Keep => Response::Keep,
				Response::Redraw => Response::Redraw,
			}
		})?;
		let value = result.value.transpose()?;
		link.finish()?;
		Ok(Finished {
			value,
			frames: result.frames,
			placement: result.placement,
		})
	}
}
/// Launch with system fonts (`system-fonts` feature).
/// Use [run] for your own fonts or [unuit_ui::routing::Router] in an existing loop.
///
/// ```no_run
/// use unuit_shell::{self as native, Event, Options, Response};
/// use unuit_ui::{Action, Form, Input, Outcome};
/// fn main() -> native::Result<()> {
///     let mut form = Form::build([
///         Input::new("name", "表示名").required("必須です").build(),
///         Action::new("apply", "適用").primary().build(),
///     ])?;
///     let result = native::run_system(Options::new("Profile", 360), &mut form, |f, event| match event {
///         Event::CloseRequested => Response::Exit(false),
///         Event::Input(Outcome::Activate("apply") | Outcome::Submit("name")) if f.check() => Response::Exit(true),
///         _ => Response::Keep,
///     })?;
///     if result.value == Some(true) {
///         println!("{}", form.field("name").unwrap().value());
///     }
///     Ok(())
/// }
/// ```
#[cfg(feature = "system-fonts")]
pub fn run_system<K: Copy + Eq, R>(
	options: Options<K>,
	form: &mut Form<K>,
	hook: impl FnMut(&mut Form<K>, Event<'_, K>) -> Response<R>,
) -> Result<Finished<R>> {
	run(options, form, &mut Fonts::system()?, hook)
}
/// Run a single window on the main thread with caller-configured fonts.
pub fn run<K: Copy + Eq, R>(
	options: Options<K>,
	form: &mut Form<K>,
	fonts: &mut Fonts,
	mut hook: impl FnMut(&mut Form<K>, Event<'_, K>) -> Response<R>,
) -> Result<Finished<R>> {
	run_dialogs(options, form, fonts, |root, _, event| hook(root, event))
}
/// The hook receives the root model even while a dialog owns input.
/// Inspect host.top() before handling actions or close requests. Unhandled
/// keys are delivered only to the modal handler, never to the root.
pub fn run_dialogs<K: Copy + Eq, R>(
	mut options: Options<K>,
	form: &mut Form<K>,
	fonts: &mut Fonts,
	mut hook: impl FnMut(&mut Form<K>, &mut Host<K>, Event<'_, K>) -> Response<R>,
) -> Result<Finished<R>> {
	let placement_exit = options.placement_exit.take();
	let visibility_changed = options.visibility_changed.take();
	let mut router = Host::default();
	router.router.style = options.style;
	let events = EventLoop::new()?;
	events.set_control_flow(ControlFlow::Wait);
	let shown = options.attributes.visible;
	let pending = Arc::new(AtomicBool::new(false));
	let visibility = Arc::new(Mutex::new(None));
	let visible_flag = Arc::new(AtomicBool::new(shown));
	let hide_on_blur_flag = Arc::new(AtomicBool::new(options.hide_on_blur));
	if let Response::Exit(value) = hook(
		form,
		&mut router,
		Event::Ready(Wake {
			proxy: events.create_proxy(),
			pending: pending.clone(),
			visibility: visibility.clone(),
			visible: visible_flag.clone(),
			hide_on_blur: hide_on_blur_flag.clone(),
		}),
	) {
		while router.close(form).is_some() {}
		return Ok(Finished {
			value: Some(value),
			frames: 0,
			placement: None,
		});
	}

	let mut app = App {
		router: &mut router,
		options: &options,
		#[cfg(feature = "desktop")]
		side: None,
		#[cfg(feature = "desktop")]
		mount: None,
		form,
		fonts,
		hook,
		output: None,
		clip: &mut SystemClipboard::default(),
		pending,
		visibility,
		visible_flag,
		hide_on_blur_flag,
		shown,
		committed_shown: shown,
		focused_since_show: false,
		wayland: false,
		resumed: false,
		last_logical_size: None,
		suppressed_destroy: None,
		pending_position: None,
		dirty: true,
		occluded: false,
		error: None,
		placement: PlacementTracker::default(),
		placement_exit,
		visibility_changed,
		finished: Finished {
			value: None,
			frames: 0,
			placement: None,
		},
	};
	let result = events.run_app(&mut app);
	app.finish_placement();
	while app.router.close(app.form).is_some() {}
	result?;
	if let Some(error) = app.error {
		return Err(unwrap_window_created_error(error));
	}
	Ok(app.finished)
}

struct Output {
	window: Rc<Window>,
	surface: softbuffer::Surface<Rc<Window>, Rc<Window>>,
}
struct App<'a, K, R, F> {
	options: &'a Options<K>,
	#[cfg(feature = "desktop")]
	mount: Option<shell::layers::Mount<'a, K>>,
	#[cfg(feature = "desktop")]
	side: Option<(f32, f32, &'a PaintSide<'a, K>)>,
	form: &'a mut Form<K>,
	fonts: &'a mut Fonts,
	hook: F,
	router: &'a mut Host<K>,
	clip: &'a mut SystemClipboard,
	output: Option<Output>,
	pending: Arc<AtomicBool>,
	visibility: Arc<Mutex<Option<VisibilityCmd>>>,
	visible_flag: Arc<AtomicBool>,
	hide_on_blur_flag: Arc<AtomicBool>,
	shown: bool,
	committed_shown: bool,
	focused_since_show: bool,
	wayland: bool,
	resumed: bool,
	last_logical_size: Option<LogicalSize<f64>>,
	suppressed_destroy: Option<WindowId>,
	pending_position: Option<(i32, i32)>,
	dirty: bool,
	occluded: bool,
	error: Option<Box<dyn std::error::Error>>,
	placement: PlacementTracker,
	placement_exit: Option<PlacementHook>,
	visibility_changed: Option<VisibilityHook>,
	finished: Finished<R>,
}
impl<K: Copy + Eq, R, F: FnMut(&mut Form<K>, &mut Host<K>, Event<'_, K>) -> Response<R>> App<'_, K, R, F> {
	fn pane_height(&self) -> f32 {
		#[cfg(feature = "desktop")]
		if let Some(m) = &self.mount {
			return m.height;
		}
		#[cfg(feature = "desktop")]
		if let Some((_, h, _)) = self.side {
			return h;
		}
		0.
	}
	fn extra(&self) -> f32 {
		#[cfg(feature = "desktop")]
		if let Some((width, _, _)) = self.side {
			return width + self.options.margin as f32;
		}
		0.
	}
	fn set_shown(&mut self, shown: bool) {
		self.shown = shown;
		self.visible_flag.store(shown, Ordering::Release);
		let prev = self.committed_shown;
		if prev != shown {
			self.committed_shown = shown;
			notify_visibility_transition(&mut self.visibility_changed, prev, shown);
		}
	}
	fn open(&mut self, events: &ActiveEventLoop) -> Result<()> {
		let width = self.options.width as f32;
		let h = self
			.router
			.measure_height(self.form, width, &mut self.fonts.measure())
			.map_err(|e| format!("Form size: {e:?}"))?;
		let pad = 2. * self.options.margin as f32;
		let initial = LogicalSize::new(width + self.extra() + pad + 1., h.max(self.pane_height()).ceil() + pad + 1.);
		let min = LogicalSize::new(initial.width, self.pane_height().ceil() + pad + 1.);
		let mut attr = self.options.attributes.clone().with_min_inner_size(min).with_visible(self.shown);
		if let Some((x, y)) = self.pending_position.take() {
			attr = attr.with_position(PhysicalPosition::new(x, y));
		}
		if let Some(sz) = self.last_logical_size {
			attr = attr.with_inner_size(sz);
		} else {
			attr = self.options.restored(attr, events);
			self.options.extension.reset();
		}
		if attr.inner_size.is_none() {
			attr = attr.with_inner_size(initial)
		}
		let window = Rc::new(events.create_window(attr)?);
		if let Some(hook) = &self.options.window_created {
			hook(&window).map_err(|e| Box::new(WindowCreatedError(e)) as Box<dyn std::error::Error>)?;
		}
		let context = Context::new(window.clone())?;
		let surface = softbuffer::Surface::new(&context, window.clone())?;
		self.suppressed_destroy = None;
		self.focused_since_show = window.has_focus();
		self.router.active_mut(self.form).set_active(self.focused_since_show);
		self.occluded = false;
		self.dirty = true;
		self.placement.reset_emission();
		self.placement.record_window(&window, &self.options.extension);
		if self.shown {
			window.request_redraw();
		}
		self.output = Some(Output { window, surface });
		Ok(())
	}
	fn hide_open_window(&mut self) {
		self.set_shown(false);
		self.focused_since_show = false;
		self.pending_position = None;
		self.router.dismiss_popup();
		self.router.active_mut(self.form).set_active(false);
		self.router.router.invalidate();
		#[cfg(feature = "desktop")]
		if let Some(m) = &mut self.mount {
			m.state.cache.reset();
		}
		self.dirty = true;
		if let Some(out) = &self.output {
			self.placement.record_window(&out.window, &self.options.extension);
			let size = out.window.inner_size();
			if size.width > 0 && size.height > 0 {
				self.last_logical_size = Some(size.to_logical::<f64>(out.window.scale_factor()));
			}
			self.router.sync_ime(self.form, &out.window);
			match plan_visibility_cmd(VisibilityCmd::Hide, true, self.resumed, self.wayland) {
				VisibilityAction::DestroyWayland => {
					// Wayland's xdg_toplevel has no set_visible(false); unmap by dropping
					// the native surface while keeping the event loop resident.
					self.suppressed_destroy = Some(out.window.id());
					self.output = None;
				}
				VisibilityAction::HideExisting => out.window.set_visible(false),
				_ => {}
			}
		}
		#[cfg(feature = "expressive")]
		self.fonts.shrink_scratch();
	}
	fn finish_placement(&mut self) {
		if let Some(out) = &self.output {
			self.placement.record_window(&out.window, &self.options.extension);
		}
		self.finished.placement = self.placement.emit_once(&mut self.placement_exit);
	}
	fn update(&mut self, events: &ActiveEventLoop, message: Event<'_, K>, redraw: bool) {
		let refresh = matches!(message, Event::Refresh);
		let previous = self.router.revision();
		let result = (self.hook)(self.form, self.router, message);
		let extended = self.output.as_ref().is_some_and(|out| self.options.extension.sync(&out.window));
		let redraw = redraw || extended || previous != self.router.revision();
		if refresh && matches!(result, Response::Redraw) {
			self.router.router.invalidate();
		}
		match result {
			Response::Exit(value) => {
				self.finished.value = Some(value);
				self.finish_placement();
				events.exit();
			}
			_ => self.request(redraw || matches!(result, Response::Redraw)),
		}
	}
	fn request(&mut self, redraw: bool) {
		if let Some(out) = &self.output {
			self.router.sync_ime(self.form, &out.window);
			if redraw {
				#[cfg(feature = "desktop")]
				if let Some(m) = &mut self.mount {
					m.state.cache.invalidate_form();
				}
				self.dirty = true;
				if self.shown && !self.occluded && out.window.is_minimized() != Some(true) {
					out.window.request_redraw();
				}
			}
		}
	}
	fn dispatch(&mut self, events: &ActiveEventLoop, event: WindowEvent) -> Result<()> {
		use WindowEvent::*;
		let extra = self.extra();
		let pane_height = self.pane_height();
		let Some(out) = self.output.as_mut() else { return Ok(()) };
		let window = &out.window;
		if matches!(event, CloseRequested) {
			if self.router.dismiss_popup() {
				self.request(true)
			} else {
				self.update(events, Event::CloseRequested, false);
			}
			return Ok(());
		}
		if matches!(event, Destroyed) {
			self.finish_placement();
			events.exit();
			return Ok(());
		}
		if matches!(event, Moved(_) | Resized(_) | ScaleFactorChanged { .. }) {
			self.placement.record_window(window, &self.options.extension);
		}
		if let Occluded(hidden) = event {
			self.occluded = hidden;
			#[cfg(feature = "desktop")]
			if !hidden && let Some(m) = &mut self.mount {
				m.state.cache.reset();
			}
			self.router.router.invalidate();
			self.request(true);
			return Ok(());
		}
		let size = window.inner_size();
		let z = window.scale_factor();
		let margin = self.options.margin as f32;
		let b = area(0., 0., size.width as f32 / z as f32 - extra, size.height as f32 / z as f32).inset(margin, margin);
		#[cfg(feature = "desktop")]
		let content = b;
		#[cfg(feature = "desktop")]
		let b = self
			.mount
			.as_ref()
			.and_then(|m| m.state.layout.as_ref())
			.map_or(b, |layout| layout.form);
		if matches!(event, Focused(true)) && self.shown {
			self.focused_since_show = true;
		}
		if matches!(event, Focused(false))
			&& should_hide_on_blur(self.hide_on_blur_flag.load(Ordering::Acquire), self.shown, self.focused_since_show)
		{
			self.hide_open_window();
			return Ok(());
		}
		if !self.shown && !should_process_hidden_event(&event) {
			return Ok(());
		}
		let hidden = !self.shown || self.occluded || size.width == 0 || size.height == 0 || window.is_minimized() == Some(true);
		if hidden && !matches!(event, Focused(_) | Resized(_) | ScaleFactorChanged { .. }) {
			return Ok(());
		}
		// A refresh can add rows between input and presentation. Never use
		// the previous targets while the host negotiates the larger minimum.
		if self.dirty && !hidden && matches!(event, RedrawRequested | MouseInput { .. } | MouseWheel { .. } | CursorMoved { .. }) {
			#[cfg(feature = "desktop")]
			let composed = self.mount.is_some();
			#[cfg(not(feature = "desktop"))]
			let composed = false;
			#[cfg(feature = "desktop")]
			if let Some(w) = self.router.workspace_mut() {
				let _ = w.set_scale_factor(z as f32);
			}
			let required = self
				.router
				.measure_height(
					self.form,
					if composed { b.w } else { b.w.max(self.options.width as f32) },
					&mut self.fonts.measure(),
				)
				.map_err(|e| format!("Form size: {e:?}"))?;
			if composed && b.h < required {
				return Err(format!("form needs {required} logical pixels in a {} high slot", b.h).into());
			}
			let required = if composed { pane_height } else { required.max(pane_height) };
			#[cfg(feature = "desktop")]
			let b = content;
			if b.h < required || b.w < self.options.width as f32 {
				self.router.router.invalidate();
				let min = LogicalSize::new(
					self.options.width as f32 + extra + margin * 2. + 1.,
					required.ceil() + margin * 2. + 1.,
				);

				let _ = window.request_inner_size(LogicalSize::new(
					min.width.max(size.width as f32 / z as f32),
					min.height.max(size.height as f32 / z as f32),
				));
				return Ok(());
			}
		}
		if matches!(event, RedrawRequested) {
			out.surface.resize(size.width.try_into()?, size.height.try_into()?)?;
			let mut buf = out.surface.buffer_mut()?;
			#[cfg(feature = "desktop")]
			let damage = if let Some(m) = &mut self.mount {
				let layout = m.state.layout.as_ref().ok_or("missing scene layout")?;

				let age = buf.age();
				let mut c = Canvas::new(&mut buf, size.width as usize, z as f32, self.fonts).map_err(|e| format!("Canvas: {e:?}"))?;
				let change = m
					.state
					.cache
					.paint(&mut c, layout, self.options.background, age, &mut *m.draw, |b, c| {
						self.router
							.paint_with(self.form, b, c, |canvas| canvas.shade())
							.map(|_| ())
							.map_err(|e| format!("Form paint: {e:?}").into())
					})?;

				Some(change.rects)
			} else {
				None
			};
			#[cfg(not(feature = "desktop"))]
			let damage: Option<Vec<softbuffer::Rect>> = None;
			if damage.is_none() {
				buf.fill(self.options.background);
				let mut canvas = Canvas::new(&mut buf, size.width as usize, z as f32, self.fonts).map_err(|e| format!("Canvas: {e:?}"))?;
				self.router
					.paint_with(self.form, b, &mut canvas, |canvas| canvas.shade())
					.map_err(|e| format!("Form paint: {e:?}"))?;
				#[cfg(feature = "desktop")]
				if let Some((width, _, paint)) = self.side {
					let side = area(b.x + b.w + margin, b.y, width, b.h);
					canvas
						.clipped(side, |c| paint(self.form, side, c))
						.map_err(|e| format!("view clip: {e:?}"))??;
				}
			}
			self.router.sync_ime(self.form, window);
			window.pre_present_notify();
			// An X11 Expose and our own invalidation may coalesce into one
			// RedrawRequested. Buffer age describes local memory, not the server's
			// surviving pixels. Reuse the clipped CPU paint but present the full image.
			#[cfg(target_os = "linux")]
			let damage = {
				use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
				match window.window_handle()?.as_raw() {
					RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_) => None,
					_ => damage,
				}
			};
			if let Some(rects) = damage
				&& !rects.is_empty()
			{
				buf.present_with_damage(&rects)?
			} else {
				buf.present()?
			}
			self.finished.frames += 1;
			if let Some(observer) = self.options.presented {
				observer(self.finished.frames)
			}
			self.dirty = false;
			return Ok(());
		}
		if self.dirty && matches!(event, MouseInput { .. } | CursorMoved { .. } | MouseWheel { .. }) {
			self.router
				.paint(self.form, b, &mut self.fonts.measure())
				.map_err(|e| format!("Form layout: {e:?}"))?;
			self.dirty = false;
		}
		let modal = self.router.top().map(|d| d.id);
		let mods = self.router.router.modifiers();
		let result = self.router.event_with(self.form, &event, z, window.has_focus(), self.clip, |key| {
			modal.is_some_and(|id| self.options.permits_modal(id, &key.logical_key, mods))
		});
		match result {
			Ok(d) => match d.outcome {
				Outcome::Forward => {
					if let KeyboardInput {
						event,
						is_synthetic: false,
						..
					} = &event
						&& event.state.is_pressed()
						&& !event.repeat
					{
						self.update(events, Event::Shortcut(event, self.router.router.modifiers()), d.redraw)
					} else {
						self.request(d.redraw)
					}
				}
				Outcome::Consumed => self.request(d.redraw),
				other => self.update(events, Event::Input(other), d.redraw),
			},
			Err(e) => {
				if let Some(id) = self.router.active(self.form).active_focus() {
					self.router.active_mut(self.form).report(id, &e);
				}
				self.update(events, Event::Rejected(e), true)
			}
		}
		Ok(())
	}
}
impl<K: Copy + Eq, R, F: FnMut(&mut Form<K>, &mut Host<K>, Event<'_, K>) -> Response<R>> ApplicationHandler for App<'_, K, R, F> {
	fn resumed(&mut self, events: &ActiveEventLoop) {
		self.resumed = true;
		self.wayland = is_wayland_display(events);
		if self.output.is_none() && (!self.wayland || self.shown) {
			if let Err(e) = self.open(events) {
				self.error = Some(e);
				events.exit();
				return;
			}
			self.set_shown(self.shown);
		}
	}
	fn suspended(&mut self, _: &ActiveEventLoop) {
		self.resumed = false;
		self.router.active_mut(self.form).set_active(false);
		self.router.router.invalidate();
		if let Some(o) = &self.output {
			self.router.sync_ime(self.form, &o.window);
		}
		self.finish_placement();
		self.output = None;
	}
	fn user_event(&mut self, events: &ActiveEventLoop, _: ()) {
		self.pending.swap(false, Ordering::AcqRel);
		let restored = match take_visibility_cmd(&self.visibility) {
			Some(cmd @ VisibilityCmd::Show { position }) => {
				let action = plan_visibility_cmd(cmd, self.output.is_some(), self.resumed, self.wayland);
				match action {
					VisibilityAction::ShowExisting { position } => {
						self.set_shown(true);
						let out = self.output.as_ref().unwrap();
						if let Some((x, y)) = position {
							out.window.set_outer_position(PhysicalPosition::new(x, y));
						}
						out.window.set_minimized(false);
						out.window.set_visible(true);
						out.window.focus_window();
						let focused = out.window.has_focus();
						self.focused_since_show = focused;
						self.router.active_mut(self.form).set_active(focused);
						self.router.sync_ime(self.form, &out.window);
						self.dirty = true;
						true
					}
					VisibilityAction::CreateWindow => {
						let prev_shown = self.shown;
						self.shown = true;
						self.pending_position = position;
						if let Err(e) = self.open(events) {
							self.shown = prev_shown;
							self.error = Some(unwrap_window_created_error(e));
							events.exit();
							return;
						}
						self.set_shown(true);
						true
					}
					_ => {
						self.pending_position = position;
						self.shown = true;
						false
					}
				}
			}
			Some(VisibilityCmd::Hide) => {
				self.hide_open_window();
				false
			}
			None => false,
		};
		self.update(events, Event::Refresh, restored)
	}
	#[cfg(feature = "data")]
	fn about_to_wait(&mut self, events: &ActiveEventLoop) {
		if !self.shown || self.occluded {
			events.set_control_flow(ControlFlow::Wait);
			return;
		}
		if unuit_ui::__shell::scroll_drag(self.router, self.form) {
			self.request(true)
		}
		events.set_control_flow(
			self.router
				.router
				.scroll_deadline()
				.map_or(ControlFlow::Wait, ControlFlow::WaitUntil),
		)
	}
	fn window_event(&mut self, events: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
		if self.suppressed_destroy == Some(id) && matches!(event, WindowEvent::Destroyed) {
			self.suppressed_destroy = None;
			return;
		}
		if !events.exiting()
			&& self.output.as_ref().is_some_and(|o| o.window.id() == id)
			&& let Err(e) = self.dispatch(events, event)
		{
			self.error = Some(e);
			events.exit()
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::cell::RefCell;

	#[test]
	fn placement_tracker_preserves_last_valid_and_emits_once() {
		let seen = Rc::new(RefCell::new(Vec::new()));
		let seen_cb = seen.clone();
		let mut hook: Option<PlacementHook> = Some(Box::new(move |p| seen_cb.borrow_mut().push(p)));
		let mut tracker = PlacementTracker::default();

		// Empty tracker never invokes callback.
		assert_eq!(tracker.emit_once(&mut hook), None);
		assert!(seen.borrow().is_empty());

		// Normal updates record without invoking callback.
		tracker.record(Some(false), Some((120, 80)), (640, 480), 1.5);
		tracker.record(None, Some((200, 140)), (800, 600), 1.25);
		assert!(seen.borrow().is_empty());

		// Minimized, zero-sized, and invalid-scale snapshots are ignored.
		tracker.record(Some(true), Some((-32000, -32000)), (160, 28), 1.25);
		tracker.record(Some(false), Some((0, 0)), (0, 600), 1.25);
		tracker.record(Some(false), Some((0, 0)), (800, 0), 1.25);
		tracker.record(Some(false), Some((0, 0)), (800, 600), 0.0);
		tracker.record(Some(false), Some((0, 0)), (800, 600), f64::NAN);

		let expected = WindowPlacement {
			outer_position: Some((200, 140)),
			inner_size: (800, 600),
			scale_factor: 1.25,
		};
		assert_eq!(tracker.emit_once(&mut hook), Some(expected));
		assert_eq!(tracker.emit_once(&mut hook), Some(expected));
		assert_eq!(seen.borrow().as_slice(), &[expected]);

		// Re-opening after suspend resets emission and accepts None position (e.g. Wayland).
		tracker.reset_emission();
		tracker.record(Some(false), None, (1024, 768), 2.0);
		let wayland = WindowPlacement {
			outer_position: None,
			inner_size: (1024, 768),
			scale_factor: 2.0,
		};
		assert_eq!(tracker.emit_once(&mut hook), Some(wayland));
		assert_eq!(seen.borrow().as_slice(), &[expected, wayland]);
	}

	#[test]
	fn a_window_returns_only_to_a_monitor_that_is_still_there() {
		let one = [((0, 0), (1920, 1080))];
		let two = [((0, 0), (1920, 1080)), ((-1280, 200), (1280, 1024))];
		assert!(reachable((100, 100), 800, one));
		assert!(reachable((-8, -8), 1936, one));
		assert!(reachable((-700, 100), 800, one));
		assert!(!reachable((-1000, 300), 800, one));
		assert!(reachable((-1000, 300), 800, two));
		assert!(!reachable((100, 1060), 800, one));
		assert!(!reachable((100, -300), 800, one));
		assert!(!reachable((i32::MAX, 0), u32::MAX, one));
		assert!(!reachable((0, 0), 800, []));
	}

	#[test]
	fn options_builder_attaches_resident_popup_hooks() {
		let options = Options::<u32>::new("Test", 360)
			.on_placement_exit(|_| {})
			.hide_on_blur(true)
			.on_window_created(|_| {});
		assert!(options.placement_exit.is_some());
		assert!(options.hide_on_blur);
		assert!(options.window_created.is_some());
	}

	#[test]
	fn visibility_commands_coalesce_last_wins() {
		let slot = Mutex::new(None);
		assert_eq!(take_visibility_cmd(&slot), None);

		store_visibility_cmd(&slot, VisibilityCmd::Show { position: None });
		store_visibility_cmd(&slot, VisibilityCmd::Hide);
		assert_eq!(take_visibility_cmd(&slot), Some(VisibilityCmd::Hide));
		assert_eq!(take_visibility_cmd(&slot), None);

		store_visibility_cmd(&slot, VisibilityCmd::Hide);
		store_visibility_cmd(
			&slot,
			VisibilityCmd::Show {
				position: Some((100, 200)),
			},
		);
		assert_eq!(
			take_visibility_cmd(&slot),
			Some(VisibilityCmd::Show {
				position: Some((100, 200))
			})
		);

		store_visibility_cmd(
			&slot,
			VisibilityCmd::Show {
				position: Some((100, 200)),
			},
		);
		store_visibility_cmd(&slot, VisibilityCmd::Show { position: None });
		assert_eq!(take_visibility_cmd(&slot), Some(VisibilityCmd::Show { position: None }));
		assert_eq!(take_visibility_cmd(&slot), None);
	}

	#[test]
	fn visibility_state_machine_transitions() {
		// Initial hidden before resume: Show queues without creating a window.
		assert_eq!(
			plan_visibility_cmd(VisibilityCmd::Show { position: Some((10, 20)) }, false, false, true),
			VisibilityAction::None
		);
		// After resume on Wayland without output: Show creates the window.
		assert_eq!(
			plan_visibility_cmd(VisibilityCmd::Show { position: Some((10, 20)) }, false, true, true),
			VisibilityAction::CreateWindow
		);
		// Hide destroys on Wayland and hides in place on Win32/X11.
		assert_eq!(
			plan_visibility_cmd(VisibilityCmd::Hide, true, true, true),
			VisibilityAction::DestroyWayland
		);
		assert_eq!(
			plan_visibility_cmd(VisibilityCmd::Hide, true, true, false),
			VisibilityAction::HideExisting
		);
		assert_eq!(plan_visibility_cmd(VisibilityCmd::Hide, false, true, true), VisibilityAction::None);
		// Existing output is shown in place with requested position.
		assert_eq!(
			plan_visibility_cmd(VisibilityCmd::Show { position: Some((40, 50)) }, true, true, false),
			VisibilityAction::ShowExisting { position: Some((40, 50)) }
		);
		// Hidden event filter allows lifecycle/resize events and blocks input/redraw.
		assert!(should_process_hidden_event(&WindowEvent::CloseRequested));
		assert!(should_process_hidden_event(&WindowEvent::Destroyed));
		assert!(should_process_hidden_event(&WindowEvent::Focused(false)));
		assert!(should_process_hidden_event(&WindowEvent::Resized(winit::dpi::PhysicalSize::new(
			320, 240
		))));
		assert!(!should_process_hidden_event(&WindowEvent::Focused(true)));
		assert!(!should_process_hidden_event(&WindowEvent::RedrawRequested));
		// Wake flag tracks logical visibility updates.
		let flag = Arc::new(AtomicBool::new(false));
		assert!(!flag.load(Ordering::Acquire));
		flag.store(true, Ordering::Release);
		assert!(flag.load(Ordering::Acquire));
		flag.store(false, Ordering::Release);
		assert!(!flag.load(Ordering::Acquire));
	}

	#[test]
	fn hide_on_blur_waits_for_focus_after_show() {
		assert!(!should_hide_on_blur(false, true, true));
		assert!(!should_hide_on_blur(true, false, true));
		// X11/Xwayland may emit a spurious Focused(false) immediately after map before Focused(true).
		assert!(!should_hide_on_blur(true, true, false));
		assert!(should_hide_on_blur(true, true, true));
	}

	#[test]
	fn visibility_hook_fires_only_on_transitions() {
		let log = Rc::new(RefCell::new(Vec::new()));
		let log_cb = log.clone();
		let mut hook: Option<VisibilityHook> = Some(Box::new(move |v| log_cb.borrow_mut().push(v)));
		notify_visibility_transition(&mut hook, false, false);
		notify_visibility_transition(&mut hook, true, true);
		assert!(log.borrow().is_empty());
		notify_visibility_transition(&mut hook, false, true);
		notify_visibility_transition(&mut hook, true, true);
		notify_visibility_transition(&mut hook, true, false);
		notify_visibility_transition(&mut hook, false, false);
		assert_eq!(*log.borrow(), vec![true, false]);
		assert!(hook.is_some());
	}

	#[test]
	fn clipboard_error_is_opaque_std_error() {
		fn assert_std_error<T: std::fmt::Debug + std::fmt::Display + std::error::Error>() {}
		assert_std_error::<ClipboardError>();
	}

	#[test]
	fn wake_hide_on_blur_flag_toggles_atomically() {
		let flag = Arc::new(AtomicBool::new(false));
		assert!(!flag.load(Ordering::Acquire));
		flag.store(true, Ordering::Release);
		assert!(should_hide_on_blur(flag.load(Ordering::Acquire), true, true));
		flag.store(false, Ordering::Release);
		assert!(!should_hide_on_blur(flag.load(Ordering::Acquire), true, true));
	}
}

#[test]
fn modal_keys_are_explicit_and_local() {
	use winit::keyboard::{Key, NamedKey::*};
	let opts = Options::new("Test", 300);
	let plain = ModifiersState::empty();
	assert!(opts.permits_modal(1, &Key::Named(Escape), plain));
	assert!(!opts.permits_modal(1, &Key::Named(Enter), plain));
	assert!(!opts.permits_modal(1, &Key::Character("z".into()), ModifiersState::CONTROL));
	let opts = opts.modal_shortcuts(|id, k, m| id == 2 && m.is_empty() && *k == Key::Named(ArrowDown));
	assert!(!opts.permits_modal(1, &Key::Named(ArrowDown), plain));
	assert!(opts.permits_modal(2, &Key::Named(ArrowDown), plain));
}
