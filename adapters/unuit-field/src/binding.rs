//! Typed projections for ordinary settings. Secrets deliberately have no projection.
use crate::{
	dialog::DialogHost,
	settings::{Apply, Setting},
	standard::Prepared,
	studio::{Difference, Item, Problem, Screen, Studio, Value},
	workspace::Workspace,
	*,
};
use std::sync::Arc;
#[macro_export]
macro_rules! bind {
 ($ty:ty,$($field:ident).+,$id:expr,$label:expr)=> {
 $crate::binding::Spec::new($id,$label,|s:&$ty,_|$crate::binding::Data::value(&s.$($field).+),|s:&mut $ty,_,v|$crate::binding::Data::assign(&mut s.$($field).+,v))
 };
}
pub trait Data<K> {
	fn value(&self) -> Value<K>;
	fn assign(&mut self, v: Value<K>) -> bool;
}
macro_rules! data {
	($t:ty,$kind:ident) => {
		impl<K: Copy> Data<K> for $t {
			fn value(&self) -> Value<K> {
				Value::$kind(self.clone())
			}
			fn assign(&mut self, v: Value<K>) -> bool {
				if let Value::$kind(x) = v {
					*self = x;
					true
				} else {
					false
				}
			}
		}
	};
}
data!(bool, Toggle);
data!(String, Text);
data!(i64, Ticks);
data!(Option<K>, Choice);
struct Link<S, K> {
	id: K,
	get: fn(&S, K) -> Value<K>,
	set: fn(&mut S, K, Value<K>) -> bool,
}
type Built<S, K> = Result<(Link<S, K>, Item<K>), Problem<K>>;
pub struct Spec<S, K> {
	link: Link<S, K>,
	label: &'static str,
	phase: Apply,
	when: Option<(K, bool)>,
	slider: bool,
	range: Option<(i64, i64, i64, Unit)>,
	choices: Vec<Choice<K>>,
}
impl<S, K: Copy + Eq> Spec<S, K> {
	/// The stable control ID is passed to both accessors for data-driven rows.
	/// Custom projections must be independent, pure, lossless field accessors.
	pub fn new(id: K, label: &'static str, get: fn(&S, K) -> Value<K>, set: fn(&mut S, K, Value<K>) -> bool) -> Self {
		Self {
			link: Link { id, get, set },
			label,
			phase: Apply::Save,
			when: None,
			slider: false,
			range: None,
			choices: vec![],
		}
	}
	pub fn phase(mut self, p: Apply) -> Self {
		self.phase = p;
		self
	}
	pub fn when(mut self, k: K, b: bool) -> Self {
		self.when = Some((k, b));
		self
	}
	pub fn range(mut self, min: i64, max: i64, step: i64, unit: Unit) -> Self {
		self.range = Some((min, max, step, unit));
		self
	}
	/// Opt in to a track for continuous settings. Discrete identifiers remain text-only.
	pub fn slider(mut self) -> Self {
		self.slider = true;
		self
	}
	pub fn choices(mut self, c: impl IntoIterator<Item = Choice<K>>) -> Self {
		self.choices = c.into_iter().collect();
		self
	}
	fn build(self, s: &S) -> Built<S, K> {
		let id = self.link.id;
		let label = self.label;
		let bad = || Problem::Invalid(id);
		if self.slider && self.range.is_none() {
			return Err(bad());
		}
		let c = match ((self.link.get)(s, id), self.range, self.choices.is_empty()) {
			(Value::Toggle(b), None, true) => Control::checkbox(id, label, b),
			(Value::Text(t), None, true) => Input::new(id, label)
				.initial(Editor::new(t).map_err(|_| bad())?)
				.history(16)
				.build(),
			(Value::Ticks(t), Some((a, b, d, u)), true) => {
				let n = Number::new(a, b, d, t, u).map_err(|_| bad())?;
				Control::number(id, label, if self.slider { n.slider() } else { n })
			}
			(Value::Choice(k), None, false) => Control::radio(id, self.choices, k).map_err(|_| bad())?,
			_ => return Err(bad()),
		};
		let mut setting = Setting::new(c.full_row(), self.phase);
		if let Some((k, b)) = self.when {
			setting = setting.when(k, b)
		}
		Ok((self.link, Item::new(setting, label)))
	}
}
pub struct Schema<S, K>(Vec<(K, &'static str, &'static str, Spec<S, K>)>);
impl<S, K> Default for Schema<S, K> {
	fn default() -> Self {
		Self(vec![])
	}
}
pub struct Bound<S, K> {
	pub root: Form<K>,
	pub workspace: Workspace<K>,
	pub state: State<S, K>,
}
impl<S: Clone, K: Copy + Eq> Schema<S, K> {
	pub fn page(mut self, page: K, category: &'static str, title: &'static str, fields: impl IntoIterator<Item = Spec<S, K>>) -> Self {
		self.0.extend(fields.into_iter().map(|f| (page, category, title, f)));
		self
	}
	pub fn build(self, s: S, save: Action<K>, cancel: Action<K>) -> Result<Bound<S, K>, Problem<K>> {
		let mut items = vec![];
		let mut links = vec![];
		for (page, cat, title, spec) in self.0 {
			let (link, item) = spec.build(&s)?;
			links.push((page, link));
			items.push((page, cat, title, item))
		}
		let actions = (save.id, cancel.id);
		let Screen { studio, root, workspace } = Studio::generate(items, save, cancel)?;
		let state = State {
			actions,
			studio,
			links,
			saved: s.clone(),
			draft: s,
			pending: None,
			revision: 0,
		};
		Ok(Bound { root, workspace, state })
	}
}
pub struct State<S, K> {
	pub(crate) actions: (K, K),
	studio: Studio<K>,
	links: Vec<(K, Link<S, K>)>,
	saved: S,
	draft: S,
	pending: Option<Arc<()>>,
	revision: u64,
}
#[derive(Clone)]
pub struct Ticket(Arc<()>);
/// A page save projects only that page onto the saved model.
#[must_use = "commit after persistence or abort with the ticket on failure"]
pub struct Transaction<S, K> {
	ticket: Ticket,
	before: S,
	after: S,
	changes: Vec<Difference<K>>,
}
impl<S, K> Transaction<S, K> {
	pub fn before(&self) -> &S {
		&self.before
	}
	pub fn after(&self) -> &S {
		&self.after
	}
	pub fn changes(&self) -> &[Difference<K>] {
		&self.changes
	}
	pub fn ticket(&self) -> Ticket {
		self.ticket.clone()
	}
}
impl<S: Clone, K: Copy + Eq> State<S, K> {
	pub fn actions(&self) -> (K, K) {
		self.actions
	}
	pub fn saved(&self) -> &S {
		&self.saved
	}
	pub fn draft(&self) -> &S {
		&self.draft
	}
	pub fn revision(&self) -> u64 {
		self.revision
	}
	pub fn studio(&self) -> &Studio<K> {
		&self.studio
	}
	pub fn pending(&self) -> bool {
		self.pending.is_some()
	}
	/// A numeric editor may hold incomplete text. Keep its last typed value
	/// until the next valid edit and always validate again before submission.
	pub fn input(&mut self, f: &mut Form<K>, out: Outcome<K>) -> Option<Apply> {
		// Slider release and keyboard stepping commit with Submit, while
		// ordinary text submission is not an edit.
		let out = match out {
			Outcome::Submit(id) if f.number(id).is_some() => Outcome::Changed(id),
			other => other,
		};
		let phase = self.studio.edited(f, out)?;
		let (Outcome::Changed(id) | Outcome::Toggled(id, _)) = out else {
			return None;
		};
		self.revision = self.revision.wrapping_add(1);
		let (_, l) = self.links.iter().find(|(_, l)| l.id == id)?;
		(l.set)(&mut self.draft, l.id, f.read_setting(id)?).then_some(phase)
	}
	/// Project changed fields only, preserving other editor histories and carets.
	pub fn update(&mut self, root: &mut Form<K>, w: &mut Workspace<K>, edit: impl FnOnce(&mut S)) -> Result<(), Problem<K>> {
		let mut next = self.draft.clone();
		edit(&mut next);
		let mut writes = vec![];
		let mut projected = self.draft.clone();
		for (page, l) in &self.links {
			let v = (l.get)(&next, l.id);
			if v == (l.get)(&self.draft, l.id) {
				continue;
			}
			let f = w.page(root, *page).ok_or(Problem::Missing(*page))?;
			if f.composing() || f.sliding().is_some() {
				return Err(Problem::Busy);
			}
			f.check_setting(l.id, &v)?;
			if !(l.set)(&mut projected, l.id, v.clone()) || (l.get)(&projected, l.id) != v {
				return Err(Problem::Invalid(l.id));
			}
			writes.push((*page, l.id, v));
		}
		for (page, id, v) in writes {
			let f = w.page_mut(root, page).unwrap();
			f.write_setting(id, &v)?;
			self.studio.panel(page).unwrap().refresh(f)
		}
		self.draft = projected;
		self.revision = self.revision.wrapping_add(1);
		Ok(())
	}
	pub fn revert(&mut self, root: &mut Form<K>, w: &mut Workspace<K>) -> Result<(), Problem<K>> {
		if self.pending() || root.sliding().is_some() {
			return Err(Problem::Busy);
		}
		self.studio.cancel(root, w)?;
		self.draft = self.saved.clone();
		self.revision = self.revision.wrapping_add(1);
		Ok(())
	}

