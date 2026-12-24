//! Replacement-only credentials. The editor, geometry and paint receive
//! one ASCII mask per Unicode scalar. Never seed this with a stored value.
use crate::{Editor, Error, Field, Form, Key, Reply, Selection};
use zeroize::Zeroizing;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SecretEdit {
	#[default]
	Keep,
	Replace,
	Delete,
}
#[derive(Default)]
pub(crate) struct Draft {
	pub(crate) revision: u64,
	text: Zeroizing<String>,
	edit: SecretEdit,
}
impl<K: Copy + Eq> Form<K> {
	pub fn secret_focus(&self) -> bool {
		self.focus().and_then(|k| self.field(k)).is_some_and(Field::is_secret)
	}
}
impl Field {
	pub fn is_secret(&self) -> bool {
		self.secret.is_some()
	}
	pub fn secret_edit(&self) -> Option<SecretEdit> {
		self.secret.as_ref().map(|s| s.edit)
	}
	/// Only pass the borrowed replacement to the product's credential store.
	/// Call discard_secret after successful persistence or on cancellation.
	pub fn with_replacement<R>(&self, store: impl FnOnce(&str) -> R) -> Option<R> {
		let s = self.secret.as_ref()?;
		(s.edit == SecretEdit::Replace).then(|| store(&s.text))
	}
	pub fn discard_secret(&mut self) -> Reply {
		self.reset_secret(SecretEdit::Keep)
	}
	/// Explicit removal is different from erasing a partially typed draft.
	pub fn delete_secret(&mut self) -> Reply {
		self.reset_secret(SecretEdit::Delete)
	}
	fn reset_secret(&mut self, edit: SecretEdit) -> Reply {
		let Some(s) = &mut self.secret else { return Reply::Consumed };
		if s.edit == edit {
			return Reply::Consumed;
		}
		**s = Draft {
			revision: s.revision.wrapping_add(1),
			edit,
			..Default::default()
		};
		self.editor = Editor::default();
		self.scroll = 0.;
		self.clear_issue();
		Reply::Changed
	}
	fn replace_secret(&mut self, r: std::ops::Range<usize>, value: &str) -> Reply {
		let s = self.secret.as_mut().unwrap();
		let pos = |i| s.text.char_indices().nth(i).map_or(s.text.len(), |(p, _)| p);
		let bytes = pos(r.start)..pos(r.end);
		let changed = &s.text[bytes.clone()] != value;
		if changed {
			// Build once at final capacity. Drop wipes the whole previous allocation.
			let mut next = Zeroizing::new(String::with_capacity(s.text.len() - bytes.len() + value.len()));
			next.push_str(&s.text[..bytes.start]);
			next.push_str(value);
			next.push_str(&s.text[bytes.end..]);
			s.revision = s.revision.wrapping_add(1);
			s.text = next;
			s.edit = if s.text.is_empty() { SecretEdit::Keep } else { SecretEdit::Replace };
			self.editor = Editor::new("*".repeat(s.text.chars().count())).unwrap();
			self.clear_issue();
		}
		self.editor.select(Selection::at(r.start + value.chars().count())).unwrap();
		if changed { Reply::Changed } else { Reply::Consumed }
	}
	pub(super) fn secret_insert(&mut self, s: &str) -> Result<Reply, Error> {
		if s.chars().any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')) {
			return Err(Error::NotSingleLine);
		}
		if s.is_empty() {
			return Ok(Reply::Consumed);
		}
		Ok(self.replace_secret(self.selection().range(), s))
	}
	pub(super) fn secret_key(&mut self, k: Key, shift: bool) -> Reply {
		let mut r = self.selection().range();
		match k {
			Key::Space => return self.replace_secret(r, " "),
			Key::Backspace if r.is_empty() => r.start = r.start.saturating_sub(1),
			Key::Delete if r.is_empty() => r.end = (r.end + 1).min(self.value().len()),
			Key::Delete | Key::Backspace => {}
			_ => return self.editor.key(k, shift),
		}
		self.replace_secret(r, "")
	}
}
