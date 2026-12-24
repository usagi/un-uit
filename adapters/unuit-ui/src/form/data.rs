//! Tables and outlines. Wrapped outlines measure expanded nodes when metrics change.
#[cfg(feature = "routing")]
use super::Outcome;
use super::{
	Choice, Control, Form, Hit, PanelStyle, Placed,
	controls::{Group, Visual},
};
use crate::{
	Error, Key, Mode, Motion,
	standard::{Prepared, Surface, caption},
};
use std::{
	cmp::Ordering,
	collections::{HashMap, HashSet},
	hash::Hash,
};
use unuit::Bounds;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataError<K> {
	Duplicate(K),
	Missing(K),
	BadDepth(K),
	BadWidth,
	CellCount(K),
	NoColumns,
	ZeroRows,
	InvalidColumn,
	WrongKind,
	Unavailable,
	Conflict(K),
	InvalidValue(K),
}
use DataError::*;
#[path = "grid.rs"]
mod grid;
pub use grid::*;

pub struct Column {
	role: grid::Role,
	#[cfg(feature = "forms")]
	scale: Option<Box<crate::Number>>,
	pub label: String,
	width: f32,
	min_width: f32,
	right: bool,
	middle: bool,
	compare: fn(&str, &str) -> Ordering,
}
impl Column {
	pub fn new(label: impl Into<String>, width: f32) -> Self {
		Self {
			role: grid::Role::Text,
			#[cfg(feature = "forms")]
			scale: None,
			label: label.into(),
			width,
			min_width: 0.,
			right: false,
			middle: false,
			compare: str::cmp,
		}
	}
	/// Protect an identifier column (such as status or timestamp) from collapsing
	/// to ellipsis before flexible columns absorb narrow widths.
	pub fn min_width(mut self, width: f32) -> Self {
		self.min_width = if width.is_finite() && width > 0. { width } else { 0. };
		self
	}
	pub fn compare(mut self, compare: fn(&str, &str) -> Ordering) -> Self {
		self.compare = compare;
		self
	}
	pub fn right(mut self) -> Self {
		self.right = true;
		self
	}
	pub fn middle(mut self) -> Self {
		self.middle = true;
		self
	}
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sort {
	pub column: usize,
	pub descending: bool,
}

#[derive(Clone)]
pub struct Record<K> {
	pub id: K,
	pub cells: Vec<String>,
}
impl<K> Record<K> {
	pub fn new(id: K, cells: impl IntoIterator<Item = impl Into<String>>) -> Self {
		Self {
			id,
			cells: cells.into_iter().map(Into::into).collect(),
		}
	}
}
/// Supply nodes in preorder. Roots have depth zero.
#[derive(Clone)]
pub struct Node<K> {
	pub id: K,
	pub label: String,
	pub depth: usize,
	pub open: bool,
}
impl<K> Node<K> {
	pub fn new(id: K, depth: usize, label: impl Into<String>) -> Self {
		Self {
			id,
			depth,
			label: label.into(),
			open: false,
		}
	}
	pub fn expanded(mut self) -> Self {
		self.open = true;
		self
	}
}
/// Stable keys only. None places an item at the end.
pub enum RowChange<K> {
	Insert(K, Option<K>),
	Remove(K),
	Move(K, Option<K>),
	Update(K),
}
type Cells<K> = Box<dyn Fn(K, usize) -> String + Send + Sync>;
type Setter<K> = Box<dyn Fn(Cell<K>, &str, &str) -> bool + Send + Sync>;
pub(super) struct Table<K> {
	pub(super) height: Option<Box<dyn Fn(K) -> f32 + Send + Sync>>,
	setters: Vec<(usize, Setter<K>)>,
	frames: Vec<(K, Bounds)>,
	source: Option<Cells<K>>,
	grid: Option<Box<grid::Grid<K>>>,
	columns: Vec<Column>,
	rows: Vec<Record<K>>,
	sort: Vec<Sort>,
	cells: Vec<Bounds>,
}
#[derive(Default)]
struct WrapRows {
	metrics: Option<(f32, f32, f32)>,
	factors: Vec<f32>,
	frames: Vec<(usize, Bounds)>,
}
pub(super) struct Tree<K> {
	wrap: Option<Box<WrapRows>>,
	revision: u64,
	nodes: Vec<Node<K>>,
	visible: Vec<usize>,
}
pub(super) enum Model<K> {
	Table(Table<K>),
	Tree(Tree<K>),
}
pub(super) struct Data<K> {
	model: Model<K>,
	frame: Option<Bounds>,
	row: f32,
}
fn validate<K: Copy + Eq + Hash>(ids: impl Iterator<Item = K>, selected: Option<K>) -> Result<(), DataError<K>> {
	let mut seen = HashSet::new();
	for id in ids {
		if !seen.insert(id) {
			return Err(Duplicate(id));
		}
	}
	if let Some(id) = selected
		&& !seen.contains(&id)
	{
		return Err(Missing(id));
	}
	Ok(())
}
fn check_rows<K: Copy + Eq + Hash>(rows: &[Record<K>], n: usize, selected: Option<K>) -> Result<(), DataError<K>> {
	validate(rows.iter().map(|r| r.id), selected)?;
	if let Some(row) = rows.iter().find(|r| r.cells.len() != n) {
		return Err(CellCount(row.id));
	}
	Ok(())
}
fn check_tree<K: Copy + Eq + Hash>(nodes: &[Node<K>], selected: Option<K>) -> Result<(), DataError<K>> {
	validate(nodes.iter().map(|n| n.id), selected)?;
	let mut max = 0;
	for node in nodes {
		if node.depth > max {
			return Err(BadDepth(node.id));
		}
		max = node.depth + 1;
	}
	Ok(())
}
impl<K: Copy + Eq> Table<K> {
	fn order(&mut self) {
		self.rows.sort_by(|a, b| {
			for k in &self.sort {
				let c = k.column;
				let ord = (self.columns[c].compare)(&a.cells[c], &b.cells[c]);
				if !ord.is_eq() {
					return if k.descending { ord.reverse() } else { ord };
				}
			}
			Ordering::Equal
		});
	}
	fn widths(&mut self, b: Bounds) {
		self.cells.clear();
		let total = self.columns.iter().map(|c| c.width).sum::<f32>();
		let min_total = self.columns.iter().map(|c| c.min_width).sum::<f32>();
		let flex_total = self.columns.iter().map(|c| (c.width - c.min_width).max(0.)).sum::<f32>();
		let mut x = 0.;
		for (i, col) in self.columns.iter().enumerate() {
			let w = if i + 1 == self.columns.len() {
				(b.w - x).max(0.)
			} else if min_total <= 0. {
				col.width * b.w / total
			} else if min_total >= b.w {
				col.min_width * b.w / min_total
			} else {
				let rem = b.w - min_total;
				let extra = if flex_total > 0. {
					rem * (col.width - col.min_width).max(0.) / flex_total
				} else {
					rem * col.width / total
				};
				col.min_width + extra
			};
			self.cells.push(b.local(x, 0., w, b.h));
			x += w;
		}
	}
}
impl<K: Copy + Eq> Tree<K> {
	fn branch(&self, i: usize) -> bool {
		self.nodes.get(i + 1).is_some_and(|n| n.depth > self.nodes[i].depth)
	}
	fn rebuild(&mut self) {
		self.revision = self.revision.wrapping_add(1);
		if let Some(w) = &mut self.wrap {
			**w = WrapRows::default();
		}
		self.visible.clear();
		let mut limit = 0;
		for (i, n) in self.nodes.iter().enumerate() {
			if n.depth <= limit {
				self.visible.push(i);
				limit = n.depth + usize::from(n.open);
			}
		}
	}
}
impl<K: Copy + Eq> Group<K> {
	pub(super) fn variable_rows(&self) -> bool {
		match self.data.as_deref().map(|d| &d.model) {
			Some(Model::Tree(t)) => t.wrap.is_some(),
			Some(Model::Table(t)) => t.height.is_some(),
			None => false,
		}
	}
	pub(super) fn row_factor(&self, i: usize) -> f32 {
		match &self.data.as_deref().unwrap().model {
			Model::Table(t) => t.factor(self.options[i].id, self.limit),
			Model::Tree(t) => t.wrap.as_ref().and_then(|w| w.factors.get(i)).copied().unwrap_or(1.),
		}
	}
	fn refresh_data(&mut self) {
		let first = self.options.get(self.first).map(|o| o.id);
		let cursor = self.cursor.map(|i| self.options[i].id);

		let data = self.data.as_mut().unwrap();
		self.options.clear();
		match &mut data.model {
			Model::Table(t) => {
				t.order();
				if let Some(grid) = &mut t.grid {
					grid.refresh(&t.rows)
				}
				self.options.extend(t.rows.iter().map(|r| Choice::new(r.id, r.cells[0].clone())));
				self.selected = self
					.selected
					.filter(|id| t.rows.iter().any(|r| r.id == *id))
					.or_else(|| t.primary());
			}
			Model::Tree(t) => {
				t.rebuild();
				self.options
					.extend(t.visible.iter().map(|&i| Choice::new(t.nodes[i].id, t.nodes[i].label.clone())));
				self.selected = self.selected.filter(|id| t.nodes.iter().any(|n| n.id == *id));
			}
		}
		let cursor = match &data.model {
			Model::Table(t) => t.editing_row().or(cursor),
			_ => cursor,
		};
		let find = |key: Option<K>| key.and_then(|k| self.options.iter().position(|o| o.id == k));
		self.cursor = find(cursor)
			.or_else(|| find(self.selected))
			.or_else(|| (!self.options.is_empty()).then_some(0));
		self.first = find(first).unwrap_or(self.first).min(self.options.len().saturating_sub(self.limit));
		if first.is_none() || matches!(&data.model,Model::Table(t) if t.grid.is_some() && t.editing_row().is_some()) {
			self.reveal()
		}
	}
	pub(super) fn branch_key(&mut self, key: Key) -> bool {
		let Some(i) = self.cursor else { return false };
		let Some(Data { model: Model::Tree(t), .. }) = self.data.as_deref_mut() else {
			return false;
		};
		let raw = t.visible[i];
		let node = &t.nodes[raw];
		match key {
			Key::Move(Motion::Right) if t.branch(raw) => {
				if node.open {
					self.cursor = Some(i + 1)
				} else {
					t.nodes[raw].open = true;
					self.refresh_data()
				}
			}
			Key::Move(Motion::Left) => {
				if node.open && t.branch(raw) {
					t.nodes[raw].open = false;
					self.refresh_data()
				} else if let Some(p) = (0..i).rev().find(|&j| t.nodes[t.visible[j]].depth < node.depth) {
					self.cursor = Some(p)
				}
			}
			Key::Move(Motion::Right) => {}
			_ => return false,
		}
		self.reveal();
		true
	}
}
impl<K: Copy + Eq + Hash> Control<K> {
	fn data_control(id: K, model: Model<K>, selected: Option<K>, visible: usize) -> Result<Self, DataError<K>> {
		let mut control = Self::list(id, [], None, visible).map_err(|_| ZeroRows)?;
		let Some(Visual::Choices(g)) = control.visual.as_deref_mut() else {
			unreachable!()
		};
		g.data = Some(Box::new(Data {
			model,
			frame: None,
			row: 0.,
		}));
		g.selected = selected;
		g.refresh_data();
		Ok(control)
	}
	pub fn table(
		id: K,
		columns: impl IntoIterator<Item = Column>,
		rows: impl IntoIterator<Item = Record<K>>,
		selected: Option<K>,
		visible: usize,
	) -> Result<Self, DataError<K>> {
		let columns: Vec<_> = columns.into_iter().collect();
		if columns.is_empty() {
			return Err(NoColumns);
		}
		if columns.iter().any(|c| !c.width.is_finite() || c.width < 32.) || !columns.iter().map(|c| c.width).sum::<f32>().is_finite() {
			return Err(BadWidth);
		}
		let rows: Vec<_> = rows.into_iter().collect();
		check_rows(&rows, columns.len(), selected)?;
		let interactive = columns.iter().any(|c| !matches!(c.role, grid::Role::Text));
		Self::data_control(
			id,
			Model::Table(Table {
				source: None,
				height: None,
				setters: vec![],
				frames: vec![],
				grid: interactive.then(|| Box::new(grid::Grid::new(GridOptions::default(), selected))),
				columns,
				rows,
				sort: vec![],
				cells: vec![],
			}),
			selected,
			visible,
		)
	}
	pub fn tree(id: K, nodes: impl IntoIterator<Item = Node<K>>, selected: Option<K>, visible: usize) -> Result<Self, DataError<K>> {
		let nodes: Vec<_> = nodes.into_iter().collect();
		check_tree(&nodes, selected)?;
		Self::data_control(
			id,
			Model::Tree(Tree {
				nodes,
				visible: vec![],
				wrap: None,
				revision: 0,
			}),
			selected,
			visible,
		)
	}
}
impl<K: Copy + Eq> Form<K> {
	#[cfg(feature = "forms")]
	pub(in crate::form) fn sync_virtual_selection(&mut self, id: K, sel: Option<K>) {
		if let Some(t) = self.group_mut(id).and_then(Group::table_mut)
			&& t.source.is_some()
			&& let Some(grid) = &mut t.grid
		{
			grid.resync(sel)
		}
	}
	pub fn records(&self, id: K) -> Option<&[Record<K>]> {
		match &self.group(id)?.data.as_ref()?.model {
			Model::Table(t) if t.source.is_none() => Some(&t.rows),
			Model::Table(_) => None,
			_ => None,
		}
	}
	pub fn nodes(&self, id: K) -> Option<&[Node<K>]> {
		match &self.group(id)?.data.as_ref()?.model {
			Model::Tree(t) => Some(&t.nodes),
			_ => None,
		}
	}
	pub fn table_order(&self, id: K) -> Option<&[Sort]> {
		match &self.group(id)?.data.as_ref()?.model {
			Model::Table(t) => Some(&t.sort),
			_ => None,
		}
	}
	pub fn sort_table(&mut self, id: K, keys: &[Sort]) -> Result<(), DataError<K>> {
		let g = self.group_mut(id).ok_or(WrongKind)?;
		let Model::Table(t) = &mut g.data.as_mut().ok_or(WrongKind)?.model else {
			return Err(WrongKind);
		};
		if t.source.is_some() {
			return Err(Unavailable);
		}
		if keys
			.iter()
			.enumerate()
			.any(|(i, k)| k.column >= t.columns.len() || keys[..i].iter().any(|o| o.column == k.column))
		{
			return Err(InvalidColumn);
		}
		t.sort.clear();
		t.sort.extend_from_slice(keys);
		g.refresh_data();
		if self.editing(id).is_none() {
			self.group_mut(id).unwrap().first = 0;
		}
		Ok(())
	}
	/// Change a single cell, reordering only if it participates in the current sort.
	pub fn set_cell(&mut self, id: K, row: K, column: usize, text: impl Into<String>) -> Result<(), DataError<K>> {
		let g = self.group_mut(id).ok_or(WrongKind)?;
		let Model::Table(t) = &mut g.data.as_mut().ok_or(WrongKind)?.model else {
			return Err(WrongKind);
		};
		if t.source.is_some() {
			return Err(Unavailable);
		}
		let i = t.rows.iter().position(|r| r.id == row).ok_or(Missing(row))?;
		let value = t.rows[i].cells.get_mut(column).ok_or(InvalidColumn)?;
		*value = text.into();
		if let Some(grid) = &mut t.grid {
			grid.rev = grid.rev.wrapping_add(1);
		}
		if t.sort.iter().any(|k| k.column == column) {
			g.refresh_data()
		} else if column == 0 {
			g.options[i].label = value.clone().into()
		}
		Ok(())
	}
	pub fn row_text(&self, id: K, row: K) -> Option<String> {
		self.records(id)?.iter().find(|r| r.id == row).map(|r| r.cells.join("\t"))
	}
	pub fn replace_records(&mut self, id: K, rows: impl IntoIterator<Item = Record<K>>) -> Result<(), DataError<K>>
	where
		K: Hash,
	{
		let g = self.group_mut(id).ok_or(WrongKind)?;
		let Model::Table(t) = &mut g.data.as_mut().ok_or(WrongKind)?.model else {
			return Err(WrongKind);
		};
		let rows: Vec<_> = rows.into_iter().collect();
		check_rows(&rows, t.columns.len(), None)?;
		if t.source.is_some() && t.editing_row().is_some() {
			return Err(Unavailable);
		}
		t.source = None;
		t.frames.clear();
		t.height = None;
		for (j, _) in t.setters.drain(..) {
			t.columns[j].role = grid::Role::Text;
		}
		t.rows = rows;
		g.refresh_data();
		if g.cursor.is_none() && self.focus() == Some(id) {
			self.clear_focus()
		}
		Ok(())
	}
	/// Opt in to variable-height tree labels. Call again after replacing fonts
	/// at the same logical size to invalidate cached measurements.
	pub fn wrap_tree(&mut self, id: K, enabled: bool) -> Result<(), DataError<K>> {
		let g = self.group_mut(id).ok_or(WrongKind)?;
		let Model::Tree(t) = &mut g.data.as_mut().ok_or(WrongKind)?.model else {
			return Err(WrongKind);
		};
		t.wrap = enabled.then(Box::default);
		t.revision = t.revision.wrapping_add(1);
		g.first = g.first.min(g.last_start());
		Ok(())
	}
	pub fn replace_nodes(&mut self, id: K, nodes: impl IntoIterator<Item = Node<K>>) -> Result<(), DataError<K>>
	where
		K: Hash,
	{
		let g = self.group_mut(id).ok_or(WrongKind)?;
		let Model::Tree(t) = &mut g.data.as_mut().ok_or(WrongKind)?.model else {
			return Err(WrongKind);
		};
		let mut nodes: Vec<_> = nodes.into_iter().collect();
		check_tree(&nodes, None)?;
		let old: HashMap<_, _> = t.nodes.iter().map(|n| (n.id, n.open)).collect();
		for n in &mut nodes {
			if let Some(&open) = old.get(&n.id) {
				n.open = open
			}
		}
		t.nodes = nodes;
		g.refresh_data();
		if g.cursor.is_none() && self.focus() == Some(id) {
			self.clear_focus()
		}
		Ok(())
	}
	pub fn expand(&mut self, id: K, node: K, open: bool) -> Result<(), DataError<K>> {
		let g = self.group_mut(id).ok_or(WrongKind)?;
		let Model::Tree(t) = &mut g.data.as_mut().ok_or(WrongKind)?.model else {
			return Err(WrongKind);
		};
		let index = t.nodes.iter().position(|n| n.id == node).ok_or(Missing(node))?;
		if !open && let Some(cursor) = g.cursor {
			let raw = t.visible[cursor];
			if raw > index && t.nodes[index + 1..=raw].iter().all(|n| n.depth > t.nodes[index].depth) {
				g.cursor = t.visible.iter().position(|&i| i == index);
			}
		}
		t.nodes[index].open = open;
		g.refresh_data();
		Ok(())
	}
}
impl<K: Copy + Eq> Data<K> {
	pub(super) fn header(&self) -> bool {
		matches!(&self.model, Model::Table(t) if !t.grid.as_ref().is_some_and(|g|g.list))
	}
	pub(super) fn hide(&mut self) {
		self.frame = None
	}
}
fn cell(s: &mut impl Surface, b: Bounds, col: &Column, label: &str, ink: u32, size: f32) -> Result<(), Error> {
	let area = b.inset(7., 2.);
	if area.w < 2. {
		return Ok(());
	}
	let h = (size * 1.28).min(area.h);
	let mode = if col.middle { Mode::Middle(area.w) } else { Mode::End(area.w) };
	let run = match s.prepare(label, size, h, mode) {
		Err(Error::TooNarrow) => return Ok(()), // Even the ellipsis cannot fit.
		result => result?,
	};
	let x = if col.right {
		(area.w - run.plan().lines().next().map_or(0., |l| l.width())).max(0.)
	} else {
		0.
	};
	s.text(area.local(x, (area.h - h) * 0.5, area.w - x, h), &run, ink, 0.);
	Ok(())
}
impl<K: Copy + Eq> Group<K> {
	pub(super) fn draw_data<S: Surface>(
		&mut self,
		id: K,
		b: Bounds,
		state: (bool, bool),
		style: PanelStyle<K>,
		s: &mut S,
		place: &mut impl FnMut(Placed<K, S::Text>),
	) -> Result<(), Error> {
		let (enabled, focused) = state;
		let metrics = (b.w, style.field.size, style.field.rows.input_height);
		let previously_visible = focused
			&& matches!(&self.data.as_ref().unwrap().model, Model::Tree(t) if t.wrap.as_ref().is_some_and(|w| w.metrics != Some(metrics)))
			&& self.cursor.is_some_and(|i| self.range().contains(&i));
		if let Model::Tree(tree) = &mut self.data.as_mut().unwrap().model
			&& let Some(wrap) = &mut tree.wrap
		{
			wrap.frames.clear();
			if wrap.metrics != Some(metrics) {
				let (width, size, unit) = metrics;
				let line = size * 1.28;
				let w = width - 8.;
				let mut factors = Vec::with_capacity(tree.visible.len());
				for &raw in &tree.visible {
					let node = &tree.nodes[raw];
					let available = w - indent(node.depth, w) - 22.;
					let lines = match s.prepare(&node.label, size, line, Mode::Wrap(available)) {
						Ok(run) => run.plan().lines().len(),
						Err(Error::TooNarrow) => 1,
						Err(e) => return Err(e),
					};
					factors.push(((lines as f32 * line + 4.) / unit).max(1.).min(self.limit as f32));
				}
				wrap.factors = factors;
				wrap.metrics = Some(metrics);
				tree.revision = tree.revision.wrapping_add(1);
				self.first = self.first.min(self.last_start());
				if previously_visible {
					self.reveal()
				}
			}
		}
		let count = self.range().len();
		let data = self.data.as_mut().unwrap();
		let c = style.field.colors;
		let h = style.field.rows.input_height;
		let size = style.field.size;

		let head = if data.header() { h } else { 0. };
		let w = b.w - 8.;
		data.row = h;
		data.frame = Some(b);
		s.rect(b, 6., c.fill, 0.);
		if let Model::Table(t) = &mut data.model {
			if t.source.is_some() {
				t.frames.clear();
				t.materialize(&self.options[self.first..self.first + count]);
			}
			let grip = t.grip();
			t.widths(b.local(grip, 0., w - grip, h));
			if head > 0. {
				for (j, (&cell_b, col)) in t.cells.iter().zip(&t.columns).enumerate() {
					let key = t.sort.iter().enumerate().find(|(_, k)| k.column == j);
					let mut head_b = cell_b;
					if let Some((i, k)) = key
						&& cell_b.w >= 50.
					{
						head_b.w -= 30.;
						let marker = format!("{}{}", if k.descending { "↓" } else { "↑" }, i + 1);
						caption(s, cell_b.local(head_b.w, 0., 30., h), &marker, 13., c.focus, false)?;
					}
					cell(s, head_b, col, &col.label, if key.is_some() { c.focus } else { c.muted }, size)?;
					if j + 1 < t.columns.len() {
						s.rect(cell_b.local(cell_b.w - 1., 6., 1., h - 12.), 0., c.border, 0.);
					}
				}
				s.rect(b.local(0., h - 1., b.w, 1.), 0., c.border, 0.);
			}
		}
		let mut y = head;
		for j in 0..count {
			let i = self.first + j;
			let o = &self.options[i];
			let target = Hit { id, item: Some(o.id) };
			let h = match &data.model {
				Model::Table(t) => h * t.factor(o.id, self.limit),
				Model::Tree(t) => h * t.wrap.as_ref().map_or(1., |w| w.factors[i]),
			};
			let row = b.local(0., y, w, h);
			y += h;
			if let Model::Table(t) = &mut data.model
				&& t.source.is_some()
			{
				t.frames.push((o.id, row))
			}
			let selected = match &data.model {
				Model::Table(t) => t.selected(o.id, self.selected),
				_ => self.selected == Some(o.id),
			};
			let focus = focused && self.cursor == Some(i);
			let ink = if enabled { c.text } else { c.muted };
			let fill = style.fill(target, enabled, if selected { c.selection } else { c.fill }, c.focus);
			s.rect(row.inset(1., 1.), 4., fill, 0.);
			if selected {
				s.rect(row.local(1., 4., 3., h - 8.), 1., c.focus, 0.)
			}
			match &mut data.model {
				Model::Table(t) => {
					let index = if t.source.is_some() { j } else { i };
					t.draw_cells(row, index, (id, enabled, focus), style, s, place)?
				}
				Model::Tree(t) => {
					if let Some(w) = &mut t.wrap {
						w.frames.push((i, row));
					}
					let raw = t.visible[i];
					let node = &t.nodes[raw];
					let x = indent(node.depth, w);
					if t.branch(raw) {
						caption(s, row.local(x, 0., 20., h), if node.open { "−" } else { "+" }, 17., c.focus, false)?
					}
					match caption(s, row.local(x + 20., 0., w - x - 22., h), &node.label, size, ink, t.wrap.is_some()) {
						Ok(()) | Err(Error::TooNarrow) => {}
						Err(e) => return Err(e),
					}
				}
			}
			if focus && !matches!(&data.model,Model::Table(t) if t.grid.is_some()) {
				style.ring(s, row, c.focus)
			}
			place(Placed::Widget {
				target,
				bounds: row,
				enabled,
				selected,
				focused: focus,
			});
		}
		if count < self.options.len() {
			let track = b.h - head - 8.;
			let thumb = (track * count as f32 / self.options.len() as f32).max(8.).min(track);
			let y = (track - thumb) * self.first as f32 / (self.options.len() - count) as f32;
			s.rect(b.local(b.w - 5., head + 4. + y, 3., thumb), 1.5, c.border, 0.)
		}
		s.rect(b, 6., c.border, 1.);
		Ok(())
	}
}
fn indent(depth: usize, width: f32) -> f32 {
	(10. + 16. * depth as f32).min(width - 36.)
}

#[cfg(feature = "routing")]
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum DataPress<K> {
	Header(K, usize),
	Resize(K, usize),
	Branch(K, K, u64),
	TreeItem(K, K, u64),
	Cell(K, Cell<K>, u64),
	Menu(K, Cell<K>, u64),
	#[cfg(feature = "forms")]
	Slide(K, Cell<K>, u64, Bounds),
	Grip(K, K, u64),
}
#[cfg(feature = "routing")]
impl<K: Copy + Eq> Form<K> {
	pub(crate) fn data_hit(&self, x: f32, y: f32) -> Option<DataPress<K>> {
		if let Some(p) = &self.panel
			&& !p.frame?.contains(x, y)
		{
			return None;
		}
		for a in &self.controls {
			if !a.enabled {
				continue;
			}
			let Some(Visual::Choices(g)) = a.visual.as_deref() else { continue };
			let Some(data) = &g.data else { continue };
			let Some(b) = data.frame.filter(|b| b.contains(x, y)) else {
				continue;
			};
			match &data.model {
				Model::Table(t) if data.header() && y < b.y + data.row => {
					if let Some(j) = t.cells.iter().take(t.cells.len() - 1).position(|c| (x - c.right()).abs() <= 4.) {
						return Some(DataPress::Resize(a.id, j));
					}
					return t.cells.iter().position(|c| c.contains(x, y)).map(|j| DataPress::Header(a.id, j));
				}
				Model::Table(t) if t.grid.is_some() => {
					let grid = t.grid.as_ref()?;
					let top = b.y + if data.header() { data.row } else { 0. };
					let i = g.first + ((y - top) / data.row) as usize;
					let row = if t.source.is_some() {
						t.frames.iter().find(|(_, r)| r.contains(x, y))?.0
					} else {
						t.rows.get(i)?.id
					};
					if x < b.x + t.grip() {
						return Some(DataPress::Grip(a.id, row, grid.rev));
					}
					let column = t.cells.iter().position(|b| x >= b.x && x < b.right())?;
					let c = Cell { row, column };
					if self.editing(a.id) == Some(c) {
						return None;
					}
					let b = t.cells[column];
					#[cfg(feature = "forms")]
					if t.columns[column].scale.is_some()
						&& b.w >= 152.
						&& x < b.right() - 76.
						&& self.editing(a.id).is_none()
						&& grid.reason(c).is_none()
					{
						let frame = Bounds {
							y: top + (i - g.first) as f32 * data.row,
							..b
						};
						if frame.y >= self.panel.as_ref().and_then(|p| p.frame).map_or(f32::NEG_INFINITY, |p| p.y)
							&& frame.bottom() <= self.panel.as_ref().and_then(|p| p.frame).map_or(f32::INFINITY, |p| p.bottom())
						{
							return Some(DataPress::Slide(a.id, c, grid.rev, frame));
						}
					}

					if matches!(t.columns[column].role, grid::Role::Split) && b.w >= 74. && x >= b.right() - 33. {
						return Some(DataPress::Menu(a.id, c, grid.rev));
					}
					return Some(DataPress::Cell(a.id, c, grid.rev));
				}
				Model::Tree(t) => {
					let i = if let Some(w) = &t.wrap {
						w.frames.iter().find(|(_, r)| r.contains(x, y))?.0
					} else {
						g.first + ((y - b.y) / data.row) as usize
					};
					let raw = *t.visible.get(i)?;
					let left = b.x + indent(t.nodes[raw].depth, b.w - 8.);
					if t.branch(raw) && (left - 5. ..left + 19.).contains(&x) {
						return Some(DataPress::Branch(a.id, t.nodes[raw].id, t.revision));
					}
					if t.wrap.is_some() {
						return Some(DataPress::TreeItem(a.id, t.nodes[raw].id, t.revision));
					}
				}
				_ => {}
			}
		}
		None
	}
	pub(crate) fn data_command(&mut self, press: DataPress<K>, shift: bool, ctrl: bool) -> Outcome<K> {
		match press {
			DataPress::Menu(id, c, _) => return self.cell_menu(id, c),
			DataPress::Cell(id, c, _) => return self.cell_press(id, c, ctrl, shift, false),
			DataPress::TreeItem(id, node, _) => return self.click(Hit { id, item: Some(node) }),
			DataPress::Branch(id, node, _) => {
				if let Some(n) = self.nodes(id).and_then(|v| v.iter().find(|n| n.id == node)) {
					let open = !n.open;
					self.focus_on(id);
					if self.expand(id, node, open).is_ok() {
						return Outcome::Changed(id);
					}
				}
			}
			DataPress::Header(id, column) => {
				let Some(keys) = self.table_order(id) else {
					return Outcome::Consumed;
				};
				let descending = keys.iter().any(|k| k.column == column && !k.descending);
				let mut order = if shift { keys.to_vec() } else { vec![] };
				if let Some(key) = order.iter_mut().find(|k| k.column == column) {
					key.descending = descending
				} else {
					order.push(Sort { column, descending })
				}
				if self.sort_table(id, &order).is_ok() {
					return Outcome::Changed(id);
				}
			}
			_ => {}
		}
		Outcome::Consumed
	}
	pub(crate) fn resize_data(&mut self, id: K, j: usize, x: f32) -> bool {
		if !self.enabled(id) || !x.is_finite() {
			return false;
		}
		let Some(Data {
			model: Model::Table(t), ..
		}) = self.group_mut(id).and_then(|g| g.data.as_deref_mut())
		else {
			return false;
		};
		let Some(pair) = t.cells.get(j..j + 2) else { return false };
		let w = pair[0].w + pair[1].w;
		if w < 80. {
			return false;
		}
		let ratio = ((x - pair[0].x).clamp(40., w - 40.)) / w;
		let total = t.columns[j].width + t.columns[j + 1].width;
		t.columns[j].width = total * ratio;
		t.columns[j + 1].width = total * (1. - ratio);
		true
	}
}

impl<K: Copy + Eq> Table<K> {
	pub(super) fn factor(&self, key: K, limit: usize) -> f32 {
		self.height.as_ref().map_or(1., |f| f(key).max(1.).min(limit as f32))
	}
	fn materialize(&mut self, visible: &[Choice<K>]) {
		let source = self.source.as_ref().unwrap();
		for (i, o) in visible.iter().enumerate() {
			if self.rows.get(i).is_some_and(|r| r.id == o.id) {
				continue;
			}
			if let Some(j) = self.rows[i..].iter().position(|r| r.id == o.id) {
				self.rows.swap(i, i + j);
			} else {
				self.rows.push(Record::new(o.id, (0..self.columns.len()).map(|j| source(o.id, j))));
				let last = self.rows.len() - 1;
				self.rows.swap(i, last);
			}
		}
		self.rows.truncate(visible.len())
	}
}
impl<K: Copy + Eq + Hash> Form<K> {
	/// Heights are multiples of one standard input row, clamped to the viewport.
	/// Supply a stable, side-effect-free function. Reinstall after metric changes.
	pub fn row_heights(&mut self, id: K, height: impl Fn(K) -> f32 + Send + Sync + 'static) -> Result<(), DataError<K>> {
		let g = self.group_mut(id).ok_or(WrongKind)?;
		let t = g.table_mut().filter(|t| t.source.is_some()).ok_or(WrongKind)?;
		t.height = Some(Box::new(height));
		t.frames.clear();
		g.first = g.first.min(g.last_start());
		if g.table().unwrap().editing_row().is_some() {
			g.reveal()
		}
		Ok(())
	}
	pub fn row_bounds(&self, id: K, row: K) -> Option<Bounds> {
		match &self.group(id)?.data.as_ref()?.model {
			Model::Table(t) => t.frames.iter().find(|r| r.0 == row).map(|r| r.1),
			Model::Tree(t) => t
				.wrap
				.as_ref()?
				.frames
				.iter()
				.find(|(i, _)| t.nodes[t.visible[*i]].id == row)
				.map(|r| r.1),
		}
	}
	/// Enable single-selection editing. The setter atomically checks the old
	/// value and product version and publishes the replacement on success.
	pub fn virtual_editor(
		&mut self,
		id: K,
		column: usize,
		rule: CellRule,
		write: impl Fn(Cell<K>, &str, &str) -> bool + Send + Sync + 'static,
	) -> Result<(), DataError<K>> {
		let g = self.group_mut(id).ok_or(WrongKind)?;
		let sel = g.selected;
		let t = g.table_mut().filter(|t| t.source.is_some()).ok_or(WrongKind)?;
		if t.editing_row().is_some() {
			return Err(Unavailable);
		}
		let col = t.columns.get_mut(column).ok_or(InvalidColumn)?;
		col.role = grid::Role::Edit(rule);
		t.grid.get_or_insert_with(|| Box::new(grid::Grid::new(GridOptions::default(), sel)));
		t.setters.retain(|v| v.0 != column);
		t.setters.push((column, Box::new(write)));
		Ok(())
	}
	/// Read-only virtual table. Only the ordered IDs are retained for offscreen
	/// rows. The host supplies display strings and controls ordering.
	pub fn virtual_table(
		&mut self,
		id: K,
		ids: impl IntoIterator<Item = K>,
		cell: impl Fn(K, usize) -> String + Send + Sync + 'static,
	) -> Result<(), DataError<K>> {
		let keys: Vec<_> = ids.into_iter().collect();
		validate(keys.iter().copied(), None)?;
		let g = self.group_mut(id).ok_or(WrongKind)?;
		let t = g.table_mut().ok_or(WrongKind)?;
		if t.grid.is_some() && (t.setters.is_empty() || t.editing_row().is_some()) {
			return Err(Unavailable);
		}
		t.frames.clear();
		t.source = Some(Box::new(cell));
		t.rows = vec![];
		t.sort.clear();
		self.install_keys(id, keys);
		Ok(())
	}
	fn install_keys(&mut self, id: K, keys: Vec<K>) {
		let g = self.group_mut(id).unwrap();
		let first = g.options.get(g.first).map(|o| o.id);
		let cursor = g.cursor.map(|i| g.options[i].id);
		let locate = |key: Option<K>| key.and_then(|k| keys.iter().position(|&v| v == k));
		g.first = locate(first).unwrap_or(g.first).min(keys.len().saturating_sub(1));
		let sel = locate(g.selected);
		if sel.is_none() {
			g.selected = None;
		}
		g.cursor = locate(cursor).or(sel).or_else(|| (!keys.is_empty()).then_some(g.first));
		g.options = keys.into_iter().map(|k| Choice::new(k, "")).collect();
		g.first = g.first.min(g.last_start());
		let sel = g.selected;
		let t = g.table_mut().unwrap();
		t.frames.clear();
		if let Some(grid) = &mut t.grid {
			grid.resync(sel);
		}
		if t.editing_row().is_some() && g.cursor.is_some() {
			g.reveal()
		}
		if g.cursor.is_none() && self.focus() == Some(id) {
			self.clear_focus()
		}
	}
	/// Apply an ordered batch atomically. Updates alone touch only the cache.
	pub fn patch_table(&mut self, id: K, changes: &[RowChange<K>]) -> Result<(), DataError<K>> {
		use RowChange::*;
		let g = self.group_mut(id).ok_or(WrongKind)?;
		if g.table_mut().is_none_or(|t| t.source.is_none()) {
			return Err(WrongKind);
		}
		let mut keys = None;
		let mut stale = HashSet::new();
		for change in changes {
			if let Update(k) = change {
				stale.insert(*k);
				continue;
			}
			let order = keys.get_or_insert_with(|| g.options.iter().map(|o| o.id).collect::<Vec<_>>());
			let position = |order: &[K], k| order.iter().position(|v| *v == k).ok_or(Missing(k));
			match *change {
				Remove(k) => {
					let i = position(order, k)?;
					order.remove(i);
					stale.insert(k);
				}
				Insert(k, before) | Move(k, before) => {
					if matches!(change, Move(..)) {
						let i = position(order, k)?;
						order.remove(i);
					} else if order.contains(&k) {
						return Err(Duplicate(k));
					}
					let i = before.map(|b| position(order, b)).transpose()?.unwrap_or(order.len());
					order.insert(i, k);
				}
				Update(_) => unreachable!(),
			}
		}
		let t = g.table_mut().unwrap();
		if let Some(grid) = &mut t.grid {
			grid.removed(changes);
		}
		t.rows.retain(|r| !stale.contains(&r.id));
		if let Some(keys) = keys {
			self.install_keys(id, keys)
		}
		Ok(())
	}
	pub fn visible_keys(&self, id: K) -> Option<impl Iterator<Item = K> + '_> {
		let g = self.group(id)?;
		Some(g.options[g.range()].iter().map(|o| o.id))
	}
}

