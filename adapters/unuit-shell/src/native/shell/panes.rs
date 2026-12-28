//! Retained form layers. Pointer location, keyboard ownership and capture
//! are separate; the model's revision never doubles as an input revision.
use super::*;
use winit::event::MouseScrollDelta;

struct Pane<K> {
	#[cfg(feature = "live")]
	generation: u64,
	order: usize,
	id: K,
	form: Form<K>,
	host: Host<K>,
	frame: Option<Bounds>,
	revision: u64,
	damage: Option<(u64, Bounds)>,
	dirty: bool,
}
#[cfg(feature = "live")]
#[derive(Clone, Copy, PartialEq)]
enum Target<K> {
	Control(K, K, u64),
	View(u32, screen::Probe, u64),
}
#[cfg(feature = "live")]
pub(super) enum Selection {
	Control([u32; 8]),
	View(u32, screen::Probe, u64),
}
#[cfg(feature = "live")]
type PickReply<K> = Box<dyn FnOnce(Option<(&Pane<K>, K)>, Option<(u32, screen::Probe, u64)>) + Send>;
#[cfg(feature = "live")]
struct Pick<K> {
	down: Option<Target<K>>,
	send: PickReply<K>,
}
pub(super) struct Deck<K> {
	#[cfg(feature = "live")]
	pick: Option<Pick<K>>,
	#[cfg(feature = "live")]
	scale: f32,
	items: Vec<Pane<K>>,
	active: Option<usize>,
	parked: Option<usize>,
	captured: bool,
}
#[cfg(feature = "repeat")]
impl Deck<u32> {
	pub(super) fn pressed_instance(&self, group: u32) -> Option<unuit_ui::Instance> {
		let pane = self.items.iter().find(|p| p.id == group)?;
		unuit_ui::__shell::instance(&pane.form, pane.host.router.style.pressed?.id)
	}
}
impl<K> Default for Deck<K> {
	fn default() -> Self {
		Self {
			#[cfg(feature = "live")]
			scale: 1.,
			#[cfg(feature = "live")]
			pick: None,
			items: Vec::new(),
			active: None,
			parked: None,
			captured: false,
		}
	}
}
pub(super) struct Input<'a, K> {
	pub root: &'a mut Form<K>,
	pub host: &'a mut Host<K>,
	pub window: &'a Window,
	pub clip: &'a mut SystemClipboard,
	pub fonts: &'a mut Fonts,
	pub at: Option<(f32, f32)>,
	pub layout: &'a mut Layout<K>,
	pub cache: &'a mut layers::Cache<K>,
}
impl<K: Copy + Eq> Pane<K> {
	fn paint(&mut self, b: Bounds, s: &mut impl Surface<Text = Arc<Run>>) -> Result<()> {
		self.form
			.scrollable(b.h - self.form.reserved_height())
			.map_err(|e| format!("pane size: {e:?}"))?;
		self.host.paint(&mut self.form, b, s).map_err(|e| format!("pane layout: {e:?}"))?;
		#[cfg(feature = "live")]
		{
			self.generation = self.generation.wrapping_add(1);
		}
		self.dirty = false;
		Ok(())
	}
	fn mark(&mut self, layout: &mut Layout<K>) {
		self.dirty = true;
		self.damage = None;
		self.revision = self.revision.wrapping_add(1);
		if let Some(v) = layout.layers.iter_mut().find(|v| v.id == self.id) {
			v.local = self.revision
		}
	}
}
impl<K: Copy + Eq> Deck<K> {
	#[cfg(feature = "live")]
	pub(super) fn blocks_reload(&self) -> bool {
		self.items.iter().any(|p| {
			#[cfg(feature = "secret")]
			if p.form.secret_focus() {
				return true;
			}
			p.form.composing()
		}) || (self.captured && !self.items.iter().any(|p| unuit_ui::__shell::sliding(&p.form).is_some()))
	}
	#[cfg(feature = "live")]
	pub(super) fn cancel_slides(&mut self) {
		for p in &mut self.items {
			if let Some(id) = unuit_ui::__shell::sliding(&p.form) {
				p.form.cancel_number(id).expect("active numeric preview");
				p.host.router.invalidate();
				p.dirty = true;
				p.revision = p.revision.wrapping_add(1);
				p.damage = None;
				self.captured = false;
			}
		}
	}
	#[cfg(feature = "live")]
	pub(super) fn picking(
		&mut self,
		event: &WindowEvent,
		layout: &Layout<K>,
		at: Option<(f32, f32)>,
		probe: impl FnOnce(Layer<K>, f32, f32) -> Option<(u32, screen::Probe)>,
	) -> bool {
		use WindowEvent::*;
		if self.pick.is_none() {
			return false;
		}
		let escape = matches!(event,KeyboardInput{event,..} if event.state.is_pressed()&&event.logical_key==winit::keyboard::Key::Named(winit::keyboard::NamedKey::Escape));
		if escape
			|| matches!(
				event,
				Focused(false) | Occluded(true) | Resized(_) | ScaleFactorChanged { .. } | CursorLeft { .. }
			) && self.pick.as_ref().unwrap().down.is_some()
		{
			(self.pick.take().unwrap().send)(None, None);
			return escape;
		}
		let MouseInput {
			button: MouseButton::Left,
			state,
			..
		} = event
		else {
			return matches!(event, MouseWheel { .. } | MouseInput { .. } | CursorMoved { .. });
		};
		let hit = self
			.under(layout, at)
			.and_then(|i| {
				let p = &self.items[i];
				let (x, y) = at?;
				if p.dirty {
					return None;
				}
				let h = p.host.router.placements().iter().rev().find_map(|v| v.hit(x, y))?;
				#[cfg(feature = "secret")]
				if p.form.field(h.id).is_some_and(|f| f.is_secret()) {
					return None;
				}
				Some(Target::Control(p.id, h.id, p.generation))
			})
			.or_else(|| {
				let (x, y) = at?;
				let l = *layout.top(x, y)?;
				if self.contains(l.id) {
					return None;
				}
				let (id, hit) = probe(l, x, y)?;
				Some(Target::View(id, hit, l.revision))
			});
		if state.is_pressed() {
			self.pick.as_mut().unwrap().down = hit;
		} else {
			let pick = self.pick.take().unwrap();
			let target = hit.filter(|&h| Some(h) == pick.down);
			match target {
				Some(Target::Control(g, id, _)) => (pick.send)(self.items.iter().find(|p| p.id == g).map(|p| (p, id)), None),
				Some(Target::View(id, h, r)) => (pick.send)(None, Some((id, h, r))),
				None => (pick.send)(None, None),
			}
		}
		true
	}
	pub fn busy(&self) -> bool {
		self.captured
			|| self.items.iter().any(|p| {
				#[cfg(feature = "secret")]
				if p.form.secret_focus() {
					return true;
				}
				p.form.composing() || unuit_ui::__shell::sliding(&p.form).is_some()
			})
	}
	pub fn push(&mut self, id: K, mut form: Form<K>) {
		form.set_active(false);
		self.items.push(Pane {
			#[cfg(feature = "live")]
			generation: 0,
			order: self.items.len(),
			id,
			form,
			host: Host::default(),
			frame: None,
			revision: 0,
			damage: None,
			dirty: true,
		})
	}
	/// Transfer retained controls, never the OS-specific input router.
	pub fn transfer(&mut self, to: &mut Self, ids: &[K], style: PanelStyle<K>, root: &mut Form<K>, window: Option<&Window>) {
		let previous = self.id();
		let parked = self.parked.map(|i| self.items[i].id);
		let other = to.id();
		let other_parked = to
			.parked
			.map(|i| to.items[i].id)
			.or_else(|| previous.filter(|id| other.is_none() && ids.contains(id)));
		if previous.is_some_and(|id| ids.contains(&id)) {
			self.suspend(window);
			root.set_active(window.is_some_and(Window::has_focus));
		}
		for id in ids {
			let index = self.items.iter().position(|p| p.id == *id).expect("validated ownership");
			let mut p = self.items.remove(index);
			p.form.set_active(false);
			p.host = Host::default();
			p.host.router.style = style;
			p.frame = None;
			p.dirty = true;
			to.items.push(p);
		}
		to.items.sort_by_key(|p| p.order);
		self.active = self.items.iter().position(|p| Some(p.id) == previous);
		self.parked = self.items.iter().position(|p| Some(p.id) == parked);
		to.active = to.items.iter().position(|p| Some(p.id) == other);
		to.parked = to.items.iter().position(|p| Some(p.id) == other_parked);
		self.captured = false;
		to.captured = false;
	}
	pub(super) fn set_style(&mut self, style: PanelStyle<K>) {
		for p in &mut self.items {
			p.host.router.invalidate();
			p.host.router.style = style;
			p.dirty = true;
			p.damage = None;
			p.revision = p.revision.wrapping_add(1);
		}
	}
	pub fn prepare(&mut self, style: PanelStyle<K>, composed: bool) -> Result<()> {
		for i in 0..self.items.len() {
			if !composed || self.items[..i].iter().any(|p| p.id == self.items[i].id) {
				return Err("panes require compose and unique IDs".into());
			}
			self.items[i].host.router.style = style;
		}
		Ok(())
	}
	pub fn active_mut<'a>(&'a mut self, root: &'a mut Form<K>) -> &'a mut Form<K> {
		if let Some(i) = self.active { &mut self.items[i].form } else { root }
	}
	pub fn composing(&self) -> bool {
		self.active.is_some_and(|i| self.items[i].form.composing())
	}
	pub fn suspend(&mut self, w: Option<&Window>) -> bool {
		self.captured = false;
		for p in &mut self.items {
			p.host.router.invalidate();
			p.dirty = true
		}
		if let Some(i) = self.active {
			let p = &mut self.items[i];
			let active = p.form.is_active();
			p.form.set_active(false);
			if let Some(w) = w {
				p.host.sync_ime(&p.form, w)
			}
			active
		} else {
			false
		}
	}
	pub fn resume(&mut self, root: &mut Form<K>, on: bool) {
		root.set_active(on && self.active.is_none());
		self.active_mut(root).set_active(on)
	}
	pub fn sync(&mut self, w: &Window) {
		if let Some(i) = self.active {
			let p = &mut self.items[i];
			p.host.sync_ime(&p.form, w)
		}
	}
	pub(super) fn get(&self, id: K) -> Option<&Form<K>> {
		self.items.iter().find(|p| p.id == id).map(|p| &p.form)
	}
	#[cfg(feature = "repeat")]
	pub(super) fn instance(&self, id: u32) -> Option<unuit_ui::Instance> {
		self.items.iter().find_map(|p| unuit_ui::__shell::instance(&p.form, id))
	}
	pub(super) fn edit(&mut self, id: K) -> Option<&mut Form<K>> {
		let p = self.items.iter_mut().find(|p| p.id == id)?;
		p.host.router.invalidate();
		p.dirty = true;
		p.damage = None;
		p.revision = p.revision.wrapping_add(1);
		Some(&mut p.form)
	}
	#[cfg(feature = "data")]
	pub(super) fn update_rows(&mut self, pane: K, id: K, keys: &[K]) -> Result<()>
	where
		K: std::hash::Hash + std::fmt::Debug,
	{
		let p = self.items.iter_mut().find(|p| p.id == pane).ok_or("unknown pane")?;
		let mut dirty: Option<Bounds> = None;
		for &k in keys {
			if let Some(row) = p.form.row_bounds(id, k) {
				dirty = Some(if let Some(b) = dirty {
					let y = b.y.min(row.y);
					Bounds {
						y,
						h: b.bottom().max(row.bottom()) - y,
						..b
					}
				} else {
					row
				});
			}
		}
		let changes = keys.iter().copied().map(unuit_ui::RowChange::Update).collect::<Vec<_>>();
		p.form.patch_table(id, &changes).map_err(|e| format!("{e:?}"))?;
		if let Some(b) = dirty {
			p.damage = Some((p.revision, b));
			p.revision = p.revision.wrapping_add(1);
			p.dirty = true;
		}
		Ok(())
	}
	pub fn contains(&self, id: K) -> bool {
		self.items.iter().any(|p| p.id == id)
	}
	pub fn is_empty(&self) -> bool {
		self.items.is_empty()
	}
	pub fn id(&self) -> Option<K> {
		self.active.map(|i| self.items[i].id)
	}
	pub fn arrange(&mut self, l: &mut Layout<K>, root: &mut Form<K>, window: &Window) -> Result<bool> {
		#[cfg(feature = "live")]
		{
			self.scale = window.scale_factor() as f32;
		}
		let mut restored = false;
		for (i, p) in self.items.iter_mut().enumerate() {
			let mut matches = l.layers.iter().filter(|v| v.id == p.id);
			if let Some(v) = matches.next()
				&& (v.passive || v.action.is_some() || matches.next().is_some())
			{
				return Err("a pane requires one unambiguous layer without an action".into());
			}
			let next = l
				.layers
				.iter_mut()
				.find(|v| v.id == p.id)
				.map(|v| {
					v.local = p.revision;
					v.damage = p.damage;
					v.visible()
				})
				.filter(|b| b.w > 0. && b.h > 0.);
			// A transfer can change focus ownership without moving either pane.
			let hide = self.active == Some(i) && next.is_none();
			let show = self.parked == Some(i) && next.is_some() && self.active.is_none() && !root.composing();
			if p.frame != next || hide || show {
				if self.captured && self.active == Some(i) {
					self.captured = false;
				}
				if let Some(id) = unuit_ui::__shell::sliding(&p.form) {
					let _ = p.form.cancel_number(id);
				}
				p.host.router.invalidate();
				p.dirty = true;
				p.frame = next;
				if show {
					self.parked = None;
					self.active = Some(i);
					root.set_active(false);
					p.form.set_active(window.has_focus());
					restored = true;
				}
				if self.active == Some(i) {
					self.captured = false;
					if next.is_none() {
						p.form.set_active(false);
						p.host.sync_ime(&p.form, window);
						self.active = None;
						self.parked = Some(i);
						root.set_active(window.has_focus());
						restored = true;
					}
				}
			}
		}
		Ok(restored)
	}
	pub fn paint(&mut self, v: Layer<K>, c: &mut Canvas<'_>) -> Result<bool> {
		let Some(p) = self.items.iter_mut().find(|p| p.id == v.id) else {
			return Ok(false);
		};
		p.paint(v.visible(), c)?;
		Ok(true)
	}
	pub(super) fn view_edge(&self, root: &Form<K>, reverse: bool) -> bool {
		let current = self.active.map_or(0, |i| i + 1);
		let at = self.active.map_or(root, |i| &self.items[i].form);
		if at.focus() != unuit_ui::__shell::tab_edge(at, !reverse) {
			return false;
		}
		self.next(root, reverse).is_none_or(|(i, _)| {
			let next = i.map_or(0, |v| v + 1);
			if reverse { next >= current } else { next <= current }
		})
	}
	fn next_on_tab(&self, root: &Form<K>, reverse: bool) -> Option<(Option<usize>, K)> {
		let current = self.active.map_or(root, |i| &self.items[i].form);
		// An empty or fully disabled form is already at both edges (None == None).
		// With enabled controls, let the form itself handle the first Tab.
		if current.focus() != unuit_ui::__shell::tab_edge(current, !reverse) {
			return None;
		}
		self.next(root, reverse)
	}
	fn next(&self, root: &Form<K>, reverse: bool) -> Option<(Option<usize>, K)> {
		let n = self.items.len() + 1;
		let current = self.active.map_or(0, |i| i + 1);
		for step in 1..n {
			let j = (current + if reverse { n - step } else { step }) % n;
			let form = if j == 0 {
				root
			} else {
				let p = &self.items[j - 1];
				if p.frame.is_none() {
					continue;
				}
				&p.form
			};
			if let Some(id) = unuit_ui::__shell::tab_edge(form, reverse) {
				return Some((j.checked_sub(1), id));
			}
		}
		None
	}
	fn switch(&mut self, x: &mut Input<'_, K>, target: Option<usize>) {
		if self.active == target {
			return;
		}
		self.captured = false;
		if let Some(i) = self.active {
			let p = &mut self.items[i];
			p.form.set_active(false);
			p.host.router.cancel();
			p.host.sync_ime(&p.form, x.window);
			p.mark(x.layout);
		} else {
			x.root.set_active(false);
			x.host.router.cancel();
			x.host.sync_ime(x.root, x.window);
			x.cache.invalidate_form();
		}
		self.active = target;
		if let Some(i) = target {
			let p = &mut self.items[i];
			p.form.set_active(true);
			p.mark(x.layout)
		} else {
			x.root.set_active(true);
			x.cache.invalidate_form()
		}
		x.window.request_redraw();
	}
	fn under(&self, l: &Layout<K>, at: Option<(f32, f32)>) -> Option<usize> {
		let (x, y) = at?;
		if l.form.contains(x, y) {
			return None;
		}
		let v = l.top(x, y)?;
		self.items.iter().position(|p| p.id == v.id)
	}
	pub fn route(&mut self, mut x: Input<'_, K>, event: &WindowEvent) -> Result<Option<Outcome<K>>> {
		use WindowEvent::*;
		let z = x.window.scale_factor();
		let focused = x.window.has_focus();
		let stop = Ok(Some(Outcome::Consumed));
		let under = self.under(x.layout, x.at);
		if matches!(event,KeyboardInput{event,..} if event.state.is_pressed())
			|| matches!(
				event,
				MouseInput {
					state: ElementState::Pressed,
					..
				} | Ime(winit::event::Ime::Preedit(..) | winit::event::Ime::Commit(_))
			) {
			self.parked = None
		}
		match event {
			Focused(on) => {
				self.captured = false;
				if let Some(i) = self.active {
					let p = &mut self.items[i];
					p.host
						.router
						.event(&mut p.form, event, z, focused, x.clip)
						.map_err(|_| "pane focus")?;
					p.host.router.cancel();
					p.mark(x.layout);
					p.host.sync_ime(&p.form, x.window);
					x.window.request_redraw();
					if *on {
						return stop;
					}
				}
				return Ok(None);
			}
			CursorLeft { .. } | Resized(_) | ScaleFactorChanged { .. } | Occluded(true) => {
				self.captured = false;
				for p in &mut self.items {
					if let Some(id) = unuit_ui::__shell::sliding(&p.form) {
						let _ = p.form.cancel_number(id);
					}
					p.host.router.invalidate();
					p.mark(x.layout)
				}
				return Ok(None);
			}
			ModifiersChanged(_) => {
				for p in &mut self.items {
					p.host
						.router
						.event(&mut p.form, event, z, focused, x.clip)
						.map_err(|_| "pane modifiers")?;
				}
				return Ok(None);
			}
			MouseWheel { delta, .. } => {
				if self.captured {
					return stop;
				}
				let Some((a, b)) = x.at else { return stop };
				let dy = match delta {
					MouseScrollDelta::LineDelta(_, y) => -y * x.host.router.style.field.rows.input_height,
					MouseScrollDelta::PixelDelta(p) => -(p.y / z) as f32,
				};
				if let Some(i) = under {
					let p = &mut self.items[i];
					if unuit_ui::__shell::wheel_at(&mut p.form, a, b, dy) {
						p.mark(x.layout);
						x.window.request_redraw()
					}
					return stop;
				}
				if self.active.is_some() {
					if x.layout.form.contains(a, b) && unuit_ui::__shell::wheel_at(x.root, a, b, dy) {
						x.cache.invalidate_form();
						x.window.request_redraw()
					}
					return stop;
				}
				return Ok(None);
			}
			MouseInput {
				state,
				button: MouseButton::Left,
				..
			} => {
				if state.is_pressed() {
					if !focused || self.active_mut(x.root).composing() {
						return stop;
					}
					self.switch(&mut x, under);
					if let Some(i) = under {
						unuit_ui::__shell::cursor_at(&mut self.items[i].host.router, x.at)
					} else {
						unuit_ui::__shell::cursor_at(&mut x.host.router, x.at)
					}
					self.captured = true;
				} else {
					if !self.captured {
						return stop;
					}
					self.captured = false;
				}
			}
			CursorMoved { .. } => {}
			KeyboardInput {
				event: k,
				is_synthetic: false,
				..
			} if k.state.is_pressed() && k.logical_key == Key::Named(NamedKey::Tab) && focused => {
				let mods = x.host.router.modifiers();
				let reverse = mods.shift_key();
				let captured = self.captured;
				let f = self.active_mut(x.root);
				let recording = f.recording().is_some();
				if !recording
					&& !captured
					&& !f.composing()
					&& (mods - ModifiersState::SHIFT).is_empty()
					&& let Some((next, id)) = self.next_on_tab(x.root, reverse)
				{
					self.switch(&mut x, next);
					let next_form = self.active_mut(x.root);
					next_form.focus_on(id);
					unuit_ui::__shell::reveal_focus(next_form);
					self.sync(x.window);
					return Ok(Some(Outcome::Focus(Some(id))));
				}
			}
			KeyboardInput { .. } | Ime(_) | MouseInput { .. } => {}
			_ => return Ok(None),
		}
		let Some(i) = self.active else { return Ok(None) };
		let p = &mut self.items[i];
		if p.dirty
			&& matches!(event, MouseInput { .. } | CursorMoved { .. })
			&& let Some(b) = p.frame
		{
			p.paint(b, &mut x.fonts.measure())?
		}
		let d = match p.host.router.event(&mut p.form, event, z, focused, x.clip) {
			Ok(d) => d,
			Err(e) => {
				if let Some(id) = p.form.active_focus() {
					p.form.report(id, &e);
				}
				p.mark(x.layout);
				x.window.request_redraw();
				return stop;
			}
		};
		if d.redraw {
			p.mark(x.layout);
			x.window.request_redraw()
		}
		p.host.sync_ime(&p.form, x.window);
		Ok(Some(d.outcome))
	}
}

