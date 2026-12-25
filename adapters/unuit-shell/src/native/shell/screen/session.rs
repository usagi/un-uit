//! One model and event loop for independent native windows and retained pages.
use super::*;
/// Window and page IDs. Control IDs are local to a page.
pub type Site = (Id, Id);
/// Borrowed for a single transaction. No Debug or automatic serialization.
#[derive(Clone, Copy, PartialEq)]
pub enum Data<'a> {
	Number(i64),
	Flag(bool),
	Row(Option<Id>),
	Text(&'a str),
}
/// The first page is the home page. Other pages remain mounted when hidden.
pub struct Window {
	id: Id,
	options: Options<Id>,
	pages: Vec<(Id, f32, Screen)>,
}
impl Window {
	pub fn new(id: Id, options: Options<Id>, home: Id, height: f32, screen: Screen) -> Self {
		Self {
			id,
			options,
			pages: vec![(home, height, screen)],
		}
	}
	pub fn page(mut self, id: Id, height: f32, screen: Screen) -> Self {
		self.pages.push((id, height, screen));
		self
	}
	fn mount<A: Application>(self, state: &mut State<A>) -> Result<WindowSpec<State<A>, Id>> {
		let mut pages = self
			.pages
			.into_iter()
			.map(|(id, h, screen)| {
				let (panel, page) = screen.mount::<A>(self.options.style, h, id);
				if state.panels.insert((self.id, id), panel).is_some() {
					return Err(format!("duplicate page {}:{id}", self.id).into());
				}
				Ok(page)
			})
			.collect::<Result<Vec<_>>>()?
			.into_iter();
		let mut window = WindowSpec::new(self.id, self.options, pages.next().unwrap());
		for p in pages {
			window = window.page(p)
		}
		Ok(window)
	}
}
pub struct Session {
	main: Window,
	children: Vec<Window>,
}
impl Session {
	pub fn new(main: Window) -> Self {
		Self { main, children: vec![] }
	}
	pub fn window(mut self, child: Window) -> Self {
		self.children.push(child);
		self
	}
	fn desktop<A: Application>(self, app: A) -> Result<Desktop<State<A>, Id>> {
		let mut state = State {
			app,
			changes: Changes::default(),
			panels: BTreeMap::new(),
		};
		let home = self.main.mount(&mut state)?;
		let mut desktop = Desktop::new(state, home);
		for child in self.children {
			let window = child.mount(&mut desktop.model)?;
			desktop = desktop.window(window);
		}
		if A::DIFFERENTIAL {
			index(&mut desktop);
		}
		desktop.model.changes.all = true;
		sync(&mut desktop)?;
		Ok(desktop)
	}
	pub fn run<A: Application>(self, app: A) -> Result<A> {
		let fonts = app.fonts()?;
		Ok(self
			.desktop(app)?
			.with_fonts(fonts)
			.run_page(sample::<A>, |desktop, i, signal, reply| {
				#[cfg(feature = "live")]
				if desktop.model.changes.project.is_some() && matches!(signal, Signal::Message(_)) {
					let list = &mut desktop.model.changes.visible;
					list.clear();
					for w in desktop
						.windows
						.iter()
						.filter(|w| w.visible && !w.present.occluded && w.present.output.is_some())
					{
						let site = (w.id, w.pages[w.index()].id);
						if let Some(layout) = &w.layers.layout {
							for v in &desktop.model.panels[&site].plan.views {
								if layout
									.layers
									.iter()
									.any(|l| l.id == HEADER + v.id && l.visible().w > 0. && l.visible().h > 0.)
								{
									list.push((site, v.id, v.binding.key))
								}
							}
						}
					}
				}
				let w = &mut desktop.windows[i];
				let j = w.index();
				let page = &mut w.pages[j];
				let site = (w.id, page.id);
				let state = &mut desktop.model;
				let plan = &mut state.panels.get_mut(&site).unwrap().plan;
				let Some(event) = plan.route(&page.panes, signal) else {
					if !state.changes.retry.is_empty() {
						sync(desktop)?;
						return Ok(Effect::Changed);
					}
					return Ok(Effect::Keep);
				};
				if let Event::Changed {
					id,
					key: Some(key),
					outcome: Outcome::Submit(_) | Outcome::Changed(_) | Outcome::Toggled(..),
				} = &event
				{
					state.changes.mark(key);
					let binding = plan.registry.find(key)?;
					let key = plan.registry.model(binding);
					state.changes.mark(key);
					let f = page.panes.get(binding.group).ok_or("missing bound pane")?;
					if state.app.read(site, key).is_some_and(|v| v != read(f, *id))
						&& !f.composing()
						&& f.number(*id)
							.is_none_or(|n| matches!(n.change(), unuit_ui::NumberChange::Committed(_)))
					{
						state.app.write(site, key, read(f, *id))?;
					}
				}
				#[cfg(feature = "live")]
				let revision = plan.design.as_ref().map(|d| d.1);
				let mut ui = Ui {
					#[cfg(feature = "live")]
					groups: &mut plan.groups,
					#[cfg(feature = "live")]
					design: &mut plan.design,
					changes: &mut state.changes,
					site,
					deck: &mut page.panes,
					registry: &mut plan.registry,
					views: &mut plan.views,
					effect: Effect::Changed,
				};
				#[cfg(feature = "live")]
				let route = match &event {
					Event::Command { id, target: None, .. } => ui.registry.navigation.iter().find(|a| a.0 == *id).copied(),
					_ => None,
				};
				#[cfg(not(feature = "live"))]
				let route: Option<(Id, Destination)> = None;
				if let Some((id, to)) = route {
					if state.app.allow_preview_navigation(site, id, to) {
						match to {
							Destination::Window((w, _)) => ui.open(w),
							Destination::Page(p) => ui.push(p),
						}
					}
				} else {
					state.app.event(event, &mut ui, reply)?;
				}
				let effect = ui.effect;
				#[cfg(feature = "live")]
				if revision != plan.design.as_ref().map(|d| d.1) {
					page.tabs = plan.tab_ids().collect();
				}
				#[cfg(feature = "live")]
				if let Some(batch) = state.changes.batch.take() {
					let placement = batch.placement;
					let ok = matches!(effect, Effect::Changed) && (placement.is_none() || i == 0) && apply_batch(desktop, &batch).is_ok();
					batch.finish(ok);
					if ok && let Some((id, false)) = placement {
						sync(desktop)?;
						return Ok(Effect::Open(id));
					}
				}
				if !matches!(effect, Effect::Quit) {
					sync(desktop)?;
					if !matches!(effect, Effect::Changed) {
						for w in &mut desktop.windows {
							if w.visible {
								w.arrange(&desktop.model)?
							}
						}
					}
				}
				Ok(effect)
			})?
			.app)
	}
}

