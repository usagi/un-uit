//! Generic controls painted entirely with the caller’s surface.
use super::{ButtonState, Paint, TextRole};
use crate::{Bounds, theme::Surface};
/// Draw inside the same surface, with space on both sides of the ring.
/// Reserve five logical units outside the control's hit box.
pub fn focus(b: Bounds, radius: f32, s: Surface, mut emit: impl FnMut(Paint<'_>)) {
	let grow = |d: f32| b.local(-d, -d, b.w + 2. * d, b.h + 2. * d);
	emit(Paint::Stroke(grow(5.), radius + 5., 5., s.surface));
	emit(Paint::Stroke(grow(4.), radius + 4., 2., s.focus));
}

pub fn button(b: Bounds, radius: f32, text: &str, primary: bool, state: ButtonState, s: Surface, mut emit: impl FnMut(Paint<'_>)) {
	let (fill, ink) = match (state, primary) {
		(ButtonState::Disabled, _) => (s.surface, s.secondary),
		(_, true) => (s.primary, s.on_primary),
		(_, false) => (s.surface, s.text),
	};
	emit(Paint::Fill(b, radius, fill));
	let hot = matches!(state, ButtonState::Hover | ButtonState::Pressed);
	if !primary || state == ButtonState::Disabled {
		emit(Paint::Stroke(b, radius, 1., if hot { s.text } else { s.boundary }));
	}
	if hot && primary || state == ButtonState::Pressed {
		let d = if state == ButtonState::Pressed { 4. } else { 2. };
		if b.w > 2. * d && b.h > 2. * d {
			emit(Paint::Stroke(
				b.local(d, d, b.w - 2. * d, b.h - 2. * d),
				(radius - d).max(0.),
				1.,
				ink,
			));
		}
	}
	emit(Paint::Text(b, TextRole::Button, text, ink));
}
