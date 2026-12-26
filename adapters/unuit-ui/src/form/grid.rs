//! Opt-in row interaction. Column indices are fixed for the lifetime of a table.
//! Only the active editor owns a Field. No per-cell widgets are retained.
use super::*;
use crate::{Editor, Field, Outcome, Row};
use std::path::PathBuf;
const GRIP: f32 = 26.;

#[derive(Clone, Copy, Default)]
pub struct GridOptions {
	pub multiple: bool,
	pub reorder: bool,
	/// Accept path candidates for this scope. Enable on at most one grid.
	pub files: bool,
}
pub type CellRule = fn(&str) -> Result<(), &'static str>;
#[derive(Clone, Copy)]
pub(super) enum Role {
	Text,
	Edit(CellRule),
	Button,
	Split,
	Check,
}
impl Column {
	/// Uses literal true / false cells. Malformed values cannot be toggled.
	pub fn checkbox(mut self) -> Self {
		#[cfg(feature = "forms")]
		{
			self.scale = None;
		}
		self.role = Role::Check;
		self
	}
	pub fn split_button(mut self) -> Self {
		#[cfg(feature = "forms")]
		{
			self.scale = None;
		}
		self.role = Role::Split;
		self
	}
	#[cfg(feature = "forms")]
	pub fn slider(mut self, n: crate::Number) -> Self {
		self.role = Role::Edit(|_| Ok(()));
		self.scale = Some(Box::new(n));
		self
	}