#[cfg(feature = "live")]
impl Deck<u32> {
	pub(super) fn add_live(&mut self, id: u32) {
		self.push(id, Form::new([]).unwrap());
		let style = self.items[0].host.router.style;
		self.items.last_mut().unwrap().host.router.style = style;
	}
	pub(super) fn remove_live(&mut self, ids: &[u32]) {
		let active = self.id();
		let parked = self.parked.map(|i| self.items[i].id);
		self.items.retain(|p| !ids.contains(&p.id));
		self.active = self.items.iter().position(|p| Some(p.id) == active);
		self.parked = self.items.iter().position(|p| Some(p.id) == parked);
	}
	pub(super) fn relocate(&mut self, moves: &[(u32, u32, u32)]) {
		if moves.is_empty() {
			return;
		}
		let owner = self.active.or(self.parked);
		let transfer = owner.and_then(|i| {
			let pane = &self.items[i];
			let focused = pane.form.focus()?;
			moves
				.iter()
				.find(|&&(id, from, _)| id == focused && from == pane.id)
				.map(|&(_, _, to)| (i, focused, to, pane.form.is_active()))
		});
		for &(id, from, to) in moves {
			let find = |key| self.items.iter().position(|p| p.id == key).unwrap();
			let indices = [find(from), find(to)];
			let [a, b] = self.items.get_disjoint_mut(indices).unwrap();
			unuit_ui::__shell::transfer_control(&mut a.form, id, &mut b.form);
		}
		if let Some((i, id, to, active)) = transfer {
			let j = self.items.iter().position(|p| p.id == to).unwrap();
			self.items[i].form.set_active(false);
			let f = &mut self.items[j].form;
			f.clear_focus();
			f.set_active(true);
			f.focus_on(id);
			f.set_active(active);
			if self.active.is_some() {
				self.active = Some(j)
			} else {
				self.parked = Some(j)
			}
		}
	}
	pub(super) fn arm_pick(&mut self, send: impl FnOnce(Option<Selection>) + Send + 'static) {
		if let Some(old) = self.pick.take() {
			(old.send)(None, None);
			return;
		}
		self.pick = Some(Pick {
			down: None,
			send: Box::new(move |result, view| {
				if let Some((id, h, r)) = view {
					return send(Some(Selection::View(id, h, r)));
				}
				send(result.map(|(p, id)| {
					#[cfg(feature = "repeat")]
					let (slot, depth) = unuit_ui::__shell::instance(&p.form, id).map_or((id, 0), |i| (i.slot, i.depth as u32));
					#[cfg(not(feature = "repeat"))]
					let (slot, depth) = (id, 0);
					Selection::Control([
						p.id,
						slot,
						id,
						p.generation as u32,
						(p.generation >> 32) as u32,
						depth,
						u32::from(p.form.focus() == Some(id)),
						u32::from(p.form.enabled(id)),
					])
				}))
			}),
		});
	}
	pub(super) fn inspection(&self, id: u32, site: screen::Site, instance: u32) -> Option<screen::Inspection> {
		for pane in &self.items {
			let Some(frame) = pane.frame else { continue };
			if unuit_ui::__shell::index(&pane.form, id).is_none() {
				continue;
			}
			let mut bounds: Option<Bounds> = None;
			let mut text = None;
			for place in pane.host.router.placements() {
				let b = match place {
					unuit_ui::Placed::Field(p) if p.id == id => {
						text = Some(p.viewport);
						p.bounds.frame
					}
					unuit_ui::Placed::Widget { target, bounds, .. } if target.id == id => *bounds,
					_ => continue,
				};
				bounds = Some(match bounds {
					None => b,
					Some(a) => {
						let x = a.x.min(b.x);
						let y = a.y.min(b.y);
						unuit::area(x, y, (a.x + a.w).max(b.x + b.w) - x, (a.y + a.h).max(b.y + b.h) - y)
					}
				})
			}
			let mut inner = frame;
			if pane.form.panel_offset().is_some() {
				inner.w -= 12.;
			}
			return Some(screen::Inspection {
				instance,
				generation: pane.generation,
				site,
				id,
				group: pane.id,
				bounds: bounds?,
				frame,
				text,
				columns: pane.form.resolved_columns(inner).ok()?,
				offset: pane.form.panel_offset().unwrap_or(0.),
				enabled: pane.form.enabled(id),
				focused: self.id() == Some(pane.id) && pane.form.focus() == Some(id),
				scale: self.scale,
				damage: pane.damage.map(|(_, b)| b),
			});
		}
		None
	}
}
#[cfg(test)]
mod tests {
	use super::*;
	use unuit_ui::Control;
	fn buttons(ids: &[u32]) -> Form<u32> {
		Form::new(ids.iter().copied().map(Control::button)).unwrap()
	}
	#[cfg(all(feature = "live", feature = "data"))]
	#[test]
	fn moving_table_keeps_row_and_scroll() {
		let mut d = Deck::default();
		let table = Control::table(
			4,
			[unuit_ui::Column::new("Name", 120.)],
			(1..=20000).map(|i| unuit_ui::Record::new(i, [i.to_string()])),
			Some(10004),
			6,
		)
		.unwrap();
		d.push(2, Form::new([table, Control::button(5)]).unwrap());
		d.push(3, buttons(&[6]));
		let keys = |f: &Form<u32>| f.visible_keys(4).unwrap().collect::<Vec<_>>();
		let before = keys(d.get(2).unwrap());
		assert!(before.contains(&10004));
		d.relocate(&[(4, 2, 3)]);
		let f = d.get(3).unwrap();
		assert_eq!(f.selected(4), Some(10004));
		assert_eq!(keys(f), before);
	}
	#[test]
	#[cfg(feature = "live")]
	fn focused_move_preserves_history_and_rejects_old_ime_targets() {
		let mut d = Deck::default();
		let mut root = buttons(&[1]);
		d.push(
			2,
			Form::new([
				unuit_ui::Control::text(4, unuit_ui::Field::new(unuit_ui::Editor::new(String::new()).unwrap(), 8)),
				unuit_ui::Control::button(5),
			])
			.unwrap(),
		);
		d.push(3, buttons(&[6]));
		d.active = Some(0);
		d.resume(&mut root, true);
		let f = d.edit(2).unwrap();
		assert!(f.focus_on(4));
		let field = f.field_mut(4).unwrap();
		field.insert("検索語").unwrap();
		field.select(unuit_ui::Selection { anchor: 0, caret: 6 }).unwrap();
		field.preedit("未", None).unwrap();
		assert!(d.blocks_reload());
		d.edit(2).unwrap().field_mut(4).unwrap().blur();
		assert!(!d.blocks_reload());
		let old = d.get(2).unwrap().target().unwrap();
		d.relocate(&[(4, 2, 3)]);
		assert_eq!(d.id(), Some(3));
		assert!(d.get(2).unwrap().field(4).is_none());
		let f = d.edit(3).unwrap();
		assert_eq!(f.active_focus(), Some(4));
		assert_ne!(f.target().unwrap(), old);
		let field = f.field_mut(4).unwrap();
		assert_eq!(field.selected(), "検索");
		field.undo();
		assert_eq!(field.value(), "");
		field.redo();
		assert_eq!(field.value(), "検索語");
	}
	#[test]
	fn a_notice_fits_inside_a_pane() {
		let mut d = Deck::default();
		d.push(2, buttons(&[1, 2, 3, 4]));
		let mut fonts = Fonts::system().unwrap();
		for band in [false, true] {
			let f = d.edit(2).unwrap();
			f.notice_band(band);
			f.notice(unuit_ui::Severity::Info, "");
			d.items[0].paint(area(0., 0., 200., 120.), &mut fonts.measure()).unwrap();
		}
	}
	#[test]
	fn initial_tab_enters_visible_panes_only_when_root_has_no_target() {
		let mut d = Deck::default();
		let empty = buttons(&[]);
		assert_eq!(d.next_on_tab(&empty, false), None);
		d.push(1, buttons(&[10]));
		d.push(2, buttons(&[20, 21]));
		d.push(3, buttons(&[30, 31]));
		for p in &mut d.items[1..] {
			p.frame = Some(area(0., 0., 120., 80.));
		}
		d.items[1].form.set_enabled(20, false);
		assert_eq!(d.next_on_tab(&empty, false), Some((Some(1), 21)));
		assert_eq!(d.next_on_tab(&empty, true), Some((Some(2), 31)));
		let mut root = buttons(&[9]);
		assert_eq!(d.next_on_tab(&root, false), None);
		assert_eq!(d.next_on_tab(&root, true), None);
		root.set_enabled(9, false);
		assert_eq!(d.next_on_tab(&root, false), Some((Some(1), 21)));
		assert_eq!(d.next_on_tab(&root, true), Some((Some(2), 31)));
	}
	#[test]
	fn order_skips_hidden_and_disabled_and_restores_owner() {
		let mut root = buttons(&[1, 2]);
		let mut d = Deck::default();
		d.push(5, buttons(&[3]));
		d.push(6, buttons(&[4, 5]));
		d.push(7, buttons(&[6, 7]));
		d.items[1].form.set_enabled(4, false);
		for p in &mut d.items[1..] {
			p.frame = Some(area(0., 0., 120., 80.))
		}
		assert_eq!(d.next(&root, false), Some((Some(1), 5)));
		assert_eq!(d.next(&root, true), Some((Some(2), 7)));
		d.active = Some(1);
		d.resume(&mut root, true);
		assert!(d.active_mut(&mut root).focus_on(5));
		assert!(!root.is_active());
		assert_eq!(d.next(&root, true), Some((None, 2)));
		assert_eq!(d.next(&root, false), Some((Some(2), 6)));
		assert!(d.suspend(None));
		assert!(d.items.iter().all(|p| !p.form.is_active()));
		d.resume(&mut root, true);
		assert_eq!(d.active_mut(&mut root).active_focus(), Some(5));
		assert!(!root.is_active());
	}
	#[test]
	fn clipped_hit_and_damage_follow_layer_not_registration_order() {
		let mut d = Deck::default();
		d.push(10, buttons(&[1]));
		d.push(11, buttons(&[2]));
		let r = area(0., 0., 80., 80.);
		let mut l = Layout::new(
			area(70., 0., 30., 80.),
			0,
			[
				Layer::new(11, r, 3),
				Layer::new(10, r, 4).within(area(20., 0., 50., 80.)),
				Layer::new(12, area(40., 0., 20., 80.), 5),
			],
		);
		assert_eq!(d.under(&l, Some((5., 1.))), Some(1));
		assert_eq!(d.under(&l, Some((25., 1.))), Some(0));
		assert_eq!(d.under(&l, Some((42., 1.))), None);
		assert_eq!(d.under(&l, Some((77., 1.))), None);
		let mut cache = layers::Cache::default();
		let mut pixels = vec![0; 100 * 80];
		let mut fonts = Fonts::empty();
		let mut c = Canvas::new(&mut pixels, 100, 1., &mut fonts).unwrap();
		let mut paint = |l: &Layout<u32>| cache.paint(&mut c, l, 0, 1, |_, _| Ok(()), |_, _| Ok(())).unwrap();
		paint(&l);
		d.items[0].mark(&mut l);
		assert_eq!(l.layers[1].revision, 4);
		let damage = paint(&l);
		assert_eq!(damage.pixels(), 50 * 80);
		assert_eq!(damage.draws, 3);
		assert!(!damage.form_painted);
		assert_eq!(paint(&l).pixels(), 0);
	}
	#[test]
	fn clipped_row_repairs_and_revision_gaps() {
		let mut cache = layers::Cache::default();
		let mut pixels = vec![0; 100 * 80];
		let mut fonts = Fonts::empty();
		let mut c = Canvas::new(&mut pixels, 100, 1., &mut fonts).unwrap();
		let mut l = Layout::new(area(80., 0., 20., 80.), 0, [Layer::new(20, area(0., 0., 80., 80.), 0)]);
		let mut paint = |l: &Layout<u32>, age| cache.paint(&mut c, l, 0, age, |_, _| Ok(()), |_, _| Ok(())).unwrap().pixels();
		assert_eq!(paint(&l, 0), 8000);
		l.layers[0].local = 1;
		l.layers[0].damage = Some((0, area(0., 20., 80., 10.)));
		assert_eq!(paint(&l, 1), 800);
		assert_eq!(paint(&l, 2), 800);
		assert_eq!(paint(&l, 1), 0);
		l.layers[0].local = 3;
		l.layers[0].damage = Some((2, area(0., 20., 80., 10.)));
		assert_eq!(paint(&l, 1), 6400);
	}
	#[test]
	fn reject_duplicate_or_unmounted_forms() {
		let mut d = Deck::default();
		d.push(1, buttons(&[1]));
		assert!(d.prepare(PanelStyle::default(), false).is_err());
		d.push(1, buttons(&[2]));
		assert!(d.prepare(PanelStyle::default(), true).is_err());
	}
}
