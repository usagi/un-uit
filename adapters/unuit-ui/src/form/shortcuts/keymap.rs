//! A form-local transaction. Showing or editing a map never registers keys.
use super::{Bindings, Chord, Form, ShortcutError};
use crate::{Choice, commands::Catalog};
use winit::keyboard::{Key, KeyCode, ModifiersState as Mods, NamedKey as N};

/// Routes installed before local shortcuts. Set only those present in the host.
#[derive(Default, Clone, Copy)]
pub struct Routes {
	pub workspace: bool,
	pub headings: bool,
	pub context_menu: bool,
	pub multiple_tabs: bool,
	pub text_input: bool,
	pub help: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Conflict<K> {
	Reserved,
	Duplicate(K),
	/// Same trigger with different modifiers. Advisory for games.
	SameKey(K),
	/// Logical/physical overlap on the supplied keyboard layout.
	Layout(K),
	WorkspaceNavigation,
	MenuBar,
	ContextMenu,
	TabSwitch,
	FocusTraversal,
	WhileEditing,
	Help,
}
/// Known nonprinting keys; printable keys require a layout supplied by the host.
pub fn named_key(code: KeyCode) -> Option<Key> {
	use KeyCode::*;
	Some(Key::Named(match code {
		Tab => N::Tab,
		Enter | NumpadEnter => N::Enter,
		Escape => N::Escape,
		Space => N::Space,
		F1 => N::F1,
		F2 => N::F2,
		F3 => N::F3,
		F4 => N::F4,
		F5 => N::F5,
		F6 => N::F6,
		F7 => N::F7,
		F8 => N::F8,
		F9 => N::F9,
		F10 => N::F10,
		F11 => N::F11,
		F12 => N::F12,
		ContextMenu => N::ContextMenu,
		ArrowUp => N::ArrowUp,
		ArrowDown => N::ArrowDown,
		ArrowLeft => N::ArrowLeft,
		ArrowRight => N::ArrowRight,
		Home => N::Home,
		End => N::End,
		Delete => N::Delete,
		Backspace => N::Backspace,
		Insert => N::Insert,
		_ => return None,
	}))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row<K> {
	pub id: K,
	pub scope: Option<K>,
	pub label: String,
	pub default: Option<Chord>,
	pub saved: Option<Chord>,
	pub draft: Option<Chord>,
}
pub struct Keymap<K> {
	rows: Vec<Row<K>>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Collision {
	Exact,
	SameKey,
}
#[derive(Debug, PartialEq, Eq)]
pub enum Failure<K, E> {
	Local(ShortcutError<K>),
	Stale,
	Host(E),
}
impl<K: Copy + Eq> Keymap<K> {
	/// All bindings in this form, including commands without a button.
	pub fn new<A>(f: &Form<K>, catalog: &Catalog<K, A>, mut fallback: impl FnMut(K) -> String) -> Self {
		let rows = f
			.bindings
			.iter()
			.flat_map(|b| b.entries.iter())
			.map(|e| Row {
				id: e.id,
				scope: e.scope,
				label: catalog.get(e.id).map_or_else(|| fallback(e.id), |a| a.label.to_string()),
				default: e.default.clone(),
				saved: e.current.clone(),
				draft: e.current.clone(),
			})
			.collect();
		Self { rows }
	}
	pub fn rows(&self) -> &[Row<K>] {
		&self.rows
	}
	pub fn choices(&self) -> impl Iterator<Item = Choice<K>> + '_ {
		self.rows.iter().map(|r| {
			Choice::new(
				r.id,
				format!(
					"{}{}    {}",
					if r.saved == r.draft { "" } else { "•  " },
					r.label,
					r.draft.as_ref().map_or_else(|| "—".into(), ToString::to_string)
				),
			)
		})
	}
	pub fn cancel(&mut self) {
		for r in &mut self.rows {
			r.draft.clone_from(&r.saved)
		}
	}
	fn index(&self, id: K) -> Result<usize, ShortcutError<K>> {
		self.rows.iter().position(|r| r.id == id).ok_or(ShortcutError::Missing)
	}
	/// Imports are drafts; conflicts must be resolved before applying.
	pub fn load(&mut self, id: K, next: Option<Chord>) -> Result<(), ShortcutError<K>> {
		let i = self.index(id)?;
		self.rows[i].draft = next;
		Ok(())
	}
	/// SameKey is advisory for games. Only Exact blocks local dispatch.
	pub fn conflicts(&self, id: K, key: &Chord) -> Result<Vec<(K, Collision)>, ShortcutError<K>> {
		let scope = self.rows[self.index(id)?].scope;
		let mut out = vec![];
		for r in &self.rows {
			if r.id == id || (r.scope.is_some() && scope.is_some() && scope != r.scope) {
				continue;
			}
			if let Some(c) = &r.draft
				&& c.trigger == key.trigger
			{
				out.push((r.id, if c.overlaps(key) { Collision::Exact } else { Collision::SameKey }))
			}
		}
		Ok(out)
	}
	/// Check a proposal or an imported draft without changing registrations.
	/// Use named_key for the default nonprinting mappings. Supply the current
	/// layout for character keys. Host-specific bindings can be checked separately.
	pub fn diagnose(
		&self,
		id: K,
		key: &Chord,
		routes: Routes,
		layout: impl Fn(KeyCode) -> Option<Key>,
	) -> Result<Vec<Conflict<K>>, ShortcutError<K>> {
		let scope = self.rows[self.index(id)?].scope;
		let mut out = vec![];
		if Bindings::<K>::allowed(key).is_err() {
			out.push(Conflict::Reserved)
		}
		for (other, collision) in self.conflicts(id, key)? {
			out.push(match collision {
				Collision::Exact => Conflict::Duplicate(other),
				Collision::SameKey => Conflict::SameKey(other),
			})
		}
		let logical = |c: &Chord| {
			c.logical_key()
				.cloned()
				.or_else(|| c.code().and_then(&layout).as_ref().map(super::normalize))
		};
		let trigger = logical(key);
		for row in &self.rows {
			if row.id == id || (scope.is_some() && row.scope.is_some() && row.scope != scope) {
				continue;
			}
			if let Some(c) = &row.draft
				&& c.code().is_some() != key.code().is_some()
				&& c.modifiers == key.modifiers
				&& (c.sides.is_none() || key.sides.is_none() || c.sides == key.sides)
				&& trigger.is_some()
				&& logical(c) == trigger
			{
				out.push(Conflict::Layout(row.id))
			}
		}
		let m = key.modifiers();
		let plain = (m - Mods::SHIFT).is_empty();
		if let Some(Key::Named(k)) = trigger.as_ref() {
			match k {
				N::F6 if routes.workspace => out.push(Conflict::WorkspaceNavigation),
				N::F10 if m.is_empty() && routes.headings => out.push(Conflict::MenuBar),
				N::ContextMenu if routes.context_menu => out.push(Conflict::ContextMenu),
				N::F10 if m.shift_key() && routes.context_menu => out.push(Conflict::ContextMenu),
				N::Tab if m.control_key() && routes.multiple_tabs => out.push(Conflict::TabSwitch),
				N::Tab if plain => out.push(Conflict::FocusTraversal),
				N::F1 if routes.help && m.is_empty() => out.push(Conflict::Help),
				_ => {}
			}
		}
		if routes.text_input {
			let fallback = !matches!(&trigger, Some(Key::Character(s)) if s.is_ascii());
			let editing = match trigger {
				Some(Key::Character(s)) => {
					plain || (m.control_key() && !m.alt_key() && !m.super_key() && matches!(s.as_str(), "a" | "x" | "c" | "v" | "z" | "y"))
				}
				Some(Key::Named(N::Enter | N::Space)) => true,
				Some(Key::Named(N::ArrowLeft | N::ArrowRight | N::Home | N::End | N::Delete | N::Backspace)) => plain,
				Some(Key::Named(N::Insert)) => m == Mods::SHIFT,
				_ => false,
			};
			if editing
				|| (fallback
					&& m.control_key()
					&& !m.alt_key()
					&& !m.super_key()
					&& matches!(
						key.code(),
						Some(KeyCode::KeyA | KeyCode::KeyX | KeyCode::KeyC | KeyCode::KeyV | KeyCode::KeyZ | KeyCode::KeyY)
					)) {
				out.push(Conflict::WhileEditing)
			}
		}
		Ok(out)
	}
	/// To displace a binding, pass every conflicting ID explicitly. Recheck
	/// the proposal on each call so a stale confirmation cannot remove a new owner.
	pub fn stage(&mut self, id: K, next: Option<Chord>, replace: &[K]) -> Result<(), ShortcutError<K>> {
		let i = self.index(id)?;
		if let Some(c) = &next {
			Bindings::<K>::allowed(c)?;
			let hits = self.conflicts(id, c)?;
			for &(other, kind) in &hits {
				if kind == Collision::Exact && !replace.contains(&other) {
					return Err(ShortcutError::Duplicate(other));
				}
			}
			for r in &mut self.rows {
				if hits.contains(&(r.id, Collision::Exact)) {
					r.draft = None
				}
			}
		}
		self.rows[i].draft = next;
		Ok(())
	}
	pub fn reset(&mut self, id: K, replace: &[K]) -> Result<(), ShortcutError<K>> {
		self.stage(id, self.rows[self.index(id)?].default.clone(), replace)
	}
	/// The host callback must install the batch atomically or roll back its
	/// own changes. The form is touched only after it returns success.
	pub fn apply<E>(&mut self, f: &mut Form<K>, install: impl FnOnce(&[Row<K>]) -> Result<(), E>) -> Result<(), Failure<K, E>> {
		if f.recording().is_some() || f.composing() {
			return Err(Failure::Local(ShortcutError::Busy));
		}
		let Some(b) = &mut f.bindings else {
			return if self.rows.is_empty() { Ok(()) } else { Err(Failure::Stale) };
		};
		if b.entries.len() != self.rows.len()
			|| b.entries
				.iter()
				.zip(&self.rows)
				.any(|(e, r)| e.id != r.id || e.scope != r.scope || e.current != r.saved || e.default != r.default)
		{
			return Err(Failure::Stale);
		}
		for r in &self.rows {
			if let Some(key) = &r.draft {
				Bindings::<K>::allowed(key).map_err(Failure::Local)?;
				if let Some((other, _)) = self
					.conflicts(r.id, key)
					.map_err(Failure::Local)?
					.into_iter()
					.find(|(_, k)| *k == Collision::Exact)
				{
					return Err(Failure::Local(ShortcutError::Duplicate(other)));
				}
			}
		}
		if self.rows.iter().all(|r| r.saved == r.draft) {
			return Ok(());
		}
		install(&self.rows).map_err(Failure::Host)?;
		for (r, e) in self.rows.iter_mut().zip(&mut b.entries) {
			e.current.clone_from(&r.draft);
			r.saved.clone_from(&r.draft);
		}
		b.candidate = None;
		Ok(())
	}
}

#[cfg(test)]
#[test]
fn route_diagnostics_are_scoped_and_non_mutating() {
	use super::Command;
	use crate::Control;
	let mut f = Form::new([Control::button(1), Control::button(2)]).unwrap();
	f.shortcut(1, None, Command::Activate, None).unwrap();
	f.shortcut(2, None, Command::Activate, Some(Chord::logical(Key::Named(N::F6), Mods::empty())))
		.unwrap();
	let map = Keymap::new(&f, &Catalog::<_, ()>::new([]).unwrap(), |_| String::new());
	let check = |c: Chord| {
		map.diagnose(
			1,
			&c,
			Routes {
				workspace: true,
				text_input: true,
				..Default::default()
			},
			named_key,
		)
		.unwrap()
	};
	assert_eq!(
		check(Chord::physical(KeyCode::F6, Mods::empty())),
		[Conflict::Layout(2), Conflict::WorkspaceNavigation]
	);
	assert_eq!(
		check(Chord::logical(Key::Named(N::F6), Mods::empty())),
		[Conflict::Duplicate(2), Conflict::WorkspaceNavigation]
	);
	assert_eq!(check(Chord::physical(KeyCode::KeyZ, Mods::CONTROL)), [Conflict::WhileEditing]);
	assert_eq!(check(Chord::physical(KeyCode::Tab, Mods::SHIFT)), [Conflict::FocusTraversal]);
	assert!(check(Chord::physical(KeyCode::F9, Mods::empty())).is_empty());
	assert!(f.binding(1).is_none());
	let routes = Routes {
		headings: true,
		multiple_tabs: true,
		context_menu: true,
		..Default::default()
	};
	for (key, mods, why) in [
		(KeyCode::F10, Mods::empty(), Conflict::MenuBar),
		(KeyCode::F10, Mods::SHIFT, Conflict::ContextMenu),
		(KeyCode::Tab, Mods::CONTROL, Conflict::TabSwitch),
	] {
		assert_eq!(map.diagnose(1, &Chord::physical(key, mods), routes, named_key).unwrap(), [why]);
	}
	assert!(
		map.diagnose(1, &Chord::physical(KeyCode::F6, Mods::ALT), Routes::default(), named_key)
			.unwrap()
			.is_empty()
	);
	assert_eq!(
		check(Chord::logical(Key::Named(N::F6), Mods::SHIFT)),
		[Conflict::SameKey(2), Conflict::WorkspaceNavigation]
	);
	assert!(
		map.diagnose(
			1,
			&Chord::physical(KeyCode::KeyZ, Mods::CONTROL),
			Routes {
				text_input: true,
				..Default::default()
			},
			|_| Some(Key::Character("y".into()))
		)
		.unwrap()
		.contains(&Conflict::WhileEditing)
	);
	assert!(
		map.diagnose(
			1,
			&Chord::physical(KeyCode::KeyZ, Mods::CONTROL),
			Routes {
				text_input: true,
				..Default::default()
			},
			|_| Some(Key::Character("q".into()))
		)
		.unwrap()
		.is_empty()
	);
}