#[cfg(feature = "live")]
fn apply_batch<A: Application>(desktop: &mut Desktop<State<A>, Id>, batch: &preview::Batch) -> std::result::Result<(), String> {
	if !desktop
		.model
		.changes
		.project
		.as_ref()
		.is_some_and(|key| std::sync::Arc::ptr_eq(key, &batch.key))
	{
		return Err("expired workspace".into());
	}
	let mut cursor = desktop.model.changes.next_instance;
	let mut patches = Vec::new();
	let mut routes = Vec::new();
	if batch.docs.len() != desktop.model.panels.len() {
		return Err("incomplete project".into());
	}
	for (&site, source) in &batch.docs {
		let plan = &desktop.model.panels.get(&site).ok_or("unknown site")?.plan;
		let live = plan.design.as_ref().ok_or("not live")?;
		let w = desktop.windows.iter().position(|w| w.id == site.0).ok_or("unknown window")?;
		let window = &desktop.windows[w];
		let p = window.pages.iter().position(|p| p.id == site.1).ok_or("unknown page")?;
		if window.scrubbing.is_some()
			|| window.layers.press.is_some()
			|| window.pointer.press.is_some()
			|| window.pages[p].panes.blocks_reload()
		{
			return Err("operation in progress".into());
		}
		let patch = live.prepare(source)?;
		for (id, path) in &patch.destinations {
			if !batch.workspace || !plan.registry.routes.iter().any(|r| r.id == *id && r.target.is_none()) {
				return Err("not a workspace action".into());
			}
			let to = if path.is_empty() {
				if !plan.registry.navigation.iter().any(|r| r.0 == *id) {
					return Err("compiled route cannot be removed".into());
				}
				None
			} else {
				let target = if let Some(page) = path.strip_prefix("page:").and_then(|p| p.parse().ok()) {
					if site.1 == page || !batch.docs.contains_key(&(site.0, page)) {
						return Err("invalid preview page".into());
					}
					Destination::Page(page)
				} else {
					let (w, p) = path
						.strip_prefix("window:")
						.and_then(|s| s.split_once(':'))
						.ok_or("invalid window")?;
					let child = (w.parse().map_err(|_| "window")?, p.parse().map_err(|_| "page")?);
					if child.0 == site.0 || !desktop.windows.iter().skip(1).any(|v| v.id == child.0 && v.pages[0].id == child.1) {
						return Err("invalid window entry".into());
					}
					Destination::Window(child)
				};
				if !desktop.model.app.allow_preview_navigation(site, *id, target) {
					return Err("preview action not allowed".into());
				}
				Some(target)
			};
			routes.push((site, *id, to));
		}

		verify(
			(&plan.groups, &plan.registry, &plan.views),
			&window.pages[p].panes,
			&patch,
			&mut cursor,
		)?;
		patches.push((site, w, p, patch, live.1.checked_add(1).ok_or("revision overflow")?));
	}
	// Commit only after all documents and the window transfer have passed preflight.
	if let Some((id, join)) = batch.placement {
		let k = desktop.windows.iter().position(|w| w.id == id).ok_or("unknown window")?;
		if k == 0 || desktop.windows[k].generation == u64::MAX || !desktop.transfer_screen(k, join) {
			return Err("window transfer refused".into());
		}
		desktop.windows[k].generation += 1;
	}
	for (site, id, to) in routes {
		let map = &mut desktop.model.panels.get_mut(&site).unwrap().plan.registry.navigation;
		map.retain(|v| v.0 != id);
		if let Some(to) = to {
			map.push((id, to))
		}
	}
	for (site, w, p, patch, seq) in patches {
		desktop.model.changes.reindex |= !patch.retarget.is_empty() || !patch.models.is_empty() || !patch.events.is_empty();
		let plan = &mut desktop.model.panels.get_mut(&site).unwrap().plan;
		commit(
			(&mut plan.groups, &mut plan.registry),
			&mut plan.views,
			&mut desktop.windows[w].pages[p].panes,
			plan.design.as_mut().unwrap(),
			patch,
			seq,
			&mut desktop.model.changes.next_instance,
		);
		desktop.windows[w].pages[p].tabs = plan.tab_ids().collect();
	}
	Ok(())
}
fn read(f: &Form<Id>, id: Id) -> Data<'_> {
	#[cfg(feature = "data")]
	if f.editing(id).is_some() {
		return Data::Row(f.selected(id));
	}
	if let Some(n) = f.number(id) {
		Data::Number(n.value())
	} else if let Some(on) = f.checked(id) {
		Data::Flag(on)
	} else if let Some(field) = f.field(id) {
		Data::Text(field.value())
	} else {
		Data::Row(f.selected(id))
	}
}

