//! The standard keys and mouse gestures, resolved while compiling.
//!
//! An app asks what an input means and never names a key itself. Follow the standard unless
//! the app has a reason not to, and write that reason down:
//!
//! ```
//! use unuit::controls::*;
//! const CONTROLS: Controls = STANDARD
//!     .pick(&[Act::Find, Act::Save, Act::View(View::Orbit), Act::View(View::Pan)])
//!     .change(Input::drag(Button::Right), Act::View(View::Pan), "the right button already pans here");
//! assert_eq!(CONTROLS.act(Input::main('f')), Some(Act::Find));
//! assert_eq!(CONTROLS.departures().count(), 1);
//! ```
//!
//! Always store the table in a `const`. Giving one input two meanings then fails to compile:
//!
//! ```compile_fail,E0080
//! use unuit::controls::*;
//! const CONTROLS: Controls = STANDARD.add(Input::main('s'), Act::Find);
//! ```
//!
//! So does an exception to something the standard no longer has:
//!
//! ```compile_fail,E0080
//! use unuit::controls::*;
//! const CONTROLS: Controls = STANDARD.without(Input::main('g'), "not in the table");
//! ```
//!
//! The table holds defaults. A key the user has changed belongs to the app's own settings and
//! wins over it. Shortcuts for the app's own features stay outside the table. System-wide hotkeys do too: they collide with other programs.
use core::{fmt, time::Duration};

/// What the user means. Later versions may add more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Act {
	/// Search what is on screen now.
	Find,
	/// Search the features of the whole app. With only a list to search, treat it as `Find`.
	Commands,
	Save,
	Refresh,
	/// Close the front dialog, menu or panel.
	Close,
	Edit(Edit),
	View(View),
}
/// Text and history. A field being edited takes these before the app does.
/// Match on it without a wildcard, so that no field forgets one, such as redo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edit {
	SelectAll,
	Copy,
	Cut,
	Paste,
	Undo,
	Redo,
}
/// A camera that looks at something in 3D.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
	Orbit,
	Pan,
	Zoom,
	ResetOrbit,
	ResetPan,
	ResetAll,
}
/// Radians to turn for one logical pixel of drag. Divide physical pixels by the scale first.
pub const ORBIT_PER_PIXEL: f32 = 0.009;
/// One wheel notch multiplies the distance by `exp(-ZOOM_PER_NOTCH)`; away from the user is closer.
pub const ZOOM_PER_NOTCH: f32 = 0.11;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Key {
	/// The lower-case ASCII letter printed on the key, not its position.
	Char(char),
	Escape,
	F(u8),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Button {
	Left,
	Right,
	Middle,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum On {
	Key(Key),
	Drag(Button),
	Double(Button),
	Wheel,
}
/// One key press or gesture. Modifiers must match exactly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Input {
	pub on: On,
	/// Ctrl, or Command on macOS.
	pub main: bool,
	pub shift: bool,
	pub alt: bool,
}
impl Input {
	pub const fn new(on: On) -> Self {
		if let On::Key(Key::Char(c)) = on {
			assert!(
				c.is_ascii_graphic() && !c.is_ascii_uppercase(),
				"use the lower-case ASCII character"
			);
		}
		Self {
			on,
			main: false,
			shift: false,
			alt: false,
		}
	}
	/// Ctrl and a letter.
	pub const fn main(c: char) -> Self {
		Self {
			main: true,
			..Self::new(On::Key(Key::Char(c)))
		}
	}
	pub const fn key(key: Key) -> Self {
		Self::new(On::Key(key))
	}
	pub const fn drag(button: Button) -> Self {
		Self::new(On::Drag(button))
	}
	pub const fn double(button: Button) -> Self {
		Self::new(On::Double(button))
	}
	pub const fn wheel() -> Self {
		Self::new(On::Wheel)
	}
	pub const fn shift(self) -> Self {
		Self { shift: true, ..self }
	}
	pub const fn alt(self) -> Self {
		Self { alt: true, ..self }
	}
	/// The same input with exactly these modifiers held.
	pub const fn held(self, main: bool, shift: bool, alt: bool) -> Self {
		Self { main, shift, alt, ..self }
	}
	/// `==` is not available while compiling.
	const fn code(self) -> u32 {
		let on = match self.on {
			On::Key(Key::Char(c)) => c as u32,
			On::Key(Key::Escape) => 0x100,
			On::Key(Key::F(n)) => 0x200 + n as u32,
			On::Drag(b) => 0x300 + b as u32,
			On::Double(b) => 0x400 + b as u32,
			On::Wheel => 0x500,
		};
		on | (self.main as u32) << 16 | (self.shift as u32) << 17 | (self.alt as u32) << 18
	}
}
impl Act {
	const fn code(self) -> u8 {
		match self {
			Self::Find => 0,
			Self::Commands => 1,
			Self::Save => 2,
			Self::Refresh => 3,
			Self::Close => 4,
			Self::Edit(e) => 0x10 + e as u8,
			Self::View(v) => 0x20 + v as u8,
		}
	}
	/// Whether holding the key down should keep acting.
	pub const fn repeats(self) -> bool {
		matches!(self, Self::Edit(Edit::Undo | Edit::Redo | Edit::Paste))
	}
	/// A stable name for settings files and the web table.
	pub const fn name(self) -> &'static str {
		match self {
			Self::Find => "find",
			Self::Commands => "commands",
			Self::Save => "save",
			Self::Refresh => "refresh",
			Self::Close => "close",
			Self::Edit(Edit::SelectAll) => "select-all",
			Self::Edit(Edit::Copy) => "copy",
			Self::Edit(Edit::Cut) => "cut",
			Self::Edit(Edit::Paste) => "paste",
			Self::Edit(Edit::Undo) => "undo",
			Self::Edit(Edit::Redo) => "redo",
			Self::View(View::Orbit) => "orbit",
			Self::View(View::Pan) => "pan",
			Self::View(View::Zoom) => "zoom",
			Self::View(View::ResetOrbit) => "reset-orbit",
			Self::View(View::ResetPan) => "reset-pan",
			Self::View(View::ResetAll) => "reset-all",
		}
	}
}

