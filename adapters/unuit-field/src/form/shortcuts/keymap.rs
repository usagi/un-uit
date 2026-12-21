//! A form-local transaction. Showing or editing a map never registers keys.
use super::{Bindings, Chord, Form, ShortcutError};
use crate::{Choice, commands::Catalog};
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
