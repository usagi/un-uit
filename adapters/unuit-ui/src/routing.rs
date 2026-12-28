//! One embedded form per focus scope. Keep the router between frames.
//! Dispatch to the active scope only. Forward only Outcome::Forward.
//! Repaint after external changes before accepting pointer input.
use crate::{
	Clipboard, Error, Failure, Form, FormIme, Hit, Outcome, PanelStyle, Placed,
	standard::{PaintError, Prepared, Surface},
};
use unuit::Bounds;
use winit::{
	event::{MouseButton, MouseScrollDelta, WindowEvent},
	keyboard::{KeyCode, ModifiersState, PhysicalKey},
	window::Window,
};

/// An opt-in, window-local exception for dedicated, one-way actions such as
/// muting transmission. Never bind toggles, resume or destructive actions.
/// Call [`Self::event`] before modal dispatch, including on release and blur.
/// The product must still validate the action at execution time.
pub struct PriorityKeys<K> {
	keys: Vec<(KeyCode, ModifiersState, K, Option<bool>)>,
	mods: ModifiersState,
}
impl<K: Copy> PriorityKeys<K> {
	/// Exact physical key and modifier matches. One binding per physical key.
	pub fn new(keys: impl IntoIterator<Item = (KeyCode, ModifiersState, K)>) -> Result<Self, KeyCode> {
		let mut this = Self {
			keys: Vec::new(),
			mods: ModifiersState::empty(),
		};
		for (key, mods, id) in keys {
			if this.keys.iter().any(|b| b.0 == key) {
				return Err(key);
			}
			this.keys.push((key, mods, id, None));
		}
		Ok(this)
	}
	/// Forward is the only result that should reach the ordinary input route.
	#[must_use]
	pub fn event(&mut self, event: &WindowEvent) -> Outcome<K> {
		match event {
			WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
			WindowEvent::Focused(false) => {
				self.mods = ModifiersState::empty();
				for binding in &mut self.keys {
					binding.3 = None;
				}
			}
			WindowEvent::KeyboardInput { event, is_synthetic, .. } => {
				if let PhysicalKey::Code(code) = event.physical_key {
					return self.edge(code, event.state.is_pressed(), event.repeat, *is_synthetic);
				}
			}
			_ => {}
		}
		Outcome::Forward
	}
	fn edge(&mut self, key: KeyCode, down: bool, repeat: bool, synthetic: bool) -> Outcome<K> {
		let Some((_, mods, id, held)) = self.keys.iter_mut().find(|b| b.0 == key) else {
			return Outcome::Forward;
		};
		// Ownership is fixed on press even if modifiers change before release.
		let owned = *mods == self.mods;
		let first = held.is_none();
		let consume = held.unwrap_or(owned);
		*held = down.then_some(consume);
		if !consume {
			return Outcome::Forward;
		}
		if !first || !down || repeat || synthetic {
			return Outcome::Consumed;
		}
		Outcome::Activate(*id)
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dispatch<K> {
	pub outcome: Outcome<K>,
	pub redraw: bool,
}
/// Logical candidate rectangle, in host coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Anchor {
	pub x: f32,
	pub y: f32,
	pub height: f32,
}

#[cfg(feature = "data")]
struct RowDrag<K> {
	id: K,
	row: K,
	rev: u64,
	origin: (f32, f32),
	moved: bool,
	next: Option<std::time::Instant>,
}
pub struct Router<K, T> {
	#[cfg(feature = "routing")]
	help_press: Option<K>,
	#[cfg(feature = "data")]
	rows: Option<RowDrag<K>>,
	pub(crate) placements: Vec<Placed<K, T>>,
	pub style: PanelStyle<K>,
	pub(crate) ime: FormIme<K>,
	pub(crate) cursor: Option<(f32, f32)>,
	mods: ModifiersState,
	#[cfg(feature = "routing")]
	full_mods: winit::event::Modifiers,
	#[cfg(feature = "routing")]
	recorded: Option<winit::keyboard::PhysicalKey>,
	drag: Option<K>,
	thumb: Option<(Option<K>, f32)>,
	wheel: f32,
	#[cfg(feature = "data")]
	data: Option<crate::DataPress<K>>,
}
impl<K, T> Default for Router<K, T> {
	fn default() -> Self {
		Self {
			#[cfg(feature = "data")]
			rows: None,
			placements: Vec::new(),
			#[cfg(feature = "routing")]
			help_press: None,
			style: PanelStyle::default(),
			ime: FormIme::default(),
			cursor: None,
			mods: ModifiersState::empty(),
			#[cfg(feature = "routing")]
			full_mods: Default::default(),
			#[cfg(feature = "routing")]
			recorded: None,
			drag: None,
			thumb: None,
			wheel: 0.,
			#[cfg(feature = "data")]
			data: None,
		}
	}
}
impl<K: Copy + Eq, T: Prepared> Router<K, T> {
	pub fn placements(&self) -> &[Placed<K, T>] {
		&self.placements
	}
	pub fn modifiers(&self) -> ModifiersState {
		self.mods
	}
	pub fn paint(&mut self, form: &mut Form<K>, area: Bounds, surface: &mut impl Surface<Text = T>) -> Result<f32, PaintError> {
		self.placements.clear();
		let result = form.paint_all(area, self.style, surface, |p| self.placements.push(p));
		#[cfg(feature = "data")]
		if let Some(d) = &self.rows
			&& d.moved
			&& form.grid_rev(d.id) == Some(d.rev)
			&& let Some((x, y)) = self.cursor
			&& let Some((_, _, line, _)) = form.drop_site(d.id, x, y)
		{
			surface.rect(line, 1., self.style.field.colors.focus, 0.);
		}
		#[cfg(all(feature = "data", feature = "forms"))]
		if result.is_ok()
			&& let Some(p @ crate::DataPress::Slide(..)) = self.data
			&& let Some((x, _)) = self.cursor
		{
			form.preview_scale(p, x, self.style, surface)?;
		}
		if result.is_err() {
			self.invalidate();
		}
		result
	}
	pub fn anchor(&self, form: &Form<K>) -> Option<Anchor> {
		let id = form.active_focus()?;
		self.placements.iter().find_map(|p| match p {
			Placed::Field(p)
				if p.id == id && p.focused && p.clip.is_none_or(|b| p.viewport.y >= b.y && p.viewport.bottom() <= b.bottom()) =>
			{
				Some(Anchor {
					x: p.anchor,
					y: p.viewport.y,
					height: p.viewport.h,
				})
			}
			_ => None,
		})
	}
	/// Call after focus changes and after laying out the frame.
	pub fn sync_ime(&mut self, form: &Form<K>, window: &Window) {
		self.ime.bind(form, window);
		if let Some(a) = self.anchor(form) {
			self.ime.anchor.place(window, a.x, a.y, a.height);
		}
	}
	#[cfg(feature = "forms")]
	pub(crate) fn cursor_at(&mut self, at: Option<(f32, f32)>) {
		self.cursor = at
	}
	pub fn cancel(&mut self) {
		self.style.cancel();
		#[cfg(feature = "routing")]
		{
			self.help_press = None;
		}
		self.drag = None;
		#[cfg(feature = "data")]
		{
			self.data = None;
			self.rows = None;
		}
		self.thumb = None;
		self.wheel = 0.;
	}
	/// Discard old targets on relocation, resize, or a host-side model replacement.
	pub fn invalidate(&mut self) {
		self.cancel();
		self.placements.clear();
		self.ime.anchor.reset();
	}
	fn hit(&self) -> Option<Hit<K>> {
		let (x, y) = self.cursor?;
		self.placements.iter().rev().find_map(|p| p.hit(x, y))
	}
	fn point(&self, form: &mut Form<K>, id: K, extend: bool) -> Result<bool, Error> {
		let Some((x, _)) = self.cursor else { return Ok(false) };
		for p in &self.placements {
			if let Placed::Field(p) = p
				&& p.id == id
			{
				p.point(form, x, extend)?;
				return Ok(true);
			}
		}
		Ok(false)
	}
	/// Embedded hosts can wake only while a drag is held at an edge.
	#[cfg(feature = "data")]
	pub fn scroll_deadline(&self) -> Option<std::time::Instant> {
		self.rows.as_ref()?.next
	}
	#[cfg(feature = "data")]
	pub fn scroll_drag(&mut self, form: &mut Form<K>, now: std::time::Instant) -> bool {
		let Some(d) = self.rows.as_mut() else { return false };
		if d.next.is_none_or(|t| t > now) {
			return false;
		}
		d.next = None;
		if form.grid_rev(d.id) != Some(d.rev) {
			return false;
		}
		if let Some((x, y)) = self.cursor
			&& let Some((_, _, _, edge)) = form.drop_site(d.id, x, y)
			&& edge != 0
			&& form.scroll_list(d.id, edge as isize)
		{
			d.next = Some(now + std::time::Duration::from_millis(80));
			return true;
		}
		false
	}
	/// Host supplies live native focus for IME (including during focus loss).
	/// Send both key edges. A failure consumes the input; use Form::report.
	pub fn event<C: Clipboard>(
		&mut self,
		form: &mut Form<K>,
		event: &WindowEvent,
		scale: f64,
		focused: bool,
		clip: &mut C,
	) -> Result<Dispatch<K>, Failure<C::Failure>> {
		use WindowEvent::*;
		let mut out = Dispatch {
			outcome: Outcome::Consumed,
			redraw: true,
		};
		// Holding Escape must never step through several layers.
		if let KeyboardInput { event, .. } = event
			&& event.repeat
			&& event.logical_key == winit::keyboard::Key::Named(winit::keyboard::NamedKey::Escape)
		{
			out.redraw = false;
			return Ok(out);
		}
		#[cfg(feature = "routing")]
		if let KeyboardInput { event, .. } = event
			&& self.recorded == Some(event.physical_key)
		{
			if !event.state.is_pressed() || !event.repeat {
				self.recorded = None
			}
			if event.repeat || !event.state.is_pressed() {
				return Ok(out);
			}
		}
		#[cfg(feature = "routing")]
		if let Some(id) = form.recording() {
			#[cfg(feature = "secret")]
			if form.secret_focus() {
				form.cancel_recording();
				return Ok(out);
			}
			match event {
				KeyboardInput { event, is_synthetic, .. } => {
					self.cancel();
					if !is_synthetic && event.state.is_pressed() {
						out.outcome = form.capture_key(&event.logical_key, event.physical_key, self.full_mods, event.repeat);
						if form.recording().is_none() {
							self.recorded = Some(event.physical_key)
						}
					}
					return Ok(out);
				}
				Focused(false) => {
					form.cancel_recording();
					out.outcome = Outcome::Changed(id);
				}
				Ime(_) => return Ok(out),
				MouseInput { state, .. } if state.is_pressed() => {
					form.cancel_recording();
					out.outcome = Outcome::Changed(id);
					self.cancel();
					return Ok(out);
				}
				_ => {}
			}
		}
		#[cfg(feature = "routing")]
		if form.is_active() && form.help_button().is_some() {
			use winit::keyboard::{Key as W, NamedKey as N};
			match event {
				KeyboardInput {
					event,
					is_synthetic: false,
					..
				} if !form.composing() && event.state.is_pressed() => {
					form.hover_help(None);
					if event.logical_key == W::Named(N::F1) && self.mods.is_empty() {
						if !event.repeat {
							if form.help_open() {
								form.close_help()
							} else if let Some(id) = form.help_target() {
								form.show_help(id);
							}
						}
						self.cancel();
						return Ok(out);
					}
					if event.logical_key == W::Named(N::Escape) && form.help_open() {
						form.close_help();
						return Ok(out);
					}
				}
				MouseInput {
					state,
					button: MouseButton::Left,
					..
				} => {
					let inside = self.cursor.is_some_and(|(x, y)| form.help_button().unwrap().contains(x, y));
					if inside && state.is_pressed() {
						self.cancel();
						self.help_press = form.help_target();
						return Ok(out);
					}
					if !state.is_pressed()
						&& let Some(id) = self.help_press.take()
					{
						if inside {
							if form.help_open() {
								form.close_help()
							} else {
								form.show_help(id);
							}
						}
						return Ok(out);
					}
				}
				Touch(t) if scale.is_finite() && scale > 0. => {
					let p = t.location.to_logical::<f32>(scale);
					if form.help_button().unwrap().contains(p.x, p.y) {
						if t.phase == winit::event::TouchPhase::Ended
							&& let Some(id) = form.help_target()
						{
							if form.help_open() {
								form.close_help()
							} else {
								form.show_help(id);
							}
						}
						return Ok(out);
					}
				}
				_ => {}
			}
		}
		#[cfg(feature = "data")]
		if let DroppedFile(path) = event {
			self.cancel();
			out.outcome = form.file_candidate(path);
			return Ok(out);
		}
		#[cfg(feature = "data")]
		if let Some(d) = &mut self.rows {
			if form.grid_rev(d.id) != Some(d.rev) || !form.enabled(d.id) {
				self.cancel();
			} else {
				match event {
					CursorMoved { position, .. } if scale.is_finite() && scale > 0. => {
						let p = position.to_logical::<f32>(scale);
						self.cursor = Some((p.x, p.y));
						d.moved |= (p.y - d.origin.1).abs().max((p.x - d.origin.0).abs()) >= 4.;
						if d.moved && form.drop_site(d.id, p.x, p.y).is_some_and(|(_, _, _, e)| e != 0) {
							d.next.get_or_insert_with(std::time::Instant::now);
						} else {
							d.next = None
						}
						self.scroll_drag(form, std::time::Instant::now());
						return Ok(out);
					}
					MouseInput {
						button: MouseButton::Left,
						state: winit::event::ElementState::Released,
						..
					} => {
						let d = self.rows.take().unwrap();
						if d.moved
							&& let Some((x, y)) = self.cursor
							&& let Some((target, after, _, _)) = form.drop_site(d.id, x, y)
							&& form.move_rows(d.id, d.row, target, after) == Ok(true)
						{
							out.outcome = Outcome::Changed(d.id)
						}
						return Ok(out);
					}
					KeyboardInput { event, .. } => {
						if event.logical_key == winit::keyboard::Key::Named(winit::keyboard::NamedKey::Escape) {
							self.cancel()
						}
						return Ok(out);
					}
					MouseInput { .. } | MouseWheel { .. } | Ime(_) => return Ok(out),
					CursorLeft { .. } => {
						self.cancel();
						self.cursor = None;
						return Ok(out);
					}
					_ => {}
				}
			}
		}
		#[cfg(feature = "forms")]
		if let Some(id) = form.sliding() {
			match event {
				CursorMoved { position, .. } if scale.is_finite() && scale > 0. => {
					let p = position.to_logical::<f32>(scale);
					self.cursor = Some((p.x, p.y));
					if let Some(b) = form.number(id).and_then(|n| n.track()) {
						let _ = form.preview_number(id, (p.x - b.x - 9.) / (b.w - 18.));
					}
					out.outcome = Outcome::Changed(id);
					return Ok(out);
				}
				MouseInput {
					button: MouseButton::Left,
					state: winit::event::ElementState::Released,
					..
				} => {
					if form.commit_number(id).is_ok() {
						out.outcome = Outcome::Submit(id)
					}
					return Ok(out);
				}
				Focused(false) | CursorLeft { .. } | Resized(_) | ScaleFactorChanged { .. } => {
					let _ = form.cancel_number(id);
					out.outcome = Outcome::Changed(id);
				}
				KeyboardInput {
					event,
					is_synthetic: false,
					..
				} if event.state.is_pressed() && event.logical_key == winit::keyboard::Key::Named(winit::keyboard::NamedKey::Escape) => {
					let _ = form.cancel_number(id);
					out.outcome = Outcome::Changed(id);
					return Ok(out);
				}
				KeyboardInput { .. } | MouseInput { .. } | MouseWheel { .. } | Ime(_) => return Ok(out),
				_ => {}
			}
		}
		match event {
			Focused(active) => {
				form.set_active(*active);
				self.cancel();
				self.mods = ModifiersState::empty();
				#[cfg(feature = "routing")]
				{
					self.full_mods = Default::default();
					self.recorded = None;
				}
			}
			Resized(_) | ScaleFactorChanged { .. } => {
				self.invalidate();
				self.cursor = None;
			}
			ModifiersChanged(m) => {
				self.mods = m.state();
				#[cfg(feature = "routing")]
				{
					self.full_mods = *m;
				}
				out.redraw = false;
			}
			CursorLeft { .. } => {
				out.redraw = out.outcome != Outcome::Consumed || self.style.hot.is_some() || self.style.pressed.is_some();
				#[cfg(feature = "data")]
				{
					out.redraw |= self.data.is_some();
				}
				#[cfg(feature = "routing")]
				{
					out.redraw |= form.hover_help(None);
				}
				self.cancel();
				self.cursor = None;
			}

			CursorMoved { position, .. } => {
				if !scale.is_finite() || scale <= 0. {
					return Err(Failure::Input(Error::InvalidMetric));
				}
				let pos = position.to_logical::<f32>(scale);
				// An inactive window may receive its last move before the
				// activating click. Keep the position, never activate on move.
				self.cursor = Some((pos.x, pos.y));
				if !form.is_active() {
					return Ok(Dispatch {
						outcome: Outcome::Forward,
						redraw: false,
					});
				}
				#[cfg(feature = "data")]
				if let Some(crate::DataPress::Resize(id, j)) = self.data {
					out.redraw = form.resize_data(id, j, pos.x);
					return Ok(out);
				}
				#[cfg(all(feature = "data", feature = "forms"))]
				if matches!(self.data, Some(crate::DataPress::Slide(..))) {
					return Ok(out);
				}
				if let Some((id, grab)) = self.thumb {
					out.redraw = form.drag_thumb(id, pos.y, grab);
					if out.redraw {
						self.placements.clear();
					}
					return Ok(out);
				}
				let hit = self.hit();
				out.redraw = self.style.hot != hit;
				#[cfg(feature = "routing")]
				if form.help_button().is_some() {
					let target = self.placements.iter().rev().find_map(|p| match p {
						Placed::Field(p) if p.bounds.frame.contains(pos.x, pos.y) && p.clip.is_none_or(|b| b.contains(pos.x, pos.y)) => {
							Some(p.id)
						}
						Placed::Widget { bounds, target, .. } if bounds.contains(pos.x, pos.y) => Some(target.id),
						_ => None,
					});
					if target.is_some() {
						out.redraw |= form.hover_help(target);
					}
				}
				if out.redraw {
					self.wheel = 0.;
				}
				self.style.hot = hit;
				if let Some(id) = self.drag {
					self.point(form, id, true).map_err(Failure::Input)?;
					out.redraw = true;
				} else if hit.is_none() && self.style.pressed.is_none() {
					out.outcome = Outcome::Forward;
				}
			}
			_ if !form.is_active() => out.redraw = false,
			MouseInput {
				button: MouseButton::Left,
				state,
				..
			} => {
				#[cfg(feature = "data")]
				if !state.is_pressed()
					&& let Some(press) = self.data.take()
				{
					#[cfg(feature = "forms")]
					if matches!(press, crate::DataPress::Slide(..))
						&& let Some((x, _)) = self.cursor
					{
						out.outcome = form.apply_scale(press, x);
						return Ok(out);
					}
					if self.cursor.and_then(|(x, y)| form.data_hit(x, y)) == Some(press) {
						out.outcome = form.data_command(press, self.mods.shift_key(), self.mods.control_key())
					}
					return Ok(out);
				}
				let hit = self.hit();
				if state.is_pressed() {
					self.cancel();
					#[cfg(feature = "data")]
					if let Some((x, y)) = self.cursor
						&& let Some(p) = form.data_hit(x, y)
					{
						if !form.composing() {
							if let crate::DataPress::Grip(id, row, rev) = p {
								if form.editing(id).is_none() && form.focus_on(id) {
									self.rows = Some(RowDrag {
										id,
										row,
										rev,
										origin: (x, y),
										moved: false,
										next: None,
									})
								}
							} else {
								self.data = Some(p)
							}
						}
						return Ok(out);
					}
					#[cfg(feature = "forms")]
					if let Some((x, y)) = self.cursor
						&& let Some(id) = form.slider_at(x, y)
					{
						if !form.composing()
							&& form.focus_on(id)
							&& let Some(b) = form.number(id).and_then(|n| n.track())
							&& form.preview_number(id, (x - b.x - 9.) / (b.w - 18.)).is_ok()
						{
							out.outcome = Outcome::Changed(id)
						}
						return Ok(out);
					}
					if let Some((x, y)) = self.cursor
						&& let Some((id, track, Some(thumb))) = form.scroll_at(x, y)
						&& track.contains(x, y)
					{
						if thumb.contains(x, y) {
							self.thumb = Some((id, (y - thumb.y) / thumb.h));
						} else {
							let dy = if y < thumb.y { -track.h } else { track.h };
							out.redraw = match id {
								Some(k) => form.scroll_pixels(k, dy),
								None => form.scroll_panel(dy),
							};
							if out.redraw {
								self.placements.clear();
							}
						}
						return Ok(out);
					}
					if let Some(h) = hit {
						if form.field(h.id).is_some_and(|f| f.composing()) {
							return Ok(out);
						}
						if self
							.point(form, h.id, self.mods.shift_key() && form.focus() == Some(h.id))
							.map_err(Failure::Input)?
						{
							self.drag = Some(h.id);
							out.outcome = Outcome::Focus(Some(h.id));
						} else {
							self.style.press(hit);
						}
					} else {
						out.outcome = Outcome::Forward;
						out.redraw = false;
					}
				} else if self.thumb.take().is_some() {
					out.redraw = false;
				} else if self.drag.take().is_none() {
					if self.style.pressed.is_some() {
						out.outcome = self.style.release(form, hit)
					} else if hit.is_none() {
						out.outcome = Outcome::Forward;
						out.redraw = false;
					}
				}
			}
			MouseWheel { delta, .. } => {
				if !scale.is_finite() || scale <= 0. {
					return Err(Failure::Input(Error::InvalidMetric));
				}
				let dy = match delta {
					MouseScrollDelta::LineDelta(_, y) => -*y * self.style.field.rows.input_height,
					MouseScrollDelta::PixelDelta(p) => -(p.y / scale) as f32,
				};
				out.redraw = false;
				out.outcome = Outcome::Forward;
				if let Some((x, y)) = self.cursor {
					if let Some((id, _, _)) = form.scroll_at(x, y) {
						out.redraw = match id {
							Some(k) => form.scroll_pixels(k, dy),
							None => form.scroll_panel(dy),
						};
					} else if let Some(h) = self.hit()
						&& let Some(crate::Description::Group {
							kind: crate::ChoiceKind::List,
							options,
							visible,
						}) = form.describe(h.id)
						&& visible.len() < options.len()
					{
						self.wheel += dy / self.style.field.rows.input_height;
						let n = self.wheel as isize;
						self.wheel -= n as f32;
						if n == 0 {
							out.outcome = Outcome::Consumed;
							return Ok(out);
						}
						out.redraw = form.scroll_list(h.id, n);
					}
					if !out.redraw && form.panel_contains(x, y) {
						out.redraw = form.scroll_panel(dy)
					}
					if out.redraw {
						out.outcome = Outcome::Consumed;
						self.invalidate();
					}
				}
			}
			KeyboardInput { is_synthetic: true, .. } => out.redraw = false,
			KeyboardInput {
				event,
				is_synthetic: false,
				..
			} => {
				let pressed = event.state.is_pressed();
				let captured = self.style.pressed.is_some() || self.style.hot.is_some();
				#[cfg(all(feature = "data", feature = "forms"))]
				if matches!(self.data, Some(crate::DataPress::Slide(..))) {
					if event.logical_key == winit::keyboard::Key::Named(winit::keyboard::NamedKey::Escape) {
						self.cancel()
					}
					return Ok(out);
				}
				if pressed {
					self.cancel();
				}
				out.outcome = form.keyboard(event, self.mods, clip)?;
				#[cfg(feature = "routing")]
				if out.outcome == Outcome::Forward && !form.composing() {
					out.outcome = form.shortcut_key(event, self.full_mods)
				}
				out.redraw = pressed && (captured || out.outcome != Outcome::Forward);
			}
			Ime(event) => {
				if let Some(t) = form.target() {
					out.outcome = form.ime(t, event, focused).map_err(Failure::Input)?;
				} else {
					out.redraw = false
				}
			}
			_ => {
				out.redraw = false;
				out.outcome = Outcome::Forward;
			}
		}
		Ok(out)
	}
}

#[test]
fn priority_key_owns_both_edges_without_repeat() {
	let key = KeyCode::F9;
	let mut p = PriorityKeys::new([(key, ModifiersState::CONTROL, 1)]).unwrap();
	assert_eq!(p.edge(key, true, false, false), Outcome::Forward);
	p.mods = ModifiersState::CONTROL;
	assert_eq!(p.edge(key, false, false, false), Outcome::Forward);
	assert_eq!(p.edge(key, true, false, false), Outcome::Activate(1));
	p.mods = ModifiersState::empty();
	assert_eq!(p.edge(key, true, true, false), Outcome::Consumed);
	assert_eq!(p.edge(key, false, false, false), Outcome::Consumed);
	assert_eq!(p.edge(key, true, false, false), Outcome::Forward);
	assert_eq!(p.event(&WindowEvent::Focused(false)), Outcome::Forward);
	p.mods = ModifiersState::CONTROL;
	assert_eq!(p.edge(key, true, false, true), Outcome::Consumed);
	assert_eq!(p.edge(key, false, false, false), Outcome::Consumed);
}