/// Where typing goes at the moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Typing {
	No,
	/// A text field is being edited.
	Field,
	/// The input method is still converting. Nothing here may take the key.
	Composing,
}
/// Who handles a key press.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
	App(Act),
	Field(Edit),
}
/// A standard input the app does differently.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Departure {
	pub input: Input,
	pub standard: Act,
	pub now: Option<Act>,
	pub reason: &'static str,
}

const ROWS: usize = 32;
const DEPARTURES: usize = 8;
#[derive(Clone, Copy, Debug)]
pub struct Controls {
	rows: [Option<(Input, Act)>; ROWS],
	departures: [Option<Departure>; DEPARTURES],
}

/// The left button is left to the app: it may select, draw or move the window.
pub const STANDARD: Controls = Controls::empty()
	.add(Input::main('f'), Act::Find)
	.add(Input::main('k'), Act::Commands)
	.add(Input::main('s'), Act::Save)
	.add(Input::key(Key::F(5)), Act::Refresh)
	.add(Input::key(Key::Escape), Act::Close)
	.add(Input::main('a'), Act::Edit(Edit::SelectAll))
	.add(Input::main('c'), Act::Edit(Edit::Copy))
	.add(Input::main('x'), Act::Edit(Edit::Cut))
	.add(Input::main('v'), Act::Edit(Edit::Paste))
	.add(Input::main('z'), Act::Edit(Edit::Undo))
	.add(Input::main('y'), Act::Edit(Edit::Redo))
	.add(Input::main('z').shift(), Act::Edit(Edit::Redo))
	.add(Input::drag(Button::Right), Act::View(View::Orbit))
	.add(Input::drag(Button::Middle), Act::View(View::Pan))
	.add(Input::wheel(), Act::View(View::Zoom))
	.add(Input::double(Button::Right), Act::View(View::ResetOrbit))
	.add(Input::double(Button::Middle), Act::View(View::ResetPan));

