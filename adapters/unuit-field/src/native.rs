//! Single-window, event-driven CPU host. Run on the main thread once.
//! Applications with an event loop should embed routing::Router instead.
use crate::{
	Error, Failure, Form, Mode, Outcome, PanelStyle, SystemClipboard,
	dialog::DialogHost,
	software::{Canvas, Fonts, Run},
	standard::Surface,
};
use softbuffer::Context;
use std::{
	rc::Rc,
	sync::{
		Arc,
		atomic::{AtomicBool, Ordering},
	},
};
use unuit::{Bounds, area};
use winit::{
	application::ApplicationHandler,
	dpi::LogicalSize,
	event::{KeyEvent, WindowEvent},
	event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
	keyboard::ModifiersState,
	window::{Window, WindowAttributes, WindowId},
};
#[cfg(feature = "shell")]
pub mod shell;
#[cfg(feature = "shell")]
type PaintSide<'a, K> = dyn Fn(&Form<K>, Bounds, &mut Canvas<'_>) -> Result<()> + 'a;
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub struct Options<K> {
	pub attributes: WindowAttributes,
	/// Minimum content width, in logical pixels. Height follows the declarations.
	pub width: u32,
	pub margin: u32,
	pub background: u32,
	/// Optional observation hook after present. Receives the cumulative frame count.
	pub presented: Option<fn(u64)>,
	pub style: PanelStyle<K>,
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
		}
	}
}
/// Publish changes in host-owned storage before notifying. Notifications coalesce.
#[derive(Clone)]
pub struct Wake {
	proxy: EventLoopProxy<()>,
	pending: Arc<AtomicBool>,
}
impl Wake {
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
}
pub enum Event<'a, K> {
	Ready(Wake),
	Refresh,
	Input(Outcome<K>),
	Shortcut(&'a KeyEvent, ModifiersState),
	Rejected(Failure<arboard::Error>),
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
}
pub type Host<K> = DialogHost<K, Arc<Run>>;
/// Launch with system fonts (features: native, system-fonts).
/// Use [run] for your own fonts or [crate::routing::Router] in an existing loop.
///
/// ```no_run
/// use unuit_field::{Action, Form, Input, Outcome, native::{self, Event, Options, Response}};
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
	options: Options<K>,
	form: &mut Form<K>,
	fonts: &mut Fonts,
	mut hook: impl FnMut(&mut Form<K>, &mut Host<K>, Event<'_, K>) -> Response<R>,
) -> Result<Finished<R>> {
	let mut router = Host::default();
	router.router.style = options.style;
	let events = EventLoop::new()?;
	events.set_control_flow(ControlFlow::Wait);
	let pending = Arc::new(AtomicBool::new(false));
	if let Response::Exit(value) = hook(
		form,
		&mut router,
		Event::Ready(Wake {
			proxy: events.create_proxy(),
			pending: pending.clone(),
		}),
	) {
		while router.close(form).is_some() {}
		return Ok(Finished {
			value: Some(value),
			frames: 0,
		});
	}

	let mut app = App {
		router: &mut router,
		options: &options,
		#[cfg(feature = "shell")]
		side: None,
		#[cfg(feature = "shell")]
		mount: None,
		form,
		fonts,
		hook,
		output: None,
		clip: &mut SystemClipboard::default(),
		pending,
		dirty: true,
		occluded: false,
		error: None,
		finished: Finished { value: None, frames: 0 },
	};
	let result = events.run_app(&mut app);
	while app.router.close(app.form).is_some() {}
	result?;
	if let Some(error) = app.error {
		return Err(error);
	}
	Ok(app.finished)
}