#[cfg(test)]
mod virtual_tests {
	use super::*;
	use RowChange::*;
	use std::sync::{
		Arc,
		atomic::{AtomicUsize, Ordering::Relaxed},
	};
	#[test]
	#[cfg(all(feature = "system-fonts", feature = "routing"))]
	#[ignore = "requires Japanese UI fonts"]
	fn wrapped_tree_uses_one_hit_per_node() {
		use crate::software::{Canvas, Fonts};
		let mut fonts = Fonts::system().unwrap();
		#[cfg(windows)]
		{
			fonts.ensure_symbol('🌙').unwrap();
			assert!(fonts.missing("🌙").is_none());
			assert!(!fonts.ensure_symbol('🌙').unwrap());
		}
		let mut root = Node::new(10u32, 0, "参加者");
		root.open = true;
		let nodes = [
			root,
			Node::new(11, 1, "在室者の長い表示名を日本語で折り返して表示します"),
			Node::new(12, 1, "次の参加者"),
		];
		let mut f = Form::new([Control::tree(1, nodes.clone(), Some(11), 6).unwrap()]).unwrap();
		f.set_active(true);
		f.wrap_tree(1, true).unwrap();
		let mut measure = |f: &mut Form<u32>, w: f32| {
			let mut pixels = vec![0; 1000 * 640];
			let mut c = Canvas::new(&mut pixels, 1000, 1.5, &mut fonts).unwrap();
			f.paint_all(unuit::area(0., 0., w, 400.), Default::default(), &mut c, |_| {})
				.unwrap();
			let b = f.row_bounds(1, 11).unwrap();
			let hit = f.data_hit(b.x + 90., b.bottom() - 2.).unwrap();
			assert!(matches!(hit, DataPress::TreeItem(1, 11, _)));
			assert!(f.nodes(1).unwrap()[0].open);
			assert_eq!(f.selected(1), Some(11));
			(b.h, hit)
		};
		let (a, initial) = measure(&mut f, 360.);
		let (b, _) = measure(&mut f, 660.);
		let (c, old) = measure(&mut f, 360.);
		assert!(initial != old);
		assert!(a > b && a == c, "{a} {b} {c}");
		f.replace_nodes(1, nodes).unwrap();
		assert!(measure(&mut f, 360.).1 != old);
		f.expand(1, 10, false).unwrap();
		assert_eq!(f.visible_keys(1).unwrap().collect::<Vec<_>>(), [10]);
	}
	#[test]
	fn variable_edit_preserves_draft_and_checks_identity() {
		let mut f = Form::new([Control::table(1, [Column::new("label", 120.)], [], None, 4).unwrap()]).unwrap();
		let value = Arc::new(std::sync::Mutex::new("original".to_string()));
		let store = value.clone();
		f.virtual_table(1, 1..=1000, move |_, _| store.lock().unwrap().clone()).unwrap();
		f.row_heights(1, |id| if id % 2 == 0 { 2. } else { 1. }).unwrap();
		let store = value.clone();
		f.virtual_editor(
			1,
			0,
			|_| Ok(()),
			move |c, before, new| {
				assert_eq!(c.row, 2);
				let mut v = store.lock().unwrap();
				if *v != before {
					return false;
				}
				new.clone_into(&mut v);
				true
			},
		)
		.unwrap();
		f.set_active(true);
		let keys = |f: &Form<u32>| f.visible_keys(1).unwrap().collect::<Vec<_>>();
		assert_eq!(keys(&f), [1, 2, 3]);
		let cell = Cell { row: 2, column: 0 };
		f.begin_cell(1, cell).unwrap();
		f.cell_field_mut(1).unwrap().insert("変更").unwrap();
		f.patch_table(1, &[Move(2, None), Insert(2000, Some(1))]).unwrap();
		assert_eq!(keys(&f).last(), Some(&2));
		assert_eq!(f.cell_field(1).unwrap().value(), "変更");
		f.commit_cell(1).unwrap();
		assert_eq!(*value.lock().unwrap(), "変更");
		f.begin_cell(1, cell).unwrap();
		*value.lock().unwrap() = "更新".into();
		f.patch_table(1, &[Update(2)]).unwrap();
		assert!(matches!(f.commit_cell(1), Err(Conflict(2))));
		assert_eq!(f.editing(1), Some(cell));
		f.patch_table(1, &[Remove(2), Insert(2, None)]).unwrap();
		assert!(matches!(f.commit_cell(1), Err(Missing(2))));
		assert!(f.cancel_cell(1));
		assert!(f.scroll_list(1, -1));
		assert!(f.scroll_list(1, 10000));
		assert_eq!(keys(&f).last(), Some(&2));
	}
	fn load(f: &mut Form<u32>) {
		let g = f.group_mut(1).unwrap();
		let range = g.range();
		let Model::Table(t) = &mut g.data.as_mut().unwrap().model else {
			panic!()
		};
		t.materialize(&g.options[range]);
		assert_eq!(t.rows.len(), 8);
	}
	#[test]
	fn middle_anchor_cache_and_removed_target() {
		let mut f = Form::new([Control::table(1, [Column::new("a", 100.), Column::new("b", 100.)], [], None, 8).unwrap()]).unwrap();
		let calls = Arc::new(AtomicUsize::new(0));
		let counter = calls.clone();
		let start = std::time::Instant::now();
		f.virtual_table(1, 1..=100_000, move |id, col| {
			counter.fetch_add(1, Relaxed);
			format!("{id}/{col}")
		})
		.unwrap();
		let init = start.elapsed();
		f.set_active(true);
		assert!(f.scroll_list(1, 50_000));
		let hit = Hit { id: 1, item: Some(50_003) };
		f.click(hit);
		let first = |f: &Form<u32>| f.visible_keys(1).unwrap().next();
		assert_eq!(first(&f), Some(50_001));
		load(&mut f);
		assert_eq!(calls.load(Relaxed), 16);
		load(&mut f);
		assert_eq!(calls.load(Relaxed), 16);
		let t = std::time::Instant::now();
		f.patch_table(1, &[Insert(100_001, Some(1)), Remove(3), Move(99_999, Some(4))])
			.unwrap();
		let batch = t.elapsed();
		assert_eq!(first(&f), Some(50_001));
		assert_eq!(f.selected(1), Some(50_003));
		assert_eq!(f.candidate(1), Some(50_003));
		load(&mut f);
		assert_eq!(calls.load(Relaxed), 16);
		assert!(f.patch_table(1, &[Remove(50_003), Insert(2, None)]).is_err());
		assert_eq!(f.selected(1), Some(50_003));
		f.patch_table(1, &[Update(90_000)]).unwrap();
		load(&mut f);
		assert_eq!(calls.load(Relaxed), 16);
		let t = std::time::Instant::now();
		f.patch_table(1, &[Update(50_002)]).unwrap();
		load(&mut f);
		let change = t.elapsed();
		assert_eq!(calls.load(Relaxed), 18);
		assert!(f.scroll_list(1, 1));
		load(&mut f);
		assert_eq!(calls.load(Relaxed), 20);
		f.patch_table(1, &[Remove(50_003)]).unwrap();
		assert_eq!(f.click(hit), crate::Outcome::Consumed);
		assert_eq!(f.selected(1), None);
		println!(
			"100000 keys, 8 visible x 2 columns: init {init:?}, structural batch {batch:?}, one update + fetch {change:?}, reads 16+0+0+0+2+2"
		);
	}