	pub fn editable(mut self, rule: CellRule) -> Self {
		#[cfg(feature = "forms")]
		{
			self.scale = None;
		}
		self.role = Role::Edit(rule);
		self
	}
	/// Nonempty cell text labels the button. Empty text disables it.
	pub fn button(mut self) -> Self {
		#[cfg(feature = "forms")]
		{
			self.scale = None;
		}
		self.role = Role::Button;
		self
	}
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell<K> {
	pub row: K,
	pub column: usize,
}
#[derive(Debug, PartialEq, Eq)]
pub enum GridEvent<K> {
	Action(Cell<K>),
	Menu(Cell<K>),
	Edited(Cell<K>),
	Moved { rows: Vec<K>, target: K, after: bool },
	File(PathBuf),
}
struct Draft<K> {
	deleted: bool,
	cell: Cell<K>,
	original: String,
	field: Field,
}
pub(super) struct Grid<K> {
	options: GridOptions,
	pub(super) list: bool,
	marked: Vec<K>,
	anchor: Option<K>,
	col: usize,
	edit: Option<Box<Draft<K>>>,
	disabled: Vec<(Cell<K>, String)>,
	event: Option<GridEvent<K>>,
	pub(super) rev: u64,
}
impl<K: Copy + Eq> Grid<K> {
	pub(super) fn new(options: GridOptions, selected: Option<K>) -> Self {
		Self {
			options,
			list: false,
			marked: selected.into_iter().collect(),
			anchor: selected,
			col: 0,
			edit: None,
			disabled: Vec::new(),
			event: None,
			rev: 0,
		}
	}
	pub(super) fn reason(&self, c: Cell<K>) -> Option<&str> {
		self.disabled.iter().find(|(k, _)| *k == c).map(|(_, v)| v.as_str())
	}
	pub(super) fn resync(&mut self, sel: Option<K>) {
		self.marked = sel.into_iter().collect();
		self.anchor = sel;
		self.rev = self.rev.wrapping_add(1);
	}
	pub(super) fn removed(&mut self, changes: &[RowChange<K>]) {
		if let Some(d) = &mut self.edit
			&& changes.iter().any(|v| matches!(v,RowChange::Remove(k) if *k==d.cell.row))
		{
			d.deleted = true;
		}
	}
	fn select(&mut self, rows: &[Record<K>], row: K, toggle: bool, extend: bool) {
		let anchor = self.anchor.and_then(|k| rows.iter().position(|r| r.id == k));
		if self.options.multiple
			&& extend
			&& let Some(a) = anchor
		{
			let b = rows.iter().position(|r| r.id == row).unwrap();
			if !toggle {
				self.marked.clear()
			}
			for r in &rows[a.min(b)..=a.max(b)] {
				if !toggle || !self.marked.contains(&r.id) {
					self.marked.push(r.id)
				}
			}
		} else {
			self.anchor = Some(row);
			if self.options.multiple && toggle && self.marked.contains(&row) {
				self.marked.retain(|k| *k != row)
			} else {
				if !self.options.multiple || !toggle {
					self.marked.clear()
				}
				self.marked.push(row)
			}
		}
	}
	pub(super) fn refresh(&mut self, rows: &[Record<K>]) {
		self.rev = self.rev.wrapping_add(1);
		let exists = |k| rows.iter().any(|r| r.id == k);
		self.marked.retain(|&k| exists(k));
		self.anchor = self.anchor.filter(|&k| exists(k));
		self.disabled.retain(|(c, _)| exists(c.row));
		if self.edit.as_ref().is_some_and(|d| !exists(d.cell.row)) {
			self.edit = None
		}
		self.event = None;
	}
}
#[cfg(feature = "forms")]
fn scale_cell<K>(s: &mut impl Surface, b: Bounds, n: &crate::Number, v: i64, style: PanelStyle<K>, enabled: bool) -> Result<(), Error> {
	let colors = style.field.colors;
	let w = b.w - 100.;
	let pos = 12. + w * n.fraction(v);
	let ink = if enabled { colors.focus } else { colors.muted };
	s.rect(b.local(12., b.h / 2. - 1.5, w, 3.), 1., colors.border, 0.);
	s.rect(b.local(12., b.h / 2. - 1.5, pos - 12., 3.), 1., ink, 0.);
	s.rect(b.local(pos - 6., b.h / 2. - 6., 12., 12.), 6., ink, 0.);
	let text = format!("{} {}", n.unit().format(v).unwrap(), n.unit().label);
	caption(s, b.local(b.w - 73., 0., 69., b.h), &text, 14., colors.text, false)
}
impl<K: Copy + Eq> Table<K> {
	pub(super) fn primary(&self) -> Option<K> {
		self.grid.as_ref()?.marked.last().copied()
	}
	pub(super) fn editing_row(&self) -> Option<K> {
		Some(self.grid.as_ref()?.edit.as_ref()?.cell.row)
	}
	pub(super) fn grip(&self) -> f32 {
		if self.sort.is_empty() && self.grid.as_ref().is_some_and(|g| g.options.reorder) {
			GRIP
		} else {
			0.
		}
	}
	pub(super) fn selected(&self, key: K, primary: Option<K>) -> bool {
		self.grid.as_ref().map_or(primary == Some(key), |g| g.marked.contains(&key))
	}
}
impl<K: Copy + Eq + Hash> Control<K> {
	pub fn grid(
		id: K,
		columns: impl IntoIterator<Item = Column>,
		rows: impl IntoIterator<Item = Record<K>>,
		selected: Option<K>,
		visible: usize,
		options: GridOptions,
	) -> Result<Self, DataError<K>> {
		let mut control = Self::table(id, columns, rows, selected, visible)?;
		let Some(Visual::Choices(g)) = control.visual.as_deref_mut() else {
			unreachable!()
		};
		let t = g.table_mut().unwrap();
		if let Some(grid) = &mut t.grid {
			grid.options = options
		} else {
			t.grid = Some(Box::new(Grid::new(options, selected)));
		}
		Ok(control)
	}
	/// A single column without a header. Drag only by the leading grip.
	pub fn reorder_list(
		id: K,
		items: impl IntoIterator<Item = (K, String)>,
		selected: Option<K>,
		visible: usize,
	) -> Result<Self, DataError<K>> {
		let mut c = Self::grid(
			id,
			[Column::new("", 128.)],
			items.into_iter().map(|(k, s)| Record::new(k, [s])),
			selected,
			visible,
			GridOptions {
				multiple: true,
				reorder: true,
				files: false,
			},
		)?;
		let Some(Visual::Choices(g)) = c.visual.as_deref_mut() else {
			unreachable!()
		};
		g.table_mut().unwrap().grid.as_mut().unwrap().list = true;
		Ok(c)
	}
}
impl<K: Copy + Eq> Group<K> {
	pub(super) fn table_mut(&mut self) -> Option<&mut Table<K>> {
		match &mut self.data.as_mut()?.model {
			Model::Table(t) => Some(t),
			_ => None,
		}
	}
	pub(in crate::form) fn table(&self) -> Option<&Table<K>> {
		match &self.data.as_ref()?.model {
			Model::Table(t) => Some(t),
			_ => None,
		}
	}
}
impl<K: Copy + Eq> Form<K> {
	fn grid(&self, id: K) -> Option<&Grid<K>> {
		self.group(id)?.table()?.grid.as_deref()
	}
	fn grid_mut(&mut self, id: K) -> Option<&mut Grid<K>> {
		self.group_mut(id)?.table_mut()?.grid.as_deref_mut()
	}
	pub fn marked(&self, id: K) -> Option<&[K]> {
		Some(&self.grid(id)?.marked)
	}
	pub fn selection_anchor(&self, id: K) -> Option<K> {
		self.grid(id)?.anchor
	}
	/// Drain immediately in the Activate or Changed hook, before model replacement.
	pub fn take_grid_event(&mut self, id: K) -> Option<GridEvent<K>> {
		self.grid_mut(id)?.event.take()
	}
	pub fn editing(&self, id: K) -> Option<Cell<K>> {
		Some(self.grid(id)?.edit.as_ref()?.cell)
	}
	pub(crate) fn cell_field(&self, id: K) -> Option<&Field> {
		Some(&self.grid(id)?.edit.as_ref()?.field)
	}
	pub(crate) fn cell_field_mut(&mut self, id: K) -> Option<&mut Field> {
		Some(&mut self.grid_mut(id)?.edit.as_mut()?.field)
	}
	pub fn disable_cell(&mut self, id: K, c: Cell<K>, reason: Option<String>) -> Result<(), DataError<K>> {
		self.cell_value(id, c)?;
		let g = self.grid_mut(id).ok_or(WrongKind)?;
		g.disabled.retain(|(cell, _)| *cell != c);
		if let Some(reason) = reason {
			g.disabled.push((c, reason))
		}
		g.rev = g.rev.wrapping_add(1);
		Ok(())
	}
	pub fn cell_value(&self, id: K, c: Cell<K>) -> Result<&str, DataError<K>> {
		self.group(id)
			.and_then(Group::table)
			.ok_or(WrongKind)?
			.rows
			.iter()
			.find(|r| r.id == c.row)
			.ok_or(Missing(c.row))?
			.cells
			.get(c.column)
			.map(String::as_str)
			.ok_or(InvalidColumn)
	}
	pub fn select_row(&mut self, id: K, row: K, toggle: bool, extend: bool) -> Outcome<K> {
		let first = self.group(id).map_or(0, |g| g.first);
		if self.composing() || self.editing(id).is_some() || self.grid(id).is_none() || !self.focus_on(id) {
			return Outcome::Consumed;
		}
		let g = self.group_mut(id).unwrap();
		let Some(i) = g.options.iter().position(|o| o.id == row) else {
			return Outcome::Consumed;
		};
		let t = g.table_mut().unwrap();
		let grid = t.grid.as_mut().unwrap();
		grid.select(&t.rows, row, toggle, extend);
		grid.rev = grid.rev.wrapping_add(1);
		g.selected = if grid.marked.contains(&row) {
			Some(row)
		} else {
			grid.marked.last().copied()
		};
		g.first = first;
		g.cursor = Some(i);
		g.reveal();
		Outcome::Changed(id)
	}
	pub fn begin_cell(&mut self, id: K, c: Cell<K>) -> Result<(), DataError<K>> {
		let group = self.group(id).ok_or(WrongKind)?;
		let value = if let Some(t) = group.table()
			&& let Some(source) = &t.source
		{
			if c.column >= t.columns.len() {
				return Err(InvalidColumn);
			}
			if !group.options.iter().any(|o| o.id == c.row) {
				return Err(Missing(c.row));
			}
			source(c.row, c.column)
		} else {
			self.cell_value(id, c)?.to_owned()
		};
		let t = self.group(id).unwrap().table().unwrap();
		let grid = t.grid.as_ref().ok_or(WrongKind)?;
		if !matches!(t.columns[c.column].role, Role::Edit(_)) || grid.reason(c).is_some() || grid.edit.is_some() || self.composing() {
			return Err(Unavailable);
		}
		let mut field = Field::new(Editor::new(value.clone()).map_err(|_| Unavailable)?, 32);
		field.key(Key::SelectAll, false);
		if !self.focus_on(id) {
			return Err(Unavailable);
		}
		self.epoch = self.epoch.wrapping_add(1);
		let g = self.group_mut(id).unwrap();
		g.cursor = g.options.iter().position(|o| o.id == c.row);
		g.reveal();
		let grid = g.table_mut().unwrap().grid.as_mut().unwrap();
		grid.col = c.column;
		grid.edit = Some(Box::new(Draft {
			deleted: false,
			cell: c,
			original: value,
			field,
		}));
		Ok(())
	}
	pub fn cancel_cell(&mut self, id: K) -> bool {
		if self.grid_mut(id).and_then(|g| g.edit.take()).is_none() {
			return false;
		}
		self.epoch = self.epoch.wrapping_add(1);
		true
	}
	pub fn commit_cell(&mut self, id: K) -> Result<Cell<K>, DataError<K>> {
		let t = self.group_mut(id).and_then(Group::table_mut).ok_or(WrongKind)?;
		let grid = t.grid.as_mut().ok_or(WrongKind)?;
		let c = grid.edit.as_ref().ok_or(Unavailable)?.cell;
		let disabled = grid.reason(c).is_some();
		let d = grid.edit.as_mut().unwrap();
		if d.field.composing() || disabled {
			return Err(Unavailable);
		}
		if d.deleted {
			return Err(Missing(c.row));
		}
		if t.source.is_none() && t.rows.iter().find(|r| r.id == c.row).ok_or(Missing(c.row))?.cells[c.column] != d.original {
			d.field.reject("Value changed");
			return Err(Conflict(c.row));
		}
		let Role::Edit(rule) = t.columns[c.column].role else {
			return Err(Unavailable);
		};
		if let Err(msg) = rule(d.field.value()) {
			d.field.reject(msg);
			return Err(InvalidValue(c.row));
		}
		let text = d.field.value().to_owned();
		#[cfg(feature = "forms")]
		let text = if let Some(n) = &t.columns[c.column].scale {
			let Ok(v) = n.parse(&text) else {
				d.field.reject(n.message);
				return Err(InvalidValue(c.row));
			};
			n.unit().format(v).unwrap()
		} else {
			text
		};
		if t.source.is_some() {
			let (_, set) = t.setters.iter().find(|v| v.0 == c.column).ok_or(Unavailable)?;
			if !set(c, &d.original, &text) {
				d.field.reject("Value changed");
				return Err(Conflict(c.row));
			}
			t.rows.retain(|r| r.id != c.row);
			grid.rev = grid.rev.wrapping_add(1);
			self.cancel_cell(id);
		} else {
			self.cancel_cell(id);
			self.set_cell(id, c.row, c.column, text)?;
		}
		self.group_mut(id).unwrap().reveal();
		self.grid_mut(id).unwrap().event = Some(GridEvent::Edited(c));
		Ok(c)
	}
	/// Move the selected block (or only the grabbed row) in current display order.
	pub fn move_rows(&mut self, id: K, source: K, target: K, after: bool) -> Result<bool, DataError<K>> {
		let g = self.group_mut(id).ok_or(WrongKind)?;
		let t = g.table_mut().ok_or(WrongKind)?;
		let grid = t.grid.as_ref().ok_or(WrongKind)?;
		if !grid.options.reorder || !t.sort.is_empty() || grid.edit.is_some() {
			return Err(Unavailable);
		}
		for k in [source, target] {
			if !t.rows.iter().any(|r| r.id == k) {
				return Err(Missing(k));
			}
		}
		let multi = grid.marked.contains(&source);
		let moving = |k| if multi { grid.marked.contains(&k) } else { k == source };
		if moving(target) {
			return Ok(false);
		}
		let order: Vec<_> = t.rows.iter().map(|r| r.id).collect();
		let (block, mut rest): (Vec<_>, Vec<_>) = t.rows.drain(..).partition(|r| moving(r.id));
		let rows = block.iter().map(|r| r.id).collect();
		let at = rest.iter().position(|r| r.id == target).unwrap() + usize::from(after);
		rest.splice(at..at, block);
		t.rows = rest;
		if t.rows.iter().map(|r| r.id).eq(order) {
			return Ok(false);
		}
		g.refresh_data();
		g.cursor = g.options.iter().position(|o| o.id == source);
		g.reveal();
		g.table_mut().unwrap().grid.as_mut().unwrap().event = Some(GridEvent::Moved { rows, target, after });
		Ok(true)
	}
	pub(crate) fn grid_submit(&mut self, id: K, tab: Option<bool>) -> Outcome<K> {
		let Ok(c) = self.commit_cell(id) else { return Outcome::Consumed };
		if let Some(back) = tab {
			let t = self.group(id).unwrap().table().unwrap();
			let n = t.columns.len();
			let rows = &self.group(id).unwrap().options;
			let start = rows.iter().position(|r| r.id == c.row).unwrap() * n + c.column;
			let mut indices = 0..rows.len() * n;
			let allowed = |i: &usize| {
				matches!(t.columns[i % n].role, Role::Edit(_))
					&& t.grid
						.as_ref()
						.unwrap()
						.reason(Cell {
							row: rows[i / n].id,
							column: i % n,
						})
						.is_none()
			};
			let next = if back {
				indices.take(start).rfind(allowed)
			} else {
				indices.find(|i| *i > start && allowed(i))
			};
			if let Some(i) = next {
				let cell = Cell {
					row: rows[i / n].id,
					column: i % n,
				};
				let _ = self.begin_cell(id, cell);
			} else {
				self.tab(back);
			}
		}
		Outcome::Changed(id)
	}
	pub(crate) fn grid_key(&mut self, id: K, key: Key, shift: bool, repeat: bool) -> Option<Outcome<K>> {
		let grid = self.grid(id)?;
		if grid.edit.is_some() {
			if key == Key::Escape {
				self.cancel_cell(id);
				return Some(Outcome::Consumed);
			}
			return None;
		}
		let row = self.candidate(id)?;
		let group = self.group(id)?;
		if matches!(key, Key::Enter | Key::Space) && !group.range().contains(&group.cursor?) {
			self.group_mut(id)?.reveal();
			return Some(Outcome::Consumed);
		}
		let col = grid.col;
		let n = self.group(id)?.table()?.columns.len();
		Some(match key {
			Key::Move(Motion::Left | Motion::Right) => {
				self.grid_mut(id)?.col = if key == Key::Move(Motion::Left) {
					col.saturating_sub(1)
				} else {
					(col + 1).min(n - 1)
				};
				Outcome::Consumed
			}
			Key::Space if !repeat && !shift && matches!(self.group(id)?.table()?.columns[col].role, Role::Check) => {
				self.cell_press(id, Cell { row, column: col }, false, false, true)
			}
			Key::Space if !repeat => self.select_row(id, row, true, shift),
			Key::Enter if !repeat => self.cell_press(id, Cell { row, column: col }, false, false, true),
			Key::SelectAll if grid.options.multiple => {
				let g = self.group_mut(id)?;
				let t = g.table_mut()?;
				let grid = t.grid.as_mut()?;
				grid.marked = t.rows.iter().map(|r| r.id).collect();
				grid.anchor = grid.marked.first().copied();
				grid.rev = grid.rev.wrapping_add(1);
				g.selected = Some(row);
				Outcome::Changed(id)
			}
			Key::Up | Key::Down if shift => {
				self.group_mut(id)?.key(id, key, repeat);
				self.select_row(id, self.candidate(id)?, false, true)
			}
			_ => return None,
		})
	}
	#[cfg(feature = "routing")]
	pub(super) fn cell_menu(&mut self, id: K, c: Cell<K>) -> Outcome<K> {
		if self.composing()
			|| self.editing(id).is_some()
			|| !self.enabled(id)
			|| !self.cell_value(id, c).is_ok_and(|s| !s.is_empty())
			|| self.grid(id).is_none_or(|g| g.reason(c).is_some())
		{
			return Outcome::Consumed;
		}
		let group = self.group_mut(id).unwrap();
		let Some(i) = group.options.iter().position(|o| o.id == c.row) else {
			return Outcome::Consumed;
		};
		group.cursor = Some(i);
		if !group.range().contains(&i) {
			group.reveal();
			return Outcome::Consumed;
		}
		self.focus_on(id);
		let grid = self.grid_mut(id).unwrap();
		grid.col = c.column;
		grid.event = Some(GridEvent::Menu(c));
		Outcome::Activate(id)
	}
	pub(super) fn cell_press(&mut self, id: K, c: Cell<K>, ctrl: bool, shift: bool, enter: bool) -> Outcome<K> {
		if self.editing(id).is_some() || self.composing() || !self.enabled(id) {
			return Outcome::Consumed;
		}
		let Some(t) = self.group(id).and_then(Group::table) else {
			return Outcome::Consumed;
		};
		let Some(col) = t.columns.get(c.column) else {
			return Outcome::Consumed;
		};
		let first = self.group(id).unwrap().first;
		let role = col.role;
		let Some(grid) = t.grid.as_ref() else { return Outcome::Consumed };
		let enabled = grid.reason(c).is_none();
		let editing = enter
			|| self.focus() == Some(id) && self.candidate(id) == Some(c.row) && grid.col == c.column && self.selected(id) == Some(c.row);
		if !self.focus_on(id) {
			return Outcome::Consumed;
		}
		let g = self.group_mut(id).unwrap();
		let Some(i) = g.options.iter().position(|o| o.id == c.row) else {
			return Outcome::Consumed;
		};
		g.first = first;
		g.cursor = Some(i);
		g.reveal();
		self.grid_mut(id).unwrap().col = c.column;
		if !ctrl && !shift {
			match role {
				Role::Check if enabled => {
					let next = match self.cell_value(id, c) {
						Ok("true") => "false",
						Ok("false") => "true",
						_ => return Outcome::Consumed,
					};
					if self.set_cell(id, c.row, c.column, next).is_ok() {
						self.grid_mut(id).unwrap().event = Some(GridEvent::Edited(c));
						return Outcome::Changed(id);
					}
					return Outcome::Consumed;
				}
				Role::Button | Role::Split => {
					if !enabled || !self.cell_value(id, c).is_ok_and(|s| !s.is_empty()) {
						return Outcome::Consumed;
					}
					self.grid_mut(id).unwrap().event = Some(GridEvent::Action(c));
					return Outcome::Activate(id);
				}
				Role::Edit(_) if editing && enabled => {
					let _ = self.begin_cell(id, c);
					return Outcome::Consumed;
				}
				_ => {}
			}
		}
		if ctrl || shift {
			self.clicked = None;
			return self.select_row(id, c.row, ctrl, shift);
		}
		// Keep every marked row, so that a decision can apply to all of them.
		if enter && self.selected(id) == Some(c.row) {
			return Outcome::Decided { list: id, row: c.row };
		}
		let out = self.select_row(id, c.row, false, false);
		if enter { out } else { self.decide(id, c.row, out) }
	}
	#[cfg(feature = "routing")]
	pub(crate) fn grid_shortcut(
		&mut self,
		id: K,
		k: &winit::keyboard::Key,
		mods: winit::keyboard::ModifiersState,
		repeat: bool,
	) -> Option<Outcome<K>> {
		use winit::keyboard::{Key as W, ModifiersState as M, NamedKey as N};
		let grid = self.grid(id)?;
		if grid.edit.is_some() {
			if self.composing() {
				return Some(Outcome::Consumed);
			}
			if *k == W::Named(N::Escape) {
				self.cancel_cell(id);
				return Some(Outcome::Consumed);
			}
			if *k == W::Named(N::Tab) && (mods.is_empty() || mods == M::SHIFT) {
				return Some(self.grid_submit(id, Some(mods.shift_key())));
			}
			return None;
		}
		match k {
			W::Named(N::F2) if mods.is_empty() => {
				let row = self.candidate(id)?;
				let t = self.group(id)?.table()?;
				let col = (0..t.columns.len())
					.map(|i| (i + grid.col) % t.columns.len())
					.find(|&j| matches!(t.columns[j].role, Role::Edit(_)) && grid.reason(Cell { row, column: j }).is_none());
				if let Some(column) = col {
					let _ = self.begin_cell(id, Cell { row, column });
				}
				Some(Outcome::Consumed)
			}
			W::Character(s) if mods == M::CONTROL && s.eq_ignore_ascii_case("a") => self.grid_key(id, Key::SelectAll, false, repeat),
			W::Named(N::Space) if mods == M::CONTROL && !repeat => Some(self.select_row(id, self.candidate(id)?, true, false)),
			W::Named(N::ArrowDown) if mods == M::ALT && matches!(self.group(id)?.table()?.columns[grid.col].role, Role::Split) => {
				let cell = Cell {
					row: self.candidate(id)?,
					column: grid.col,
				};
				Some(if repeat { Outcome::Consumed } else { self.cell_menu(id, cell) })
			}
			W::Named(N::ArrowUp | N::ArrowDown) if mods == M::ALT && grid.options.reorder => {
				let down = *k == W::Named(N::ArrowDown);
				let row = self.candidate(id)?;
				let rows = self.records(id)?;
				let i = rows.iter().position(|r| r.id == row)?;
				let skip = |r: &&Record<K>| !grid.marked.contains(&row) || !grid.marked.contains(&r.id);
				let next = if down {
					rows[i + 1..].iter().find(skip)
				} else {
					rows[..i].iter().rfind(skip)
				};
				Some(
					if let Some(r) = next
						&& self.move_rows(id, row, r.id, down) == Ok(true)
					{
						Outcome::Changed(id)
					} else {
						Outcome::Consumed
					},
				)
			}
			_ => None,
		}
	}
	#[cfg(feature = "routing")]
	pub(crate) fn grid_copy(&self, id: K) -> Option<String> {
		let grid = self.grid(id)?;
		Some(
			self.records(id)?
				.iter()
				.filter(|r| grid.marked.contains(&r.id))
				.map(|r| r.cells.join("\t"))
				.collect::<Vec<_>>()
				.join("\n"),
		)
	}
	#[cfg(feature = "routing")]
	pub(crate) fn file_candidate(&mut self, path: &std::path::Path) -> Outcome<K> {
		let mut targets = self
			.controls
			.iter()
			.filter(|a| a.enabled && self.grid(a.id).is_some_and(|g| g.options.files));
		let Some(id) = targets.next().map(|a| a.id) else {
			return Outcome::Forward;
		};
		if targets.next().is_some() || self.composing() {
			return Outcome::Consumed;
		}
		self.grid_mut(id).unwrap().event = Some(GridEvent::File(path.to_owned()));
		Outcome::Changed(id)
	}
}
impl<K: Copy + Eq> Table<K> {
	pub(super) fn draw_cells<S: Surface>(
		&mut self,
		row: Bounds,
		index: usize,
		state: (K, bool, bool),
		style: PanelStyle<K>,
		s: &mut S,
		place: &mut impl FnMut(Placed<K, S::Text>),
	) -> Result<(), Error> {
		let (id, enabled, focus) = state;
		let r = &self.rows[index];
		let colors = style.field.colors;
		let size = style.field.size;
		let ink = if enabled { colors.text } else { colors.muted };
		if self.grip() > 0. {
			for offset in [-4., 0., 4.] {
				s.rect(row.local(8., row.h / 2. + offset, 11., 1.5), 0., colors.muted, 0.)
			}
		}
		for (j, ((&cb, col), value)) in self.cells.iter().zip(&self.columns).zip(&r.cells).enumerate() {
			let b = Bounds { y: row.y, h: row.h, ..cb };
			if let Some(grid) = self.grid.as_mut() {
				let c = Cell { row: r.id, column: j };

				if let Some(d) = grid.edit.as_mut().filter(|d| d.cell == c) {
					let frame = if b.w >= 56. { b.inset(2., 2.) } else { row.inset(2., 2.) };
					let zero = frame.local(frame.w, 0., 0., 0.);
					let note = if d.field.issue().is_some() && frame.w >= 116. {
						let w = (frame.w * 0.6).min(frame.w - 56.);
						frame.local(frame.w - w, 0., w, frame.h)
					} else {
						zero
					};
					let frame = Bounds {
						w: frame.w - note.w,
						..frame
					};
					let bounds = unuit::layout::FieldRow {
						frame,
						text: frame,
						action: zero,
						leading: zero,
						feedback: note,
					};
					let p = style.field.draw(
						Row {
							id,
							caption: Default::default(),
							label: None,
							bounds,
							enabled,
							focused: focus,
							field: &mut d.field,
						},
						s,
					)?;
					if d.field.issue().is_some() {
						s.rect(frame.local(3., frame.h - 3., frame.w - 6., 2.), 1., colors.error, 0.);
					}
					place(Placed::Field(p));
					if b.w < 56. {
						break;
					}
					continue;
				}
				if focus && grid.col == j {
					style.ring(s, b, colors.focus)
				}
				if let Some(reason) = grid.reason(c) {
					cell(s, b, col, reason, colors.muted, size)?;
					continue;
				}
				#[cfg(feature = "forms")]
				if let Some(n) = &col.scale
					&& let Ok(v) = n.parse(value)
					&& b.w >= 152.
				{
					scale_cell(s, b, n, v, style, enabled)?;
					continue;
				}
				match col.role {
					Role::Check if b.w >= 36. => {
						let a = b.local((b.w - 18.) * 0.5, (b.h - 18.) * 0.5, 18., 18.);
						if value == "true" {
							s.rect(a, 4., ink, 0.);
							super::super::render::tick(s, a, colors.fill)
						} else if value == "false" {
							s.rect(a, 4., colors.border, 1.5)
						} else {
							caption(s, a, "!", 14., colors.error, false)?
						}
						continue;
					}
					Role::Split if !value.is_empty() && b.w >= 74. => {
						let a = b.inset(5., 4.);
						s.rect(a, 5., colors.focus, 1.);
						cell(s, a.local(0., 0., a.w - 29., a.h), col, value, ink, size - 1.)?;
						s.rect(a.local(a.w - 28., 4., 1., a.h - 8.), 0., colors.border, 0.);
						caption(s, a.local(a.w - 20., 0., 20., a.h), "▾", 14., ink, false)?;
						continue;
					}
					Role::Button | Role::Split if !value.is_empty() && b.w >= 36. => {
						let a = b.inset(6., 5.);
						s.rect(a, 5., if enabled { colors.focus } else { colors.border }, 0.);
						cell(s, a, col, value, colors.fill, size - 1.)?;
						continue;
					}
					Role::Edit(_) if b.w >= 40. => s.rect(b.local(8., b.h - 6., b.w - 16., 1.), 0., colors.border, 0.),
					_ => {}
				}
			}
			cell(s, b, col, value, ink, size)?
		}
		Ok(())
	}
}
#[cfg(feature = "routing")]
impl<K: Copy + Eq> Form<K> {
	#[cfg(feature = "forms")]
	fn sliding_cell(&self, p: DataPress<K>, x: f32) -> Option<(&crate::Number, i64, Bounds)> {
		let DataPress::Slide(id, c, rev, b) = p else { return None };
		if !self.is_active() || !self.enabled(id) || self.grid_rev(id) != Some(rev) || self.editing(id).is_some() {
			return None;
		}
		let n = self.group(id)?.table()?.columns.get(c.column)?.scale.as_deref()?;
		n.parse(self.cell_value(id, c).ok()?).ok()?;
		Some((n, n.tick((x - b.x - 12.) / (b.w - 100.)), b))
	}
	#[cfg(feature = "forms")]
	pub(crate) fn preview_scale(&self, p: DataPress<K>, x: f32, style: PanelStyle<K>, s: &mut impl Surface) -> Result<(), Error> {
		if let Some((n, v, b)) = self.sliding_cell(p, x) {
			s.rect(b.inset(2., 2.), 4., style.field.colors.fill, 0.);
			scale_cell(s, b, n, v, style, true)?;
			s.rect(b.inset(2., 2.), 4., style.field.colors.focus, 1.);
		}
		Ok(())
	}
	#[cfg(feature = "forms")]
	pub(crate) fn apply_scale(&mut self, p: DataPress<K>, x: f32) -> Outcome<K> {
		if let DataPress::Slide(id, c, ..) = p
			&& let Some((n, v, _)) = self.sliding_cell(p, x)
		{
			let value = n.unit().format(v).unwrap();
			if self.set_cell(id, c.row, c.column, value).is_ok() {
				self.focus_on(id);
				let g = self.group_mut(id).unwrap();
				g.cursor = g.options.iter().position(|o| o.id == c.row);
				g.reveal();
				let grid = self.grid_mut(id).unwrap();
				grid.col = c.column;
				grid.event = Some(GridEvent::Edited(c));
				return Outcome::Changed(id);
			}
		}
		Outcome::Consumed
	}
	pub(crate) fn grid_rev(&self, id: K) -> Option<u64> {
		Some(self.grid(id)?.rev)
	}
	pub(crate) fn drop_site(&self, id: K, x: f32, y: f32) -> Option<(K, bool, Bounds, i8)> {
		let g = self.group(id)?;
		let data = g.data.as_ref()?;
		let b = data.frame?;
		if !self.enabled(id) || !b.contains(x, y) || self.panel.as_ref().is_some_and(|p| p.frame.is_none_or(|b| !b.contains(x, y))) {
			return None;
		}
		let top = b.y + if data.header() { data.row } else { 0. };
		if y < top {
			return None;
		}
		let offset = ((y - top) / data.row) as usize;
		let i = (offset + g.first).min(g.options.len().checked_sub(1)?);
		let mid = top + (i - g.first) as f32 * data.row;
		let after = y >= mid + data.row * 0.5;
		let line = b.local(3., mid - b.y + if after { data.row - 2. } else { 0. }, b.w - 6., 2.);
		let edge = if y - top < 10. {
			-1
		} else if b.bottom() - y < 10. {
			1
		} else {
			0
		};
		Some((g.options[i].id, after, line, edge))
	}
}
