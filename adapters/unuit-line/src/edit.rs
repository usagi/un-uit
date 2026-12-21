use super::{Error, single};
use std::{borrow::Cow, ops::Range};
use unicode_segmentation::UnicodeSegmentation;

/// Directed UTF-8 byte offsets. The moving end is the caret.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selection {
	pub anchor: usize,
	pub caret: usize,
}
impl Selection {
	pub fn range(self) -> Range<usize> {
		self.anchor.min(self.caret)..self.anchor.max(self.caret)
	}
	pub fn at(caret: usize) -> Self {
		Self { anchor: caret, caret }
	}
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
	Left,
	Right,
	Home,
	End,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
	Move(Motion),
	Backspace,
	Delete,
	SelectAll,
	Enter,
	Escape,
	Up,
	Down,
	Space,
}
/// Only Forward may be dispatched to an enclosing UI. Submit is for the
/// field itself, never a request to activate the selected result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
	Consumed,
	Changed,
	Submit,
	Forward,
}
struct Composition {
	text: String,
	cursor: Option<Selection>,
}
/// Offsets here refer to the displayed string, not the committed value.
/// An IME can hide the caret by supplying no cursor.
pub struct Display<'a> {
	pub text: Cow<'a, str>,
	pub selection: Option<Selection>,
	pub composing: Option<Range<usize>>,
}
/// Single-line editor. Owns the committed value, no OS, clipboard or clock.
/// Route events only while focused and call cancel on focus loss. Route text
/// via insert OR commit, never both for one OS event. Dispatch printable
/// spaces once (Key::Space or insert). Refilter only on Reply::Changed.
/// Keep the editor across DPI/theme changes. Use Display selection and
/// Line::x to place the IME candidate area, subtracting the scroll offset.
#[derive(Default)]
pub struct Editor {
	value: String,
	sel: Selection,
	ime: Option<Composition>,
	// A platform can clear preedit immediately before Commit, then deliver
	// the confirming Enter to the application.
	guard: bool,
}
fn boundary(s: &str, i: usize) -> bool {
	i == s.len() || s.grapheme_indices(true).any(|(b, _)| b == i)
}
fn next(s: &str, i: usize) -> usize {
	s.grapheme_indices(true).map(|(b, _)| b).find(|&b| b > i).unwrap_or(s.len())
}
fn prev(s: &str, i: usize) -> usize {
	s[..i].grapheme_indices(true).next_back().map_or(0, |(b, _)| b)
}
fn snap(s: &str, i: usize) -> usize {
	s.grapheme_indices(true).map(|(b, _)| b).find(|&b| b >= i).unwrap_or(s.len())
}
impl Editor {
	pub fn new(value: String) -> Result<Self, Error> {
		single(&value)?;
		Ok(Self {
			sel: Selection::at(value.len()),
			value,
			..Self::default()
		})
	}
	pub fn value(&self) -> &str {
		&self.value
	}
	pub fn selection(&self) -> Selection {
		self.sel
	}
	pub fn selected(&self) -> &str {
		&self.value[self.sel.range()]
	}
	pub fn composing(&self) -> bool {
		self.ime.is_some()
	}
	pub fn select(&mut self, s: Selection) -> Result<(), Error> {
		if self.composing() {
			return Err(Error::Composing);
		}
		if !boundary(&self.value, s.anchor) || !boundary(&self.value, s.caret) {
			return Err(Error::InvalidBoundary);
		}
		self.sel = s;
		Ok(())
	}
	pub fn display(&self) -> Display<'_> {
		let Some(c) = &self.ime else {
			return Display {
				text: Cow::Borrowed(&self.value),
				selection: Some(self.sel),
				composing: None,
			};
		};
		let mut text = self.value.clone();
		let r = self.sel.range();
		let start = r.start;
		text.replace_range(r, &c.text);
		let selection = c.cursor.map(|p| Selection {
			anchor: snap(&text, start + p.anchor),
			caret: snap(&text, start + p.caret),
		});
		let end = start + c.text.len();
		let from = if boundary(&text, start) { start } else { prev(&text, start) };
		Display {
			selection,
			composing: Some(from..snap(&text, end)),
			text: Cow::Owned(text),
		}
	}
	/// Cursor offsets are UTF-8 bytes in the preedit. Empty preedit restores
	/// the selection and permits a following commit to replace it.
	pub fn preedit(&mut self, s: &str, cursor: Option<Selection>) -> Result<(), Error> {
		single(s)?;
		if cursor.is_some_and(|c| !s.is_char_boundary(c.anchor) || !s.is_char_boundary(c.caret)) {
			return Err(Error::InvalidBoundary);
		}
		self.guard = true;
		self.ime = (!s.is_empty()).then(|| Composition { text: s.into(), cursor });
		Ok(())
	}
	pub fn cancel(&mut self) {
		self.ime = None;
		self.guard = false;
	}
	pub fn commit(&mut self, s: &str) -> Result<Reply, Error> {
		single(s)?;
		self.ime = None;
		self.guard = true;
		Ok(if s.is_empty() { Reply::Consumed } else { self.replace(s) })
	}
	/// Keyboard text and host-provided clipboard text. Reject controls
	/// atomically. During composition only the IME may replace the selection.
	pub fn insert(&mut self, s: &str) -> Result<Reply, Error> {
		if self.composing() {
			return Err(Error::Composing);
		}
		single(s)?;
		self.guard = false;
		Ok(if s.is_empty() { Reply::Consumed } else { self.replace(s) })
	}
	fn replace(&mut self, s: &str) -> Reply {
		let r = self.sel.range();
		let i = r.start + s.len();
		let changed = &self.value[r.clone()] != s;
		if changed {
			self.value.replace_range(r, s)
		}
		// Insertion or deletion can join graphemes on opposite sides.
		self.sel = Selection::at(snap(&self.value, i));
		if changed { Reply::Changed } else { Reply::Consumed }
	}
	/// End the IME confirmation guard on the host's Enter release.
	pub fn enter_released(&mut self) {
		self.guard = false;
	}
	pub fn key(&mut self, key: Key, shift: bool) -> Reply {
		use Key::*;
		use Motion::*;
		if self.composing() {
			return Reply::Consumed;
		}
		if key == Enter && self.guard {
			return Reply::Consumed;
		}
		self.guard = false;
		let r = self.sel.range();
		let i = self.sel.caret;
		match key {
			Enter => return Reply::Submit,
			Up | Down | Escape => return Reply::Forward,
			Space => return self.replace(" "),
			SelectAll => {
				self.sel = Selection {
					anchor: 0,
					caret: self.value.len(),
				}
			}
			Move(dir) => {
				let target = match dir {
					Home => 0,
					End => self.value.len(),
					Left if !shift && !r.is_empty() => r.start,
					Right if !shift && !r.is_empty() => r.end,
					Left => prev(&self.value, i),
					Right => next(&self.value, i),
				};
				self.sel.caret = target;
				if !shift {
					self.sel.anchor = target
				}
			}
			Backspace | Delete => {
				if r.is_empty() {
					self.sel.anchor = if key == Backspace {
						prev(&self.value, i)
					} else {
						next(&self.value, i)
					}
				}
				return self.replace("");
			}
		}
		Reply::Consumed
	}
}
