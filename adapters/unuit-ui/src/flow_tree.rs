//! A measured, heterogeneous document. The host owns its data, viewport and input.
use crate::{
	Error, Mode,
	standard::{Prepared, Surface},
};
use std::collections::BTreeSet;
use unuit::{Bounds, area};

pub type Key = u128;
pub enum Node<'a, V> {
	Stack { gap: f32, children: Vec<Self> },
	Row { gap: f32, children: Vec<Self> },
	Text { key: Key, text: &'a str, size: f32, leading: f32 },
	View { key: Key, view: V },
}
pub enum Content<T, V> {
	Text { run: T, leading: f32 },
	View(V),
}
pub struct Cell<T, V> {
	pub key: Key,
	pub bounds: Bounds,
	pub content: Content<T, V>,
}
pub struct Layout<T, V> {
	cells: Vec<Cell<T, V>>,
	height: f32,
	sizes: std::collections::BTreeMap<Key, f32>,
}
#[derive(Clone, Copy, Debug)]
pub struct Anchor {
	pub key: Key,
	pub byte: usize,
	pub screen_y: f32,
}

fn metric(n: f32) -> Result<f32, Error> {
	if n.is_finite() && n >= 0. {
		Ok(n)
	} else {
		Err(Error::InvalidMetric)
	}
}
impl<T: Prepared, V> Layout<T, V> {
	/// Measure the actual wrapped runs and custom views at their assigned widths.
	pub fn measure<S: Surface<Text = T>>(
		root: Node<'_, V>,
		width: f32,
		s: &mut S,
		mut height: impl FnMut(&mut S, &V, f32) -> Result<f32, Error>,
	) -> Result<Self, Error> {
		Self::build(root, width, s, &mut height, |_, _, _| None, |_, _, _, _, _| None)
	}
	/// Reuse measurements on the same font/DPI context. The view predicate must
	/// include every external input that affects height. Errors leave self intact.
	pub fn remeasure<S: Surface<Text = T>>(
		&self,
		root: Node<'_, V>,
		width: f32,
		s: &mut S,
		mut height: impl FnMut(&mut S, &V, f32) -> Result<f32, Error>,
		same: impl Fn(Key, &V, &V) -> bool,
	) -> Result<Self, Error>
	where
		T: Clone,
	{
		let old: std::collections::BTreeMap<_, _> = self.cells.iter().map(|c| (c.key, c)).collect();
		Self::build(
			root,
			width,
			s,
			&mut height,
			|k, v, w| {
				let c = old.get(&k)?;
				let Content::View(prev) = &c.content else { return None };
				(c.bounds.w == w && same(k, prev, v)).then_some(c.bounds.h)
			},
			|k, text, size, leading, w| {
				let c = old.get(&k)?;
				let Content::Text { run, leading: l } = &c.content else {
					return None;
				};
				(c.bounds.w == w && *l == leading && self.sizes.get(&k) == Some(&size) && run.plan().original() == text)
					.then(|| run.clone())
			},
		)
	}
	fn build<S: Surface<Text = T>>(
		root: Node<'_, V>,
		width: f32,
		s: &mut S,
		height: &mut impl FnMut(&mut S, &V, f32) -> Result<f32, Error>,
		cached_view: impl Fn(Key, &V, f32) -> Option<f32>,
		cached_run: impl Fn(Key, &str, f32, f32, f32) -> Option<T>,
	) -> Result<Self, Error> {
		let mut sizes = std::collections::BTreeMap::new();
		let mut cells = vec![];
		let mut keys = BTreeSet::new();
		let mut leaf = |node: Node<'_, V>, w: f32| -> Result<_, Error> {
			Ok(match node {
				Node::Text { key, text, size, leading } => {
					if metric(size)? == 0. || metric(leading)? == 0. {
						return Err(Error::InvalidMetric);
					}
					sizes.insert(key, size);
					let run = match cached_run(key, text, size, leading, w) {
						Some(t) => t,
						None => s.prepare(text, size, leading, Mode::Wrap(w))?,
					};
					let h = run.plan().lines().len() as f32 * leading;
					(key, h, Content::Text { run, leading })
				}
				Node::View { key, view } => (
					key,
					match cached_view(key, &view, w) {
						Some(h) => h,
						None => height(s, &view, w)?,
					},
					Content::View(view),
				),
				_ => unreachable!(),
			})
		};
		fn visit<T, V>(
			node: Node<'_, V>,
			b: Bounds,
			depth: usize,
			cells: &mut Vec<Cell<T, V>>,
			keys: &mut BTreeSet<Key>,
			leaf: &mut impl FnMut(Node<'_, V>, f32) -> Result<(Key, f32, Content<T, V>), Error>,
		) -> Result<f32, Error> {
			if depth > 128 || metric(b.w)? == 0. {
				return Err(Error::InvalidMetric);
			}
			let (key, h, content) = match node {
				Node::Stack { gap, children } => {
					metric(gap)?;
					let mut h = 0.;
					for (i, n) in children.into_iter().enumerate() {
						if i > 0 {
							h += gap
						}
						h += visit(n, b.local(0., h, b.w, 0.), depth + 1, cells, keys, leaf)?;
					}
					return metric(h);
				}
				Node::Row { gap, children } => {
					metric(gap)?;
					let count = children.len();
					if count == 0 {
						return Ok(0.);
					}
					let w = (b.w - gap * (count - 1) as f32) / count as f32;
					let mut h = 0f32;
					for (i, n) in children.into_iter().enumerate() {
						h = h.max(visit(n, b.local(i as f32 * (w + gap), 0., w, 0.), depth + 1, cells, keys, leaf)?)
					}
					return Ok(h);
				}
				n => leaf(n, b.w)?,
			};
			if !keys.insert(key) || metric(h)? == 0. {
				return Err(Error::InvalidMetric);
			}
			cells.push(Cell {
				key,
				bounds: area(b.x, b.y, b.w, h),
				content,
			});
			Ok(h)
		}
		let height = visit(root, area(0., 0., width, 0.), 0, &mut cells, &mut keys, &mut leaf)?;
		cells.sort_by(|a, b| a.bounds.y.total_cmp(&b.bounds.y));
		Ok(Self { cells, height, sizes })
	}
	pub fn height(&self) -> f32 {
		self.height
	}
	pub fn cell(&self, key: Key) -> Option<&Cell<T, V>> {
		self.cells.iter().find(|c| c.key == key)
	}
	pub fn visible(&self, scroll: f32, h: f32) -> impl Iterator<Item = &Cell<T, V>> {
		self.cells[..self.cells.partition_point(|c| c.bounds.y < scroll + h)]
			.iter()
			.filter(move |c| c.bounds.bottom() > scroll)
	}
	/// Capture the start of the grapheme at a point in document coordinates.
	pub fn anchor(&self, x: f32, y: f32, scroll: f32) -> Option<Anchor> {
		let c = self.cells.iter().find(|c| c.bounds.contains(x, y))?;
		let (byte, dy) = match &c.content {
			Content::View(_) => (0, 0.),
			Content::Text { run, leading } => {
				let n = ((y - c.bounds.y) / leading).floor() as usize;
				let line = run.plan().lines().nth(n)?;
				let b = line.hit(x - c.bounds.x);
				let b = if b == line.bytes().end {
					line.cells().last().map_or(b, |(r, _)| r.start)
				} else {
					b
				};
				(b, n as f32 * leading)
			}
		};
		Some(Anchor {
			key: c.key,
			byte,
			screen_y: c.bounds.y + dy - scroll,
		})
	}
	pub fn position(&self, key: Key, byte: usize) -> Option<f32> {
		let c = self.cell(key)?;
		let dy = match &c.content {
			Content::View(_) if byte == 0 => 0.,
			Content::View(_) => return None,
			Content::Text { run, leading } => {
				let plan = run.plan();
				let n = plan.lines().position(|line| {
					(line.bytes().contains(&byte) || byte == plan.original().len() && line.bytes().end == byte) && line.x(byte).is_some()
				})?;
				n as f32 * leading
			}
		};
		Some(c.bounds.y + dy)
	}
	/// None for an absent key or invalid byte index. Map edits within a paragraph before restoring.
	pub fn restore(&self, a: Anchor, viewport: f32) -> Option<f32> {
		if !viewport.is_finite() || viewport <= 0. || !a.screen_y.is_finite() {
			return None;
		}
		Some((self.position(a.key, a.byte)? - a.screen_y).clamp(0., (self.height - viewport).max(0.)))
	}
	/// Move per-view state after a successful layout. Compatible keys survive
	/// reparenting. Drop removed or incompatible state; never manufacture it.
	pub fn transfer_views<State>(
		&self,
		next: &Self,
		states: &mut std::collections::BTreeMap<Key, State>,
		compatible: impl Fn(Key, &V, &V) -> bool,
	) {
		fn views<T, V>(l: &Layout<T, V>) -> std::collections::BTreeMap<Key, &V> {
			l.cells
				.iter()
				.filter_map(|c| match &c.content {
					Content::View(v) => Some((c.key, v)),
					_ => None,
				})
				.collect()
		}
		let before = views(self);
		let after = views(next);
		states.retain(|&k, _| matches!((before.get(&k),after.get(&k)),(Some(a),Some(b)) if compatible(k,a,b)));
	}
	/// Keep the same character across one contiguous edit. Reject deleted
	/// anchors, replaced kinds and offsets inside a new grapheme.
	pub fn migrate(&self, next: &Self, mut a: Anchor) -> Option<Anchor> {
		self.position(a.key, a.byte)?;
		match (&self.cell(a.key)?.content, &next.cell(a.key)?.content) {
			(Content::View(_), Content::View(_)) => {}
			(Content::Text { run: before, .. }, Content::Text { run: after, .. }) => {
				let (old, new) = (before.plan().original(), after.plan().original());
				if old != new {
					let prefix = old
						.chars()
						.zip(new.chars())
						.take_while(|(a, b)| a == b)
						.map(|(a, _)| a.len_utf8())
						.sum::<usize>();
					if a.byte >= prefix {
						let suffix = &old[a.byte..];
						if !new[prefix..].ends_with(suffix) {
							return None;
						}
						a.byte = new.len() - suffix.len();
					}
				}
			}
			_ => return None,
		}
		next.position(a.key, a.byte)?;
		Some(a)
	}
	/// Coordinates are in the same logical frame as paint.
	pub fn hit(&self, viewport: Bounds, scroll: f32, x: f32, y: f32) -> Option<&Cell<T, V>> {
		if !viewport.contains(x, y) {
			return None;
		}
		self.visible(scroll, viewport.h)
			.find(|c| c.bounds.contains(x - viewport.x, y - viewport.y + scroll))
	}
	pub fn paint<S: Surface<Text = T>>(
		&self,
		s: &mut S,
		viewport: Bounds,
		scroll: f32,
		ink: u32,
		mut view: impl FnMut(&mut S, &V, Bounds),
	) -> Result<(), Error> {
		metric(scroll)?;
		s.clipped(viewport, |s| {
			for c in self.visible(scroll, viewport.h) {
				let b = c.bounds;
				let frame = viewport.local(b.x, b.y - scroll, b.w, b.h);
				match &c.content {
					Content::Text { run, .. } => s.text(frame, run, ink, 0.),
					Content::View(v) => view(s, v, frame),
				}
			}
		})
	}
}

