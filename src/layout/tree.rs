//! A window's split tree. Prefix order keeps tab siblings contiguous.
//! N counts panels + tab groups + dividers (3*p - 1 covers p panels).
use super::{Axis, Bounds, Edge};
use crate::area;
use Node::*;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Node {
	Split(Axis, u16),
	Group(u32),
	Tab(u32),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
	Capacity,
	Unknown,
	Duplicate,
	Invalid,
	Depth,
	TooSmall,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropAt {
	/// Insert after the target and activate.
	Tab,
	/// Leading child's share in thousandths, independent of moving side.
	Side(Edge, u16),
}
impl core::fmt::Display for Error {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		write!(f, "dock tree: {self:?}")
	}
}
impl core::error::Error for Error {}
/// Header is shared by every tab in the group. Only active pages have a body.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageSlot {
	pub id: u32,
	pub header: Bounds,
	pub index: usize,
	pub count: usize,
	pub body: Option<Bounds>,
}
impl PageSlot {
	/// Equal-width tab targets share their edges. Custom headers can use index/count directly.
	pub fn tab_bounds(self) -> Bounds {
		let edge = |i: usize| self.header.x + self.header.w * (i as f32 / self.count as f32);
		let x = edge(self.index);
		area(x, self.header.y, edge(self.index + 1) - x, self.header.h)
	}
	/// Header or center joins tabs. Outer quarters split toward the nearest normalized edge.
	pub fn drop_at(self, x: f32, y: f32) -> Option<DropAt> {
		if self.tab_bounds().contains(x, y) {
			return Some(DropAt::Tab);
		}
		let b = self.body.filter(|r| r.contains(x, y))?;
		let (u, v) = ((x - b.x) / b.w, (y - b.y) / b.h);
		let (d, edge) = [(u, Edge::Left), (1. - u, Edge::Right), (v, Edge::Top), (1. - v, Edge::Bottom)]
			.into_iter()
			.min_by(|a, b| a.0.total_cmp(&b.0))?;
		Some(if d < 0.25 { DropAt::Side(edge, 500) } else { DropAt::Tab })
	}
}
/// A handle from the current tree. Resolve again after changing the layout.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Divider {
	index: usize,
	pub axis: Axis,
	pub frame: Bounds,
	pub ratio: u16,
}
impl Divider {
	pub fn strip(self, thickness: f32) -> Bounds {
		let b = self.frame;
		let r = self.ratio as f32 / 1000.;
		if self.axis == Axis::Horizontal {
			b.local(b.w * r - thickness / 2., 0., thickness, b.h)
		} else {
			b.local(0., b.h * r - thickness / 2., b.w, thickness)
		}
	}
	pub fn dragged(self, dx: f32, dy: f32) -> Self {
		let delta = if self.axis == Axis::Horizontal {
			dx / self.frame.w
		} else {
			dy / self.frame.h
		};
		let ratio = (self.ratio as f32 + 1000. * delta + 0.5).clamp(1., 999.) as u16;
		Self { ratio, ..self }
	}
}
fn halves(b: Bounds, a: Axis, r: u16) -> (Bounds, Bounds) {
	let (mut l, mut h) = (b, b);
	if a == Axis::Horizontal {
		l.w = b.w * (r as f32 / 1000.);
		h.x = l.right();
		h.w = b.right() - h.x
	} else {
		l.h = b.h * (r as f32 / 1000.);
		h.y = l.bottom();
		h.h = b.bottom() - h.y
	}
	(l, h)
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tree<const N: usize> {
	nodes: [Node; N],
	len: usize,
}
fn skip(nodes: &[Node], mut i: usize) -> usize {
	let mut pending = 1;
	while pending > 0 && i < nodes.len() {
		match nodes[i] {
			Split(..) => {
				pending += 1;
				i += 1
			}
			Group(_) => {
				pending -= 1;
				i += 1;
				while matches!(nodes.get(i), Some(Tab(_))) {
					i += 1
				}
			}
			Tab(_) => break,
		}
	}
	i
}
impl<const N: usize> Tree<N> {
	pub fn new(id: u32) -> Result<Self, Error> {
		let mut t = Self {
			nodes: [Tab(0); N],
			len: 0,
		};
		t.insert(0, &[Group(id), Tab(id)])?;
		Ok(t)
	}
	fn all(&self) -> &[Node] {
		&self.nodes[..self.len]
	}
	pub fn ids(&self) -> impl Iterator<Item = u32> + '_ {
		self.all().iter().filter_map(|v| if let Tab(k) = v { Some(*k) } else { None })
	}
	fn find(&self, id: u32) -> Result<(usize, usize), Error> {
		let i = self.all().iter().position(|n| *n == Tab(id)).ok_or(Error::Unknown)?;
		Ok((self.nodes[..i].iter().rposition(|n| matches!(n, Group(_))).unwrap(), i))
	}
	fn insert(&mut self, i: usize, n: &[Node]) -> Result<(), Error> {
		if N - self.len < n.len() {
			return Err(Error::Capacity);
		}
		self.nodes.copy_within(i..self.len, i + n.len());
		self.nodes[i..i + n.len()].copy_from_slice(n);
		self.len += n.len();
		Ok(())
	}
	fn erase(&mut self, i: usize, count: usize) {
		self.nodes.copy_within(i + count..self.len, i);
		self.nodes[self.len - count..self.len].fill(Tab(0));
		self.len -= count;
	}
	pub fn select(&mut self, id: u32) -> Result<(), Error> {
		let (g, _) = self.find(id)?;
		self.nodes[g] = Group(id);
		Ok(())
	}
	/// Cycle relative to the active tab. A host can bind this to Ctrl+Tab
	/// and Ctrl+Shift+Tab after checking IME and shortcut ownership.
	pub fn cycle(&mut self, id: u32, backward: bool) -> Result<u32, Error> {
		let (g, i) = self.find(self.selected(id)?)?;
		let end = skip(self.all(), g);
		let next = if backward {
			if i == g + 1 { end - 1 } else { i - 1 }
		} else if i + 1 == end {
			g + 1
		} else {
			i + 1
		};
		let Tab(next) = self.nodes[next] else { unreachable!() };
		self.nodes[g] = Group(next);
		Ok(next)
	}
	pub fn selected(&self, id: u32) -> Result<u32, Error> {
		let (g, _) = self.find(id)?;
		let Group(k) = self.nodes[g] else { unreachable!() };
		Ok(k)
	}
	fn parent(&self, g: usize) -> Option<usize> {
		(0..g)
			.rev()
			.find(|&i| matches!(self.nodes[i], Split(..)) && skip(self.all(), i) > g)
	}
	/// Resize the nearest enclosing divider, or an ancestor (zero-based).
	pub fn resize(&mut self, id: u32, levels: usize, ratio: u16) -> Result<(), Error> {
		if !(1..1000).contains(&ratio) {
			return Err(Error::Invalid);
		}
		let mut i = self.find(id)?.0;
		for _ in 0..=levels {
			i = self.parent(i).ok_or(Error::Unknown)?
		}
		if let Split(_, r) = &mut self.nodes[i] {
			*r = ratio
		}
		Ok(())
	}
	/// Use only when arrange reports an expanded layout.
	pub fn dividers(&self, b: Bounds, mut emit: impl FnMut(Divider)) {
		fn visit(n: &[Node], i: usize, b: Bounds, emit: &mut impl FnMut(Divider)) {
			if let Split(axis, ratio) = n[i] {
				emit(Divider {
					index: i,
					frame: b,
					axis,
					ratio,
				});
				let (l, h) = halves(b, axis, ratio);
				visit(n, i + 1, l, emit);
				visit(n, skip(n, i + 1), h, emit);
			}
		}
		visit(self.all(), 0, b, &mut emit)
	}
	pub fn set_divider(&mut self, d: Divider) -> Result<(), Error> {
		match self.nodes.get_mut(d.index) {
			Some(Split(a, r)) if *a == d.axis && (1..1000).contains(&d.ratio) => {
				*r = d.ratio;
				Ok(())
			}
			_ => Err(Error::Invalid),
		}
	}
	/// Insert on the leading half of a header, including before the first tab.
	pub fn dock_before(&mut self, id: u32, target: u32) -> Result<(), Error> {
		self.dock(id, target, DropAt::Tab)?;
		let (_, i) = self.find(target)?;
		self.nodes.swap(i, i + 1);
		Ok(())
	}
	/// A window must retain at least one page.
	pub fn remove(&mut self, id: u32) -> Result<(), Error> {
		let (g, i) = self.find(id)?;
		let end = skip(self.all(), g);
		if end == g + 2 {
			let p = self.parent(g).ok_or(Error::Invalid)?;
			self.erase(g, 2);
			self.erase(p, 1);
		} else {
			if self.nodes[g] == Group(id) {
				let Tab(next) = self.nodes[if i + 1 < end { i + 1 } else { i - 1 }] else {
					unreachable!()
				};
				self.nodes[g] = Group(next)
			}
			self.erase(i, 1)
		}
		Ok(())
	}
	/// Move an existing panel or add a new one. Failed edits are atomic.
	pub fn dock(&mut self, id: u32, target: u32, at: DropAt) -> Result<(), Error> {
		if id == target {
			return Err(Error::Invalid);
		}
		let mut t = *self;
		if t.ids().any(|x| x == id) {
			t.remove(id)?
		}
		let (g, i) = t.find(target)?;
		match at {
			DropAt::Tab => {
				t.insert(i + 1, &[Tab(id)])?;
				t.nodes[g] = Group(id)
			}
			DropAt::Side(edge, r) => {
				if !(1..1000).contains(&r) {
					return Err(Error::Invalid);
				}
				let s = Split(
					match edge {
						Edge::Left | Edge::Right => Axis::Horizontal,
						_ => Axis::Vertical,
					},
					r,
				);
				if matches!(edge, Edge::Left | Edge::Top) {
					t.insert(g, &[s, Group(id), Tab(id)])?
				} else {
					t.insert(skip(t.all(), g), &[Group(id), Tab(id)])?;
					t.insert(g, &[s])?
				}
				t.validate()?;
			}
		}
		*self = t;
		Ok(())
	}
	fn validate(&self) -> Result<(), Error> {
		fn parse(n: &[Node], i: usize, d: u8) -> Result<usize, Error> {
			match n.get(i) {
				Some(Split(_, 1..=999)) if d < 32 => parse(n, parse(n, i + 1, d + 1)?, d + 1),
				Some(Split(..)) if d >= 32 => Err(Error::Depth),
				Some(Group(active)) => {
					let end = skip(n, i);
					if !n[i + 1..end].contains(&Tab(*active)) {
						return Err(Error::Invalid);
					}
					for j in i + 1..end {
						if n[..j].contains(&n[j]) {
							return Err(Error::Duplicate);
						}
					}
					Ok(end)
				}
				_ => Err(Error::Invalid),
			}
		}
		if parse(self.all(), 0, 0)? != self.len {
			return Err(Error::Invalid);
		}
		Ok(())
	}
	/// If the minimum body cannot fit, show a single tab stack with the
	/// requested page. This does not mutate the saved split or selection.
	pub fn arrange(&self, b: Bounds, min: [f32; 2], bar: f32, compact: u32, mut emit: impl FnMut(PageSlot)) -> Result<bool, Error> {
		self.find(compact)?;
		if ![b.x, b.y, b.right(), b.bottom(), bar].iter().all(|v| v.is_finite())
			|| bar < 0.
			|| min.iter().any(|x| !x.is_finite() || *x <= 0.)
		{
			return Err(Error::Invalid);
		}
		if b.w < min[0] || b.h - bar < min[1] {
			return Err(Error::TooSmall);
		}
		fn walk(n: &[Node], b: Bounds, min: [f32; 2], bar: f32, emit: &mut impl FnMut(PageSlot)) -> bool {
			match n[0] {
				Split(a, r) => {
					let k = skip(n, 1);
					let (l, h) = halves(b, a, r);
					walk(&n[1..k], l, min, bar, emit) && walk(&n[k..], h, min, bar, emit)
				}
				Group(active) => {
					if b.w < min[0] || b.h - bar < min[1] {
						return false;
					}
					for (index, node) in n[1..].iter().enumerate() {
						let Tab(id) = *node else { unreachable!() };
						emit(slot(b, bar, id, index, n.len() - 1, id == active))
					}
					true
				}
				_ => unreachable!(),
			}
		}
		fn slot(b: Bounds, bar: f32, id: u32, index: usize, count: usize, active: bool) -> PageSlot {
			PageSlot {
				id,
				index,
				count,
				header: area(b.x, b.y, b.w, bar),
				body: active.then(|| b.local(0., bar, b.w, b.h - bar)),
			}
		}
		if walk(self.all(), b, min, bar, &mut |_| {}) {
			walk(self.all(), b, min, bar, &mut emit);
			Ok(false)
		} else {
			let count = self.ids().count();
			for (i, id) in self.ids().enumerate() {
				emit(slot(b, bar, id, i, count, id == compact))
			}
			Ok(true)
		}
	}
	pub fn encoded_len(&self) -> usize {
		9 + self.len * 5
	}
	pub fn encode<'a>(&self, out: &'a mut [u8]) -> Result<&'a [u8], Error> {
		let out = out.get_mut(..self.encoded_len()).ok_or(Error::Capacity)?;
		out[..5].copy_from_slice(b"UITT\x01");
		out[5..9].copy_from_slice(&u32::try_from(self.len).map_err(|_| Error::Capacity)?.to_le_bytes());
		for (node, c) in self.all().iter().zip(out[9..].as_chunks_mut::<5>().0.iter_mut()) {
			let (tag, v) = match *node {
				Split(a, r) => (u8::from(a == Axis::Vertical), u32::from(r)),
				Group(k) => (2, k),
				Tab(k) => (3, k),
			};
			c[0] = tag;
			c[1..].copy_from_slice(&v.to_le_bytes())
		}
		Ok(out)
	}
	pub fn decode(data: &[u8]) -> Result<Self, Error> {
		let body = data.strip_prefix(b"UITT\x01").ok_or(Error::Invalid)?;
		let (count, body) = body.split_at_checked(4).ok_or(Error::Invalid)?;
		if body.len() % 5 != 0 || body.len() / 5 != u32::from_le_bytes(count.try_into().unwrap()) as usize {
			return Err(Error::Invalid);
		}
		let mut t = Self {
			nodes: [Tab(0); N],
			len: 0,
		};
		for c in body.as_chunks::<5>().0 {
			let v = u32::from_le_bytes(c[1..].try_into().unwrap());
			let node = match c[0] {
				0 | 1 if (1..1000).contains(&v) => Split(if c[0] == 0 { Axis::Horizontal } else { Axis::Vertical }, v as u16),
				2 => Group(v),
				3 => Tab(v),
				_ => return Err(Error::Invalid),
			};
			t.insert(t.len, &[node])?
		}
		t.validate()?;
		Ok(t)
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn drop_zones_use_visible_page() {
		let mut t = Tree::<6>::new(1).unwrap();
		t.dock(2, 1, DropAt::Tab).unwrap();
		t.arrange(area(0., 0., 200., 120.), [40., 40.], 20., 1, |p| {
			assert_eq!(p.drop_at(100., 10.), (p.id == 2).then_some(DropAt::Tab));
			assert_eq!(p.drop_at(100., 119.), (p.id == 2).then_some(DropAt::Side(Edge::Bottom, 500)));
			assert_eq!(p.drop_at(100., 70.), (p.id == 2).then_some(DropAt::Tab));
			assert_eq!(p.drop_at(-1., 0.), None);
		})
		.unwrap();
	}
	#[test]
	fn nested_tabs_fold_without_changing_selection() {
		let mut tree = Tree::<16>::new(10).unwrap();
		tree.dock(20, 10, DropAt::Side(Edge::Right, 600)).unwrap();
		tree.dock(30, 20, DropAt::Side(Edge::Bottom, 400)).unwrap();
		tree.dock(40, 30, DropAt::Tab).unwrap();
		tree.dock(50, 20, DropAt::Side(Edge::Left, 500)).unwrap();
		tree.resize(40, 1, 500).unwrap();
		assert_eq!(tree.cycle(30, false), Ok(30));
		assert_eq!(tree.cycle(40, true), Ok(40));
		let original = tree;
		for width in [1440., 390., 1440.] {
			let mut count = 0;
			let folded = tree
				.arrange(area(0., 0., width, 800.), [160., 110.], 30., 30, |p| {
					if let Some(b) = p.body {
						count += 1;
						if width == 390. {
							assert_eq!(p.id, 30)
						} else {
							assert_ne!(p.id, 30);
							if p.id == 40 {
								assert_eq!(b, area(720., 350., 720., 450.))
							}
						}
					}
				})
				.unwrap();
			assert_eq!(folded, width == 390.);
			assert_eq!(count, if folded { 1 } else { 4 });
		}
		assert_eq!(original, tree);
		tree.dock(40, 10, DropAt::Tab).unwrap();
		assert_eq!(tree.selected(30), Ok(30));
		tree.remove(10).unwrap();
		tree.remove(50).unwrap();
		tree.remove(20).unwrap();
		tree.dock(30, 40, DropAt::Tab).unwrap();
		assert_eq!(tree.selected(40), Ok(30));
		let mut bytes = [0; 100];
		let data = tree.encode(&mut bytes).unwrap();
		assert_eq!(Tree::decode(data), Ok(tree));
		for n in 0..data.len() {
			assert!(Tree::<16>::decode(&data[..n]).is_err());
		}
		let len = data.len();
		bytes[len - 4..len].copy_from_slice(&40u32.to_le_bytes());
		assert!(Tree::<16>::decode(&bytes[..len]).is_err());
	}
	#[test]
	fn repeated_moves_keep_every_page() {
		let mut t = Tree::<24>::new(0).unwrap();
		for i in 1..8 {
			t.dock(i, 0, DropAt::Tab).unwrap()
		}
		for i in 0..512 {
			let id = i % 8;
			let dst = (id + 1 + i / 8 % 7) % 8;
			let at = match i % 5 {
				0 => DropAt::Tab,
				1 => DropAt::Side(Edge::Left, 300),
				2 => DropAt::Side(Edge::Top, 400),
				3 => DropAt::Side(Edge::Bottom, 500),
				_ => DropAt::Side(Edge::Right, 600),
			};
			t.dock(id, dst, at).unwrap();
			let mut b = [0; 150];
			assert_eq!(Tree::decode(t.encode(&mut b).unwrap()), Ok(t));
			assert_eq!(t.ids().count(), 8);
		}
		let mut small = Tree::<4>::new(1).unwrap();
		small.dock(2, 1, DropAt::Tab).unwrap();
		let old = small;
		assert_eq!(small.dock(2, 1, DropAt::Side(Edge::Right, 500)), Err(Error::Capacity));
		assert_eq!(old, small);
	}
}
