mod workbench;
pub use workbench::*;
// Dock gestures in logical coordinates. The host owns capture and persistence.
use super::spaces::{Error, Scene, Spaces};
use unuit::{
	Bounds,
	layout::tree::{Divider, DropAt, PageSlot, Tree},
};
use unuit_ui::{
	Action, Choice, Control, Form, Input, Mode,
	standard::{Colors, Surface},
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Region {
	pub id: u32,
	pub bounds: Bounds,
	pub minimum: [f32; 2],
	pub bar: f32,
	pub compact: u32,
}
impl Region {
	pub fn arrange<const N: usize>(self, t: &Tree<N>, emit: impl FnMut(PageSlot)) -> Result<bool, Error> {
		let fallback = if t.ids().any(|id| id == self.compact) {
			self.compact
		} else {
			t.ids().next().unwrap()
		};
		t.arrange(self.bounds, self.minimum, self.bar, fallback, emit)
			.map_err(|_| Error::Invalid)
	}
	fn hit<const N: usize>(self, t: &Tree<N>, x: f32, y: f32) -> Option<Hit> {
		let mut result = None;
		let folded = self
			.arrange(t, |slot| {
				if slot.tab_bounds().contains(x, y) {
					result = Some(Hit::Tab(slot.id))
				}
			})
			.ok()?;
		if !folded {
			t.dividers(self.bounds, |d| {
				if d.strip(8.).contains(x, y) {
					result = Some(Hit::Bar(d))
				}
			})
		}
		result
	}
}
#[derive(Debug, Clone, Copy, PartialEq)]
enum Hit {
	Tab(u32),
	Bar(Divider),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
	Press,
	Motion,
	Release,
	Cancel,
}
#[derive(Debug, Clone, Copy)]
pub struct Pointer {
	pub phase: Phase,
	/// Local to the destination. None means outside all eligible windows.
	pub at: Option<(f32, f32)>,
	/// Relative to press in source logical coordinates.
	pub delta: [f32; 2],
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Preview {
	pub surface: u32,
	pub bounds: Bounds,
	pub allowed: bool,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Edit {
	Select(u32),
	Move {
		panel: u32,
		to: u32,
		target: u32,
		at: DropAt,
		before: bool,
	},
	Resize(u32, Divider),
}
impl<const N: usize> Scene<N> {
	/// Atomic, also suitable for menu actions. Each registered group retains at least one page.
	pub fn apply(&mut self, edit: Edit) -> Result<(), Error> {
		match edit {
			Edit::Select(id) => {
				let owner = self.owner(id).ok_or(Error::Unknown)?;
				self.surface_mut(owner).unwrap().tree.select(id).map_err(|_| Error::Invalid)
			}
			Edit::Resize(id, d) => self
				.surface_mut(id)
				.ok_or(Error::Unknown)?
				.tree
				.set_divider(d)
				.map_err(|_| Error::Invalid),
			Edit::Move {
				panel,
				to,
				target,
				at,
				before,
			} => {
				let from = self.owner(panel).ok_or(Error::Unknown)?;
				let mut dest = self.surface(to).ok_or(Error::Unknown)?.tree;
				if before && at == DropAt::Tab {
					dest.dock_before(panel, target)
				} else {
					dest.dock(panel, target, at)
				}
				.map_err(|_| Error::Invalid)?;
				if from != to {
					self.surface_mut(from).unwrap().tree.remove(panel).map_err(|_| Error::Invalid)?
				}
				self.surface_mut(to).unwrap().tree = dest;
				Ok(())
			}
		}
	}
}
struct Drag<const N: usize> {
	name: String,
	source: Region,
	hit: Hit,
	snapshot: Scene<N>,
	moved: bool,
}
pub struct Gesture<const N: usize> {
	drag: Option<Drag<N>>,
	preview: Option<Preview>,
}
impl<const N: usize> Default for Gesture<N> {
	fn default() -> Self {
		Self { drag: None, preview: None }
	}
}
impl<const N: usize> Gesture<N> {
	pub fn preview(&self) -> Option<Preview> {
		self.preview
	}
	pub fn cancel(&mut self) {
		self.drag = None;
		self.preview = None
	}
	/// False on an unhandled press. Re-evaluate both geometry and product veto on release.
	pub fn input(&mut self, spaces: &mut Spaces<N>, region: Option<Region>, p: Pointer, allow: impl Fn(Edit) -> bool) -> bool {
		self.drive(spaces, region, p, |s, e| allow(e) && s.apply(e).is_ok())
	}
	fn drive(
		&mut self,
		spaces: &mut Spaces<N>,
		region: Option<Region>,
		p: Pointer,
		mut apply: impl FnMut(&mut Scene<N>, Edit) -> bool,
	) -> bool {
		self.preview = None;
		if p.phase == Phase::Cancel {
			self.cancel();
			return false;
		}
		let scene = spaces.current();
		if p.phase == Phase::Press {
			self.cancel();
			let (Some(source), Some((x, y))) = (region, p.at) else {
				return false;
			};
			let Some(hit) = scene.surface(source.id).and_then(|s| source.hit(&s.tree, x, y)) else {
				return false;
			};
			self.drag = Some(Drag {
				name: spaces.active().into(),
				source,
				hit,
				snapshot: scene.clone(),
				moved: false,
			});
			return true;
		}
		let Some(mut d) = self.drag.take() else { return false };
		if d.name != spaces.active() || &d.snapshot != scene {
			return true;
		}
		let [dx, dy] = p.delta;
		d.moved |= dx * dx + dy * dy >= 16. || region.is_some_and(|r| r.id != d.source.id);
		if let (Some(r), Some((x, y))) = (region, p.at)
			&& let Some(layout) = scene.surface(r.id)
		{
			let t = &layout.tree;
			let mut edit = None;
			let mut bounds = r.bounds;
			match d.hit {
				Hit::Bar(div) if d.source == r && d.moved => {
					let next = div.dragged(dx, dy);
					bounds = next.strip(4.);
					edit = Some(Edit::Resize(r.id, next))
				}
				Hit::Tab(panel) if !d.moved && d.source == r && r.hit(t, x, y) == Some(d.hit) => edit = Some(Edit::Select(panel)),
				Hit::Tab(panel) if d.moved => {
					let _ = r.arrange(t, |s| {
						if s.id != panel
							&& let Some(at) = s.drop_at(x, y)
						{
							let tab = s.tab_bounds();
							let before = tab.contains(x, y) && x < tab.center().0;
							bounds = s.body.unwrap_or(tab);
							edit = Some(Edit::Move {
								panel,
								to: r.id,
								target: s.id,
								at,
								before,
							})
						}
					});
				}
				_ => (),
			}
			if let Some(e) = edit {
				let mut candidate = scene.clone();
				let mut ok = apply(&mut candidate, e);
				if ok && d.moved {
					let mut body = None;
					let folded = r.arrange(&candidate.surface(r.id).unwrap().tree, |s| {
						if let Hit::Tab(id) = d.hit
							&& id == s.id
						{
							body = s.body
						}
					});
					if matches!(e, Edit::Move { at: DropAt::Tab, .. }) && folded == Ok(true) {
						ok = body.is_some()
					} else {
						ok = folded == Ok(false)
					}
					if let Some(b) = body {
						bounds = b
					}
				}
				if p.phase == Phase::Release {
					if ok {
						*spaces.current_mut() = candidate
					}
				} else if d.moved {
					self.preview = Some(Preview {
						surface: r.id,
						bounds,
						allowed: ok,
					})
				}
			}
		}
		if p.phase != Phase::Release {
			self.drag = Some(d)
		}
		true
	}
}
/// Default chrome. Supply the same palette as the surrounding form.
pub fn tab(s: &mut impl Surface, c: Colors, b: Bounds, label: &str, active: bool) -> Result<(), unuit_ui::Error> {
	s.rect(b, 5., if active { c.selection } else { c.fill }, 0.);
	let r = b.inset((b.w * 0.15).min(12.), 0.);
	if active {
		s.rect(r.local(0., (r.h - 2.).max(0.), r.w, 2.), 1., c.focus, 0.)
	}
	let text = s.prepare(label, 15., r.h, Mode::End(r.w))?;
	s.text(r, &text, c.text, 0.);
	Ok(())
}
pub fn divider(s: &mut impl Surface, c: Colors, b: Bounds) {
	let horizontal = b.w > b.h;
	let (w, h) = if horizontal { (b.w.min(42.), 3.) } else { (3., b.h.min(42.)) };
	s.rect(b.local((b.w - w) / 2., (b.h - h) / 2., w, h), 1.5, c.muted, 0.)
}
pub fn preview(s: &mut impl Surface, c: Colors, b: Bounds, valid: bool) -> Result<(), unuit_ui::Error> {
	preview_label(s, c, b, valid, if valid { "ここに配置" } else { "配置不可" })
}
pub fn preview_label(s: &mut impl Surface, c: Colors, b: Bounds, valid: bool, label: &str) -> Result<(), unuit_ui::Error> {
	let ink = if valid { c.focus } else { c.error };
	s.rect(b, 4., ink, 3.);
	if b.w >= 104. && b.h >= 32. {
		let r = b.local((b.w - 100.) / 2., (b.h - 30.) / 2., 100., 30.);
		s.rect(r, 5., c.fill, 0.);
		let t = s.prepare(label, 14., 30., Mode::End(84.))?;
		s.text(r.inset(8., 0.), &t, ink, 0.)
	}
	Ok(())
}

/// Built-in UI messages. The host can supply text from its own catalog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum DockMessage {
	Drop,
	Invalid,
	Workspaces,
	Name,
	Switch,
	Duplicate,
	Rename,
	Delete,
	Close,
	Confirm,
	BadName,
	Exists,
	Busy,
	Check,
}
impl DockMessage {
	pub fn japanese(self) -> &'static str {
		match self {
			Self::Drop => "ここに配置",
			Self::Invalid => "配置不可",
			Self::Workspaces => "作業空間",
			Self::Name => "新しい名前",
			Self::Switch => "選択した配置に切替",
			Self::Duplicate => "現在の配置を複製",
			Self::Rename => "選択した配置を改名",
			Self::Delete => "選択した配置を削除",
			Self::Close => "戻る",
			Self::Confirm => "削除しますか？",
			Self::BadName => "名前を確認してください",
			Self::Exists => "その名前は既にあります",
			Self::Busy => "現在は操作できません",
			Self::Check => "配置を確認してください",
		}
	}
	pub fn english(self) -> &'static str {
		match self {
			Self::Drop => "Drop here",
			Self::Invalid => "Invalid",
			Self::Workspaces => "Workspace",
			Self::Name => "New name",
			Self::Switch => "Switch to selection",
			Self::Duplicate => "Duplicate current",
			Self::Rename => "Rename selection",
			Self::Delete => "Delete selection",
			Self::Close => "Back",
			Self::Confirm => "Delete?",
			Self::BadName => "Check the name.",
			Self::Exists => "Name already in use.",
			Self::Busy => "Unavailable.",
			Self::Check => "Check the layout.",
		}
	}
}
/// A self-contained u32 form for a dedicated page. Names are frozen until
/// refresh, so a delayed command never selects a different row by index.
#[derive(Default)]
pub struct Manager {
	#[cfg(feature = "i18n")]
	translator: Option<Box<dyn Fn(DockMessage) -> std::borrow::Cow<'static, str> + Send + Sync>>,
	rows: Vec<String>,
	armed: Option<String>,
}
impl Manager {
	#[cfg(feature = "i18n")]
	pub fn localized(tr: impl Fn(DockMessage) -> std::borrow::Cow<'static, str> + Send + Sync + 'static) -> Self {
		Self {
			translator: Some(Box::new(tr)),
			..Self::default()
		}
	}
	fn text(&self, key: DockMessage) -> std::borrow::Cow<'static, str> {
		#[cfg(feature = "i18n")]
		if let Some(f) = &self.translator {
			return f(key);
		}
		key.japanese().into()
	}
	pub const SWITCH: u32 = 3;
	pub const DUPLICATE: u32 = 4;
	pub const RENAME: u32 = 5;
	pub const DELETE: u32 = 6;
	pub const CLOSE: u32 = 7;
	pub fn form<const N: usize>(&mut self, spaces: &Spaces<N>) -> Form<u32> {
		self.armed = None;
		self.rows = spaces.names().map(str::to_owned).collect();
		let current = spaces.active();
		let list = self
			.rows
			.iter()
			.enumerate()
			.map(|(i, n)| Choice::new(i as u32, if n == current { format!("●  {n}") } else { format!("     {n}") }));
		let selected = self.rows.iter().position(|v| v == current).unwrap() as u32;
		let mut f = Form::new([
			Action::new(0, format!("{}    /    {current}", self.text(DockMessage::Workspaces)))
				.disabled()
				.build()
				.full_row(),
			Control::list(1, list, Some(selected), 5).unwrap().full_row(),
			Input::new(2, "")
				.owned_label(self.text(DockMessage::Name).into_owned())
				.history(8)
				.build()
				.full_row(),
			Action::new(3, self.text(DockMessage::Switch)).primary().build(),
			Action::new(4, self.text(DockMessage::Duplicate)).build(),
			Action::new(5, self.text(DockMessage::Rename)).build(),
			Action::new(6, self.text(DockMessage::Delete)).build(),
			Action::new(Self::CLOSE, self.text(DockMessage::Close)).build().full_row(),
		])
		.unwrap();
		f.columns(10., [unuit::layout::Track::fill(1); 2]).unwrap();
		f.focus_on(1);
		f
	}
	/// Call on activation. Rebuild after success only. The caller handles CLOSE.
	pub fn activate<const N: usize>(
		&mut self,
		spaces: &mut Spaces<N>,
		form: &mut Form<u32>,
		action: u32,
		allow: impl FnOnce(&Scene<N>, &Scene<N>) -> bool,
	) -> Result<(), Error> {
		let selected = self
			.rows
			.get(form.selected(1).ok_or(Error::Unknown)? as usize)
			.ok_or(Error::Unknown)?;
		if form.composing() {
			return Err(Error::Busy);
		}
		if form.field(2).is_none() {
			return Err(Error::Invalid);
		}
		let armed = self.armed.take();
		form.set_action_label(6, self.text(DockMessage::Delete));
		let result = if !spaces.names().eq(self.rows.iter().map(String::as_str)) {
			Err(Error::Incompatible)
		} else {
			match action {
				3 => spaces.switch(selected, allow),
				4 => spaces.save_as(form.field(2).unwrap().value()),
				5 => spaces.rename(selected, form.field(2).unwrap().value()),
				6 if selected == spaces.active() => Err(Error::Busy),
				6 if armed.as_ref() == Some(selected) => spaces.delete(selected),
				6 => {
					self.armed = Some(selected.clone());
					form.set_action_label(6, {
						let prompt = self.text(DockMessage::Confirm);
						if prompt == DockMessage::Confirm.japanese() {
							format!("「{selected}」{prompt}")
						} else {
							format!("{prompt}  {selected}")
						}
					});
					return Ok(());
				}
				_ => return Err(Error::Unknown),
			}
		};
		if let Err(err) = result {
			form.set_action_label(
				0,
				match err {
					Error::InvalidName => self.text(DockMessage::BadName),
					Error::Duplicate => self.text(DockMessage::Exists),
					Error::Busy => self.text(DockMessage::Busy),
					_ => self.text(DockMessage::Check),
				},
			);
		} else {
			*form = self.form(spaces)
		}
		result
	}
}
use super::{Desktop, Key, MouseButton, NamedKey, WindowEvent, WindowSpec};