	#[test]
	fn column_min_width_protects_identifier_columns() {
		let mut t = Table::<u32> {
			height: None,
			setters: Vec::new(),
			frames: Vec::new(),
			source: None,
			grid: None,
			columns: vec![
				Column::new("Status", 90.).min_width(90.),
				Column::new("Time", 120.).min_width(120.),
				Column::new("Title", 300.),
			],
			rows: Vec::new(),
			sort: Vec::new(),
			cells: Vec::new(),
		};
		// Narrow width above min_total (210): protected columns keep their exact floor, Title shrinks.
		t.widths(unuit::area(0., 0., 310., 28.));
		assert!((t.cells[0].w - 90.).abs() < 1e-3);
		assert!((t.cells[1].w - 120.).abs() < 1e-3);
		assert!((t.cells[2].w - 100.).abs() < 1e-3);

		// Ultra-narrow width below min_total: scales down cleanly without overflow or NaN.
		t.widths(unuit::area(0., 0., 105., 28.));
		assert!((t.cells[0].w - 45.).abs() < 1e-3);
		assert!((t.cells[1].w - 60.).abs() < 1e-3);
		assert!(t.cells[2].w.abs() < 1e-3);
		let sum: f32 = t.cells.iter().map(|c| c.w).sum();
		assert!((sum - 105.).abs() < 1e-3);

		// Default (no min_width): exact proportional distribution preserved.
		t.columns[0].min_width = 0.;
		t.columns[1].min_width = 0.;
		t.widths(unuit::area(0., 0., 255., 28.));
		assert!((t.cells[0].w - 45.).abs() < 1e-3);
		assert!((t.cells[1].w - 60.).abs() < 1e-3);
		assert!((t.cells[2].w - 150.).abs() < 1e-3);
	}
}
