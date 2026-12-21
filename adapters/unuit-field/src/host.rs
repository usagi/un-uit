use crate::{Clipboard, Error, Failure, Field, Key, Motion, Reply, Selection, Transfer};
use winit::{
	dpi::{PhysicalPosition, PhysicalSize},
	event::{Ime, KeyEvent},
	keyboard::{Key as K, ModifiersState, NamedKey as N},
	window::Window,
};

impl Field {
	/// Supply events only for the active field. Clear local composition if
	/// the platform sends invalid input. A rejected commit never replaces text.
	pub fn ime(&mut self, event: &Ime) -> Result<Reply, Error> {
		let result = match event {
			Ime::Enabled => Ok(Reply::Consumed),
			Ime::Disabled => {
				// Windows may end composition immediately after Commit.
				// Preserve the confirmation guard until the Enter release.
				if self.composing() {
					self.blur();
				}
				Ok(Reply::Consumed)
			}
			Ime::Preedit(s, range) => self
				.preedit(s, range.map(|(anchor, caret)| Selection { anchor, caret }))
				.map(|_| Reply::Consumed),
			Ime::Commit(s) => self.commit(s),
		};
		if result.is_err() {
			self.blur()
		}
		result
	}
	/// Host owns focus and modifiers. Dispatch both press and release.
	/// Do not route consumed keys or failed operations to application actions.
	pub fn keyboard<C: Clipboard>(
		&mut self,
		event: &KeyEvent,
		mods: ModifiersState,
		clipboard: &mut C,
	) -> Result<Reply, Failure<C::Failure>> {
		let k = &event.logical_key;
		if !event.state.is_pressed() {
			if *k == K::Named(N::Enter) {
				self.enter_released()
			}
			return Ok(Reply::Consumed);
		}
		if self.composing() {
			return Ok(Reply::Consumed);
		}
		// An enclosing default button must never receive a confirming Enter,
		// including repeats or a modifier held through IME conversion.
		if *k == K::Named(N::Enter) {
			return Ok(if event.repeat {
				Reply::Consumed
			} else {
				self.key(Key::Enter, mods.shift_key())
			});
		}
		if *k == K::Named(N::Space) && (mods.control_key() || mods.alt_key() || mods.super_key()) {
			return Ok(Reply::Consumed);
		}
		if mods.shift_key() && !mods.control_key() && !mods.alt_key() && !mods.super_key() && *k == K::Named(N::Insert) {
			return self.transfer(Transfer::Paste, clipboard);
		}
		if mods.super_key() {
			return Ok(Reply::Forward);
		}
		if mods.control_key() && !mods.alt_key() {
			let K::Character(letter) = k else { return Ok(Reply::Forward) };
			return match letter.as_str() {
				"a" | "A" => Ok(self.key(Key::SelectAll, false)),
				"c" | "C" => self.transfer(Transfer::Copy, clipboard),
				"x" | "X" => self.transfer(Transfer::Cut, clipboard),
				"v" | "V" => self.transfer(Transfer::Paste, clipboard),
				"z" | "Z" if !mods.shift_key() => Ok(self.undo()),
				"y" | "Y" | "z" | "Z" => Ok(self.redo()),
				_ => Ok(Reply::Forward),
			};
		}
		if mods.alt_key() && !mods.control_key() {
			return Ok(Reply::Forward);
		}
		let op = match k {
			K::Named(N::ArrowLeft) => Key::Move(Motion::Left),
			K::Named(N::ArrowRight) => Key::Move(Motion::Right),
			K::Named(N::Home) => Key::Move(Motion::Home),
			K::Named(N::End) => Key::Move(Motion::End),
			K::Named(N::Backspace) => Key::Backspace,
			K::Named(N::Delete) => Key::Delete,
			K::Named(N::Space) => Key::Space,
			K::Character(_) => {
				return match &event.text {
					Some(s) => self.insert(s).map_err(Failure::Input),
					None => Ok(Reply::Consumed),
				};
			}
			_ => return Ok(Reply::Forward),
		};
		Ok(self.key(op, mods.shift_key()))
	}
}
/// Per-window IME candidate anchor. Reset when focus moves or the input
/// context is recreated. Input units are logical; output units physical.
#[derive(Default)]
pub struct ImeAnchor(Option<(i32, i32, u32)>);
impl ImeAnchor {
	pub fn reset(&mut self) {
		self.0 = None
	}
	pub fn update(
		&mut self,
		x: f32,
		y: f32,
		height: f32,
		scale: f64,
		mut notify: impl FnMut(PhysicalPosition<i32>, PhysicalSize<u32>),
	) -> bool {
		if !x.is_finite() || !y.is_finite() || !(height > 0. && height.is_finite() && scale > 0. && scale.is_finite()) {
			return false;
		}
		let rect = (
			(f64::from(x) * scale).round() as i32,
			(f64::from(y) * scale).round() as i32,
			(f64::from(height) * scale).ceil().max(1.) as u32,
		);
		if self.0 == Some(rect) {
			return false;
		}
		notify(PhysicalPosition::new(rect.0, rect.1), PhysicalSize::new(1, rect.2));
		self.0 = Some(rect);
		true
	}
	pub fn place(&mut self, w: &Window, x: f32, y: f32, height: f32) -> bool {
		self.update(x, y, height, w.scale_factor(), |pos, size| w.set_ime_cursor_area(pos, size))
	}
}

/// One bridge per window and form. Synchronize after focus changes and
/// before placing the candidate area. The host controls native focus.
pub struct FormIme<K> {
	target: Option<crate::Target<K>>,
	pub anchor: ImeAnchor,
}
impl<K> Default for FormIme<K> {
	fn default() -> Self {
		Self {
			target: None,
			anchor: ImeAnchor::default(),
		}
	}
}
impl<K: Copy + Eq> FormIme<K> {
	/// A text-to-text switch ends the previous composition before enabling
	/// the new target. Repeated calls for the same target do nothing.
	pub fn sync(&mut self, form: &crate::Form<K>, mut allow: impl FnMut(bool)) {
		let next = form.target();
		#[cfg(feature = "secret")]
		let next = next.filter(|_| !form.secret_focus());
		if next == self.target {
			return;
		}
		self.anchor.reset();
		if self.target.take().is_some() {
			allow(false);
		}
		self.target = next;
		if next.is_some() {
			allow(true);
		}
	}
	pub fn bind(&mut self, form: &crate::Form<K>, window: &Window) {
		self.sync(form, |enabled| window.set_ime_allowed(enabled))
	}
}
