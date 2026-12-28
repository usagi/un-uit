//! Window host for screens that draw themselves with [`unuit_ui::stage`].
use super::{
	Options, Output, PlacementHook, PlacementTracker, Result, VisibilityAction, VisibilityCmd, VisibilityHook, Wake, WindowCreatedError,
	is_wayland_display, notify_visibility_transition, plan_visibility_cmd, should_hide_on_blur, should_process_hidden_event,
	take_visibility_cmd, unwrap_window_created_error,
};
use softbuffer::Context;
use std::{
	collections::VecDeque,
	rc::Rc,
	sync::{Arc, Mutex, atomic::Ordering},
	time::Instant,
};
use unuit_ui::{
	SystemClipboard,
	software::{Canvas, Fonts},
	stage::{Ending, Frame, Signal, Stage},
};
use winit::{
	application::ApplicationHandler,
	dpi::{LogicalSize, PhysicalPosition},
	event::{KeyEvent, WindowEvent},
	event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
	keyboard::ModifiersState,
	window::{Window, WindowId},
};

/// An application window whose content is drawn by the application itself.
///
/// The window repaints only when something changed: after a [`Signal`], after input that
/// changes how a part looks, or when a method calls [`Cx::redraw`]. It never runs a timer
/// unless [`Cx::wake_at`] asks for one.
///
/// ```no_run
/// use unuit::area;
/// use unuit_shell::{self as native, Cx, Frame, Options, Screen, Signal};
/// use unuit_ui::{software::{Fonts, TextStyle}, standard::Surface};
///
/// #[derive(Clone, Copy, PartialEq, Eq)]
/// enum Act { Add }
/// struct Counter(u32);
/// impl Screen for Counter {
///     type Act = Act;
///     type Message = u32;
///     fn draw(&mut self, f: &mut Frame<'_, Act>) {
///         let button = area(20., 20., 160., 40.);
///         f.canvas.rect(button, 8., if f.hot(Act::Add) { 0x4080ff } else { 0x3060c0 }, 0.);
///         let text = format!("{} times", self.0);
///         let _ = f.canvas.styled_text(button, &text, &TextStyle::new(16.).centered(), 0xffffff);
///         f.press(Act::Add, button);
///     }
///     fn signal(&mut self, signal: Signal<Act>, _: &mut Cx<'_, Act>) {
///         if signal == Signal::Press(Act::Add) { self.0 += 1 }
///     }
///     fn message(&mut self, add: u32, cx: &mut Cx<'_, Act>) {
///         self.0 += add;
///         cx.redraw();
///     }
/// }
/// fn main() -> native::Result<()> {
///     let options = Options::new("Counter", 200);
///     let counter = native::run_screen(options, &mut Fonts::system()?, |post| {
///         std::thread::spawn(move || post.send(10)); // from any thread
///         Counter(0)
///     })?;
///     println!("{}", counter.0);
///     Ok(())
/// }
/// ```
pub trait Screen {
	/// The application's name for each part of the screen.
	type Act: Copy + Eq;
	/// Sent from other threads through [`Post`].
	type Message: Send + 'static;
	/// Draw everything and register what can be used. Runs only when needed.
	fn draw(&mut self, frame: &mut Frame<'_, Self::Act>);
	/// The user did something. The window repaints afterwards.
	fn signal(&mut self, signal: Signal<Self::Act>, cx: &mut Cx<'_, Self::Act>);
	fn message(&mut self, _message: Self::Message, _cx: &mut Cx<'_, Self::Act>) {}
	/// A pressed key that no part of the screen used, for shortcuts.
	fn key(&mut self, _key: &KeyEvent, _mods: ModifiersState, _cx: &mut Cx<'_, Self::Act>) {}
	/// See any window event first, such as dropped files or a theme change. Return true to
	/// keep it from the rest. Resizing, closing and painting cannot be kept.
	fn event(&mut self, _event: &WindowEvent, _cx: &mut Cx<'_, Self::Act>) -> bool {
		false
	}
	/// The window opened, or was hidden or shown since. The first call comes once the
	/// window exists, even if it starts hidden, and suits [`Window::theme`] and the like.
	/// Shown again, it may be another window.
	fn shown(&mut self, _shown: bool, _cx: &mut Cx<'_, Self::Act>) {}
	/// The time given to [`Cx::wake_at`] has come.
	fn tick(&mut self, _cx: &mut Cx<'_, Self::Act>) {}
	/// The user wants to close the window. Exits unless overridden. Edited text was
	/// reported before this.
	fn close(&mut self, cx: &mut Cx<'_, Self::Act>) {
		cx.exit()
	}
}
/// What a [`Screen`] can ask of its window.
pub struct Cx<'a, A> {
	/// Focus, scroll positions and editing.
	pub stage: &'a mut Stage<A>,
	window: Option<&'a Window>,
	due: &'a mut Option<Instant>,
	wake: &'a Wake,
	redraw: bool,
	exit: bool,
	hide: bool,
	close: bool,
}
impl<A> Cx<'_, A> {
	pub fn redraw(&mut self) {
		self.redraw = true
	}
	/// Close the window and return from [`run_screen`].
	pub fn exit(&mut self) {
		self.exit = true
	}
	/// Do as if the user closed the window: end editing, then call [`Screen::close`].
	pub fn close(&mut self) {
		self.close = true
	}
	/// Hide the window and keep running. [`Wake::show`] brings it back.
	pub fn hide(&mut self) {
		self.hide = true
	}
	/// Show the window in front, also from the notification area or minimized.
	pub fn show(&mut self) {
		self.wake.show();
	}
	/// Call [`Screen::tick`] once at `time`, also while the window is hidden. The earliest
	/// request counts. For an animation or a clock, prefer [`Frame::again_at`], which rests
	/// while nobody sees it.
	pub fn wake_at(&mut self, time: Instant) {
		*self.due = Some(self.due.map_or(time, |t| t.min(time)))
	}
	/// None before the window opens, and on Wayland while hidden.
	pub fn window(&self) -> Option<&Window> {
		self.window
	}
}
/// Sends messages to a [`Screen`] from any thread.
pub struct Post<M> {
	queue: Arc<Mutex<VecDeque<M>>>,
	wake: Wake,
}
impl<M> Clone for Post<M> {
	fn clone(&self) -> Self {
		Self {
			queue: self.queue.clone(),
			wake: self.wake.clone(),
		}
	}
}
impl<M> Post<M> {
	/// Messages arrive in order. Returns false once the window has closed for good.
	pub fn send(&self, message: M) -> bool {
		self.queue.lock().unwrap_or_else(|e| e.into_inner()).push_back(message);
		self.wake.wake()
	}
	/// Show, hide or bring the window to the front.
	pub fn wake(&self) -> &Wake {
		&self.wake
	}
}
/// Run a [`Screen`] in a window on the main thread and return it when the window closes.
///
/// `start` builds the screen and gets the [`Post`] for its worker threads. Of `options`,
/// the margin and the form style do not apply, and the width is the smallest one unless
/// the attributes say otherwise.
pub fn run_screen<S: Screen>(mut options: Options<S::Act>, fonts: &mut Fonts, start: impl FnOnce(Post<S::Message>) -> S) -> Result<S> {
	let events = EventLoop::new()?;
	let shown = options.attributes.visible;
	let post = Post {
		queue: Arc::default(),
		wake: Wake::new(events.create_proxy(), shown, options.hide_on_blur),
	};
	let screen = start(post.clone());
	let mut host = Host {
		screen,
		fonts,
		stage: Stage::new(),
		clip: SystemClipboard::default(),
		mods: ModifiersState::empty(),
		output: None,
		placement: PlacementTracker::default(),
		placement_exit: options.placement_exit.take(),
		visibility_changed: options.visibility_changed.take(),
		options,
		post,
		shown,
		focused: false,
		wayland: false,
		resumed: false,
		occluded: false,
		size: None,
		dropped: None,
		position: None,
		due: None,
		repaint: None,
		told: None,
		closing: false,
		frames: 0,
		error: None,
	};
	let result = events.run_app(&mut host);
	host.leave();
	result?;
	match host.error {
		Some(e) => Err(unwrap_window_created_error(e)),
		None => Ok(host.screen),
	}
}

struct Host<'a, S: Screen> {
	screen: S,
	fonts: &'a mut Fonts,
	stage: Stage<S::Act>,
	clip: SystemClipboard,
	mods: ModifiersState,
	output: Option<Output>,
	options: Options<S::Act>,
	placement: PlacementTracker,
	placement_exit: Option<PlacementHook>,
	visibility_changed: Option<VisibilityHook>,
	post: Post<S::Message>,
	shown: bool,
	/// Had the focus since it was shown.
	focused: bool,
	wayland: bool,
	resumed: bool,
	occluded: bool,
	size: Option<LogicalSize<f64>>,
	/// A window closed on purpose, whose end is no reason to exit.
	dropped: Option<WindowId>,
	position: Option<(i32, i32)>,
	due: Option<Instant>,
	/// When the picture asked to be drawn again.
	repaint: Option<Instant>,
	/// What the screen last heard of being shown.
	told: Option<bool>,
	closing: bool,
	frames: u64,
	error: Option<Box<dyn std::error::Error>>,
}
impl<S: Screen> Host<'_, S> {
	/// Let the screen react, then do what it asked for and deliver what follows from it.
	fn tell<R>(&mut self, events: &ActiveEventLoop, redraw: bool, act: impl FnOnce(&mut S, &mut Cx<'_, S::Act>) -> R) -> R {
		let mut cx = Cx {
			stage: &mut self.stage,
			window: self.output.as_ref().map(|o| &*o.window),
			due: &mut self.due,
			wake: &self.post.wake,
			redraw,
			exit: false,
			hide: false,
			close: false,
		};
		let result = act(&mut self.screen, &mut cx);
		while let Some(signal) = cx.stage.next_signal() {
			cx.redraw = true;
			self.screen.signal(signal, &mut cx);
		}
		let (redraw, exit, hide, close) = (cx.redraw, cx.exit, cx.hide, cx.close);
		if let Some(out) = &self.output {
			let extended = self.options.extension.sync(&out.window);
			self.stage.sync(&out.window);
			if redraw || extended {
				self.request();
			}
		}
		if exit {
			events.exit();
		} else if close && !self.closing {
			self.close(events);
		} else if hide {
			self.hide(events);
		}
		result
	}
	fn tell_shown(&mut self, events: &ActiveEventLoop) {
		let shown = self.shown;
		if self.told.replace(shown) != Some(shown) {
			self.tell(events, false, |s, cx| s.shown(shown, cx));
		}
	}
	fn request(&self) {
		if let Some(out) = &self.output
			&& self.shown
			&& !self.occluded
			&& out.window.is_minimized() != Some(true)
		{
			out.window.request_redraw();
		}
	}
	fn set_shown(&mut self, shown: bool) {
		let before = self.post.wake.visible.swap(shown, Ordering::AcqRel);
		self.shown = shown;
		notify_visibility_transition(&mut self.visibility_changed, before, shown);
	}
	fn note_placement(&mut self) {
		if let Some(out) = &self.output
			&& !out.window.is_maximized()
		{
			self.placement.record_window(&out.window, &self.options.extension);
		}
	}
	/// The window goes away for good or is suspended.
	fn leave(&mut self) {
		self.note_placement();
		self.placement.emit_once(&mut self.placement_exit);
	}
	fn open(&mut self, events: &ActiveEventLoop) -> Result<()> {
		let mut attr = self.options.attributes.clone().with_visible(self.shown);
		if attr.min_inner_size.is_none() {
			attr = attr.with_min_inner_size(LogicalSize::new(self.options.width, 1));
		}
		if let Some(size) = self.size {
			attr = attr.with_inner_size(size);
		} else {
			attr = self.options.restored(attr, events);
			self.options.extension.reset();
		}
		if let Some((x, y)) = self.position.take() {
			attr = attr.with_position(PhysicalPosition::new(x, y));
		}
		let window = Rc::new(events.create_window(attr)?);
		if let Some(hook) = &self.options.window_created {
			hook(&window).map_err(WindowCreatedError)?;
		}
		let surface = softbuffer::Surface::new(&Context::new(window.clone())?, window.clone())?;
		(self.dropped, self.occluded) = (None, false);
		self.focused = window.has_focus();
		self.stage.window_replaced();
		self.placement.reset_emission();
		self.output = Some(Output { window, surface });
		self.note_placement();
		self.request();
		Ok(())
	}
	fn hide(&mut self, events: &ActiveEventLoop) {
		if !self.shown {
			return;
		}
		self.note_placement();
		self.set_shown(false);
		(self.focused, self.position) = (false, None);
		if let Some(out) = &self.output {
			let size = out.window.inner_size();
			if size.width > 0 && size.height > 0 {
				self.size = Some(size.to_logical(out.window.scale_factor()));
			}
			match plan_visibility_cmd(VisibilityCmd::Hide, true, self.resumed, self.wayland) {
				// Wayland cannot hide a window, so close it and open another one later.
				VisibilityAction::DestroyWayland => {
					self.dropped = Some(out.window.id());
					self.output = None;
				}
				_ => out.window.set_visible(false),
			}
		}
		#[cfg(feature = "expressive")]
		self.fonts.shrink_scratch();
		self.tell_shown(events);
	}
	fn show(&mut self, events: &ActiveEventLoop, position: Option<(i32, i32)>) -> Result<()> {
		let cmd = VisibilityCmd::Show { position };
		match plan_visibility_cmd(cmd, self.output.is_some(), self.resumed, self.wayland) {
			VisibilityAction::ShowExisting { position } => {
				self.set_shown(true);
				let window = &self.output.as_ref().expect("checked above").window;
				if let Some((x, y)) = position {
					window.set_outer_position(PhysicalPosition::new(x, y));
				}
				window.set_minimized(false);
				window.set_visible(true);
				window.focus_window();
				self.focused = window.has_focus();
				self.request();
			}
			VisibilityAction::CreateWindow => {
				(self.position, self.shown) = (position, true);
				if let Err(e) = self.open(events) {
					self.shown = false;
					return Err(e);
				}
				self.set_shown(true);
			}
			// The window opens when the system resumes the application.
			_ => {
				(self.position, self.shown) = (position, true);
				return Ok(());
			}
		}
		self.tell_shown(events);
		Ok(())
	}
	fn paint(&mut self, events: &ActiveEventLoop) -> Result<()> {
		let Some(out) = &mut self.output else { return Ok(()) };
		let (size, scale) = (out.window.inner_size(), out.window.scale_factor() as f32);
		let (Ok(w), Ok(h)) = (size.width.try_into(), size.height.try_into()) else {
			return Ok(());
		};
		out.surface.resize(w, h)?;
		let mut pixels = out.surface.buffer_mut()?;
		// Content that got shorter moves its page. Show the settled picture only.
		for _ in 0..2 {
			pixels.fill(self.options.background);
			let mut canvas = Canvas::new(&mut pixels, size.width as usize, scale, self.fonts).map_err(|e| format!("Canvas: {e:?}"))?;
			if !self.stage.paint(&mut canvas, |f| self.screen.draw(f)) {
				break;
			}
		}
		self.repaint = self.stage.next_paint();
		out.window.pre_present_notify();
		pixels.present()?;
		self.frames += 1;
		if let Some(observer) = self.options.presented {
			observer(self.frames)
		}
		// Deliver what ended because it is no longer drawn.
		self.tell(events, false, |_, _| ());
		Ok(())
	}
	fn close(&mut self, events: &ActiveEventLoop) {
		self.tell(events, false, |_, cx| cx.stage.finish(Ending::Leave));
		if !events.exiting() {
			self.closing = true;
			self.tell(events, false, |s, cx| s.close(cx));
			self.closing = false;
		}
	}
	fn handle(&mut self, events: &ActiveEventLoop, event: &WindowEvent) -> Result<()> {
		use WindowEvent::*;
		let Some(out) = &self.output else { return Ok(()) };
		let scale = out.window.scale_factor();
		match event {
			RedrawRequested => {
				return if self.shown && !self.occluded { self.paint(events) } else { Ok(()) };
			}
			CloseRequested => {
				self.close(events);
				return Ok(());
			}
			Destroyed => {
				self.leave();
				events.exit();
				return Ok(());
			}
			Moved(_) | Resized(_) | ScaleFactorChanged { .. } => self.note_placement(),
			Occluded(hidden) => {
				self.occluded = *hidden;
				self.request();
			}
			ModifiersChanged(m) => self.mods = m.state(),
			Focused(true) if self.shown => self.focused = true,
			Focused(false) => self.mods = ModifiersState::empty(),
			_ => {}
		}
		if !self.shown && !should_process_hidden_event(event) {
			return Ok(());
		}
		let kept = self.tell(events, false, |s, cx| s.event(event, cx));
		if events.exiting() || kept && !matches!(event, Resized(_) | ScaleFactorChanged { .. } | Focused(_) | ModifiersChanged(_)) {
			return Ok(());
		}
		let reaction = match event {
			Ime(ime) => self.stage.ime(ime, self.output.as_ref().is_some_and(|o| o.window.has_focus())),
			_ => self.stage.event(event, scale, &mut self.clip),
		};
		self.tell(events, reaction.redraw, |_, _| ());
		if let KeyboardInput {
			event,
			is_synthetic: false,
			..
		} = event
			&& event.state.is_pressed()
			&& !reaction.used
			&& !events.exiting()
		{
			let mods = self.mods;
			self.tell(events, false, |s, cx| s.key(event, mods, cx));
		}
		let blurred = matches!(event, Focused(false));
		if blurred && should_hide_on_blur(self.post.wake.hide_on_blur(), self.shown, self.focused) {
			self.hide(events);
		}
		Ok(())
	}
	fn fail(&mut self, events: &ActiveEventLoop, result: Result<()>) {
		if let Err(e) = result {
			self.error = Some(e);
			events.exit();
		}
	}
}
impl<S: Screen> ApplicationHandler for Host<'_, S> {
	fn resumed(&mut self, events: &ActiveEventLoop) {
		self.resumed = true;
		self.wayland = is_wayland_display(events);
		if self.output.is_none() && (!self.wayland || self.shown) {
			let opened = self.open(events);
			if opened.is_ok() {
				self.set_shown(self.shown);
			}
			self.fail(events, opened);
		}
		if !events.exiting() {
			self.tell_shown(events);
		}
	}
	fn suspended(&mut self, _: &ActiveEventLoop) {
		self.resumed = false;
		self.leave();
		(self.output, self.told) = (None, None);
	}
	fn user_event(&mut self, events: &ActiveEventLoop, _: ()) {
		self.post.wake.pending.store(false, Ordering::Release);
		match take_visibility_cmd(&self.post.wake.visibility) {
			Some(VisibilityCmd::Show { position }) => {
				let shown = self.show(events, position);
				self.fail(events, shown);
			}
			Some(VisibilityCmd::Hide) => self.hide(events),
			None => {}
		}
		// Take what is there now. A screen that answers itself must not block the window.
		let messages = std::mem::take(&mut *self.post.queue.lock().unwrap_or_else(|e| e.into_inner()));
		for message in messages {
			if events.exiting() {
				break;
			}
			self.tell(events, false, |s, cx| s.message(message, cx));
		}
	}
	fn about_to_wait(&mut self, events: &ActiveEventLoop) {
		if events.exiting() {
			return;
		}
		let now = Instant::now();
		if self.repaint.is_some_and(|t| t <= now) {
			self.repaint = None;
			self.request();
		}
		if self.due.is_some_and(|t| t <= now) {
			self.due = None;
			self.tell(events, false, |s, cx| s.tick(cx));
			if events.exiting() {
				return;
			}
		}
		let rests = !self.shown || self.occluded;
		let due = self.due.into_iter().chain(self.repaint.filter(|_| !rests)).min();
		events.set_control_flow(due.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
	}
	fn window_event(&mut self, events: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
		if self.dropped == Some(id) && matches!(event, WindowEvent::Destroyed) {
			self.dropped = None;
			return;
		}
		if !events.exiting() && self.output.as_ref().is_some_and(|o| o.window.id() == id) {
			let result = self.handle(events, &event);
			self.fail(events, result);
		}
	}
}