	pub fn begin<T: Prepared>(
		&mut self,
		root: &mut Form<K>,
		host: &mut DialogHost<K, T>,
		page: Option<K>,
	) -> Result<Transaction<S, K>, Problem<K>> {
		if self.pending() || root.composing() || !root.is_active() || host.depth() != 0 {
			return Err(Problem::Busy);
		}
		if let Some(p) = page {
			let panel = self.studio.panel(p).ok_or(Problem::Missing(p))?;
			let f = host.workspace_mut().and_then(|w| w.page_mut(root, p)).ok_or(Problem::Missing(p))?;
			let active = f.is_active();
			f.set_active(true);
			panel.refresh(f);
			let valid = f.commit_numbers();
			let focus = f.focus();
			f.set_active(active);
			if !valid {
				if !active {
					host.select_tab(root, p);
				}
				return Err(Problem::Invalid(focus.unwrap_or(p)));
			}
		} else {
			self.studio.validate(root, host)?
		}
		let w = host.workspace().ok_or(Problem::Busy)?;
		let mut changes = self.studio.changes(root, w)?;
		let mut after = self.saved.clone();
		let mut validated = self.draft.clone();
		for (p, l) in &self.links {
			if page.is_some_and(|k| k != *p) {
				continue;
			}
			let v = w.page(root, *p).and_then(|f| f.read_setting(l.id)).ok_or(Problem::Missing(l.id))?;
			if !(l.set)(&mut after, l.id, v.clone()) || !(l.set)(&mut validated, l.id, v.clone()) || (l.get)(&after, l.id) != v {
				return Err(Problem::Invalid(l.id));
			}
		}
		if let Some(p) = page {
			changes.retain(|d| self.studio.panel(p).unwrap().phase(d.id).is_some())
		}
		self.draft = validated;
		let ticket = Ticket(Arc::new(()));
		self.pending = Some(ticket.0.clone());
		Ok(Transaction {
			ticket,
			before: self.saved.clone(),
			after,
			changes,
		})
	}
	/// Release the reservation on failure, including a failed worker launch.
	pub fn abort(&mut self, ticket: Ticket) -> Result<(), Problem<K>> {
		if !self.pending.as_ref().is_some_and(|p| Arc::ptr_eq(p, &ticket.0)) {
			return Err(Problem::Busy);
		}
		self.pending = None;
		Ok(())
	}
	/// After durable host success, advance the baseline to the submitted snapshot.
	/// New edits made while waiting remain dirty.
	pub fn commit(&mut self, tx: Transaction<S, K>) -> Result<(), Problem<K>> {
		self.abort(tx.ticket)?;
		self.studio.acknowledge(&tx.changes);
		self.saved = tx.after;
		Ok(())
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	#[derive(Clone, Default, Debug, PartialEq)]
	struct Model {
		first: bool,
		second: bool,
		name: String,
		gain: i64,
		hidden: bool,
	}
	fn sample() -> Bound<Model, u32> {
		Schema::default()
			.page(100, "", "A", [bind!(Model, first, 1, "A"), bind!(Model, name, 3, "Name")])
			.page(
				101,
				"",
				"B",
				[
					bind!(Model, second, 2, "B"),
					bind!(Model, gain, 4, "Gain")
						.range(0, 100, 1, Unit::new("%", 1, 0).unwrap())
						.slider()
						.when(2, true),
				],
			)
			.build(Model::default(), Action::new(91, "Save"), Action::new(92, "Cancel"))
			.unwrap()
	}
	#[test]
	fn placements_follow_identity_after_reordering() {
		type Rows = std::collections::BTreeMap<u32, bool>;
		let rows: Rows = (1..=128).map(|id| (id, false)).collect();
		let mut schema = Schema::default();
		for page in 0..8 {
			let fields = (1..=16).rev().map(|n| {
				Spec::new(
					page * 16 + n,
					"Allow preview builds",
					|s: &Rows, id| Value::Toggle(s[&id]),
					|s, id, v| s.get_mut(&id).is_some_and(|x| x.assign(v)),
				)
			});
			schema = schema.page(500 + page, "Library", "Channel", fields);
		}
		let Bound {
			mut root,
			mut state,
			workspace,
		} = schema.build(rows, Action::new(901, "Save"), Action::new(902, "Cancel")).unwrap();
		let mut h = DialogHost::<_, Plan>::default();
		h.install(workspace);
		assert_eq!(state.studio().jump(&mut root, &mut h, 101), Ok(None));
		let out = root.activate(101);
		state.input(&mut root, out);
		let tx = state.begin(&mut root, &mut h, None).unwrap();
		assert_eq!(tx.changes().len(), 1);
		assert_eq!(tx.changes()[0].id, 101);
		assert!(tx.after()[&101]);
		assert!(!tx.after()[&100]);
		state.commit(tx).unwrap();
	}
	#[test]
	fn numeric_submit_updates_revision_before_any_other_edit() {
		let Bound {
			mut root,
			mut state,
			workspace,
		} = sample();
		let mut h = DialogHost::<_, Plan>::default();
		h.install(workspace);
		assert!(h.select_tab(&mut root, 101));
		let toggle = root.activate(2);
		state.input(&mut root, toggle);
		assert!(root.focus_on(4));
		let before = state.revision();
		let out = root.key(Key::Up, false, false);
		assert_eq!(out, Outcome::Submit(4));
		assert_eq!(state.input(&mut root, out), Some(Apply::Save));
		assert_eq!(state.draft().gain, 1);
		assert_ne!(before, state.revision());
		root.preview_number(4, 0.53).unwrap();
		root.commit_number(4).unwrap();
		state.input(&mut root, Outcome::Submit(4));
		assert_eq!(state.draft().gain, 53);
	}
	#[test]
	fn scope_failure_retry_and_late_ack() {
		let Bound {
			mut root,
			mut state,
			workspace,
		} = sample();
		let mut h = DialogHost::<_, Plan>::default();
		h.install(workspace);
		let out = root.activate(1);
		assert_eq!(state.input(&mut root, out), Some(Apply::Save));
		state
			.update(&mut root, h.workspace_mut().unwrap(), |s| {
				s.second = true;
				s.gain = 80
			})
			.unwrap();
		let failed = state.begin(&mut root, &mut h, Some(101)).unwrap();
		assert!(state.begin(&mut root, &mut h, None).is_err());
		assert_eq!(state.revert(&mut root, h.workspace_mut().unwrap()), Err(Problem::Busy));
		assert!(!failed.after().first);
		assert_eq!(failed.changes().len(), 2);
		state.abort(failed.ticket()).unwrap();
		assert!(state.draft().first);
		assert_eq!(state.saved(), &Model::default());
		let retry = state.begin(&mut root, &mut h, Some(101)).unwrap();
		assert_eq!(state.commit(failed), Err(Problem::Busy));
		state.update(&mut root, h.workspace_mut().unwrap(), |s| s.gain = 50).unwrap();
		state.commit(retry).unwrap();
		assert_eq!(state.saved().gain, 80);
		assert_eq!(state.draft().gain, 50);
		assert_eq!(state.studio().changes(&root, h.workspace().unwrap()).unwrap().len(), 2);
		state.revert(&mut root, h.workspace_mut().unwrap()).unwrap();
		assert!(!state.draft().first);
		assert_eq!(root.checked(1), Some(false));
		assert!(h.select_tab(&mut root, 101));
		assert_eq!(root.field(4).unwrap().value(), "80");
		assert!(root.enabled(4));
	}
	#[test]
	fn preflight_and_preserve_unrelated_edits() {
		let Bound {
			mut root,
			mut state,
			mut workspace,
		} = sample();
		root.field_mut(3).unwrap().insert("作業").unwrap();
		state.input(&mut root, Outcome::Changed(3));
		assert_eq!(state.draft().name, "作業");
		assert_eq!(
			state.update(&mut root, &mut workspace, |s| {
				s.first = true;
				s.gain = 110
			}),
			Err(Problem::Invalid(4))
		);
		assert!(!state.draft().first);
		assert_eq!(root.checked(1), Some(false));
		state
			.update(&mut root, &mut workspace, |s| {
				s.first = true;
				s.hidden = true
			})
			.unwrap();
		assert!(root.field(3).unwrap().can_undo());
		assert!(!state.draft().hidden);
		assert_eq!(root.checked(1), Some(true));
	}
	#[test]
	fn invalid_data_on_other_page_does_not_block_partial_save() {
		let Bound {
			mut root,
			mut state,
			workspace,
		} = sample();
		let mut h = DialogHost::<_, Plan>::default();
		h.install(workspace);
		state
			.update(&mut root, h.workspace_mut().unwrap(), |s| {
				s.second = true;
				s.first = true
			})
			.unwrap();
		assert!(h.select_tab(&mut root, 101));
		root.field_mut(4).unwrap().clear();
		assert_eq!(state.input(&mut root, Outcome::Changed(4)), None);
		assert!(state.begin(&mut root, &mut h, None).is_err());
		let tx = state.begin(&mut root, &mut h, Some(100)).unwrap();
		state.commit(tx).unwrap();
		assert!(state.saved().first);
		assert!(!state.saved().second);
		assert_eq!(root.field(4).unwrap().value(), "");
	}
}
