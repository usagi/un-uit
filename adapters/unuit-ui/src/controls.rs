//! Read winit events as [`unuit::controls`] inputs, and use the standard as shortcut defaults.
use crate::Chord;
pub use unuit::controls::*;
use winit::{
	event::MouseButton,
	keyboard::{Key as Logical, KeyCode, ModifiersState as Mods, NamedKey, PhysicalKey},
};

fn held(input: Input, mods: Mods) -> Option<Input> {
	let (main, other) = if cfg!(target_os = "macos") {
		(mods.super_key(), mods.control_key())
	} else {
		(mods.control_key(), mods.super_key())
	};
	(!other).then_some(input.held(main, mods.shift_key(), mods.alt_key()))
}
/// The key's place in the US layout, for layouts without Latin letters.
fn latin(code: KeyCode) -> Option<char> {
	use KeyCode::*;
	let codes = [
		KeyA, KeyB, KeyC, KeyD, KeyE, KeyF, KeyG, KeyH, KeyI, KeyJ, KeyK, KeyL, KeyM, KeyN, KeyO, KeyP, KeyQ, KeyR, KeyS, KeyT, KeyU, KeyV,
		KeyW, KeyX, KeyY, KeyZ,
	];
	codes.iter().position(|c| *c == code).map(|i| (b'a' + i as u8) as char)
}
const F: [(NamedKey, KeyCode); 12] = [
	(NamedKey::F1, KeyCode::F1),
	(NamedKey::F2, KeyCode::F2),
	(NamedKey::F3, KeyCode::F3),
	(NamedKey::F4, KeyCode::F4),
	(NamedKey::F5, KeyCode::F5),
	(NamedKey::F6, KeyCode::F6),
	(NamedKey::F7, KeyCode::F7),
	(NamedKey::F8, KeyCode::F8),
	(NamedKey::F9, KeyCode::F9),
	(NamedKey::F10, KeyCode::F10),
	(NamedKey::F11, KeyCode::F11),
	(NamedKey::F12, KeyCode::F12),
];
/// A key press. Letters go by what the layout prints, so Ctrl+Z is the key marked Z.
pub fn key(logical: &Logical, physical: PhysicalKey, mods: Mods) -> Option<Input> {
	let key = match logical {
		Logical::Character(s) => {
			let mut chars = s.chars();
			let c = chars.next().filter(|_| chars.next().is_none())?;
			if c.is_ascii_graphic() {
				Key::Char(c.to_ascii_lowercase())
			} else {
				let PhysicalKey::Code(code) = physical else { return None };
				Key::Char(latin(code)?)
			}
		}
		Logical::Named(NamedKey::Escape) => Key::Escape,
		Logical::Named(n) => Key::F(F.iter().position(|f| f.0 == *n)? as u8 + 1),
		_ => return None,
	};
	held(Input::key(key), mods)
}
/// A mouse button pressed over a 3D view, for [`Pointer::press`].
pub fn drag(button: MouseButton, mods: Mods) -> Option<Input> {
	held(Input::drag(self::button(button)?), mods)
}
pub fn button(button: MouseButton) -> Option<Button> {
	Some(match button {
		MouseButton::Left => Button::Left,
		MouseButton::Right => Button::Right,
		MouseButton::Middle => Button::Middle,
		_ => return None,
	})
}
/// The default for a shortcut the user may change. Gestures and Escape have none.
pub fn chord(input: Input) -> Option<Chord> {
	let On::Key(key) = input.on else { return None };
	let mut mods = Mods::empty();
	mods.set(if cfg!(target_os = "macos") { Mods::SUPER } else { Mods::CONTROL }, input.main);
	mods.set(Mods::SHIFT, input.shift);
	mods.set(Mods::ALT, input.alt);
	match key {
		Key::Char(c) => Some(Chord::logical(Logical::Character(c.encode_utf8(&mut [0; 4]).into()), mods)),
		Key::F(n) => Some(Chord::physical(F.get(usize::from(n).checked_sub(1)?)?.1, mods)),
		_ => None,
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	const MAIN: Mods = if cfg!(target_os = "macos") { Mods::SUPER } else { Mods::CONTROL };

	#[test]
	fn letters_follow_the_layout() {
		let read = |s: &str, code, mods| key(&Logical::Character(s.into()), PhysicalKey::Code(code), mods).and_then(|i| STANDARD.act(i));
		// The key marked Z on a German keyboard sits where Y is.
		assert_eq!(read("z", KeyCode::KeyY, MAIN), Some(Act::Edit(Edit::Undo)));
		assert_eq!(read("Z", KeyCode::KeyZ, MAIN | Mods::SHIFT), Some(Act::Edit(Edit::Redo)));
		// Russian has no F, so its place counts.
		assert_eq!(read("а", KeyCode::KeyF, MAIN), Some(Act::Find));
		assert_eq!(read("s", KeyCode::KeyS, MAIN | Mods::ALT), None);
		assert_eq!(read("s", KeyCode::KeyS, Mods::CONTROL | Mods::SUPER), None);
	}
	#[test]
	fn every_standard_key_makes_a_default() {
		for (input, act) in STANDARD.rows().filter(|r| matches!(r.0.on, On::Key(_))) {
			assert_eq!(chord(input).is_some(), act != Act::Close, "{input}");
			if let Some(c) = chord(input).filter(|_| !cfg!(target_os = "macos")) {
				assert_eq!(c.to_string(), input.to_string());
			}
		}
		assert_eq!(chord(Input::wheel()), None);
		assert_eq!(chord(Input::key(Key::F(0))), None);
		let f2 = PhysicalKey::Code(KeyCode::F2);
		assert_eq!(key(&Logical::Named(NamedKey::F2), f2, Mods::empty()), Some(Input::key(Key::F(2))));
	}
}