#[derive(Clone, Copy)]
pub enum Dependency {
	Field(Name),
	Command(Id, Name),
	View(Id, Name),
}
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Sink {
	Field(usize),
	Command(usize),
	View(usize),
}
type Address = (usize, usize, Sink);
#[derive(Default)]
pub(super) struct Changes {
	#[cfg(any(feature = "repeat", feature = "live"))]
	pub(super) next_instance: u32,
	#[cfg(feature = "live")]
	pub(super) project: Option<std::sync::Arc<()>>,
	#[cfg(feature = "live")]
	pub(super) batch: Option<preview::Batch>,
	#[cfg(feature = "live")]
	pub(super) reindex: bool,
	#[cfg(feature = "live")]
	pub(super) visible: Vec<(Site, Id, Name)>,
	pub(super) all: bool,
	by_key: BTreeMap<Name, Vec<Address>>,
	pending: Vec<Address>,
	retry: Vec<Name>,
}
impl Changes {
	pub(super) fn mark(&mut self, key: Name) {
		if let Some(list) = self.by_key.get(key) {
			self.pending.extend_from_slice(list)
		}
	}
}
fn index<A: Application>(d: &mut Desktop<State<A>, Id>) {
	let s = &mut d.model;
	for (wi, w) in d.windows.iter().enumerate() {
		for (pi, p) in w.pages.iter().enumerate() {
			let site = (w.id, p.id);
			let plan = &s.panels[&site].plan;
			let mut add = |id: Id, sink, output, base: Option<Binding>| {
				let mut push = |k| s.changes.by_key.entry(k).or_default().push((wi, pi, sink));
				if let Some(b) = base {
					push(b.key);
					let k = plan.registry.model(b);
					if k != b.key {
						push(k)
					}
				}
				for &k in A::dependencies(site, output) {
					push(k)
				}
				let declared = A::declared_dependencies(site, output);
				#[cfg(feature = "live")]
				if let Some((_, keys)) = plan.registry.events.iter().find(|v| v.0 == id) {
					for key in keys.split(',').filter(|k| !k.is_empty()) {
						if let Some(k) = declared
							.iter()
							.copied()
							.find(|v| *v == key)
							.or_else(|| plan.registry.find(key).ok().map(|b| b.key))
						{
							push(k)
						}
					}
					return;
				}
				#[cfg(not(feature = "live"))]
				let _ = id;
				for &k in declared {
					push(k)
				}
			};
			for (i, b) in plan.registry.bindings.iter().enumerate() {
				add(b.id, Sink::Field(i), Dependency::Field(b.key), Some(*b))
			}
			for (i, r) in plan.registry.routes.iter().enumerate() {
				add(r.id, Sink::Command(i), Dependency::Command(r.id, r.name), r.target)
			}
			for (i, v) in plan.views.iter().enumerate() {
				add(v.id, Sink::View(i), Dependency::View(v.id, v.binding.key), Some(v.binding))
			}
		}
	}
}
fn sync<A: Application>(d: &mut Desktop<State<A>, Id>) -> Result<()> {
	#[cfg(feature = "live")]
	if std::mem::take(&mut d.model.changes.reindex) {
		d.model.changes.by_key.clear();
		if A::DIFFERENTIAL {
			index(d)
		}
		d.model.changes.all = true;
	}
	let s = &mut d.model;
	let c = &mut s.changes;
	if !A::DIFFERENTIAL || std::mem::take(&mut c.all) {
		c.pending.clear();
		c.retry.clear();
		for (wi, w) in d.windows.iter().enumerate() {
			for (pi, p) in w.pages.iter().enumerate() {
				let plan = &s.panels[&(w.id, p.id)].plan;
				c.pending
					.extend((0..plan.registry.bindings.len()).map(|i| (wi, pi, Sink::Field(i))));
				c.pending
					.extend((0..plan.registry.routes.len()).map(|i| (wi, pi, Sink::Command(i))));
				c.pending.extend((0..plan.views.len()).map(|i| (wi, pi, Sink::View(i))));
			}
		}
	} else {
		for k in c.retry.drain(..) {
			c.pending.extend_from_slice(&c.by_key[k]);
		}
		c.pending.sort_unstable();
		c.pending.dedup();
	}
	for (wi, pi, sink) in c.pending.drain(..) {
		let w = &mut d.windows[wi];
		let page = &mut w.pages[pi];
		let site = (w.id, page.id);
		let plan = &mut s.panels.get_mut(&site).unwrap().plan;
		match sink {
			Sink::Field(i) => {
				let b = plan.registry.bindings[i];
				if let Some(value) = s.app.read(site, plan.registry.model(b))
					&& !project(&mut page.panes, b, value).map_err(|e| format!("window {} page {} field {}: {e}", site.0, site.1, b.key))?
					&& A::DIFFERENTIAL
					&& !c.retry.contains(&b.key)
				{
					c.retry.push(b.key);
				}
			}
			Sink::Command(i) => {
				let r = &plan.registry.routes[i];
				if let Some(on) = s.app.command_enabled(site, r.id, r.name) {
					let f = page.panes.get(r.group).unwrap();
					#[cfg(feature = "repeat")]
					let f = unuit_ui::__shell::prototype(f);
					if f.enabled(r.id) != on {
						let form = page.panes.edit(r.group).unwrap();
						#[cfg(feature = "repeat")]
						unuit_ui::__shell::enable_slot(form, r.id, on);
						#[cfg(not(feature = "repeat"))]
						form.set_enabled(r.id, on);
					}
				}
			}
			Sink::View(i) => {
				let v = &mut plan.views[i];
				let revision = s.app.view_revision(site, v.binding.key);
				v.sync(&page.panes, revision);
			}
		}
	}
	Ok(())
}
fn project(deck: &mut panes::Deck<Id>, b: Binding, value: Data<'_>) -> Result<bool> {
	let f = deck.get(b.group).ok_or("missing pane")?;
	let id = b.id;
	let current = read(f, id);
	if std::mem::discriminant(&current) != std::mem::discriminant(&value) {
		return Err("model type mismatch".into());
	}
	if current == value {
		return Ok(true);
	}
	#[cfg(feature = "data")]
	if f.editing(id).is_some() {
		return Ok(false);
	}
	if f.composing()
		|| f.number(id)
			.is_some_and(|n| matches!(n.change(), unuit_ui::NumberChange::Draft | unuit_ui::NumberChange::Sliding(_)))
		|| matches!(value, Data::Text(_)) && f.active_focus() == Some(id)
	{
		return Ok(false);
	}
	let f = deck.edit(b.group).unwrap();
	match value {
		Data::Number(n) => {
			unuit_ui::__shell::load_number(f, id, n).map_err(|e| format!("{e:?}"))?;
			// A projected value is not an undoable edit in the new transaction.
			f.field_mut(id).unwrap().clear_history();
		}
		Data::Flag(on) => {
			if !unuit_ui::__shell::load_flag(f, id, on) {
				return Err("not a flag".into());
			}
		}
		Data::Row(key) => {
			if !unuit_ui::__shell::load_row(f, id, key) {
				return Err("row unavailable".into());
			}
		}
		Data::Text(text) => {
			let field = f.field_mut(id).ok_or("missing text")?;
			unuit_ui::Editor::new(text.into()).map_err(|_| "invalid text")?;
			field.clear();
			field.insert(text).map_err(|_| "invalid text")?;
			field.clear_history()
		}
	}
	Ok(true)
}

