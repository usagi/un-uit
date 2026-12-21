//! A settings workspace with retained drafts. A page is identified by its
//! stable key. Category paths are presentation metadata, never storage keys.
use super::{Action, Form, Kind, Outcome};
use crate::{
	Editor,
	commands::{Catalog, Entry},
	dialog::DialogHost,
	settings::{Apply, BuildError, Setting, Settings},
	standard::Prepared,
	workspace::Workspace,
};
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value<K> {
	Text(String),
	Toggle(bool),
	Choice(Option<K>),
	#[cfg(feature = "numeric")]
	Ticks(i64),
	#[cfg(feature = "secret")]
	Secret(crate::SecretEdit),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
	Default,
	Parent,
	Explicit,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reset {
	Default,
	Inherit,
	Revert,
}
#[derive(Debug, PartialEq, Eq)]
pub enum Problem<K> {
	Empty,
	Build(BuildError<K>),
	Missing(K),
	Invalid(K),
	Busy,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Difference<K> {
	pub id: K,
	pub phase: Apply,
	pub saved: Option<Value<K>>,
	pub draft: Option<Value<K>>,
	pub effective: Value<K>,
	pub source: Source,
	pub default: Value<K>,
	pub parent: Option<Value<K>>,
	#[cfg(feature = "secret")]
	revision: Option<u64>,
}
pub struct Item<K> {
	transient: bool,
	setting: Setting<K>,
	label: String,
	aliases: String,
	default: Option<Value<K>>,
	parent: Option<Value<K>>,
	inherits: bool,
}
impl<K> Item<K> {
	/// The control carries the initial local value. Inherited controls instead
	/// display the supplied parent value or factory default.
	pub fn new(setting: Setting<K>, label: impl Into<String>) -> Self {
		Self {
			setting,
			transient: false,
			label: label.into(),
			aliases: String::new(),
			default: None,
			parent: None,
			inherits: false,
		}
	}
	/// Navigation, keymap selection and custom controls that have their own state.
	pub fn transient(mut self) -> Self {
		self.transient = true;
		self
	}
	pub fn aliases(mut self, aliases: impl Into<String>) -> Self {
		self.aliases = aliases.into();
		self
	}
	pub fn layers(mut self, default: Value<K>, parent: Option<Value<K>>, inherits: bool) -> Self {
		self.default = Some(default);
		self.parent = parent;
		self.inherits = inherits;
		self
	}
}
pub struct Page<K> {
	pub id: K,
	pub category: String,
	pub title: String,
	pub items: Vec<Item<K>>,
}
impl<K> Page<K> {
	pub fn new(id: K, category: impl Into<String>, title: impl Into<String>, items: impl IntoIterator<Item = Item<K>>) -> Self {
		Self {
			id,
			category: category.into(),
			title: title.into(),
			items: items.into_iter().collect(),
		}
	}
}
struct Layer<K> {
	id: K,
	page: K,
	default: Value<K>,
	parent: Option<Value<K>>,
	saved: Option<Value<K>>,
	inherits: bool,
	prerequisite: Option<K>,
}
impl<K> Layer<K> {
	fn inherited(&self) -> &Value<K> {
		self.parent.as_ref().unwrap_or(&self.default)
	}
}
pub struct Studio<K> {
	pages: Vec<(K, Settings<K>)>,
	layers: Vec<Layer<K>>,
	index: Catalog<K, K>,
}
pub struct Screen<K> {
	pub studio: Studio<K>,
	pub root: Form<K>,
	pub workspace: Workspace<K>,
}
impl<K: Copy + Eq> Form<K> {
	pub(crate) fn read_setting(&self, id: K) -> Option<Value<K>> {
		if let Some(f) = self.field(id) {
			#[cfg(feature = "secret")]
			if let Some(edit) = f.secret_edit() {
				return Some(Value::Secret(edit));
			}
			#[cfg(feature = "numeric")]
			if let Some(n) = self.number(id)
				&& let Ok(t) = n.parse(f.value())
			{
				return Some(Value::Ticks(t));
			}
			return Some(Value::Text(f.value().into()));
		}
		if let Some(v) = self.checked(id) {
			return Some(Value::Toggle(v));
		}
		self.group(id).map(|g| Value::Choice(g.selected))
	}
	// Check every destination before a batch revert. In particular a live
	// list may have lost its saved choice while another page was edited.
	pub(crate) fn check_setting(&self, id: K, v: &Value<K>) -> Result<(), Problem<K>> {
		let i = self.index(id).ok_or(Problem::Missing(id))?;
		let a = &self.controls[i];
		match (&a.kind, v) {
			(Kind::Toggle(_), Value::Toggle(_)) => Ok(()),
			(Kind::Button, Value::Choice(k))
				if self
					.group(id)
					.is_some_and(|g| k.is_none_or(|key| g.options.iter().any(|o| o.id == key))) =>
			{
				Ok(())
			}
			#[cfg(feature = "secret")]
			(Kind::Text(f), v) if f.is_secret() => {
				if matches!(v, Value::Secret(crate::SecretEdit::Keep)) {
					Ok(())
				} else {
					Err(Problem::Invalid(id))
				}
			}
			#[cfg(feature = "numeric")]
			(Kind::Text(_), v) if self.number(id).is_some() => {
				let n = self.number(id).unwrap();
				if let Value::Ticks(t) = v
					&& n.unit().format(*t).and_then(|s| n.parse(&s)) == Ok(*t)
				{
					Ok(())
				} else {
					Err(Problem::Invalid(id))
				}
			}
			(Kind::Text(_), Value::Text(text)) => Editor::new(text.clone()).map(|_| ()).map_err(|_| Problem::Invalid(id)),
			_ => Err(Problem::Invalid(id)),
		}
	}
	pub(crate) fn write_setting(&mut self, id: K, v: &Value<K>) -> Result<(), Problem<K>> {
		if self.composing() {
			return Err(Problem::Busy);
		}
		self.check_setting(id, v)?;
		let i = self.index(id).unwrap();
		let a = &mut self.controls[i];
		match (&mut a.kind, v) {
			(Kind::Toggle(x), Value::Toggle(value)) => *x = *value,
			(Kind::Button, Value::Choice(value)) => {
				let g = self.group_mut(id).unwrap();
				g.selected = *value;
				g.reset()
			}
			(Kind::Text(f), Value::Text(text)) => **f = crate::Field::new(Editor::new(text.clone()).unwrap(), f.capacity),
			#[cfg(feature = "numeric")]
			(Kind::Text(f), Value::Ticks(t)) => {
				a.spec.as_mut().unwrap().number.as_mut().unwrap().apply(f, *t);
				f.clear_history()
			}
			#[cfg(feature = "secret")]
			(Kind::Text(f), Value::Secret(_)) => {
				f.discard_secret();
			}
			_ => unreachable!("validated control kind"),
		}
		Ok(())
	}
}
impl<K: Copy + Eq> Studio<K> {
	/// Generate category and page order by first appearance, even when
	/// declarations originate in different modules. Page IDs are global.
	pub fn generate(
		items: impl IntoIterator<Item = (K, &'static str, &'static str, Item<K>)>,
		save: Action<K>,
		cancel: Action<K>,
	) -> Result<Screen<K>, Problem<K>> {
		let mut pages = Vec::<Page<K>>::new();
		for (id, category, title, item) in items {
			if let Some(p) = pages.iter_mut().find(|p| p.id == id) {
				if p.category != category || p.title != title {
					return Err(Problem::Build(BuildError::Duplicate(id)));
				}
				p.items.push(item);
			} else {
				let index = pages.iter().rposition(|p| p.category == category).map_or(pages.len(), |i| i + 1);
				pages.insert(index, Page::new(id, category, title, [item]));
			}
		}
		Self::build(pages, save, cancel)
	}
	pub fn build(pages: impl IntoIterator<Item = Page<K>>, save: Action<K>, cancel: Action<K>) -> Result<Screen<K>, Problem<K>> {
		let mut forms = vec![];
		let mut layers = Vec::<Layer<K>>::new();
		let mut entries = vec![];
		let mut panels = vec![];
		for p in pages {
			let title = if p.category.is_empty() {
				p.title
			} else {
				format!("{} / {}", p.category, p.title)
			};
			let mut controls = vec![];
			let mut config = vec![];
			for item in p.items {
				let s = item.setting;
				let id = s.control.id;
				let desc = s.control.spec.as_ref().map_or("", |v| v.caption.description);
				let help = s.help.as_ref().map_or("", |v| v.0.as_str());
				entries
					.push(Entry::new(id, format!("{title}   /   {}", item.label), p.id).aliases(format!("{} {desc} {help}", item.aliases)));
				if !item.transient {
					config.push((id, item.default, item.parent, item.inherits, s.condition.map(|c| c.0)));
				}
				controls.push(s)
			}
			let (panel, d) = Settings::dialog(p.id, &title, controls, save.clone(), cancel.clone()).map_err(Problem::Build)?;
			let mut f = d.form;
			for (id, default, parent, inherits, prerequisite) in config {
				// Product-specific action controls are searchable, without a value.
				let Some(initial) = f.read_setting(id) else { continue };
				#[cfg(feature = "secret")]
				if matches!(initial, Value::Secret(_))
					&& (initial != Value::Secret(crate::SecretEdit::Keep) || inherits || parent.is_some() || default.is_some())
				{
					return Err(Problem::Invalid(id));
				}
				if inherits && default.is_none() {
					return Err(Problem::Invalid(id));
				}
				let default = default.unwrap_or_else(|| initial.clone());
				f.check_setting(id, &default)?;
				if let Some(v) = &parent {
					f.check_setting(id, v)?
				}
				if inherits {
					f.write_setting(id, parent.as_ref().unwrap_or(&default))?
				} else {
					f.check_setting(id, &initial)?
				}
				layers.push(Layer {
					id,
					page: p.id,
					default,
					parent,
					saved: (!inherits).then_some(initial),
					inherits,
					prerequisite,
				});
			}
			panel.refresh(&mut f);
			if f.focus().is_none() {
				f.tab(false);
			}
			panels.push((p.id, panel));
			forms.push((p.id, title, f));
		}
		let mut iter = forms.into_iter();
		let (id, title, root) = iter.next().ok_or(Problem::Empty)?;
		let mut workspace = Workspace::new(id, title);
		let duplicate = |k| Problem::Build(BuildError::Duplicate(k));
		for (id, title, f) in iter {
			workspace.add_tab(id, title, f).map_err(duplicate)?
		}
		let index = Catalog::new(entries).map_err(duplicate)?;
		for (id, _) in &panels {
			if index.get(*id).is_some() || *id == save.id || *id == cancel.id {
				return Err(duplicate(*id));
			}
		}
		Ok(Screen {
			studio: Self {
				pages: panels,
				layers,
				index,
			},
			root,
			workspace,
		})
	}
	#[cfg(feature = "binding")]
	pub(crate) fn acknowledge(&mut self, changes: &[Difference<K>]) {
		for d in changes {
			self.layers
				.iter_mut()
				.find(|l| l.id == d.id)
				.expect("bound field")
				.saved
				.clone_from(&d.draft);
		}
	}
	pub fn catalog(&self) -> &Catalog<K, K> {
		&self.index
	}
	fn layer(&mut self, id: K) -> Result<&mut Layer<K>, Problem<K>> {
		self.layers.iter_mut().find(|l| l.id == id).ok_or(Problem::Missing(id))
	}
	pub fn panel(&self, id: K) -> Option<&Settings<K>> {
		self.pages.iter().find(|p| p.0 == id).map(|p| &p.1)
	}
	/// Feed committed edits, not focus transitions. Same-value overrides are
	/// explicit via pin even when an editor emits no change.
	pub fn edited(&mut self, f: &mut Form<K>, out: Outcome<K>) -> Option<Apply> {
		let (Outcome::Changed(id) | Outcome::Toggled(id, _)) = out else {
			return None;
		};
		let l = self.layer(id).ok()?;
		if !f.enabled(id) {
			return None;
		}
		l.inherits = false;
		let page = l.page;
		let panel = self.panel(page)?;
		panel.refresh(f);
		panel.phase(id)
	}
	pub fn pin(&mut self, id: K) -> Result<(), Problem<K>> {
		self.layer(id)?.inherits = false;
		Ok(())
	}
	/// Return the ID of a blocking prerequisite without silently changing it.
	pub fn jump<T: Prepared>(&self, root: &mut Form<K>, host: &mut DialogHost<K, T>, id: K) -> Result<Option<K>, Problem<K>> {
		let page = self.index.get(id).ok_or(Problem::Missing(id))?.args;
		if root.composing() || host.depth() != 0 {
			return Err(Problem::Busy);
		}
		if host.workspace().and_then(Workspace::active_tab) != Some(page) && !host.select_tab(root, page) {
			return Err(Problem::Busy);
		}
		root.reveal_focus();
		if root.focus_on(id) {
			return Ok(None);
		}
		let mut target = id;
		while let Some(parent) = self.layers.iter().find(|l| l.id == target).and_then(|l| l.prerequisite) {
			target = parent;
			if root.focus_on(target) {
				break;
			}
		}
		Ok(Some(target))
	}

	pub fn reset(&mut self, root: &mut Form<K>, w: &mut Workspace<K>, id: K, reset: Reset) -> Result<(), Problem<K>> {
		let l = self.layer(id)?;
		let page = l.page;
		let f = w.page_mut(root, page).ok_or(Problem::Missing(page))?;
		#[cfg(feature = "secret")]
		if reset == Reset::Inherit && matches!(l.default, Value::Secret(_)) {
			return Err(Problem::Invalid(id));
		}
		let local = match reset {
			Reset::Inherit => None,
			Reset::Default => Some(&l.default),
			Reset::Revert => l.saved.as_ref(),
		};
		f.write_setting(id, local.unwrap_or_else(|| l.inherited()))?;
		l.inherits = local.is_none();
		self.panel(page).unwrap().refresh(f);
		Ok(())
	}
	pub fn parent(&mut self, root: &mut Form<K>, w: &mut Workspace<K>, id: K, next: Option<Value<K>>) -> Result<(), Problem<K>> {
		let l = self.layer(id)?;
		let page = l.page;
		let f = w.page_mut(root, page).ok_or(Problem::Missing(page))?;
		#[cfg(feature = "secret")]
		if matches!(l.default, Value::Secret(_)) {
			return Err(Problem::Invalid(id));
		}
		let value = next.as_ref().unwrap_or(&l.default);
		if l.inherits {
			f.write_setting(id, value)?
		} else {
			f.check_setting(id, value)?
		}
		l.parent = next;
		self.panel(page).unwrap().refresh(f);
		Ok(())
	}
	pub fn values(&self, root: &Form<K>, w: &Workspace<K>) -> Result<Vec<Difference<K>>, Problem<K>> {
		self.layers
			.iter()
			.map(|l| {
				let f = w.page(root, l.page).ok_or(Problem::Missing(l.page))?;
				let effective = f.read_setting(l.id).ok_or(Problem::Missing(l.id))?;
				let source = if !l.inherits {
					Source::Explicit
				} else if l.parent.is_some() {
					Source::Parent
				} else {
					Source::Default
				};
				Ok(Difference {
					id: l.id,
					#[cfg(feature = "secret")]
					revision: f.field(l.id).and_then(|f| f.secret.as_ref()).map(|s| s.revision),
					phase: self.panel(l.page).unwrap().phase(l.id).unwrap(),
					saved: l.saved.clone(),
					draft: (!l.inherits).then(|| effective.clone()),
					effective,
					source,
					default: l.default.clone(),
					parent: l.parent.clone(),
				})
			})
			.collect()
	}
	pub fn changes(&self, root: &Form<K>, w: &Workspace<K>) -> Result<Vec<Difference<K>>, Problem<K>> {
		let mut v = self.values(root, w)?;
		v.retain(|d| d.saved != d.draft);
		Ok(v)
	}
	pub fn cancel(&mut self, root: &mut Form<K>, w: &mut Workspace<K>) -> Result<(), Problem<K>> {
		if root.composing() {
			return Err(Problem::Busy);
		}
		for l in &self.layers {
			let f = w.page(root, l.page).ok_or(Problem::Missing(l.page))?;
			f.check_setting(l.id, l.saved.as_ref().unwrap_or_else(|| l.inherited()))?;
		}
		for i in 0..self.layers.len() {
			self.reset(root, w, self.layers[i].id, Reset::Revert)?
		}
		Ok(())
	}
	/// Validate all pages before persistence. On failure switch to the first
	/// invalid page. A successful check alone does not advance the baseline.
	pub fn validate<T: Prepared>(&self, root: &mut Form<K>, host: &mut DialogHost<K, T>) -> Result<(), Problem<K>> {
		if root.composing() || host.depth() != 0 || !root.is_active() {
			return Err(Problem::Busy);
		}
		for (page, panel) in &self.pages {
			let f = host
				.workspace_mut()
				.and_then(|w| w.page_mut(root, *page))
				.ok_or(Problem::Missing(*page))?;
			let active = f.is_active();
			f.set_active(true);
			panel.refresh(f);
			#[cfg(feature = "numeric")]
			let valid = f.commit_numbers();
			#[cfg(not(feature = "numeric"))]
			let valid = f.check();
			let focus = f.focus();
			f.set_active(active);
			if !valid {
				if host.workspace().and_then(Workspace::active_tab) != Some(*page) && !host.select_tab(root, *page) {
					return Err(Problem::Busy);
				}
				return Err(Problem::Invalid(focus.unwrap_or(*page)));
			}
		}
		Ok(())
	}
	/// Acknowledge only the exact snapshot saved by the host. For async
	/// writes the host must keep editing locked until credentials are consumed.
	pub fn accept(&mut self, root: &mut Form<K>, w: &mut Workspace<K>, saved: &[Difference<K>]) -> Result<(), Problem<K>> {
		if root.composing() || self.changes(root, w)? != saved {
			return Err(Problem::Busy);
		}
		for diff in saved {
			let l = self.layer(diff.id)?;
			#[cfg(feature = "secret")]
			if matches!(diff.effective, Value::Secret(_)) {
				let f = w.page_mut(root, l.page).ok_or(Problem::Missing(l.page))?;
				f.field_mut(l.id).ok_or(Problem::Missing(l.id))?.discard_secret();
				continue;
			}
			l.saved.clone_from(&diff.draft);
		}
		Ok(())
	}
}
