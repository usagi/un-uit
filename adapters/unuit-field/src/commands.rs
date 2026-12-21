//! An invocation has a stable key and typed arguments. Never use a row offset
//! for the key. The host owns authorization, confirmation, execution and I/O.
use std::borrow::Cow;
type Text = Cow<'static, str>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
	Ready,
	Disabled(Text),
	Running(Text),
}
impl State {
	pub fn reason(&self) -> Option<&str> {
		match self {
			Self::Ready => None,
			Self::Disabled(s) | Self::Running(s) => Some(s),
		}
	}
}
pub struct Entry<K, A> {
	pub id: K,
	pub args: A,
	pub label: Text,
	pub aliases: Text,
	pub help: Text,
	pub state: State,
	pub checked: Option<bool>,
	#[cfg(feature = "command-ui")]
	pub shortcut: Option<crate::Chord>,
}
impl<K, A> Entry<K, A> {
	pub fn new(id: K, label: impl Into<Text>, args: A) -> Self {
		Self {
			id,
			label: label.into(),
			args,
			help: "".into(),
			aliases: "".into(),
			state: State::Ready,
			checked: None,
			#[cfg(feature = "command-ui")]
			shortcut: None,
		}
	}
	pub fn aliases(mut self, s: impl Into<Text>) -> Self {
		self.aliases = s.into();
		self
	}
	pub fn help(mut self, s: impl Into<Text>) -> Self {
		self.help = s.into();
		self
	}
	#[cfg(feature = "command-ui")]
	pub fn shortcut(mut self, c: crate::Chord) -> Self {
		self.shortcut = Some(c);
		self
	}
}
#[derive(Debug, PartialEq, Eq)]
pub enum Blocked<'a> {
	Missing,
	Unavailable(&'a str),
	Stale,
}

pub struct Catalog<K, A>(Vec<Entry<K, A>>);
impl<K: Copy + Eq, A> Catalog<K, A> {
	pub fn new(entries: impl IntoIterator<Item = Entry<K, A>>) -> Result<Self, K> {
		let mut list = Self(vec![]);
		for e in entries {
			if list.get(e.id).is_some() {
				return Err(e.id);
			}
			list.0.push(e)
		}
		Ok(list)
	}
	pub fn entries(&self) -> impl Iterator<Item = &Entry<K, A>> {
		self.0.iter()
	}
	pub fn get(&self, id: K) -> Option<&Entry<K, A>> {
		self.entries().find(|e| e.id == id)
	}
	pub fn set(&mut self, id: K, state: State, checked: Option<bool>) -> bool {
		let Some(e) = self.0.iter_mut().find(|e| e.id == id) else {
			return false;
		};
		e.state = state;
		e.checked = checked;
		true
	}
	/// Check the live target (including its generation) immediately before dispatch.
	pub fn resolve(&self, id: K, valid: impl FnOnce(&A) -> bool) -> Result<&A, Blocked<'_>> {
		let e = self.get(id).ok_or(Blocked::Missing)?;
		if let Some(s) = e.state.reason() {
			return Err(Blocked::Unavailable(s));
		}
		if !valid(&e.args) {
			return Err(Blocked::Stale);
		}
		Ok(&e.args)
	}
	/// No index or normalized copies are retained while idle.
	pub fn search<'a>(&'a self, query: &str) -> impl Iterator<Item = &'a Entry<K, A>> {
		let q = query.to_lowercase();
		self.entries().filter(move |e| {
			if q.is_empty() {
				return true;
			}
			let label = e.label.to_lowercase();
			let aliases = e.aliases.to_lowercase();
			q.split_whitespace().all(|t| label.contains(t) || aliases.contains(t))
		})
	}
}
#[cfg(feature = "command-ui")]
mod ui {
	use super::*;
	use crate::{Action, Command, Form, ShortcutError};
	impl<K: Copy + Eq, A> Entry<K, A> {
		pub fn action(&self, form: &Form<K>) -> Action<K> {
			let mark = match self.checked {
				Some(true) => "✓  ",
				Some(false) => "○  ",
				None => "",
			};
			let mut s = format!("{mark}{}", self.label);
			if let Some(why) = self.state.reason() {
				s.push_str("  ·  ");
				s.push_str(why)
			} else if let Some(c) = form.binding(self.id) {
				s.push_str(&format!("    {c}"))
			}
			let mut a = Action::new(self.id, s);
			a.enabled = self.state == State::Ready;
			a
		}
		/// Register without a button or tab stop. Activation preserves field focus.
		pub fn bind(&self, form: &mut Form<K>) -> Result<(), ShortcutError<K>> {
			form.bind_command(self.id, self.shortcut.clone(), self.state == State::Ready)
		}
		/// Install a visible local command. A conflicting binding leaves no button behind.
		pub fn install(&self, form: &mut Form<K>) -> Result<(), ShortcutError<K>> {
			form.push(self.action(form).build()).map_err(ShortcutError::Duplicate)?;
			if let Err(err) = form.shortcut(self.id, None, Command::Activate, self.shortcut.clone()) {
				form.remove(self.id);
				return Err(err);
			}
			self.sync(form);
			Ok(())
		}
		pub fn sync(&self, form: &mut Form<K>) -> bool {
			if form.sync_command(self.id, self.state == State::Ready) {
				return true;
			}
			let a = self.action(form);
			if !form.set_action_label(self.id, a.label) {
				return false;
			}
			form.set_enabled(self.id, a.enabled);
			if !self.help.is_empty() || self.state.reason().is_some() || form.help_for(self.id).is_some() {
				form.help(
					self.id,
					self.state.reason().unwrap_or(&self.label),
					if self.help.is_empty() { &*self.label } else { &*self.help },
				);
			}
			true
		}
	}
	impl<K: Copy + Eq, A> Catalog<K, A> {
		/// Call on state or binding changes, not on every frame.
		pub fn sync(&self, form: &mut Form<K>) {
			for e in self.entries() {
				e.sync(form);
			}
		}
		#[cfg(feature = "menu-bar")]
		pub fn menu(&self, form: &Form<K>, heading: Action<K>, width: f32, ids: &[K]) -> Result<crate::workspace::Tool<K>, MenuError<K>> {
			let mut actions = Vec::new();
			for &id in ids {
				if actions.iter().any(|a: &Action<K>| a.id == id) {
					return Err(MenuError::Duplicate(id));
				}
				actions.push(self.get(id).ok_or(MenuError::Missing(id))?.action(form));
			}
			if actions.is_empty() {
				return Err(MenuError::Empty);
			}
			let mut t = crate::workspace::Tool::new(heading, width, 0)
				.map_err(|_| MenuError::Width)?
				.pinned();
			t.items = actions;
			Ok(t)
		}
	}
}
#[cfg(feature = "menu-bar")]
#[derive(Debug, PartialEq, Eq)]
pub enum MenuError<K> {
	Missing(K),
	Duplicate(K),
	Empty,
	Width,
}
