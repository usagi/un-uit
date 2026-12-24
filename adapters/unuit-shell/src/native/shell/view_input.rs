use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewKey {
	Left,
	Right,
	Up,
	Down,
	Space,
	Backspace,
	Enter,
	Escape,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ViewInput {
	Hover(f32, f32),
	Leave,
	Press(f32, f32),
	Drag(f32, f32),
	Release(f32, f32),
	Cancel,
	Focus(bool),
	Key(ViewKey),
}
#[derive(Clone, Copy, PartialEq)]
struct Target<K> {
	id: K,
	bounds: Bounds,
	visible: Bounds,
	epoch: u64,
}
impl<K: Copy> Target<K> {
	fn of(l: &Layer<K>) -> Option<Self> {
		Some(Self {
			id: l.id,
			bounds: l.bounds,
			visible: l.visible(),
			epoch: l.input?,
		})
	}
}
pub(super) struct Route<S, K> {
	handler: fn(&mut S, K, Bounds, ViewInput) -> bool,
	pressed: Option<Target<K>>,
	hover: Option<Target<K>>,
	focus: Option<Target<K>>,
}
impl<S, K: Copy + Eq> Route<S, K> {
	pub(super) fn new(handler: fn(&mut S, K, Bounds, ViewInput) -> bool) -> Self {
		Self {
			handler,
			pressed: None,
			hover: None,
			focus: None,
		}
	}
	fn emit(&self, m: &mut S, t: Target<K>, e: ViewInput) -> bool {
		(self.handler)(m, t.id, t.bounds, e)
	}
	fn clear(&mut self, m: &mut S) -> bool {
		let mut dirty = false;
		if let Some(t) = self.pressed.take() {
			dirty |= self.emit(m, t, ViewInput::Cancel)
		}
		if let Some(t) = self.hover.take() {
			dirty |= self.emit(m, t, ViewInput::Leave)
		}
		dirty
	}
	pub(super) fn reset(&mut self, m: &mut S) -> bool {
		let mut dirty = self.clear(m);
		if let Some(t) = self.focus.take() {
			dirty |= self.emit(m, t, ViewInput::Focus(false))
		}
		dirty
	}
	pub(super) fn focused(&self) -> bool {
		self.focus.is_some()
	}
	pub(super) fn tab(&mut self, m: &mut S, l: &Layout<K>, reverse: bool, edge: bool) -> (bool, bool) {
		if self.pressed.is_some() {
			return (true, false);
		}
		if self.focus.is_none() && !edge {
			return (false, false);
		}
		let mut list = l
			.layers
			.iter()
			.filter_map(Target::of)
			.filter(|t| t.visible.w > 0. && t.visible.h > 0.);
		let next = if reverse {
			self.next_tab(list.rev())
		} else {
			self.next_tab(&mut list)
		};
		let mut dirty = self.reset(m);
		if let Some(t) = next {
			self.focus = Some(t);
			dirty |= self.emit(m, t, ViewInput::Focus(true))
		}
		(next.is_some(), dirty)
	}
	fn next_tab(&self, mut list: impl Iterator<Item = Target<K>>) -> Option<Target<K>> {
		if let Some(t) = self.focus {
			list.find(|v| *v == t)?;
		}
		list.next()
	}
	pub(super) fn dispatch(
		&mut self,
		m: &mut S,
		l: &Layout<K>,
		at: Option<(f32, f32)>,
		event: &WindowEvent,
		focused: bool,
		blocked: bool,
	) -> (bool, bool) {
		use WindowEvent::*;
		let mut dirty = false;
		let valid = |t| l.layers.iter().any(|v| Target::of(v) == Some(t));
		let down = self.pressed.is_some();
		if let Some(old) = self.focus.filter(|&t| !valid(t)) {
			// A completed drill-down changes pointer targets, but not the keyboard owner.
			if !down
				&& let Some(next) = l
					.layers
					.iter()
					.filter_map(Target::of)
					.find(|v| v.id == old.id && v.bounds == old.bounds && v.visible == old.visible)
			{
				dirty |= self.clear(m);
				self.focus = Some(next);
			} else {
				dirty |= self.reset(m)
			}
		} else if let Some(old) = self.hover.filter(|&t| !valid(t)) {
			self.hover = None;
			dirty |= self.emit(m, old, ViewInput::Leave)
		}
		if blocked || matches!(event, Focused(false) | Occluded(true) | Resized(_) | ScaleFactorChanged { .. }) {
			return (false, dirty | self.reset(m));
		}
		let hit = at.and_then(|(x, y)| l.top(x, y)).and_then(Target::of);
		match event {
			CursorLeft { .. } => dirty |= self.clear(m),
			CursorMoved { .. } => {
				if self.hover != hit {
					if let Some(t) = self.hover.take() {
						dirty |= self.emit(m, t, ViewInput::Leave)
					}
					self.hover = hit
				}
				if let Some((x, y)) = at {
					if let Some(t) = self.pressed {
						dirty |= self.emit(m, t, ViewInput::Drag(x - t.bounds.x, y - t.bounds.y));
						return (true, dirty);
					}
					if let Some(t) = hit {
						dirty |= self.emit(m, t, ViewInput::Hover(x - t.bounds.x, y - t.bounds.y))
					}
				}
			}
			MouseInput {
				button: MouseButton::Left,
				state,
				..
			} => {
				if state.is_pressed() {
					if self.focus.is_some() && self.focus != hit || down {
						dirty |= self.reset(m)
					}
					if let (true, Some(t), Some((x, y))) = (focused, hit, at) {
						if self.focus.is_none() {
							dirty |= self.emit(m, t, ViewInput::Focus(true))
						}
						if self.hover != hit
							&& let Some(old) = self.hover.take()
						{
							dirty |= self.emit(m, old, ViewInput::Leave)
						}
						self.pressed = hit;
						self.focus = hit;
						self.hover = hit;
						return (true, dirty | self.emit(m, t, ViewInput::Press(x - t.bounds.x, y - t.bounds.y)));
					}
				} else if let Some(t) = self.pressed.take() {
					let e = match at {
						Some((x, y)) if hit == Some(t) && focused => ViewInput::Release(x - t.bounds.x, y - t.bounds.y),
						_ => ViewInput::Cancel,
					};
					return (true, dirty | self.emit(m, t, e));
				} else if down {
					return (true, dirty);
				}
			}
			KeyboardInput {
				event: key,
				is_synthetic: false,
				..
			} if focused && self.focus.is_some() => {
				let t = self.focus.unwrap();
				let keycode = match key.logical_key {
					Key::Named(NamedKey::Tab | NamedKey::Shift) => return (false, dirty),
					Key::Named(NamedKey::Escape) => {
						if key.state.is_pressed() {
							if !down {
								dirty |= self.emit(m, t, ViewInput::Key(ViewKey::Escape))
							}
							dirty |= self.reset(m)
						}
						return (true, dirty);
					}
					Key::Named(NamedKey::ArrowLeft) => ViewKey::Left,
					Key::Named(NamedKey::ArrowRight) => ViewKey::Right,
					Key::Named(NamedKey::ArrowUp) => ViewKey::Up,
					Key::Named(NamedKey::ArrowDown) => ViewKey::Down,
					Key::Named(NamedKey::Space) => ViewKey::Space,
					Key::Named(NamedKey::Backspace) => ViewKey::Backspace,
					Key::Named(NamedKey::Enter) => ViewKey::Enter,
					_ => return (false, dirty | self.reset(m)),
				};
				if key.state.is_pressed()
					&& !down
					&& (!key.repeat || !matches!(keycode, ViewKey::Space | ViewKey::Enter | ViewKey::Backspace))
				{
					dirty |= self.emit(m, t, ViewInput::Key(keycode))
				}
				return (true, dirty);
			}
			_ => (),
		}
		(false, dirty)
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use winit::event::{DeviceId, ElementState};
	#[test]
	fn search_first_does_not_capture_the_canvas() {
		let mut page =
			Page::new(0, Form::new([unuit_ui::Input::new(1, "Search").build()]).unwrap()).view_input(|out: &mut Vec<_>, _, _, e| {
				out.push(e);
				true
			});
		assert!(page.form.focus_on(1));
		let layout = Layout::new(
			unuit::area(0., 0., 160., 60.),
			0,
			[Layer::new(2, unuit::area(160., 0., 120., 120.), 0).interactive(0)],
		);
		let at = Some((170., 30.));
		let mouse = |state| WindowEvent::MouseInput {
			device_id: DeviceId::dummy(),
			state,
			button: MouseButton::Left,
		};
		let moved = WindowEvent::CursorMoved {
			device_id: DeviceId::dummy(),
			position: winit::dpi::PhysicalPosition::new(170., 30.),
		};
		let mut events = Vec::new();
		let dispatch = |p: &mut Page<Vec<ViewInput>, i32>, out: &mut Vec<_>, pt, e: &WindowEvent| {
			let blocked = p.view_blocked();
			let route = p.input.as_mut().unwrap();
			let was = route.focused();
			let consumed = route.dispatch(out, &layout, pt, e, true, blocked).0;
			if was != route.focused() {
				p.panes.resume(&mut p.form, !route.focused())
			}
			consumed
		};
		for _ in 0..2 {
			events.clear();
			assert_eq!(page.form.active_focus(), Some(1));
			dispatch(&mut page, &mut events, at, &moved);
			assert!(dispatch(&mut page, &mut events, at, &mouse(ElementState::Pressed)));
			assert_eq!(page.form.active_focus(), None);
			assert!(dispatch(&mut page, &mut events, at, &mouse(ElementState::Released)));
			assert_eq!(
				events,
				[
					ViewInput::Hover(10., 30.),
					ViewInput::Focus(true),
					ViewInput::Press(10., 30.),
					ViewInput::Release(10., 30.)
				]
			);
			assert!(!dispatch(&mut page, &mut events, Some((10., 10.)), &mouse(ElementState::Pressed)));
			assert!(page.form.focus_on(1));
		}
		page.form.field_mut(1).unwrap().preedit("検索", None).unwrap();
		assert!(page.view_blocked());
		assert!(!dispatch(&mut page, &mut events, at, &mouse(ElementState::Pressed)));
		assert!(page.form.composing());
	}
	#[test]
	fn view_capture_tracks_input_identity_and_local_bounds() {
		let mut events = Vec::new();
		let mut r = Route::new(|out: &mut Vec<_>, id, _, e| {
			out.push((id, e));
			true
		});
		let layout = |rev, epoch| {
			Layout::new(
				Bounds::default(),
				0,
				[
					Layer::new(1, unuit::area(12., 20., 50., 60.), rev).interactive(epoch),
					Layer::new(2, unuit::area(72., 20., 50., 60.), 0).interactive(0),
				],
			)
		};
		let mouse = |state| WindowEvent::MouseInput {
			device_id: DeviceId::dummy(),
			state,
			button: MouseButton::Left,
		};
		let at = Some((15., 25.));
		let down = mouse(ElementState::Pressed);
		let up = mouse(ElementState::Released);
		assert!(r.dispatch(&mut events, &layout(1, 1), at, &down, true, false).0);
		r.dispatch(&mut events, &layout(2, 1), at, &up, true, false);
		assert_eq!(
			events,
			[
				(1, ViewInput::Focus(true)),
				(1, ViewInput::Press(3., 5.)),
				(1, ViewInput::Release(3., 5.))
			]
		);
		r.dispatch(&mut events, &layout(3, 2), None, &WindowEvent::Focused(true), true, false);
		assert!(r.focused());
		assert_eq!(events.last(), Some(&(1, ViewInput::Leave)));
		for event in [up, WindowEvent::Focused(false)] {
			events.clear();
			r.dispatch(&mut events, &layout(2, 1), at, &down, true, false);
			let epoch = if matches!(event, WindowEvent::Focused(_)) { 1 } else { 2 };
			r.dispatch(&mut events, &layout(2, epoch), at, &event, true, false);
			assert_eq!(events.iter().filter(|e| e.1 == ViewInput::Cancel).count(), 1);
			assert!(!events.iter().any(|e| matches!(e.1, ViewInput::Release(..))));
			assert!(!r.focused());
		}
		for (reverse, id) in [(false, 1), (false, 2), (true, 1)] {
			assert!(r.tab(&mut events, &layout(3, 3), reverse, true).0);
			assert_eq!(events.last(), Some(&(id, ViewInput::Focus(true))));
		}
		assert!(!r.tab(&mut events, &layout(3, 3), true, true).0);
	}
}
