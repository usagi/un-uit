use crate::{Raster, Screen, View};
use softbuffer::{Context, Surface};
use std::{
	error::Error,
	rc::Rc,
	sync::{
		Arc,
		atomic::{AtomicBool, Ordering},
	},
	time::{Duration, Instant},
};
use winit::{
	application::ApplicationHandler,
	dpi::LogicalSize,
	event::{ElementState, MouseButton, WindowEvent},
	event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
	keyboard::{Key, NamedKey},
	window::{Window, WindowId},
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
/// Edge-triggered notification, not a queue. Publish data before calling wake.
/// Use separate storage for lossless commands and replaceable measurements.
#[derive(Clone)]
pub struct Wake {
	proxy: EventLoopProxy<()>,
	pending: Arc<AtomicBool>,
}
impl Wake {
	/// False if dispatch failed because the event loop closed. Stop workers on drop.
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

pub struct Options<'a> {
	pub title: &'a str,
	pub size: (u32, u32),
	/// Diagnostic mode. Open without activation and close after the given idle interval.
	pub measure: Option<Duration>,
}
pub fn run(title: &str, size: (u32, u32), view: impl View) -> Result<()> {
	run_with(
		Options {
			title,
			size,
			measure: None,
		},
		view,
	)
}
pub fn run_with(options: Options<'_>, mut view: impl View) -> Result<()> {
	let start = Instant::now();
	let events = EventLoop::new()?;
	events.set_control_flow(ControlFlow::Wait);
	let pending = Arc::new(AtomicBool::new(false));
	view.connected(Wake {
		proxy: events.create_proxy(),
		pending: pending.clone(),
	});
	let mut app = App {
		pending,
		options,
		view,
		screen: Screen::default(),
		output: None,
		shift: false,
		hidden: false,
		occluded: false,
		layout_dirty: true,
		error: None,
		start,
		deadline: None,
		frames: 0,
	};
	events.run_app(&mut app)?;
	if let Some(e) = app.error {
		return Err(e);
	}
	if app.options.measure.is_some() {
		eprintln!("present_count={} elapsed_ms={}", app.frames, start.elapsed().as_millis())
	}
	Ok(())
}
struct Output {
	window: Rc<Window>,
	surface: Surface<Rc<Window>, Rc<Window>>,
	raster: Raster,
}
struct App<'a, V: View> {
	options: Options<'a>,
	view: V,
	screen: Screen<V::Id>,
	output: Option<Output>,
	shift: bool,
	hidden: bool,
	occluded: bool,
	layout_dirty: bool,
	pending: Arc<AtomicBool>,
	error: Option<Box<dyn Error>>,
	start: Instant,
	deadline: Option<Instant>,
	frames: usize,
}
impl<V: View> App<'_, V> {
	fn open(&mut self, events: &ActiveEventLoop) -> Result<()> {
		let (w, h) = self.options.size;
		let size = LogicalSize::new(w, h);
		let attr = Window::default_attributes()
			.with_title(self.options.title)
			.with_inner_size(size)
			.with_min_inner_size(size)
			.with_active(self.options.measure.is_none());
		let window = Rc::new(events.create_window(attr)?);
		let context = Context::new(window.clone())?;
		let surface = Surface::new(&context, window.clone())?;
		let raster = Raster::new(w, h, 1.).ok_or("invalid initial size")?;
		window.request_redraw();
		self.output = Some(Output { window, surface, raster });
		self.layout_dirty = true;
		self.hidden = false;
		self.occluded = false;
		self.view.visibility(true);
		self.update();
		Ok(())
	}
	fn update(&mut self) {
		if self.hidden || self.output.is_none() {
			return;
		}
		self.pending.swap(false, Ordering::AcqRel);
		if self.view.refresh(Instant::now()) {
			self.layout_dirty = true;
			if let Some(out) = &self.output {
				out.window.request_redraw();
			}
		}
	}
	fn visible(&mut self, visible: bool) {
		if self.hidden != visible {
			return;
		}
		self.hidden = !visible;
		self.screen.cancel();
		self.shift = false;
		self.layout_dirty = true;
		if self.options.measure.is_some() {
			eprintln!("visible={visible} frame={} ms={}", self.frames, self.start.elapsed().as_millis());
		}
		self.view.visibility(visible);
		if visible {
			self.update();
			if let Some(out) = &self.output {
				out.window.request_redraw();
			}
		}
	}
	fn draw(&mut self, events: &ActiveEventLoop) -> Result<()> {
		let Some(out) = self.output.as_mut() else { return Ok(()) };
		if self.hidden {
			return Ok(());
		}
		let size = out.window.inner_size();
		let (Ok(w), Ok(h)) = (size.width.try_into(), size.height.try_into()) else {
			return Ok(());
		};
		let z = out.window.scale_factor() as f32;
		let r = &mut out.raster;
		if !r.resize(size.width, size.height, z) {
			return Err("raster resize failed".into());
		}
		r.begin();
		self.screen
			.draw_on(&self.view, unuit::area(0., 0., size.width as f32 / z, size.height as f32 / z), r);
		out.surface.resize(w, h)?;
		let mut buf = out.surface.buffer_mut()?;
		for (pixel, rgba) in buf.iter_mut().zip(r.rgba().as_chunks::<4>().0) {
			*pixel = u32::from_be_bytes([0, rgba[0], rgba[1], rgba[2]]);
		}
		out.window.pre_present_notify();
		buf.present()?;
		self.view.presented(Instant::now());
		self.layout_dirty = false;
		self.frames += 1;
		if let Some(interval) = self.options.measure
			&& self.deadline.is_none()
		{
			eprintln!(
				"first_present_ms={} missing={} overflow={}",
				self.start.elapsed().as_millis(),
				r.missing,
				r.overflows
			);
			let deadline = Instant::now() + interval;
			self.deadline = Some(deadline);
			events.set_control_flow(ControlFlow::WaitUntil(deadline));
		}
		Ok(())
	}
	fn dispatch(&mut self, events: &ActiveEventLoop, event: WindowEvent) -> Result<()> {
		let Some(out) = self.output.as_mut() else { return Ok(()) };
		let mut action = None;
		if self.hidden
			&& !matches!(
				event,
				WindowEvent::Resized(_) | WindowEvent::Occluded(_) | WindowEvent::CloseRequested | WindowEvent::Destroyed
			) {
			return Ok(());
		}
		if self.layout_dirty
			&& matches!(
				event,
				WindowEvent::MouseInput { .. } | WindowEvent::KeyboardInput { .. } | WindowEvent::CursorMoved { .. }
			) {
			let size = out.window.inner_size();
			let z = out.window.scale_factor() as f32;
			if size.width == 0 || size.height == 0 {
				return Ok(());
			}
			if !out.raster.resize(size.width, size.height, z) {
				return Err("raster resize failed".into());
			}
			self.screen.layout_on(
				&self.view,
				unuit::area(0., 0., size.width as f32 / z, size.height as f32 / z),
				&mut out.raster,
			);
			self.layout_dirty = false;
		}
		match event {
			WindowEvent::CloseRequested => {
				events.exit();
				return Ok(());
			}
			WindowEvent::RedrawRequested => return self.draw(events),
			WindowEvent::Occluded(hidden) => {
				self.occluded = hidden;
				let size = out.window.inner_size();
				let visible = !hidden && size.width > 0 && size.height > 0 && out.window.is_minimized() != Some(true);
				self.visible(visible);
				return Ok(());
			}
			WindowEvent::Resized(size) => {
				let visible = !self.occluded && size.width > 0 && size.height > 0 && out.window.is_minimized() != Some(true);
				self.screen.cancel();
				self.layout_dirty = true;
				if visible == self.hidden {
					self.visible(visible);
					return Ok(());
				}
			}
			WindowEvent::ScaleFactorChanged { .. } => {
				self.screen.cancel();
				self.layout_dirty = true;
			}
			WindowEvent::Focused(false) => {
				self.screen.cancel();
				self.shift = false;
			}
			WindowEvent::ModifiersChanged(m) => {
				self.shift = m.state().shift_key();
				return Ok(());
			}
			WindowEvent::CursorMoved { position, .. } => {
				let p = position.to_logical::<f32>(out.window.scale_factor());
				if !self.screen.pointer(Some((p.x, p.y))) {
					return Ok(());
				}
			}
			WindowEvent::CursorLeft { .. } => self.screen.cancel(),
			WindowEvent::MouseInput {
				button: MouseButton::Left,
				state,
				..
			} => {
				if state == ElementState::Pressed {
					self.screen.press()
				} else {
					action = self.screen.release()
				}
			}
			WindowEvent::KeyboardInput {
				event,
				is_synthetic: false,
				..
			} if event.state.is_pressed() => match event.logical_key {
				Key::Named(NamedKey::Tab) => self.screen.tab(self.shift),
				Key::Named(NamedKey::Escape) if !event.repeat => {
					self.screen.cancel_press();
					self.layout_dirty |= self.view.escape();
				}
				Key::Named(NamedKey::Enter | NamedKey::Space) if !event.repeat => action = self.screen.focus(),
				_ => return Ok(()),
			},
			_ => return Ok(()),
		}
		if let Some(id) = action {
			self.view.activate(id);
			self.layout_dirty = true;
		}
		if !self.hidden {
			out.window.request_redraw()
		}
		Ok(())
	}
}
impl<V: View> ApplicationHandler for App<'_, V> {
	fn resumed(&mut self, e: &ActiveEventLoop) {
		if self.output.is_none()
			&& let Err(err) = self.open(e)
		{
			self.error = Some(err);
			e.exit()
		}
	}
	fn suspended(&mut self, _: &ActiveEventLoop) {
		self.visible(false);
		self.output = None;
		self.screen.cancel();
	}
	fn window_event(&mut self, e: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
		if self.output.as_ref().is_some_and(|o| o.window.id() == id)
			&& let Err(err) = self.dispatch(e, event)
		{
			self.error = Some(err);
			e.exit();
		}
	}
	fn user_event(&mut self, _: &ActiveEventLoop, _: ()) {
		if self.pending.load(Ordering::Acquire) {
			self.update();
		}
	}
	fn about_to_wait(&mut self, e: &ActiveEventLoop) {
		let now = Instant::now();
		if self.deadline.is_some_and(|t| now >= t) {
			e.exit();
			return;
		}
		let mut next = self.deadline;
		if !self.hidden && self.output.is_some() {
			if self.view.next_update().is_some_and(|t| t <= now) {
				self.update();
			}
			if let Some(t) = self.view.next_update() {
				next = Some(next.map_or(t, |d| d.min(t)));
			}
		}
		e.set_control_flow(next.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
	}
}