#[cfg(test)]
#[test]
fn reuse_and_migration() {
	use std::sync::Arc;
	struct Counter(usize);
	impl Surface for Counter {
		type Text = Arc<crate::Plan>;
		fn prepare(&mut self, text: &str, _: f32, _: f32, m: Mode) -> Result<Self::Text, Error> {
			self.0 += 1;
			crate::Plan::new(text, m, |_| 8.).map(Arc::new)
		}
		fn rect(&mut self, _: Bounds, _: f32, _: u32, _: f32) {}
		fn text(&mut self, _: Bounds, _: &Self::Text, _: u32, _: f32) {}
	}
	let mut s = Counter(0);
	let tree = |label| Node::Stack {
		gap: 4.,
		children: vec![
			Node::Text {
				key: 1,
				text: "私の日本語 English。",
				size: 18.,
				leading: 23.,
			},
			Node::View { key: 2, view: 3u32 },
			Node::Text {
				key: 3,
				text: label,
				size: 15.,
				leading: 18.,
			},
		],
	};
	let a = Layout::measure(tree("春の日"), 120., &mut s, |_, _, _| Ok(24.)).unwrap();
	let b = a
		.remeasure(tree("朝の春の日"), 120., &mut s, |_, _, _| panic!(), |_, x, y| x == y)
		.unwrap();
	let mut states = std::collections::BTreeMap::from([(2, String::from("draft")), (9, String::from("removed"))]);
	a.transfer_views(&b, &mut states, |_, a, b| a == b);
	assert_eq!(states.len(), 1);
	assert_eq!(states[&2], "draft");
	assert_eq!(s.0, 3);
	let pair = (&a.cell(1).unwrap().content, &b.cell(1).unwrap().content);
	assert!(matches!(pair,(Content::Text{run:x,..},Content::Text{run:y,..}) if Arc::ptr_eq(x,y)));
	let old = Anchor {
		key: 3,
		byte: 3,
		screen_y: 42.,
	};
	assert_eq!(a.migrate(&b, old).unwrap().byte, 9);
	let c = b.remeasure(tree("次"), 100., &mut s, |_, _, _| Ok(65.), |_, _, _| true).unwrap();
	assert_eq!(c.cell(2).unwrap().bounds.h, 65.);
	assert!(a.migrate(&c, old).is_none());
	let v = area(10., 20., 100., 90.);
	assert_eq!(c.hit(v, c.cell(2).unwrap().bounds.y, 15., 32.).unwrap().key, 2);
	assert!(c.hit(v, 0., 9., 32.).is_none());
	let d = c
		.remeasure(Node::View { key: 3, view: 2 }, 100., &mut s, |_, _, _| Ok(32.), |_, _, _| true)
		.unwrap();
	c.transfer_views(&d, &mut states, |_, a, b| a == b);
	assert!(states.is_empty());
	assert!(d.cell(1).is_none() && d.cell(2).is_none());
	assert!(c.migrate(&d, Anchor { byte: 0, ..old }).is_none());
}