/// The standard where the left button has no other use in the 3D view.
pub const VIEWER: Controls = STANDARD
	.add(Input::drag(Button::Left), Act::View(View::Orbit))
	.add(Input::drag(Button::Left).shift(), Act::View(View::Pan))
	.add(Input::double(Button::Left), Act::View(View::ResetAll));

impl Controls {
	pub const fn empty() -> Self {
		Self {
			rows: [None; ROWS],
			departures: [None; DEPARTURES],
		}
	}
	const fn position(&self, input: Input) -> Option<usize> {
		let mut i = 0;
		while i < ROWS {
			if let Some((at, _)) = self.rows[i]
				&& at.code() == input.code()
			{
				return Some(i);
			}
			i += 1;
		}
		None
	}
	/// Give an unused input a meaning. Taking one that is in use needs `change`.
	pub const fn add(mut self, input: Input, act: Act) -> Self {
		assert!(
			self.position(input).is_none(),
			"this input already has a meaning; use change() and say why"
		);
		let mut i = 0;
		while self.rows[i].is_some() {
			i += 1;
			assert!(i < ROWS, "too many inputs");
		}
		self.rows[i] = Some((input, act));
		self
	}
	const fn depart(mut self, input: Input, now: Option<Act>, reason: &'static str) -> Self {
		assert!(!reason.is_empty(), "say why the app differs from the standard");
		let Some(at) = self.position(input) else {
			panic!("this input has no meaning to replace")
		};
		let Some((_, standard)) = self.rows[at] else { unreachable!() };
		self.rows[at] = match now {
			Some(act) => Some((input, act)),
			None => None,
		};
		let mut i = 0;
		while self.departures[i].is_some() {
			i += 1;
			assert!(i < DEPARTURES, "too many exceptions to call this the standard");
		}
		self.departures[i] = Some(Departure {
			input,
			standard,
			now,
			reason,
		});
		self
	}
	/// Give an input another meaning than the standard one.
	pub const fn change(self, input: Input, act: Act, reason: &'static str) -> Self {
		self.depart(input, Some(act), reason)
	}
	/// Leave an input without the standard meaning.
	pub const fn without(self, input: Input, reason: &'static str) -> Self {
		self.depart(input, None, reason)
	}
	/// Keep only what the app can do, so its help lists nothing else. This is not a departure.
	pub const fn pick(mut self, acts: &[Act]) -> Self {
		let mut n = 0;
		while n < acts.len() {
			let mut i = 0;
			while !matches!(self.rows[i], Some((_, act)) if act.code() == acts[n].code()) {
				i += 1;
				assert!(i < ROWS, "no input has this meaning");
			}
			n += 1;
		}
		let mut i = 0;
		while i < ROWS {
			if let Some((_, act)) = self.rows[i] {
				let mut n = 0;
				while n < acts.len() && acts[n].code() != act.code() {
					n += 1;
				}
				if n == acts.len() {
					self.rows[i] = None;
				}
			}
			i += 1;
		}
		self
	}
	/// What an input means, wherever the focus is. Use `key` for key presses.
	pub const fn act(&self, input: Input) -> Option<Act> {
		match self.position(input) {
			Some(i) => match self.rows[i] {
				Some((_, act)) => Some(act),
				None => None,
			},
			None => None,
		}
	}
	/// Who should take a key press. `None` leaves it to the field or the input method as text.
	pub const fn key(&self, input: Input, repeat: bool, typing: Typing) -> Option<Target> {
		let Some(act) = self.act(input) else { return None };
		if matches!(typing, Typing::Composing) || (repeat && !act.repeats()) {
			return None;
		}
		if matches!(typing, Typing::No) {
			return Some(Target::App(act));
		}
		match act {
			Act::Edit(edit) => Some(Target::Field(edit)),
			// Escape leaves the field first.
			Act::Close => None,
			// A plain character is text.
			_ if !input.main && matches!(input.on, On::Key(Key::Char(_))) => None,
			_ => Some(Target::App(act)),
		}
	}
	/// Every input with its meaning, for help and manuals.
	pub fn rows(&self) -> impl Iterator<Item = (Input, Act)> + '_ {
		self.rows.iter().flatten().copied()
	}
	/// The first input for an act, for a button's label.
	pub fn input(&self, act: Act) -> Option<Input> {
		self.rows().find(|r| r.1 == act).map(|r| r.0)
	}
	pub fn departures(&self) -> impl Iterator<Item = Departure> + '_ {
		self.departures.iter().flatten().copied()
	}
}