struct Output {
	window: Rc<Window>,
	surface: softbuffer::Surface<Rc<Window>, Rc<Window>>,
}
struct App<'a, K, R, F> {
	options: &'a Options<K>,
	#[cfg(feature = "shell")]
	mount: Option<shell::layers::Mount<'a, K>>,
	#[cfg(feature = "shell")]
	side: Option<(f32, f32, &'a PaintSide<'a, K>)>,
	form: &'a mut Form<K>,
	fonts: &'a mut Fonts,
	hook: F,
	router: &'a mut Host<K>,
	clip: &'a mut SystemClipboard,
	output: Option<Output>,
	pending: Arc<AtomicBool>,
	dirty: bool,
	occluded: bool,
	error: Option<Box<dyn std::error::Error>>,
	finished: Finished<R>,
}
struct Measure<'a>(&'a mut Fonts);
impl Surface for Measure<'_> {
	fn clipped<R>(&mut self, _: Bounds, draw: impl FnOnce(&mut Self) -> R) -> std::result::Result<R, Error> {
		Ok(draw(self))
	}
	type Text = Arc<Run>;
	fn prepare(&mut self, t: &str, size: f32, h: f32, mode: Mode) -> std::result::Result<Self::Text, Error> {
		self.0.prepare(t, size, h, mode)
	}
	fn rect(&mut self, _: Bounds, _: f32, _: u32, _: f32) {}
	fn text(&mut self, _: Bounds, _: &Self::Text, _: u32, _: f32) {}
}
impl<K: Copy + Eq, R, F: FnMut(&mut Form<K>, &mut Host<K>, Event<'_, K>) -> Response<R>> App<'_, K, R, F> {
	fn pane_height(&self) -> f32 {
		#[cfg(feature = "shell")]
		if let Some(m) = &self.mount {
			return m.height;
		}
		#[cfg(feature = "shell")]
		if let Some((_, h, _)) = self.side {
			return h;
		}
		0.
	}
	fn extra(&self) -> f32 {
		#[cfg(feature = "shell")]
		if let Some((width, _, _)) = self.side {
			return width + self.options.margin as f32;
		}
		0.
	}
	fn open(&mut self, events: &ActiveEventLoop) -> Result<()> {
		let width = self.options.width as f32;
		let h = self
			.router
			.measure_height(self.form, width, &mut Measure(self.fonts))
			.map_err(|e| format!("Form size: {e:?}"))?;
		let pad = 2. * self.options.margin as f32;
		let initial = LogicalSize::new(width + self.extra() + pad + 1., h.max(self.pane_height()).ceil() + pad + 1.);
		let min = LogicalSize::new(initial.width, self.pane_height().ceil() + pad + 1.);
		let mut attr = self.options.attributes.clone().with_min_inner_size(min);
		if attr.inner_size.is_none() {
			attr = attr.with_inner_size(initial)
		}
		let window = Rc::new(events.create_window(attr)?);
		let context = Context::new(window.clone())?;
		let surface = softbuffer::Surface::new(&context, window.clone())?;
		self.router.active_mut(self.form).set_active(window.has_focus());
		self.occluded = false;
		self.dirty = true;
		window.request_redraw();
		self.output = Some(Output { window, surface });
		Ok(())
	}
	fn update(&mut self, events: &ActiveEventLoop, message: Event<'_, K>, redraw: bool) {
		let refresh = matches!(message, Event::Refresh);
		let previous = self.router.revision();
		let result = (self.hook)(self.form, self.router, message);
		let redraw = redraw || previous != self.router.revision();
		if refresh && matches!(result, Response::Redraw) {
			self.router.router.invalidate();
		}
		match result {
			Response::Exit(value) => {
				self.finished.value = Some(value);
				events.exit();
			}
			_ => self.request(redraw || matches!(result, Response::Redraw)),
		}
	}
	fn request(&mut self, redraw: bool) {
		if let Some(out) = &self.output {
			self.router.sync_ime(self.form, &out.window);
			if redraw {
				#[cfg(feature = "shell")]
				if let Some(m) = &mut self.mount {
					m.state.cache.invalidate_form();
				}
				self.dirty = true;
				if !self.occluded && out.window.is_minimized() != Some(true) {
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
			events.exit();
			return Ok(());
		}
		if let Occluded(hidden) = event {
			self.occluded = hidden;
			self.router.router.invalidate();
			self.request(true);
			return Ok(());
		}
		let size = window.inner_size();
		let z = window.scale_factor();
		let margin = self.options.margin as f32;
		let b = area(0., 0., size.width as f32 / z as f32 - extra, size.height as f32 / z as f32).inset(margin, margin);
		#[cfg(feature = "shell")]
		let content = b;
		#[cfg(feature = "shell")]
		let b = self
			.mount
			.as_ref()
			.and_then(|m| m.state.layout.as_ref())
			.map_or(b, |layout| layout.form);
		let hidden = self.occluded || size.width == 0 || size.height == 0 || window.is_minimized() == Some(true);
		if hidden && !matches!(event, Focused(_) | Resized(_) | ScaleFactorChanged { .. }) {
			return Ok(());
		}
		// A refresh can add rows between input and presentation. Never use
		// the previous targets while the host negotiates the larger minimum.
		if self.dirty && !hidden && matches!(event, RedrawRequested | MouseInput { .. } | MouseWheel { .. } | CursorMoved { .. }) {
			#[cfg(feature = "shell")]
			let composed = self.mount.is_some();
			#[cfg(not(feature = "shell"))]
			let composed = false;
			let required = self
				.router
				.measure_height(
					self.form,
					if composed { b.w } else { b.w.max(self.options.width as f32) },
					&mut Measure(self.fonts),
				)
				.map_err(|e| format!("Form size: {e:?}"))?;
			if composed && b.h < required {
				return Err(format!("form needs {required} logical pixels in a {} high slot", b.h).into());
			}
			let required = if composed { pane_height } else { required.max(pane_height) };
			#[cfg(feature = "shell")]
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
			#[cfg(feature = "shell")]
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
			#[cfg(not(feature = "shell"))]
			let damage: Option<Vec<softbuffer::Rect>> = None;
			if damage.is_none() {
				buf.fill(self.options.background);
				let mut canvas = Canvas::new(&mut buf, size.width as usize, z as f32, self.fonts).map_err(|e| format!("Canvas: {e:?}"))?;
				self.router
					.paint_with(self.form, b, &mut canvas, |canvas| canvas.shade())
					.map_err(|e| format!("Form paint: {e:?}"))?;
				#[cfg(feature = "shell")]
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
				.paint(self.form, b, &mut Measure(self.fonts))
				.map_err(|e| format!("Form layout: {e:?}"))?;
			self.dirty = false;
		}
		let result = self
			.router
			.event_with(self.form, &event, z, window.has_focus(), self.clip, |_| true);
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
		if self.output.is_none()
			&& let Err(e) = self.open(events)
		{
			self.error = Some(e);
			events.exit();
		}
	}
	fn suspended(&mut self, _: &ActiveEventLoop) {
		self.router.active_mut(self.form).set_active(false);
		self.router.router.invalidate();
		if let Some(o) = &self.output {
			self.router.sync_ime(self.form, &o.window);
		}
		self.output = None;
	}
	fn user_event(&mut self, events: &ActiveEventLoop, _: ()) {
		self.pending.swap(false, Ordering::AcqRel);
		self.update(events, Event::Refresh, false)
	}
	#[cfg(feature = "data")]
	fn about_to_wait(&mut self, events: &ActiveEventLoop) {
		if self.router.scroll_drag(self.form) {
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
		if !events.exiting()
			&& self.output.as_ref().is_some_and(|o| o.window.id() == id)
			&& let Err(e) = self.dispatch(events, event)
		{
			self.error = Some(e);
			events.exit()
		}
	}
}
