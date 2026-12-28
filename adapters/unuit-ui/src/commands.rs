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
	#[cfg(feature = "routing")]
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
			#[cfg(feature = "routing")]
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
	#[cfg(feature = "routing")]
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

/// Opt-in test evidence for Workbench project replay. Pass only public test
/// labels: the reason is included verbatim. No arguments, field values or
/// keyboard events are recorded. Use increasing revisions per page and ID.
impl<A> Entry<u32, A> {
	pub fn write_gate(&self, out: &mut impl std::io::Write, page: &str, command: &str, revision: u64) -> std::io::Result<()> {
		let (kind, reason) = match &self.state {
			State::Ready => ("ready", "-"),
			State::Disabled(t) => ("disable", t.as_ref()),
			State::Running(t) => ("running", t.as_ref()),
		};
		if [page, command, reason]
			.iter()
			.any(|s| s.trim().is_empty() || s.chars().any(char::is_control))
		{
			return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "invalid gate observation"));
		}
		writeln!(out, "UNUIT-GATE\t1\t{page}\t{}\t{command}\t{revision}\t{kind}\t{reason}", self.id)
	}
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
	/// Returns `true` when `id` exists and its current gate state is [`State::Ready`].
	pub fn is_ready(&self, id: K) -> bool {
		self.get(id).is_some_and(|e| e.state == State::Ready)
	}
	/// Evaluate one shared permission matrix across every entry in the catalog.
	/// Reuse the updated catalog for buttons, menus, shortcuts, and dispatch validation.
	pub fn apply_gate(&mut self, mut gate: impl FnMut(K, &A) -> State) {
		for e in &mut self.0 {
			e.state = gate(e.id, &e.args);
		}
	}
	/// Evaluate both availability state and checked mark for every entry in one pass.
	pub fn apply_gate_checked(&mut self, mut gate: impl FnMut(K, &A) -> (State, Option<bool>)) {
		for e in &mut self.0 {
			let (state, checked) = gate(e.id, &e.args);
			e.state = state;
			e.checked = checked;
		}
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
#[cfg(feature = "routing")]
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
			form.bind_command(self.id, self.shortcut.clone(), self.state == State::Ready)?;
			form.sync_reason(self.id, &self.state);
			Ok(())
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
				form.sync_reason(self.id, &self.state);
				return true;
			}
			let a = self.action(form);
			if !form.set_action_label(self.id, a.label) {
				return false;
			}
			form.set_enabled(self.id, a.enabled);
			form.sync_reason(self.id, &self.state);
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
		/// Re-evaluate at the point of execution using the same policy as apply_gate.
		/// A stale reply must never overwrite the current target's gate. Update
		/// the active form before returning, even when the operation is refused.
		pub fn recheck(
			&mut self,
			form: &mut Form<K>,
			id: K,
			valid: impl FnOnce(&A) -> bool,
			gate: impl FnOnce(K, &A) -> State,
		) -> Result<&A, Blocked<'_>> {
			let e = self.0.iter_mut().find(|e| e.id == id).ok_or(Blocked::Missing)?;
			if !valid(&e.args) {
				return Err(Blocked::Stale);
			}
			e.state = gate(id, &e.args);
			e.sync(form);
			if let Some(reason) = e.state.reason() {
				form.explain_command(id);
				return Err(Blocked::Unavailable(reason));
			}
			Ok(&e.args)
		}
		/// Call on state or binding changes, not on every frame.
		pub fn sync(&self, form: &mut Form<K>) {
			for e in self.entries() {
				e.sync(form);
			}
		}
		/// Build a shared action list (for buttons, menu bars, or row context menus)
		/// carrying each entry's live disabled reason and bound shortcut.
		pub fn actions(&self, form: &Form<K>, ids: &[K]) -> Result<Vec<Action<K>>, ActionListError<K>> {
			let mut actions = Vec::new();
			for &id in ids {
				if actions.iter().any(|a: &Action<K>| a.id == id) {
					return Err(ActionListError::Duplicate(id));
				}
				actions.push(self.get(id).ok_or(ActionListError::Missing(id))?.action(form));
			}
			if actions.is_empty() {
				return Err(ActionListError::Empty);
			}
			Ok(actions)
		}
		#[cfg(feature = "workspace")]
		pub fn menu(&self, form: &Form<K>, heading: Action<K>, width: f32, ids: &[K]) -> Result<crate::workspace::Tool<K>, MenuError<K>> {
			let actions = self.actions(form, ids).map_err(|e| match e {
				ActionListError::Missing(id) => MenuError::Missing(id),
				ActionListError::Duplicate(id) => MenuError::Duplicate(id),
				ActionListError::Empty => MenuError::Empty,
			})?;
			let mut t = crate::workspace::Tool::new(heading, width, 0)
				.map_err(|_| MenuError::Width)?
				.pinned();
			t.items = actions;
			Ok(t)
		}
	}
}
#[cfg(feature = "routing")]
#[derive(Debug, PartialEq, Eq)]
pub enum ActionListError<K> {
	Missing(K),
	Duplicate(K),
	Empty,
}
#[cfg(feature = "workspace")]
#[derive(Debug, PartialEq, Eq)]
pub enum MenuError<K> {
	Missing(K),
	Duplicate(K),
	Empty,
	Width,
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn apply_gate_shares_state_and_reason_across_checks() {
		let mut cat = Catalog::new([Entry::new(1, "Approve", "draft"), Entry::new(2, "Cancel", "published")]).unwrap();
		cat.apply_gate(|_, stage| match *stage {
			"draft" => State::Ready,
			_ => State::Disabled("Already published".into()),
		});
		assert!(cat.is_ready(1));
		assert!(!cat.is_ready(2));
		assert!(!cat.is_ready(99));
		assert_eq!(cat.resolve(1, |_| true), Ok(&"draft"));
		assert_eq!(cat.resolve(2, |_| true), Err(Blocked::Unavailable("Already published")));

		cat.apply_gate_checked(|id, _| (State::Ready, Some(id == 1)));
		assert_eq!(cat.get(1).unwrap().checked, Some(true));
		assert_eq!(cat.get(2).unwrap().checked, Some(false));
		assert!(cat.is_ready(2));
	}