/// A retained child window or a page pushed in the current window.
#[derive(Clone, Copy)]
pub enum Destination {
	Window(Site),
	Page(Id),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogError {
	AlreadyOpen,
	WrongSite,
	Closed,
	Conflict,
	Busy,
	Invalid(Id),
	Rejected,
}
/// Product-owned edit scope. V identifies the exact target and its revision.
/// No automatic persistence, replay or restoration of a stale snapshot.
pub struct EditDialog<T, V> {
	pending: Option<(Request, T)>,
	active: Option<(Site, bool, V, T)>,
}
impl<T, V> Default for EditDialog<T, V> {
	fn default() -> Self {
		Self {
			active: None,
			pending: None,
		}
	}
}
impl<T, V: Eq> EditDialog<T, V> {
	pub fn begin(&mut self, ui: &mut Ui<'_>, dest: Destination, version: V, draft: T) -> std::result::Result<(), DialogError> {
		if self.active.is_some() {
			return Err(DialogError::AlreadyOpen);
		}
		if ui.deck.composing() {
			return Err(DialogError::Busy);
		}
		let site = match dest {
			Destination::Page(page) if page != ui.site.1 => {
				ui.push(page);
				(ui.site.0, page)
			}
			Destination::Window(site) if site.0 != ui.site.0 => {
				ui.open(site.0);
				site
			}
			_ => return Err(DialogError::WrongSite),
		};
		self.active = Some((site, site.0 != ui.site.0, version, draft));
		ui.resync();
		Ok(())
	}
	pub fn draft(&self, site: Site) -> Option<&T> {
		self.active.as_ref().filter(|a| a.0 == site).map(|a| &a.3)
	}
	pub fn draft_mut(&mut self, site: Site) -> Option<&mut T> {
		self.active.as_mut().filter(|a| a.0 == site).map(|a| &mut a.3)
	}
	pub fn version(&self) -> Option<&V> {
		self.active.as_ref().map(|a| &a.2)
	}
	fn check(&self, ui: &Ui<'_>) -> std::result::Result<(), DialogError> {
		match &self.active {
			None => Err(DialogError::Closed),
			Some(a) if a.0 != ui.site => Err(DialogError::WrongSite),
			_ => Ok(()),
		}
	}
	/// Use on Escape and CloseRequested. The product's latest committed model
	/// becomes authoritative again, including after a concurrent change.
	pub fn cancel(&mut self, ui: &mut Ui<'_>) -> std::result::Result<(), DialogError> {
		self.check(ui)?;
		self.finish(ui);
		Ok(())
	}
	fn finish(&mut self, ui: &mut Ui<'_>) {
		self.pending = None;
		let (_, child, ..) = self.active.take().unwrap();
		for b in &ui.registry.bindings {
			let f = ui.deck.edit(b.group).unwrap();
			f.clear_focus();
			if f.number(b.id).is_some() {
				f.cancel_number(b.id).expect("numeric control");
			}
			if let Some(field) = f.field_mut(b.id) {
				field.clear_history();
				field.clear_issue();
			}
		}
		ui.resync();
		if child { ui.close() } else { ui.back() }
	}
	/// Recheck identity at submission. Fold pending numeric text through the
	/// generated writer. Only a successful apply consumes the transaction.
	pub fn commit(
		&mut self,
		ui: &mut Ui<'_>,
		current: &V,
		write: fn(&mut T, &str, Data<'_>) -> Result<()>,
		apply: impl FnOnce(&T) -> bool,
	) -> std::result::Result<(), DialogError>
	where
		T: Clone,
	{
		if self.pending.is_some() {
			return Err(DialogError::Busy);
		}
		let candidate = self.candidate(ui, current, write)?;
		if !apply(&candidate) {
			return Err(DialogError::Rejected);
		}
		self.finish(ui);
		Ok(())
	}
	pub fn pending(&self) -> bool {
		self.pending.is_some()
	}
	/// The caller sends the snapshot with its version to a worker. A worker
	/// touching persistent state must enforce the version at the write boundary.
	pub fn submit(
		&mut self,
		ui: &Ui<'_>,
		current: &V,
		write: fn(&mut T, &str, Data<'_>) -> Result<()>,
	) -> std::result::Result<(Request, T), DialogError>
	where
		T: Clone,
	{
		if self.pending() {
			return Err(DialogError::Busy);
		}
		let candidate = self.candidate(ui, current, write)?;
		let request = Request::new();
		self.pending = Some((request.clone(), candidate.clone()));
		Ok((request, candidate))
	}
	/// None means the worker failed. On success supply the new revision.
	/// Publish only the acknowledged snapshot. A newer draft stays open.
	pub fn complete(
		&mut self,
		ui: &mut Ui<'_>,
		request: &Request,
		current: &V,
		next: Option<V>,
		write: fn(&mut T, &str, Data<'_>) -> Result<()>,
		publish: impl FnOnce(&T),
	) -> std::result::Result<Completion, DialogError>
	where
		T: Clone + PartialEq,
	{
		if self.pending.as_ref().is_none_or(|(r, _)| r != request) {
			return Ok(Completion::Stale);
		}
		self.check(ui)?;
		let (_, sent) = self.pending.take().unwrap();
		if self.version() != Some(current) {
			return Err(DialogError::Conflict);
		}
		let Some(next) = next else { return Ok(Completion::Failed) };
		let unchanged = self.candidate(ui, current, write).is_ok_and(|v| v == sent);
		publish(&sent);
		if unchanged {
			self.finish(ui);
			Ok(Completion::Closed)
		} else {
			self.active.as_mut().unwrap().2 = next;
			ui.resync();
			Ok(Completion::Editing)
		}
	}
	fn candidate(&self, ui: &Ui<'_>, current: &V, write: fn(&mut T, &str, Data<'_>) -> Result<()>) -> std::result::Result<T, DialogError>
	where
		T: Clone,
	{
		self.check(ui)?;
		let (_, _, version, draft) = self.active.as_ref().unwrap();
		if current != version {
			return Err(DialogError::Conflict);
		}
		if ui.deck.composing() {
			return Err(DialogError::Busy);
		}
		let mut candidate = draft.clone();
		for b in &ui.registry.bindings {
			let f = ui.deck.get(b.group).unwrap();
			if !f.enabled(b.id) {
				continue;
			}
			if let Some(n) = f.number(b.id) {
				match n.change() {
					unuit_ui::NumberChange::Sliding(_) => return Err(DialogError::Busy),
					unuit_ui::NumberChange::Draft => {
						let value = n.parse(f.field(b.id).unwrap().value()).map_err(|_| DialogError::Invalid(b.id))?;
						write(&mut candidate, b.key, Data::Number(value)).map_err(|_| DialogError::Invalid(b.id))?;
					}
					_ => (),
				}
			}
		}
		Ok(candidate)
	}
}
/// Opaque identity shared with a worker. Never serialized or reused.
#[derive(Clone)]
pub struct Request(std::sync::Arc<()>);
impl Request {
	fn new() -> Self {
		Self(std::sync::Arc::new(()))
	}
}
impl PartialEq for Request {
	fn eq(&self, other: &Self) -> bool {
		std::sync::Arc::ptr_eq(&self.0, &other.0)
	}
}
impl Eq for Request {}
#[derive(Debug, PartialEq, Eq)]
pub enum Completion {
	Stale,
	Failed,
	Editing,
	Closed,
}
/// Latest request wins, scoped to one source (including its revision).
#[derive(Default)]
pub struct Requests(Option<Request>);
impl Requests {
	pub fn start(&mut self) -> Request {
		let r = Request::new();
		self.0 = Some(r.clone());
		r
	}
	pub fn cancel(&mut self) {
		self.0 = None
	}
	pub fn accept(&mut self, r: &Request) -> bool {
		if self.0.as_ref() != Some(r) {
			return false;
		}
		self.cancel();
		true
	}
}
#[cfg(feature = "data")]
pub trait TableRow {
	fn record(&self) -> unuit_ui::Record<Id>;
}
#[cfg(feature = "data")]
pub trait TreeRow {
	fn node(&self) -> unuit_ui::Node<Id>;
}
#[cfg(feature = "data")]
impl Ui<'_> {
	/// A complete ordered snapshot. Stable IDs, column counts and tree depths
	/// are validated before replacement. Never replace an in-progress cell.
	pub fn table<'a, T: TableRow + 'a>(&mut self, key: &str, rows: impl IntoIterator<Item = &'a T>) -> Result<()> {
		let (f, id) = self.field(key)?;
		if f.editing(id).is_some() {
			return Err("table cell is being edited".into());
		}
		let (f, id) = self.edit(key)?;
		f.replace_records(id, rows.into_iter().map(TableRow::record))
			.map_err(|e| format!("{key}: {e:?}").into())
	}
	pub fn tree<'a, T: TreeRow + 'a>(&mut self, key: &str, rows: impl IntoIterator<Item = &'a T>) -> Result<()> {
		let (f, id) = self.edit(key)?;
		f.replace_nodes(id, rows.into_iter().map(TreeRow::node))
			.map_err(|e| format!("{key}: {e:?}").into())
	}
}
#[cfg(test)]
mod tests {
	use super::*;
	use unuit_ui::{Control, Key, Number, Unit};
	struct Model {
		gain: i64,
		on: bool,
	}
	impl Application for Model {
		type Message = ();
		fn event(&mut self, _: Event<()>, _: &mut Ui<'_>, _: ReplyTo<Id, ()>) -> Result<()> {
			Ok(())
		}
		fn read(&self, _: Site, k: &str) -> Option<Data<'_>> {
			match k {
				"on" => Some(Data::Flag(self.on)),
				"gain" => Some(Data::Number(self.gain)),
				_ => None,
			}
		}
		fn command_enabled(&self, _: Site, _: u32, _: &str) -> Option<bool> {
			Some(self.on)
		}
	}
	fn screen() -> Screen {
		let f = Form::new([
			Control::checkbox(2, "on", false),
			Control::number(3, "gain", Number::new(0, 200, 1, 80, Unit::new("%", 1, 0).unwrap()).unwrap()),
			Control::button(4),
		])
		.unwrap();
		Screen::new(
			&[(1, 0, "test")],
			&[1],
			&[(2, "check", "on"), (3, "number", "gain"), (4, "primary", "send@gain")],
			[f],
		)
		.unwrap()
	}
	fn window(id: Id) -> Window {
		Window::new(id, Options::new("test", 440), 1, 400., screen())
	}
	#[test]
	#[cfg(feature = "live")]
	fn project_rejects_late_mismatch_without_partial_commit() {
		let src = "UNUIT\t3\t5\t4\n1\t0\tgroup\t1\t1\t0\t8\t0\t1\t\t0\ttest\n2\t1\tcheck\t1\t1\t0\t8\t0\t1\ton\t0\ton\n3\t1\tnumber\t80\t1\t0\t8\t0\t1\tgain\t0\t感度\n4\t1\tprimary\t1\t1\t0\t8\t0\t1\tsend@gain\t0\tRun\n";
		let window = |id| Window::new(id, Options::new("test", 440), 1, 400., screen().with_design(src).unwrap());
		let mut d = Session::new(window(1))
			.window(window(2))
			.desktop(Model { gain: 132, on: true })
			.unwrap();
		d.prepare().unwrap();
		let key = std::sync::Arc::new(());
		d.model.changes.project = Some(key.clone());
		let mut b = preview::Batch {
			key,
			docs: std::collections::BTreeMap::from([((1, 1), src.replace("test", "v2")), ((2, 1), src.replace("on\t0", "bad\t0"))]),
			workspace: true,
			placement: None,
			ack: std::sync::mpsc::sync_channel(1).0,
		};
		assert!(apply_batch(&mut d, &b).is_err());
		assert_eq!(d.model.panels[&(1, 1)].plan.groups[0].title(), "test");
		b.docs.insert((2, 1), src.replace("test", "v2"));
		b.placement = Some((2, true));
		assert!(apply_batch(&mut d, &b).is_err());
		assert!(d.model.panels.values().all(|p| p.plan.groups[0].title() == "test"));
		b.placement = None;
		apply_batch(&mut d, &b).unwrap();
		for panel in d.model.panels.values() {
			assert_eq!(panel.plan.groups[0].title(), "v2")
		}
		d.model.changes.project = None;
		assert!(apply_batch(&mut d, &b).is_err());
	}
	#[test]
	fn hidden_form_projection_and_stale_replies() {
		let mut d = Session::new(window(1))
			.window(window(2).page(2, 400., screen()))
			.desktop(Model { gain: 132, on: true })
			.unwrap();
		d.prepare().unwrap();
		d.windows[1].visible = true;
		let before = d.windows[1].address();
		d.windows[1].navigate(&d.model, Some(2)).unwrap();
		assert_eq!(d.target(before), None);
		d.model.app.gain = 133;
		d.model.app.on = false;
		sync(&mut d).unwrap();
		for w in &d.windows {
			for p in &w.pages {
				let f = p.panes.get(1).unwrap();
				assert_eq!(f.number(3).unwrap().value(), 133);
				assert_eq!(f.checked(2), Some(false));
				assert!(!f.enabled(4))
			}
		}
		d.windows[1].navigate(&d.model, None).unwrap();
		assert_eq!(d.target(before), None);
		let current = d.windows[1].address();
		d.windows[1].retire().unwrap();
		d.windows[1].visible = true;
		assert_eq!(d.target(current), None);
	}
	#[test]
	fn protect_uncommitted_draft() {
		let mut d = Session::new(window(1)).desktop(Model { gain: 132, on: true }).unwrap();
		let f = d.windows[0].pages[0].panes.edit(1).unwrap();
		f.set_active(true);
		assert!(f.focus_on(3));
		f.key(Key::Move(unuit_ui::Motion::End), false, false);
		assert_eq!(f.key(Key::Backspace, false, false), Outcome::Changed(3));
		let draft = f.field(3).unwrap().value().to_owned();
		d.model.app.gain = 144;
		sync(&mut d).unwrap();
		let f = d.windows[0].pages[0].panes.edit(1).unwrap();
		assert_eq!(f.field(3).unwrap().value(), draft);
		f.cancel_number(3).unwrap();
		sync(&mut d).unwrap();
		assert_eq!(d.windows[0].pages[0].panes.get(1).unwrap().number(3).unwrap().value(), 144)
	}