pub(super) type Handler<S, K> = fn(&mut S, K, Bounds, Pointer) -> bool;
enum Route<S, K> {
	Basic(Handler<S, K>),
	Extended(fn(&mut S, K, Bounds, DockEvent) -> bool),
}
impl<S, K> Route<S, K> {
	fn send(&self, s: &mut S, k: K, b: Bounds, e: DockEvent) -> bool {
		match (self, e) {
			(Self::Basic(f), DockEvent::Pointer { pointer, .. }) => f(s, k, b, pointer),
			(Self::Extended(f), _) => f(s, k, b, e),
			_ => false,
		}
	}
}
pub(super) struct Host<S, K> {
	handler: Route<S, K>,
	shift: bool,
	keys: bool,
	blocked: bool,
	capture: Option<(usize, (f32, f32))>,
	last: Option<(usize, (f32, f32))>,
}
impl<S, K: Copy + Eq + std::fmt::Debug> Desktop<S, K> {
	/// Called only on composed home pages. Return true to capture a tab or divider.
	pub fn dock_input(mut self, handler: Handler<S, K>) -> Self {
		self.dock = Some(Host {
			handler: Route::Basic(handler),
			shift: false,
			blocked: false,
			keys: false,
			capture: None,
			last: None,
		});
		self
	}
	/// Enable the extended pointer and keyboard routes on composed pages.
	pub fn dock_events(mut self, handler: fn(&mut S, K, Bounds, DockEvent) -> bool) -> Self {
		self.dock = Some(Host {
			handler: Route::Extended(handler),
			shift: false,
			blocked: false,
			keys: true,
			capture: None,
			last: None,
		});
		self
	}
	fn eligible(w: &WindowSpec<S, K>) -> bool {
		w.visible
			&& !w.present.occluded
			&& !w.passive
			&& w.index() == 0
			&& w.pages[0].composition.is_some()
			&& w.present.output.as_ref().is_some_and(|o| o.window.is_minimized() != Some(true))
	}
	#[cfg(test)]
	pub(super) fn seed_dock_capture(&mut self, i: usize, at: (f32, f32)) {
		let host = self.dock.as_mut().unwrap();
		host.capture = Some((i, at));
		host.last = Some((i, at));
	}
	#[cfg(test)]
	pub(super) fn has_dock_state(&self) -> bool {
		self.dock.as_ref().is_some_and(|h| h.capture.is_some() || h.last.is_some())
	}
	pub(super) fn cancel_dock(&mut self, i: usize) {
		let Some(host) = self.dock.as_mut() else { return };
		if host.last.is_some_and(|(k, _)| k == i) {
			host.last = None;
		}
		if let Some((src, _)) = host.capture.take() {
			let w = &self.windows[src];
			host.handler.send(
				&mut self.model,
				w.id,
				w.layers.viewport,
				DockEvent::Pointer {
					group: host.shift,
					desktop: None,
					pointer: Pointer {
						phase: Phase::Cancel,
						at: None,
						delta: [0., 0.],
					},
				},
			);
		}
	}
	pub(super) fn route_dock(&mut self, i: usize, event: &WindowEvent) -> Option<bool> {
		let host = self.dock.as_mut()?;
		let captured = host.capture.is_some();
		if let WindowEvent::ModifiersChanged(m) = event {
			host.blocked = m.state().control_key() || m.state().alt_key() || m.state().super_key();
			host.shift = m.state().shift_key()
		}
		if host.keys
			&& !host.blocked
			&& !captured
			&& let WindowEvent::KeyboardInput {
				event: k,
				is_synthetic: false,
				..
			} = event
		{
			let w = &self.windows[i];
			if Self::eligible(w)
				&& k.state.is_pressed()
				&& !k.repeat
				&& !self.windows.iter().any(|w| {
					let p = &w.pages[w.index()];
					({
						#[cfg(feature = "secret")]
						if p.form.secret_focus() {
							return true;
						}
						p.form.composing()
					}) || unuit_ui::__shell::sliding(&p.form).is_some()
						|| p.panes.busy()
						|| w.scrubbing.is_some()
				}) {
				let key = match k.logical_key {
					Key::Named(NamedKey::F6) => DockKey::Next,
					Key::Named(NamedKey::F7) => DockKey::Pick,
					Key::Named(NamedKey::F8) => DockKey::Place,
					Key::Named(NamedKey::F9) => DockKey::Detach,
					Key::Named(NamedKey::F3) => DockKey::Undo,
					Key::Named(NamedKey::F4) => DockKey::Redo,
					Key::Named(NamedKey::Escape) => DockKey::Cancel,
					_ => return None,
				};
				if host
					.handler
					.send(&mut self.model, w.id, w.layers.viewport, DockEvent::Key(key, host.shift))
				{
					return Some(true);
				}
			}
		}
		let phase = match event {
			WindowEvent::CursorMoved { position, .. } => {
				let scale = self.windows[i].present.output.as_ref()?.window.scale_factor();
				let at = position.to_logical::<f32>(scale);
				host.last = Some((i, (at.x, at.y)));
				if !captured {
					return None;
				}
				Phase::Motion
			}
			WindowEvent::MouseInput {
				button: MouseButton::Left,
				state,
				..
			} if !captured && state.is_pressed() => Phase::Press,
			WindowEvent::MouseInput {
				button: MouseButton::Left,
				state,
				..
			} if captured && !state.is_pressed() => Phase::Release,
			WindowEvent::KeyboardInput { event, .. }
				if captured && event.logical_key == Key::Named(NamedKey::Escape) && event.state.is_pressed() =>
			{
				Phase::Cancel
			}
			WindowEvent::CursorLeft { .. } => {
				if host.last.is_some_and(|(k, _)| k == i) {
					host.last = None
				}
				return None;
			}
			WindowEvent::Focused(false)
			| WindowEvent::Resized(_)
			| WindowEvent::Moved(_)
			| WindowEvent::ScaleFactorChanged { .. }
			| WindowEvent::CloseRequested
			| WindowEvent::Destroyed
			| WindowEvent::Occluded(true)
				if captured =>
			{
				Phase::Cancel
			}
			_ => return None,
		};
		let w = &self.windows[i];
		if phase == Phase::Press {
			if !Self::eligible(w)
				|| !w.present.output.as_ref()?.window.has_focus()
				|| self.windows.iter().any(|w| {
					let p = &w.pages[w.index()];
					({
						#[cfg(feature = "secret")]
						if p.form.secret_focus() {
							return true;
						}
						p.form.composing()
					}) || unuit_ui::__shell::sliding(&p.form).is_some()
						|| p.panes.busy()
						|| w.scrubbing.is_some()
				}) {
				return None;
			}
			let (j, at) = host.last?;
			if j != i {
				return None;
			}
			if !host.handler.send(
				&mut self.model,
				w.id,
				w.layers.viewport,
				DockEvent::Pointer {
					group: host.shift,
					desktop: None,
					pointer: Pointer {
						phase,
						at: Some(at),
						delta: [0., 0.],
					},
				},
			) {
				return None;
			}
			host.capture = Some((i, at));
			return Some(true);
		}
		let (src, (sx, sy)) = host.capture?;
		let mut delta = [0.; 2];
		let mut dest = src;
		let mut pos = None;
		let mut desktop = None;
		if phase != Phase::Cancel
			&& let Some((j, at)) = host.last
			&& let Some(out) = &self.windows[j].present.output
		{
			let reference = &out.window;
			let z = reference.scale_factor();
			let origin = reference.inner_position().ok();
			if host.keys
				&& !host.blocked
				&& let Some(o) = origin
			{
				let x = o.x as f64 + at.0 as f64 * z;
				let y = o.y as f64 + at.1 as f64 * z;
				if self.windows.iter().filter(|w| w.visible).all(|w| {
					let Some(w) = w.present.output.as_ref().map(|o| &o.window) else {
						return false;
					};
					if w.is_minimized() == Some(true) {
						return true;
					}
					let Ok(p) = w.outer_position() else { return false };
					let sz = w.outer_size();
					x < p.x as f64 || y < p.y as f64 || x >= p.x as f64 + sz.width as f64 || y >= p.y as f64 + sz.height as f64
				}) {
					desktop = Some([x.round() as i32, y.round() as i32])
				}
			}
			for (n, other) in self.windows.iter().enumerate() {
				if !Self::eligible(other) {
					continue;
				}
				let window = &other.present.output.as_ref()?.window;
				let point = if n == j {
					at
				} else {
					let (Some(a), Ok(b)) = (origin, window.inner_position()) else {
						continue;
					};
					let scale = window.scale_factor();
					(
						((a.x as f64 - b.x as f64 + at.0 as f64 * z) / scale) as f32,
						((a.y as f64 - b.y as f64 + at.1 as f64 * z) / scale) as f32,
					)
				};
				if n == src {
					delta = [point.0 - sx, point.1 - sy]
				}
				if other.layers.viewport.contains(point.0, point.1) {
					if pos.is_some() {
						pos = None;
						break;
					}
					pos = Some(point);
					dest = n;
				}
			}
		}
		if phase != Phase::Motion {
			host.capture = None
		}
		let target = &self.windows[dest];
		host.handler.send(
			&mut self.model,
			target.id,
			target.layers.viewport,
			DockEvent::Pointer {
				group: host.shift,
				desktop,
				pointer: Pointer { phase, at: pos, delta },
			},
		);
		Some(phase != Phase::Cancel || matches!(event, WindowEvent::KeyboardInput { .. }))
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::shell::spaces::SurfaceLayout;
	use unuit::area;
	fn setup() -> Spaces<12> {
		let mut t = Tree::new(1).unwrap();
		t.dock(2, 1, DropAt::Tab).unwrap();
		let scene = Scene::new([
			(10, SurfaceLayout { tree: t, floating: None }),
			(
				20,
				SurfaceLayout {
					tree: Tree::new(3).unwrap(),
					floating: None,
				},
			),
		])
		.unwrap();
		Spaces::new("one", scene).unwrap()
	}
	fn region(id: u32) -> Region {
		Region {
			id,
			bounds: area(0., 0., 400., 300.),
			minimum: [220., 100.],
			bar: 32.,
			compact: 1,
		}
	}
	fn point(phase: Phase, x: f32, y: f32) -> Pointer {
		Pointer {
			phase,
			at: Some((x, y)),
			delta: [x - 300., y - 16.],
		}
	}
	#[test]
	fn no_mutation_until_release_and_recheck_veto() {
		let mut spaces = setup();
		let initial = spaces.clone();
		let mut g = Gesture::default();
		let a = Some(region(10));
		let b = Some(region(20));
		for release in [Phase::Cancel, Phase::Release] {
			assert!(g.input(&mut spaces, a, point(Phase::Press, 300., 16.), |_| true));
			g.input(&mut spaces, b, point(Phase::Motion, 10., 150.), |_| true);
			assert!(!g.preview().unwrap().allowed);
			g.input(&mut spaces, b, point(Phase::Motion, 220., 150.), |_| true);
			assert!(g.preview().unwrap().allowed);
			assert_eq!(spaces, initial);
			g.input(&mut spaces, b, point(release, 220., 150.), |_| false);
			assert!(g.preview().is_none());
			assert_eq!(spaces, initial);
		}
		g.input(&mut spaces, a, point(Phase::Press, 300., 16.), |_| true);
		spaces.save_as("two").unwrap();
		g.input(&mut spaces, b, point(Phase::Release, 220., 150.), |_| true);
		assert_eq!(spaces.current(), initial.current());
	}
	#[test]
	fn transfer_snapshot_and_empty_source() {
		let mut s = setup();
		let defaults = s.current().clone();
		s.save_as("two").unwrap();
		let transfer = |panel| Edit::Move {
			panel,
			to: 20,
			target: 3,
			at: DropAt::Tab,
			before: true,
		};
		s.current_mut().apply(transfer(2)).unwrap();
		let saved = s.clone();
		assert!(s.current_mut().apply(transfer(1)).is_err());
		assert_eq!(saved, s);
		assert_eq!(s.current().surface(20).unwrap().tree.ids().next(), Some(2));
		let data = s.encode().unwrap();
		assert_eq!(Spaces::restore(&defaults, &data), Err(Error::Incompatible));
		assert_eq!(
			Spaces::restore_movable(&defaults, &data, |id, to| id == 2 || defaults.owner(id) == Some(to)),
			Ok(saved)
		);
		s.switch("one", |_, _| true).unwrap();
		assert_eq!(s.current(), &defaults);
	}
	#[test]
	fn manager_checks_selection_and_confirmation() {
		let mut s = setup();
		s.save_as("two").unwrap();
		let mut manager = Manager::default();
		let mut form = manager.form(&s);
		assert_eq!(manager.activate(&mut s, &mut form, 6, |_, _| true), Err(Error::Busy));
		s.switch("one", |_, _| true).unwrap();
		manager.activate(&mut s, &mut form, 6, |_, _| true).unwrap();
		assert_eq!(s.names().count(), 2);
		manager.activate(&mut s, &mut form, 6, |_, _| true).unwrap();
		assert_eq!(s.names().count(), 1);
		s.rename("one", "作業").unwrap();
		assert_eq!(s.active(), "作業");
		assert_eq!(manager.activate(&mut s, &mut form, 3, |_, _| true), Err(Error::Incompatible));
	}
}
