//! Use in a DialogHost. Only an explicit submit/run can request execution.
//! The search field retains its editor, IME and undo history on refresh.
use crate::{
	Action, Choice, Control, Form, Input, Key, Outcome,
	commands::{Blocked, Catalog},
	dialog::Dialog,
};
use winit::keyboard::NamedKey;

pub struct Palette<K, A> {
	query: K,
	list: K,
	run: K,
	shown: Vec<(K, A)>,
}
impl<K: Copy + Eq, A: Clone + Eq> Palette<K, A> {
	/// The dialog id also identifies the search field in its private scope.
	pub fn open(
		catalog: &Catalog<K, A>,
		root: &Form<K>,
		title: &str,
		query: Input<K>,
		list: K,
		run: Action<K>,
	) -> Result<(Self, Dialog<K>), K> {
		let field = query.build();
		let mut p = Self {
			query: field.id,
			list,
			run: run.id,
			shown: vec![],
		};
		let results = Control::list(list, [], None, 6).unwrap_or_else(|_| unreachable!());
		let mut f = Form::new([field, results, run.build()])?;
		f.group_mut(list).unwrap().palette = true;
		f.focus_on(p.query);
		p.rebuild(catalog, root, &mut f, true);
		let mut d = Dialog::new(p.query, title, f);
		d.width = 560.;
		Ok((p, d))
	}
	/// Keep the old identity through reordering. A disappearance or changed
	/// argument disarms Enter until the user explicitly picks a new result.
	pub fn refresh(&mut self, catalog: &Catalog<K, A>, root: &Form<K>, f: &mut Form<K>) {
		self.rebuild(catalog, root, f, false)
	}
	fn rebuild(&mut self, catalog: &Catalog<K, A>, root: &Form<K>, f: &mut Form<K>, new_query: bool) {
		let old = f
			.selected(self.list)
			.and_then(|k| self.shown.iter().find(|(id, _)| *id == k))
			.cloned();
		self.shown.clear();
		let mut rows = vec![];
		for e in catalog.search(f.field(self.query).unwrap().value()) {
			let a = e.action(root);
			rows.push(Choice {
				id: a.id,
				label: a.label,
				enabled: a.enabled,
			});
			self.shown.push((a.id, e.args.clone()))
		}
		f.replace_choices(self.list, rows).unwrap_or_else(|_| unreachable!());
		let g = f.group_mut(self.list).unwrap();
		g.selected = None;
		if new_query {
			g.reset()
		} else if old
			.as_ref()
			.is_none_or(|v| !self.shown.contains(v) || g.cursor.is_none_or(|i| g.options[i].id != v.0))
		{
			g.reveal();
			f.set_enabled(self.run, false);
			f.focus_on(self.query);
			return;
		}
		g.selected = g.cursor.map(|i| g.options[i].id);
		let armed = g.cursor.is_some();
		f.set_enabled(self.run, armed);
		if f.focus().is_none() {
			f.focus_on(self.query);
		}
	}
	/// Pass unmodified forwarded arrow keys from the search field.
	pub fn navigate(&self, f: &mut Form<K>, key: NamedKey) -> bool {
		if !f.is_active() || f.composing() || f.focus() != Some(self.query) {
			return false;
		}
		let k = match key {
			NamedKey::ArrowUp => Key::Up,
			NamedKey::ArrowDown => Key::Down,
			_ => return false,
		};
		let g = f.group_mut(self.list).unwrap();
		if g.selected.is_none() {
			g.reset()
		} else {
			g.key(self.list, k, false);
		}
		g.selected = g.cursor.map(|i| g.options[i].id);
		let ready = g.cursor.is_some();
		f.set_enabled(self.run, ready);
		true
	}
	/// Route Input outcomes from the matching modal only. Revalidate through
	/// Catalog::resolve before performing the product operation.
	pub fn input<'a>(
		&mut self,
		catalog: &'a Catalog<K, A>,
		root: &Form<K>,
		f: &mut Form<K>,
		out: Outcome<K>,
	) -> Result<Option<K>, Blocked<'a>> {
		if !f.is_active() || f.composing() {
			return Ok(None);
		}
		match out {
			Outcome::Changed(id) if id == self.query => self.rebuild(catalog, root, f, true),
			Outcome::Changed(id) if id == self.list => {
				f.set_enabled(self.run, true);
			}
			Outcome::Submit(id) if id == self.query => return self.request(catalog, f),
			Outcome::Decided { list, .. } if list == self.list => return self.request(catalog, f),
			Outcome::Activate(id) if id == self.run => return self.request(catalog, f),
			_ => {}
		}
		Ok(None)
	}
	fn request<'a>(&self, catalog: &'a Catalog<K, A>, f: &Form<K>) -> Result<Option<K>, Blocked<'a>> {
		let Some(g) = f.group(self.list) else {
			return Err(Blocked::Missing);
		};
		let Some(k) = g.selected else { return Ok(None) };
		if !f.enabled(self.run) || !g.cursor.is_some_and(|i| g.range().contains(&i) && g.options[i].id == k) {
			return Err(Blocked::Stale);
		}
		catalog.resolve(k, |arg| self.shown.iter().any(|(id, a)| *id == k && a == arg))?;
		Ok(Some(k))
	}
}