	#[derive(Default)]
	struct Counted {
		reads: std::cell::Cell<u32>,
		gain: i64,
	}
	impl Application for Counted {
		type Message = ();
		const DIFFERENTIAL: bool = true;
		fn event(&mut self, _: Event<()>, _: &mut Ui<'_>, _: ReplyTo<Id, ()>) -> Result<()> {
			Ok(())
		}
		fn read(&self, _: Site, k: &str) -> Option<Data<'_>> {
			self.reads.set(self.reads.get() + 1);
			(k == "gain").then_some(Data::Number(self.gain))
		}
		fn dependencies(_: Site, out: Dependency) -> &'static [&'static str] {
			match out {
				Dependency::Field("gain") => &["scale"],
				_ => &[],
			}
		}
	}
	#[test]
	fn indexed_and_deferred() {
		let mut d = Session::new(window(1)).window(window(2)).desktop(Counted::default()).unwrap();
		assert_eq!(d.model.app.reads.get(), 4);
		d.model.changes.mark("telemetry");
		sync(&mut d).unwrap();
		assert_eq!(d.model.app.reads.get(), 4);
		let f = d.windows[0].pages[0].panes.edit(1).unwrap();
		f.set_active(true);
		assert!(f.focus_on(3));
		f.key(Key::Move(unuit_ui::Motion::End), false, false);
		f.key(Key::Backspace, false, false);
		d.model.app.gain = 153;
		for key in ["scale", "gain", "scale"] {
			d.model.changes.mark(key);
		}
		sync(&mut d).unwrap();
		assert_eq!(d.model.app.reads.get(), 6);
		assert_eq!(d.windows[1].pages[0].panes.get(1).unwrap().number(3).unwrap().value(), 153);
		let f = d.windows[0].pages[0].panes.edit(1).unwrap();
		assert_eq!(f.number(3).unwrap().value(), 0);
		f.cancel_number(3).unwrap();
		sync(&mut d).unwrap();
		assert_eq!(d.windows[0].pages[0].panes.get(1).unwrap().number(3).unwrap().value(), 153);
		assert!(d.model.changes.retry.is_empty());
	}
	#[test]
	fn delayed_reply_cannot_publish_into_another_edit() {
		let mut d = Session::new(window(1).page(2, 400., screen())).desktop(Counted::default()).unwrap();
		let plan = &mut d.model.panels.get_mut(&(1, 2)).unwrap().plan;
		let mut ui = Ui {
			#[cfg(feature = "live")]
			groups: &mut plan.groups,
			#[cfg(feature = "live")]
			design: &mut plan.design,
			changes: &mut d.model.changes,
			site: (1, 1),
			deck: &mut d.windows[0].pages[1].panes,
			registry: &mut plan.registry,
			views: &mut plan.views,
			effect: Effect::Keep,
		};

		let mut edit = EditDialog::default();
		let dest = Destination::Page(2);
		let mut saved = 132;
		let write = |_: &mut i64, _: &str, _: Data<'_>| Ok(());
		edit.begin(&mut ui, dest, 1, 132i64).unwrap();
		ui.site = (1, 2);
		let (cancelled, _) = edit.submit(&ui, &1, write).unwrap();
		edit.cancel(&mut ui).unwrap();
		ui.site = (1, 1);
		edit.begin(&mut ui, dest, 2, 133).unwrap();
		ui.site = (1, 2);
		let (first, _) = edit.submit(&ui, &2, write).unwrap();
		assert!(matches!(edit.submit(&ui, &2, write), Err(DialogError::Busy)));
		assert_eq!(
			edit.complete(&mut ui, &cancelled, &2, Some(3), write, |_| panic!()),
			Ok(Completion::Stale)
		);
		assert!(edit.pending());
		*edit.draft_mut(ui.site).unwrap() = 134;
		assert_eq!(
			edit.complete(&mut ui, &first, &2, None, write, |_| panic!()),
			Ok(Completion::Failed)
		);
		let (retry, value) = edit.submit(&ui, &2, write).unwrap();
		assert_eq!(value, 134);
		*edit.draft_mut(ui.site).unwrap() = 135;
		assert_eq!(
			edit.complete(&mut ui, &first, &2, Some(3), write, |_| panic!()),
			Ok(Completion::Stale)
		);
		assert_eq!(
			edit.complete(&mut ui, &retry, &2, Some(3), write, |v| saved = *v),
			Ok(Completion::Editing)
		);
		assert_eq!(saved, 134);
		assert_eq!(edit.draft(ui.site), Some(&135));
		assert_eq!(edit.version(), Some(&3));
		let (last, _) = edit.submit(&ui, &3, write).unwrap();
		assert_eq!(
			edit.complete(&mut ui, &last, &4, Some(5), write, |_| panic!()),
			Err(DialogError::Conflict)
		);
		assert_eq!(edit.draft(ui.site), Some(&135));
	}
	#[test]
	fn requests_are_single_use() {
		let mut requests = Requests::default();
		let a = requests.start();
		let b = requests.start();
		assert!(!requests.accept(&a));
		assert!(requests.accept(&b));
		assert!(!requests.accept(&b));
		let c = requests.start();
		requests.cancel();
		assert!(!requests.accept(&c));
	}
	#[test]
	fn transactional_page() {
		let mut d = Session::new(window(1).page(2, 400., screen())).desktop(Counted::default()).unwrap();
		let plan = &mut d.model.panels.get_mut(&(1, 2)).unwrap().plan;
		let mut ui = Ui {
			#[cfg(feature = "live")]
			groups: &mut plan.groups,
			#[cfg(feature = "live")]
			design: &mut plan.design,
			changes: &mut d.model.changes,
			site: (1, 1),
			deck: &mut d.windows[0].pages[1].panes,
			registry: &mut plan.registry,
			views: &mut plan.views,
			effect: Effect::Keep,
		};
		let mut edit = EditDialog::default();
		let ver = (85, 2);
		let dest = Destination::Page(2);
		edit.begin(&mut ui, dest, ver, 132i64).unwrap();
		assert_eq!(edit.begin(&mut ui, dest, ver, 0), Err(DialogError::AlreadyOpen));
		assert_eq!(edit.cancel(&mut ui), Err(DialogError::WrongSite));
		ui.site = (1, 2);
		*edit.draft_mut(ui.site).unwrap() = 150;
		fn write(out: &mut i64, _: &str, v: Data<'_>) -> Result<()> {
			if let Data::Number(n) = v {
				*out = n;
				Ok(())
			} else {
				Err("type".into())
			}
		}
		assert_eq!(edit.commit(&mut ui, &(85, 3), write, |_| panic!()), Err(DialogError::Conflict));
		assert_eq!(edit.commit(&mut ui, &ver, write, |_| false), Err(DialogError::Rejected));
		assert_eq!(edit.draft(ui.site), Some(&150));
		let mut saved = 132;
		edit.commit(&mut ui, &ver, write, |v| {
			saved = *v;
			true
		})
		.unwrap();
		assert_eq!(saved, 150);
		assert!(matches!(ui.effect, Effect::Back));
		assert_eq!(edit.commit(&mut ui, &ver, write, |_| panic!()), Err(DialogError::Closed));
		ui.site = (1, 1);
		edit.begin(&mut ui, dest, ver, 150).unwrap();
		ui.site = (1, 2);
		let f = ui.deck.edit(1).unwrap();
		f.set_active(true);
		f.focus_on(3);
		unuit_ui::__shell::load_number(f, 3, 151).unwrap();
		f.key(Key::SelectAll, false, false);
		f.key(Key::Backspace, false, false);
		assert_eq!(edit.commit(&mut ui, &ver, write, |_| panic!()), Err(DialogError::Invalid(3)));
		edit.cancel(&mut ui).unwrap();
		d.model.app.gain = 132;
		sync(&mut d).unwrap();
		let f = d.windows[0].pages[1].panes.get(1).unwrap();
		assert_eq!(f.number(3).unwrap().value(), 132);
		assert!(!f.field(3).unwrap().can_undo());
	}
}