/// What a mouse did in a 3D view.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum Look {
	Orbit { dx: f32, dy: f32 },
	Pan { dx: f32, dy: f32 },
	Reset(View),
}
/// Turns presses and moves over a 3D view into camera steps, including double presses.
/// Positions are logical pixels. The app owns the camera and the clock.
#[derive(Clone, Copy, Debug, Default)]
pub struct Pointer {
	held: Option<(Button, View)>,
	at: Option<(f32, f32)>,
	last: Option<(Button, Duration)>,
	/// Where the last press was, once known.
	pressed: Option<(f32, f32)>,
}
impl Pointer {
	/// The longest pause between the two presses of a double press.
	pub const DOUBLE: Duration = Duration::from_millis(500);
	/// How far the pointer may stray between them, so that two quick drags are not one.
	pub const NEAR: f32 = 4.;
	/// `press` is a plain drag input with the modifiers held. `now` is any steady clock.
	pub fn press(&mut self, controls: &Controls, press: Input, now: Duration) -> Option<Look> {
		let On::Drag(button) = press.on else { return None };
		if self.held.is_some() {
			return None;
		}
		let double = self.last.is_some_and(|(b, t)| b == button && now.saturating_sub(t) <= Self::DOUBLE);
		if double
			&& let Some(Act::View(view)) = controls.act(Input {
				on: On::Double(button),
				..press
			}) {
			self.last = None;
			return Some(Look::Reset(view));
		}
		self.last = Some((button, now));
		self.pressed = self.at;
		if let Some(Act::View(view)) = controls.act(press) {
			self.held = Some((button, view));
		}
		None
	}
	pub fn move_to(&mut self, x: f32, y: f32) -> Option<Look> {
		let (ox, oy) = *self.pressed.get_or_insert((x, y));
		if (x - ox).abs() > Self::NEAR || (y - oy).abs() > Self::NEAR {
			self.last = None;
		}
		let (px, py) = self.at.replace((x, y))?;
		let (dx, dy) = (x - px, y - py);
		match self.held?.1 {
			View::Orbit => Some(Look::Orbit { dx, dy }),
			View::Pan => Some(Look::Pan { dx, dy }),
			_ => None,
		}
	}
	pub fn release(&mut self, button: Button) {
		if self.held.is_some_and(|h| h.0 == button) {
			self.held = None;
		}
	}
	/// Call when the pointer leaves the window. A held drag goes on from where it returns.
	pub fn leave(&mut self) {
		self.at = None;
	}
	/// Call when the window loses focus or the camera is locked.
	pub fn cancel(&mut self) {
		*self = Self::default();
	}
	pub const fn dragging(&self) -> bool {
		self.held.is_some()
	}
}

