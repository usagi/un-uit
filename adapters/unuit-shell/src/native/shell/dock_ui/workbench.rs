//! Opt-in workspaces with bounded, layout-only history. Native window
//! creation is provisional until the host reports Opened.
use super::super::spaces::SurfaceLayout;
use super::*;
use std::collections::VecDeque;
use unuit::layout::docking::Floating;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Command {
	Select(u32),
	Move {
		panel: u32,
		target: u32,
		at: DropAt,
		before: bool,
		group: bool,
	},
	Float {
		panel: u32,
		geometry: Floating,
		group: bool,
	},
	Resize(u32, Divider),
	Undo,
	Redo,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockKey {
	Next,
	Pick,
	Place,
	Detach,
	Undo,
	Redo,
	Cancel,
}
#[derive(Debug, Clone, Copy)]
pub enum DockEvent {
	Key(DockKey, bool),
	Pointer {
		pointer: Pointer,
		group: bool,
		desktop: Option<[i32; 2]>,
	},
}
#[derive(Clone, Copy, PartialEq)]
enum Step {
	New,
	Undo,
	Redo,
}
struct Pending<const N: usize> {
	id: u32,
	next: Scene<N>,
	step: Step,
}

pub struct Workbench<const N: usize> {
	spaces: Spaces<N>,
	gesture: Gesture<N>,
	limit: usize,
	undo: VecDeque<Scene<N>>,
	redo: VecDeque<Scene<N>>,
	pending: Option<Pending<N>>,
	cursor: Option<u32>,
	picked: Option<(u32, bool)>,
	group: bool,
	tear: Option<[i32; 2]>,
}
fn members<const N: usize>(t: &Tree<N>, panel: u32, group: bool) -> Result<(Vec<u32>, u32), Error> {
	let active = t.selected(panel).map_err(|_| Error::Unknown)?;
	if !group {
		return Ok((vec![panel], panel));
	}
	Ok((t.ids().filter(|&k| t.selected(k) == Ok(active)).collect(), active))
}
fn edit<const N: usize>(s: &mut Scene<N>, cmd: Command, pool: &[u32]) -> Result<(), Error> {
	let (panel, group) = match cmd {
		Command::Move { panel, group, .. } | Command::Float { panel, group, .. } => (panel, group),
		Command::Resize(k, d) => return s.apply(Edit::Resize(k, d)),
		Command::Select(k) => return s.apply(Edit::Select(k)),
		_ => return Err(Error::Invalid),
	};
	let from = s.owner(panel).ok_or(Error::Unknown)?;
	let source = &s.0[&from].tree;
	let (ids, active) = members(source, panel, group)?;
	let empty = ids.len() == source.ids().count();
	if empty && !pool.contains(&from) {
		return Err(Error::Invalid);
	}
	let (to, mut tree, first) = match cmd {
		Command::Move { target, at, before, .. } => {
			if ids.contains(&target) {
				return Err(Error::Invalid);
			}
			let to = s.owner(target).ok_or(Error::Unknown)?;
			let mut t = s.0[&to].tree;
			if to == from {
				for &k in &ids {
					t.remove(k).map_err(|_| Error::Invalid)?
				}
			}
			if before && at == DropAt::Tab {
				t.dock_before(ids[0], target)
			} else {
				t.dock(ids[0], target, at)
			}
			.map_err(|_| Error::Invalid)?;
			(to, t, s.0[&to].floating)
		}
		Command::Float { geometry, .. } => {
			if geometry.size.iter().any(|v| !(1..=32768).contains(v)) {
				return Err(Error::Invalid);
			}
			let to = if empty {
				from
			} else {
				*pool.iter().find(|k| !s.0.contains_key(k)).ok_or(Error::Busy)?
			};
			(to, Tree::new(ids[0]).map_err(|_| Error::Invalid)?, Some(geometry))
		}
		_ => unreachable!(),
	};
	for pair in ids.windows(2) {
		tree.dock(pair[1], pair[0], DropAt::Tab).map_err(|_| Error::Invalid)?
	}
	tree.select(active).map_err(|_| Error::Invalid)?;
	if from != to {
		if empty {
			s.0.remove(&from);
		} else {
			for id in ids {
				s.0.get_mut(&from).unwrap().tree.remove(id).map_err(|_| Error::Invalid)?
			}
		}
	}
	s.0.insert(to, SurfaceLayout { tree, floating: first });
	Ok(())
}
impl<const N: usize> Workbench<N> {
	pub fn new(spaces: Spaces<N>, limit: usize) -> Self {
		Self {
			spaces,
			limit,
			gesture: Gesture::default(),
			undo: Default::default(),
			redo: Default::default(),
			pending: None,
			cursor: None,
			picked: None,
			group: false,
			tear: None,
		}
	}
	pub fn spaces(&self) -> &Spaces<N> {
		&self.spaces
	}
	pub fn display(&self) -> &Scene<N> {
		self.pending.as_ref().map_or(self.scene(), |p| &p.next)
	}
	pub fn scene(&self) -> &Scene<N> {
		self.spaces.current()
	}
	pub fn preview(&self) -> Option<Preview> {
		self.gesture.preview()
	}
	pub fn detaching(&self) -> Option<[i32; 2]> {
		self.tear
	}
	pub fn cursor(&self) -> Option<u32> {
		self.cursor
	}
	pub fn picked(&self) -> Option<(u32, bool)> {
		self.picked
	}
	pub fn can_undo(&self) -> bool {
		!self.undo.is_empty()
	}
	pub fn can_redo(&self) -> bool {
		!self.redo.is_empty()
	}
	/// Switch or manage presets outside an in-flight gesture. Do not replay
	/// history across names, including after deletion and name reuse.
	pub fn manage(&mut self) -> Result<&mut Spaces<N>, Error> {
		if self.pending.is_some() {
			return Err(Error::Busy);
		}
		self.cancel();
		self.undo.clear();
		self.redo.clear();
		self.cursor = None;
		Ok(&mut self.spaces)
	}
	pub fn cancel(&mut self) {
		self.gesture.cancel();
		self.picked = None;
		self.tear = None
	}
	fn commit(&mut self, next: Scene<N>, step: Step) {
		let previous = std::mem::replace(self.spaces.current_mut(), next);
		match step {
			Step::Undo => {
				self.undo.pop_back();
				self.redo.push_back(previous);
			}
			Step::New | Step::Redo => {
				if step == Step::New {
					self.redo.clear()
				} else {
					self.redo.pop_back();
				}
				if self.limit > 0 {
					if self.undo.len() == self.limit {
						self.undo.pop_front();
					}
					self.undo.push_back(previous)
				}
			}
		}
	}
	pub fn command(&mut self, c: Command, allow: impl Fn(&Scene<N>, &Scene<N>) -> bool) -> Result<(), Error> {
		if self.pending.is_some() {
			return Err(Error::Busy);
		}
		self.cancel();
		let (next, step) = match c {
			Command::Undo => (self.undo.back().ok_or(Error::Unknown)?.clone(), Step::Undo),
			Command::Redo => (self.redo.back().ok_or(Error::Unknown)?.clone(), Step::Redo),
			_ => {
				let mut n = self.scene().clone();
				edit(&mut n, c, self.spaces.pool())?;
				(n, Step::New)
			}
		};
		if !allow(self.scene(), &next) {
			return Err(Error::Busy);
		}
		if let Some(&id) = next.0.keys().find(|k| !self.scene().0.contains_key(k)) {
			self.pending = Some(Pending { id, next, step });
		} else if next != *self.scene() {
			if matches!(c, Command::Select(_)) {
				*self.spaces.current_mut() = next
			} else {
				self.commit(next, step)
			}
		}
		Ok(())
	}
	/// Bind to satellite read. The proposed geometry is visible before ownership changes.
	pub fn geometry(&self, id: u32) -> Option<Floating> {
		self.pending
			.as_ref()
			.filter(|p| p.id == id)
			.map_or(self.scene(), |p| &p.next)
			.surface(id)?
			.floating
	}
	pub fn opened(&mut self, id: u32) {
		if self.pending.as_ref().is_some_and(|p| p.id == id) {
			let p = self.pending.take().unwrap();
			self.commit(p.next, p.step)
		}
	}
	/// A failed creation does not consume Undo/Redo. Normal close joins all
	/// remaining tabs to the supplied primary tab in a single history step.
	pub fn window(&mut self, id: u32, g: Option<Floating>, home: u32) -> Result<(), Error> {
		if self.pending.as_ref().is_some_and(|p| p.id == id) {
			if g.is_none() {
				self.pending = None
			}
			return Ok(());
		}
		if !self.spaces.pool().contains(&id) {
			return Err(Error::Invalid);
		}
		if let Some(rect) = g {
			self.spaces.current_mut().surface_mut(id).ok_or(Error::Unknown)?.floating = Some(rect);
		} else if self.scene().surface(id).is_some() {
			let mut n = self.scene().clone();
			if n.owner(home) == Some(id) {
				return Err(Error::Invalid);
			}
			let mut target = home;
			let active = n.0[&id].tree.selected(n.0[&id].tree.ids().next().unwrap()).unwrap();
			let ids: Vec<_> = n.0[&id].tree.ids().collect();
			for panel in ids {
				edit(
					&mut n,
					Command::Move {
						panel,
						target,
						at: DropAt::Tab,
						before: false,
						group: false,
					},
					self.spaces.pool(),
				)?;
				target = panel
			}
			n.apply(Edit::Select(active))?;
			self.cancel();
			self.commit(n, Step::New)
		}
		Ok(())
	}
	/// F6 cycles the cursor, F7 picks, F8 places, F9 tears off. Shift selects a group.
	pub fn key(
		&mut self,
		key: DockKey,
		group: bool,
		geometry: Floating,
		allow: impl Fn(&Scene<N>, &Scene<N>) -> bool,
	) -> Result<(), Error> {
		let mut ids = self.scene().0.values().flat_map(|s| s.tree.ids());
		let first = ids.next().ok_or(Error::Unknown)?;
		let current = self.cursor.unwrap_or(first);
		let following = if current == first {
			ids.next()
		} else {
			ids.find(|&i| i == current).and_then(|_| ids.next())
		};
		drop(ids);
		let c = match key {
			DockKey::Cancel => {
				self.cursor = None;
				self.cancel();
				return Ok(());
			}
			DockKey::Next => {
				let k = if self.cursor.is_none() { first } else { following.unwrap_or(first) };
				self.cursor = Some(k);
				return Ok(());
			}
			DockKey::Pick => {
				self.picked = Some((current, group));
				return Ok(());
			}
			DockKey::Place => {
				if let Some((panel, group)) = self.picked {
					Command::Move {
						panel,
						target: current,
						group,
						at: DropAt::Tab,
						before: false,
					}
				} else {
					Command::Select(current)
				}
			}
			DockKey::Detach => Command::Float {
				panel: current,
				geometry,
				group,
			},
			DockKey::Undo => Command::Undo,
			DockKey::Redo => Command::Redo,
		};
		self.command(c, allow)
	}
	pub fn pointer(
		&mut self,
		region: Option<Region>,
		pointer: Pointer,
		group: bool,
		desktop: Option<[i32; 2]>,
		size: [u32; 2],
		allow: impl Fn(&Scene<N>, &Scene<N>) -> bool,
	) -> bool {
		if self.pending.is_some() {
			return false;
		}
		self.tear = None;
		if pointer.phase == Phase::Press {
			self.group = group;
			self.picked = None
		}
		if let Some(d) = &self.gesture.drag
			&& let Hit::Tab(panel) = d.hit
		{
			if pointer.phase == Phase::Press {
				self.cursor = None
			} else if matches!(pointer.phase, Phase::Release | Phase::Motion)
				&& let Some(origin) = desktop
				&& pointer.at.is_none()
				&& pointer.delta[0].abs().max(pointer.delta[1].abs()) >= 16.
				&& d.snapshot == *self.scene()
			{
				let cmd = Command::Float {
					panel,
					group: self.group,
					geometry: Floating { origin, size },
				};
				if pointer.phase == Phase::Release {
					self.gesture.cancel();
					let _ = self.command(cmd, allow);
				} else {
					self.gesture.preview = None;
					let mut next = self.scene().clone();
					if edit(&mut next, cmd, self.spaces.pool()).is_ok() && allow(self.scene(), &next) {
						self.tear = Some(origin)
					}
				}
				return true;
			}
		}
		let pool = self.spaces.pool().to_vec();
		let group = self.group;
		let mut previous = None;
		let mut selected = None;
		let handled = self.gesture.drive(&mut self.spaces, region, pointer, |n, e| {
			let cmd = match e {
				Edit::Select(id) => {
					selected = Some(id);
					Command::Select(id)
				}
				Edit::Move {
					panel,
					to: _,
					target,
					at,
					before,
				} => Command::Move {
					panel,
					target,
					at,
					before,
					group,
				},
				Edit::Resize(id, d) => Command::Resize(id, d),
			};
			let before = n.clone();
			let accepted = edit(n, cmd, &pool).is_ok() && allow(&before, n);
			if accepted && pointer.phase == Phase::Release {
				previous = Some(before)
			}
			accepted
		});
		if let Some(id) = selected {
			if previous.is_some() {
				self.cursor = Some(id)
			}
		} else if let Some(old) = previous
			&& old != *self.scene()
		{
			let new = std::mem::replace(self.spaces.current_mut(), old);
			self.commit(new, Step::New)
		}
		handled
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	const G: Floating = Floating {
		origin: [700, 100],
		size: [460, 560],
	};
	fn init() -> Workbench<16> {
		let mut t = Tree::new(1).unwrap();
		t.dock(2, 1, DropAt::Tab).unwrap();
		t.dock(3, 2, DropAt::Side(unuit::layout::Edge::Right, 500)).unwrap();
		let s = Scene::new([(10, SurfaceLayout { tree: t, floating: None })]).unwrap();
		Workbench::new(Spaces::new("x", s).unwrap().satellites(&[20, 30]).unwrap(), 4)
	}
	#[test]
	fn group_and_history_are_transactional() {
		let mut w = init();
		let before = w.scene().clone();
		let f = Command::Float {
			panel: 1,
			group: true,
			geometry: G,
		};
		assert_eq!(w.command(f, |_, n| n.owner(2) == Some(10)), Err(Error::Busy));
		w.command(f, |_, _| true).unwrap();
		assert_eq!(w.scene(), &before);
		w.window(20, None, 3).unwrap();
		assert_eq!(w.scene(), &before);
		assert!(!w.can_undo());
		w.command(f, |_, _| true).unwrap();
		w.opened(20);
		let after = w.scene().clone();
		assert_eq!(after.0[&20].tree.selected(1), Ok(2));
		assert_eq!(after.0[&20].tree.ids().collect::<Vec<_>>(), [1, 2]);
		let data = w.spaces().encode().unwrap();
		assert_eq!(
			Spaces::restore_satellites(&before, &data, &[20, 30], |_, _| true)
				.unwrap()
				.current(),
			&after
		);
		w.command(Command::Undo, |_, _| true).unwrap();
		assert_eq!(w.scene(), &before);
		w.command(Command::Redo, |_, _| true).unwrap();
		w.window(20, None, 3).unwrap();
		assert!(w.can_redo());
		w.command(Command::Redo, |_, _| true).unwrap();
		w.opened(20);
		assert_eq!(w.scene(), &after);
		w.command(
			Command::Move {
				panel: 1,
				target: 3,
				at: DropAt::Tab,
				before: false,
				group: true,
			},
			|_, _| true,
		)
		.unwrap();
		assert!(w.geometry(20).is_none());
		assert_eq!(w.scene().0[&10].tree.selected(1), Ok(2));
		w.command(Command::Undo, |_, _| true).unwrap();
		w.opened(20);
		w.window(20, None, 3).unwrap();
		assert!(!w.can_redo());
	}
	#[test]
	fn keyboard_retains_main_and_moves_last_tab() {
		let mut w = init();
		for k in [DockKey::Next, DockKey::Detach] {
			w.key(k, false, G, |_, _| true).unwrap()
		}
		w.opened(20);
		for k in [DockKey::Pick, DockKey::Next, DockKey::Place] {
			w.key(k, false, G, |_, _| true).unwrap()
		}
		assert_eq!(w.scene().owner(1), Some(10));
		assert_eq!(w.geometry(20), None);
	}
}