	#[cfg(feature = "routing")]
	#[test]
	fn actions_carry_gate_disabled_reason_and_validate_ids() {
		let form = crate::Form::<u32>::new([]).unwrap();
		let mut cat = Catalog::new([Entry::new(1, "Approve", ()), Entry::new(2, "Cancel", ())]).unwrap();
		cat.apply_gate(|id, _| {
			if id == 1 {
				State::Ready
			} else {
				State::Disabled("Published".into())
			}
		});
		assert!(matches!(cat.actions(&form, &[]), Err(ActionListError::Empty)));
		assert!(matches!(cat.actions(&form, &[1, 1]), Err(ActionListError::Duplicate(1))));
		assert!(matches!(cat.actions(&form, &[99]), Err(ActionListError::Missing(99))));
		let list = cat.actions(&form, &[1, 2]).unwrap();
		assert!(list[0].enabled);
		assert!(!list[1].enabled);
		assert!(list[1].label.contains("Published"));
	}

	#[cfg(feature = "routing")]
	#[test]
	fn gate_changes_reject_late_results_and_preserve_errors() {
		use crate::{Chord, Form, Intent, Outcome, Severity};
		use winit::keyboard::{Key, KeyCode, NamedKey, PhysicalKey};
		let mut f = Form::new([]).unwrap();
		let mut c = Catalog::new([
			Entry::new(1, "Run", 42).shortcut(Chord::physical(KeyCode::F7, Default::default())),
			Entry::new(2, "Start", 42),
		])
		.unwrap();
		c.get(1).unwrap().install(&mut f).unwrap();
		c.get(2).unwrap().bind(&mut f).unwrap();
		f.notice(Severity::Info, "selected");
		c.apply_gate(|_, _| State::Disabled("Confirm compatibility".into()));
		c.sync(&mut f);
		assert_eq!(f.intent(Intent::Invoke(2)), Outcome::Consumed);
		assert_eq!(f.current_notice(), Some((Severity::Info, "Confirm compatibility")));
		assert_eq!(
			f.dispatch_shortcut(&Key::Named(NamedKey::F7), PhysicalKey::Code(KeyCode::F7), Default::default(), false),
			Outcome::Consumed
		);
		assert_eq!(
			c.recheck(&mut f, 1, |_| true, |_, _| State::Running("Connecting".into())),
			Err(Blocked::Unavailable("Connecting"))
		);
		assert_eq!(c.recheck(&mut f, 1, |a| *a == 41, |_, _| State::Ready), Err(Blocked::Stale));
		assert_eq!(f.current_notice(), Some((Severity::Info, "Connecting")));
		assert_eq!(c.recheck(&mut f, 1, |_| true, |_, _| State::Ready), Ok(&42));
		assert_eq!(f.current_notice(), Some((Severity::Info, "selected")));
		assert_eq!(f.intent(Intent::Invoke(1)), Outcome::Activate(1));
		f.notice(Severity::Error, "offline");
		assert_eq!(
			c.recheck(&mut f, 1, |_| true, |_, _| State::Disabled("Version removed".into())),
			Err(Blocked::Unavailable("Version removed"))
		);
		assert_eq!(f.current_notice(), Some((Severity::Error, "offline")));
		assert_eq!(f.command_reason(1), Some("Version removed"));
		assert!(f.unbind_command(2));
		assert!(f.command_reason(2).is_none());
	}
}