/// `Ctrl+Shift+Z`, `Right drag`. Spell it for the macOS keyboard in the app.
impl fmt::Display for Input {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		for (held, name) in [(self.main, "Ctrl+"), (self.shift, "Shift+"), (self.alt, "Alt+")] {
			if held {
				f.write_str(name)?;
			}
		}
		match self.on {
			On::Key(Key::Char(c)) => write!(f, "{}", c.to_ascii_uppercase()),
			On::Key(Key::Escape) => f.write_str("Esc"),
			On::Key(Key::F(n)) => write!(f, "F{n}"),
			On::Drag(b) => write!(f, "{b:?} drag"),
			On::Double(b) => write!(f, "{b:?} double-click"),
			On::Wheel => f.write_str("Wheel"),
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn fields_and_input_methods_come_first() {
		let undo = Input::main('z');
		assert_eq!(STANDARD.key(undo, false, Typing::No), Some(Target::App(Act::Edit(Edit::Undo))));
		assert_eq!(STANDARD.key(undo, true, Typing::Field), Some(Target::Field(Edit::Undo)));
		assert_eq!(STANDARD.key(undo, false, Typing::Composing), None);
		assert_eq!(STANDARD.key(Input::main('f'), false, Typing::Field), Some(Target::App(Act::Find)));
		assert_eq!(STANDARD.key(Input::main('s'), true, Typing::No), None);
		assert_eq!(STANDARD.key(Input::key(Key::Escape), false, Typing::Field), None);
		const SLASH: Controls = STANDARD.add(Input::key(Key::Char('/')), Act::Find);
		let slash = Input::key(Key::Char('/'));
		assert_eq!(SLASH.key(slash, false, Typing::No), Some(Target::App(Act::Find)));
		assert_eq!(SLASH.key(slash, false, Typing::Field), None);
	}
	#[test]
	fn exact_modifiers() {
		assert_eq!(STANDARD.act(Input::main('z').shift()), Some(Act::Edit(Edit::Redo)));
		// AltGr arrives as Ctrl+Alt on Windows.
		assert_eq!(STANDARD.act(Input::main('s').alt()), None);
		assert_eq!(STANDARD.act(Input::drag(Button::Left)), None);
		assert_eq!(VIEWER.act(Input::drag(Button::Left).shift()), Some(Act::View(View::Pan)));
	}
	#[test]
	fn every_input_and_act_is_distinct() {
		for (i, a) in VIEWER.rows().enumerate() {
			for b in VIEWER.rows().skip(i + 1) {
				assert_ne!(a.0.code(), b.0.code());
				assert_eq!(a.1.code() == b.1.code(), a.1.name() == b.1.name());
				assert_eq!(a.1.code() == b.1.code(), a.1 == b.1);
			}
		}
	}
	#[test]
	fn drags_and_double_presses() {
		let (mut p, ms) = (Pointer::default(), Duration::from_millis);
		p.move_to(10., 10.);
		assert_eq!(p.press(&STANDARD, Input::drag(Button::Left), ms(0)), None);
		assert_eq!(p.move_to(20., 10.), None);
		assert_eq!(p.press(&STANDARD, Input::drag(Button::Right), ms(50)), None);
		assert_eq!(p.press(&STANDARD, Input::drag(Button::Middle), ms(60)), None);
		p.release(Button::Middle);
		assert_eq!(p.move_to(30., 14.), Some(Look::Orbit { dx: 10., dy: 4. }));
		p.move_to(20., 10.);
		p.release(Button::Right);
		// Moved in between, so another drag and not a double press.
		assert_eq!(p.press(&STANDARD, Input::drag(Button::Right), ms(200)), None);
		p.release(Button::Right);
		assert_eq!(p.move_to(24., 14.), None);
		assert_eq!(
			p.press(&STANDARD, Input::drag(Button::Right), ms(340)),
			Some(Look::Reset(View::ResetOrbit))
		);
		assert!(!p.dragging());
		// The press after a double press starts over.
		assert_eq!(p.press(&STANDARD, Input::drag(Button::Right), ms(400)), None);
		p.release(Button::Right);
		assert_eq!(p.press(&STANDARD, Input::drag(Button::Middle), ms(450)), None);
		assert_eq!(p.move_to(31., 14.), Some(Look::Pan { dx: 7., dy: 0. }));
		p.leave();
		assert_eq!(p.move_to(90., 90.), None);
		assert_eq!(p.move_to(91., 90.), Some(Look::Pan { dx: 1., dy: 0. }));
		p.cancel();
		assert_eq!(p.move_to(40., 14.), None);
	}
	#[test]
	fn departures_keep_their_reason() {
		const APP: Controls = STANDARD
			.pick(&[Act::Save, Act::View(View::Zoom)])
			.without(Input::wheel(), "the page scrolls");
		assert!(APP.rows().eq([(Input::main('s'), Act::Save)]));
		let d = APP.departures().next().unwrap();
		assert_eq!((d.standard, d.now, d.reason), (Act::View(View::Zoom), None, "the page scrolls"));
	}
}
