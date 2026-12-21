//! Workbench flow records shared by the designer, live renderer and Rust generator.
use std::collections::BTreeMap;
mod edit;
mod picture;
pub use edit::*;
pub use picture::*;
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
	Stack(f32),
	Row(f32),
	Text { size: f32, leading: f32 },
	View,
}
#[derive(Debug, Clone, PartialEq)]
pub struct Document {
	root: u32,
	records: BTreeMap<u32, Kind>,
	children: BTreeMap<u32, Vec<u32>>,
	parents: BTreeMap<u32, u32>,
	depths: BTreeMap<u32, usize>,
}
impl Document {
	/// Stable numeric design only. No labels, source text or model values.
	pub fn encode(&self) -> String {
		use std::fmt::Write;
		let mut out = String::from("UNFLOW|1\n");
		let mut stack = vec![self.root];
		while let Some(id) = stack.pop() {
			let p = self.parents[&id];
			match self.records[&id] {
				Kind::Stack(g) => writeln!(out, "stack|{id}|{p}|{g}"),
				Kind::Row(g) => writeln!(out, "row|{id}|{p}|{g}"),
				Kind::Text { size, leading } => writeln!(out, "text|{id}|{p}|{size}|{leading}"),
				Kind::View => writeln!(out, "view|{id}|{p}"),
			}
			.unwrap();
			if let Some(ids) = self.children.get(&id) {
				stack.extend(ids.iter().rev())
			}
		}
		out
	}
	/// Move before/after a sibling, or append inside a container. Validate
	/// the complete result before returning, including depth and empty parents.
	pub fn moved(&self, from: u32, to: u32, inside: bool) -> Result<Self, String> {
		if from == to || from == self.root || !self.records.contains_key(&from) || !self.records.contains_key(&to) {
			return Err("移動元または移動先が無効です".into());
		}
		let old = self.parents[&from];
		let dest = if inside { to } else { self.parents[&to] };
		if !self.children.contains_key(&dest) {
			return Err("移動先にはコンテナーが必要です".into());
		}
		let mut k = dest;
		while k != 0 {
			if k == from {
				return Err("子孫には移動できません".into());
			}
			k = self.parents[&k];
		}
		let mut next = self.clone();
		let src = next.children.get_mut(&old).unwrap();
		let i = src.iter().position(|&id| id == from).unwrap();
		src.remove(i);
		if old != dest && src.is_empty() {
			return Err("元の親に子が一つ必要です".into());
		}
		let dst = next.children.get_mut(&dest).unwrap();
		let at = if inside {
			dst.len()
		} else {
			self.children[&dest].iter().position(|&id| id == to).unwrap()
		};
		dst.insert(at, from);
		next.parents.insert(from, dest);
		Self::parse(&next.encode())
	}

	/// Stable identity order, independent of painting or sibling order.
	pub fn items(&self) -> impl Iterator<Item = (u32, Kind)> + '_ {
		self.records.iter().map(|(&k, &kind)| (k, kind))
	}
	pub fn kind(&self, id: u32) -> Option<Kind> {
		self.records.get(&id).copied()
	}
	pub fn parent(&self, id: u32) -> Option<u32> {
		self.parents.get(&id).copied().filter(|&p| p != 0)
	}
	pub fn root(&self) -> u32 {
		self.root
	}
	pub fn parse(source: &str) -> Result<Self, String> {
		let mut parents = BTreeMap::new();
		let mut lines = source.lines();
		if lines.next() != Some("UNFLOW|1") {
			return Err("expected UNFLOW|1".into());
		}
		let mut records = BTreeMap::new();
		let mut children = BTreeMap::new();
		let mut depths = BTreeMap::new();
		let mut root = None;
		for (i, line) in lines.enumerate() {
			let bad = || format!("UNFLOW line {}: invalid record, metric, key or parent", i + 2);
			let fields: Vec<_> = line.split('|').collect();
			let id = |s: &str| s.parse::<u32>().map_err(|_| bad());
			let number = |s: &str, min: f32| s.parse::<f32>().ok().filter(|n| n.is_finite() && *n >= min).ok_or_else(bad);
			let [kind, key, parent, ..] = fields.as_slice() else {
				return Err(bad());
			};
			let (k, p) = (id(key)?, id(parent)?);
			if i >= 1024 || k == 0 || records.contains_key(&k) {
				return Err(bad());
			}
			let depth = if p == 0 {
				if root.replace(k).is_some() {
					return Err(bad());
				}
				0
			} else {
				let list: &mut Vec<u32> = children.get_mut(&p).ok_or_else(bad)?;
				list.push(k);
				depths[&p] + 1
			};
			if depth > 128 {
				return Err(bad());
			}
			depths.insert(k, depth);

			parents.insert(k, p);
			let value = match (*kind, &fields[3..]) {
				("row" | "stack", [gap]) => {
					children.insert(k, vec![]);
					let gap = number(gap, 0.)?;
					if *kind == "row" { Kind::Row(gap) } else { Kind::Stack(gap) }
				}
				("text", [size, leading]) => Kind::Text {
					size: number(size, f32::MIN_POSITIVE)?,
					leading: number(leading, f32::MIN_POSITIVE)?,
				},
				("view", []) => Kind::View,
				_ => return Err(bad()),
			};
			records.insert(k, value);
		}
		if let Some((id, _)) = children.iter().find(|(_, list)| list.is_empty()) {
			return Err(format!("empty container #{id}"));
		}
		Ok(Self {
			root: root.ok_or("empty flow")?,
			records,
			children,
			parents,
			depths,
		})
	}
}
pub fn compile(source: &str) -> Result<String, String> {
	let Document {
		root,
		records,
		children,
		depths,
		..
	} = Document::parse(source)?;
	let mut out = String::from(
		"pub fn flow<'a,V>(mut text:impl FnMut(u32)->&'a str,mut view:impl FnMut(u32)->V)->unuit_field::flow_tree::Node<'a,V>{\nuse unuit_field::flow_tree::Node;\nlet _=(&mut text,&mut view);\n",
	);
	// Construct bottoms first without nesting macro expansion or requiring Clone.
	let mut order: Vec<_> = records.keys().copied().collect();
	order.sort_by_key(|k| std::cmp::Reverse(depths[k]));
	for k in order {
		let code = match records[&k] {
			Kind::Stack(gap) => format!("Node::Stack{{gap:{gap:?},children:vec!["),
			Kind::Row(gap) => format!("Node::Row{{gap:{gap:?},children:vec!["),
			Kind::Text { size, leading } => format!("Node::Text{{key:{k},text:text({k}),size:{size:?},leading:{leading:?}}}"),
			Kind::View => format!("Node::View{{key:{k},view:view({k})}}"),
		};
		out += &format!("let n{k}={code}");
		if let Some(list) = children.get(&k) {
			for child in list {
				out += &format!("n{child},")
			}
			out += "]}";
		}
		out += ";\n";
	}
	Ok(out + &format!("n{root}\n}}\n"))
}

#[test]
fn flow_records() {
	let code = compile("UNFLOW|1\nstack|1|0|8\nrow|2|1|4\nview|3|2\ntext|4|2|14|20").unwrap();
	assert!(code.contains("vec![n3,n4,]") && code.contains("view(3)") && code.contains("text(4)"));
	for bad in [
		"",
		"row|1|0|0",
		"view|0|0",
		"view|1|0\nview|2|0",
		"stack|1|0|1\nview|1|1",
		"view|1|0\nview|2|1",
		"text|1|0|NaN|2",
		"view|2|0|payload",
		"view|1|2",
		"text|1|0|10|0",
	] {
		assert!(compile(&format!("UNFLOW|1\n{bad}")).is_err())
	}
}

use crate::Error;
use std::collections::BTreeSet;
use unuit::{Bounds, area};
struct Block<T> {
	width: f32,
	height: f32,
	// Relative origins: moving an ancestor never touches its descendants.
	children: Vec<(u32, f32, f32)>,
	leaf: Option<T>,
}
type Blocks<T> = BTreeMap<u32, Block<T>>;
type Measure<'a, T> = dyn FnMut(u32, Kind, f32) -> Result<(T, f32), Error> + 'a;
/// Retained measurements for a single font/DPI and model context.
pub struct Scene<T> {
	doc: Document,
	blocks: Blocks<T>,
}
#[derive(Default, Debug, PartialEq)]
pub struct Change {
	pub measured: usize,
	pub arranged: usize,
}
fn valid(n: f32) -> Result<f32, Error> {
	if n > 0. && n.is_finite() {
		Ok(n)
	} else {
		Err(Error::InvalidMetric)
	}
}
struct Pass<'a, T> {
	doc: &'a Document,
	old: &'a Blocks<T>,
	new: Blocks<T>,
	dirty: BTreeSet<u32>,
	stats: Change,
	measure: &'a mut Measure<'a, T>,
}
impl<T> Pass<'_, T> {
	fn solve(&mut self, k: u32, w: f32) -> Result<f32, Error> {
		valid(w)?;
		if let Some(done) = self.new.get(&k) {
			return Ok(done.height);
		}
		if let Some(old) = self.old.get(&k)
			&& old.width == w
			&& !self.dirty.contains(&k)
		{
			return Ok(old.height);
		}
		let kind = self.doc.records[&k];
		let mut children = vec![];
		let (leaf, height) = if let Kind::Stack(gap) | Kind::Row(gap) = kind {
			let row = matches!(kind, Kind::Row(_));
			let ids = &self.doc.children[&k];
			let width = if row {
				(w - gap * (ids.len() - 1) as f32) / ids.len() as f32
			} else {
				w
			};
			let mut h = 0f32;
			for (index, &id) in ids.iter().enumerate() {
				if !row && index > 0 {
					h += gap
				}
				children.push((id, if row { index as f32 * (width + gap) } else { 0. }, if row { 0. } else { h }));
				let next = self.solve(id, width)?;
				h = if row { h.max(next) } else { h + next };
			}
			self.stats.arranged += 1;
			(None, h)
		} else {
			let (data, h) = (self.measure)(k, kind, w)?;
			self.stats.measured += 1;
			(Some(data), h)
		};
		valid(height)?;
		self.new.insert(
			k,
			Block {
				width: w,
				height,
				children,
				leaf,
			},
		);
		Ok(height)
	}
}
impl<T> Scene<T> {
	pub fn new(doc: Document, width: f32, mut measure: impl FnMut(u32, Kind, f32) -> Result<(T, f32), Error>) -> Result<Self, Error> {
		let old = BTreeMap::new();
		let mut pass = Pass {
			doc: &doc,
			old: &old,
			new: Blocks::new(),
			dirty: BTreeSet::new(),
			stats: Change::default(),
			measure: &mut measure,
		};
		pass.solve(doc.root, width)?;
		let blocks = pass.new;
		Ok(Self { doc, blocks })
	}
	pub fn document(&self) -> &Document {
		&self.doc
	}
	pub fn height(&self) -> f32 {
		self.blocks[&self.doc.root].height
	}
	/// Resolve one stable ID in document coordinates, even off screen.
	pub fn get(&self, id: u32) -> Option<(Bounds, Option<&T>)> {
		let block = self.blocks.get(&id)?;
		let mut path = Vec::new();
		let mut child = id;
		while let Some(parent) = self.doc.parent(child) {
			let &(_, dx, dy) = self.blocks[&parent].children.iter().find(|(k, _, _)| *k == child)?;
			path.push((dx, dy));
			child = parent;
		}
		let (x, y) = path.into_iter().rev().fold((0., 0.), |(x, y), (dx, dy)| (x + dx, y + dy));
		Some((area(x, y, block.width, block.height), block.leaf.as_ref()))
	}
	/// Data-only edits. Rebuild only the named branch, then propagate height
	/// changes until a parent absorbs them. Failed measurements never commit.
	pub fn refresh(&mut self, id: u32, mut measure: impl FnMut(u32, Kind, f32) -> Result<(T, f32), Error>) -> Result<Change, Error> {
		let mut dirty = BTreeSet::new();
		let mut todo = vec![id];
		while let Some(k) = todo.pop() {
			if !self.blocks.contains_key(&k) {
				return Err(Error::InvalidMetric);
			}
			dirty.insert(k);
			if let Some(ids) = self.doc.children.get(&k) {
				todo.extend(ids)
			}
		}
		let mut pass = Pass {
			doc: &self.doc,
			old: &self.blocks,
			new: Blocks::new(),
			dirty,
			stats: Change::default(),
			measure: &mut measure,
		};
		let mut k = id;
		loop {
			let old = &self.blocks[&k];
			if pass.solve(k, old.width)? == old.height {
				break;
			}
			let Some(parent) = self.doc.parent(k) else { break };
			k = parent;
			pass.dirty.insert(k);
		}
		let stats = pass.stats;
		for (k, b) in pass.new {
			self.blocks.insert(k, b);
		}
		Ok(stats)
	}
	/// Diff immutable design records. Supply any additionally changed model leaves.
	pub fn apply(
		&mut self,
		doc: Document,
		width: f32,
		changed: &[u32],
		mut measure: impl FnMut(u32, Kind, f32) -> Result<(T, f32), Error>,
	) -> Result<Change, Error> {
		let mut dirty = BTreeSet::new();
		let add = |dirty: &mut BTreeSet<_>, mut k| {
			while dirty.insert(k) {
				let Some(p) = doc.parent(k) else { break };
				k = p
			}
		};
		for &id in changed {
			if !doc.records.contains_key(&id) {
				return Err(Error::InvalidMetric);
			}
			add(&mut dirty, id);
		}
		for (&k, value) in &doc.records {
			if self.doc.records.get(&k) != Some(value) || self.doc.children.get(&k) != doc.children.get(&k) {
				add(&mut dirty, k)
			}
		}
		let mut pass = Pass {
			doc: &doc,
			old: &self.blocks,
			new: Blocks::new(),
			dirty,
			stats: Change::default(),
			measure: &mut measure,
		};
		pass.solve(doc.root, width)?;
		let stats = pass.stats;
		let new = pass.new;
		self.blocks.retain(|id, _| doc.records.contains_key(id));
		self.blocks.extend(new);
		self.doc = doc;
		Ok(stats)
	}
	/// Visit visible nodes in paint order with absolute, unclipped rectangles.
	pub fn visit(&self, viewport: Bounds, scroll: f32, mut draw: impl FnMut(u32, Kind, Bounds, Option<&T>)) {
		fn walk<T>(s: &Scene<T>, id: u32, x: f32, y: f32, v: Bounds, draw: &mut impl FnMut(u32, Kind, Bounds, Option<&T>)) {
			let block = &s.blocks[&id];
			let b = area(x, y, block.width, block.height);
			if b.bottom() <= v.y || b.y >= v.bottom() || b.right() <= v.x || b.x >= v.right() {
				return;
			}
			draw(id, s.doc.records[&id], b, block.leaf.as_ref());
			for &(k, dx, dy) in &block.children {
				walk(s, k, x + dx, y + dy, v, draw)
			}
		}
		walk(self, self.doc.root, viewport.x, viewport.y - scroll, viewport, &mut draw)
	}
}

#[test]
fn local_edits_are_atomic_and_stop_at_unchanged_parent() {
	let src = "UNFLOW|1\nstack|1|0|4\nrow|2|1|0\nview|3|2\nview|4|2\nstack|5|1|0\nview|6|5";
	let doc = Document::parse(src).unwrap();
	let mut tree = Scene::new(doc.clone(), 200., |id, _, _| Ok((id, if id == 4 { 80. } else { 40. }))).unwrap();
	let y = |tree: &Scene<u32>| {
		let mut result = vec![];
		tree.visit(area(0., 0., 200., 500.), 0., |k, _, b, _| result.push((k, b)));
		result
	};
	let original = y(&tree);
	assert_eq!(
		tree.refresh(3, |id, _, _| Ok((id, 40.))).unwrap(),
		Change { measured: 1, arranged: 0 }
	);
	assert_eq!(
		tree.refresh(3, |id, _, _| Ok((id, 50.))).unwrap(),
		Change { measured: 1, arranged: 1 }
	);
	assert_eq!(tree.height(), 124.);
	assert_eq!(
		tree.refresh(3, |id, _, _| Ok((id, 100.))).unwrap(),
		Change { measured: 1, arranged: 2 }
	);
	assert_eq!(tree.height(), 144.);
	let before = y(&tree);
	for &(k, b) in &before {
		assert_eq!(tree.get(k).unwrap().0, b)
	}
	assert!(tree.get(7).is_none());
	assert_eq!(before.last().unwrap().1.y, 104.);
	assert_ne!(original, before);
	assert!(tree.refresh(2, |id, _, _| Ok((id, if id == 4 { 0. } else { 55. }))).is_err());
	assert_eq!(before, y(&tree));
	let new = Document::parse(&src.replace("row|2|1|0", "row|2|1|4")).unwrap();
	let stats = tree
		.apply(new.clone(), 200., &[], |id, _, w| {
			assert_eq!(w, 98.);
			Ok((id, 40.))
		})
		.unwrap();
	assert_eq!(stats.measured, 2);
	let full = Scene::new(new, 200., |id, _, _| Ok((id, 40.))).unwrap();
	assert_eq!(y(&tree), y(&full));
	let denied = Document::parse(&src.replace("row|2|1|0", "row|2|1|200")).unwrap();
	assert!(tree.apply(denied, 200., &[], |_, _, _| panic!()).is_err());
	assert_eq!(y(&tree), y(&full));
}

/// Static design-time primitives. Coordinates are fractions of 1000,
/// independent of pixels and of the running product's model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SampleInk {
	Accent,
	Primary,
	Muted,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SampleMark {
	pub rect: [u16; 4],
	pub radius: u16,
	pub ink: SampleInk,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewSample {
	pub height: u16,
	pub marks: Vec<SampleMark>,
}
#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct Samples(BTreeMap<u32, ViewSample>, BTreeMap<u32, Picture>);
impl ViewSample {
	/// Resolve the same geometry in the host and Workbench.
	pub fn visit(&self, b: Bounds, mut draw: impl FnMut(Bounds, f32, SampleInk)) {
		for mark in &self.marks {
			let [x, y, w, h] = mark.rect.map(|v| v as f32 / 1000.);
			let rect = b.local(x * b.w, y * b.h, w * b.w, h * b.h);
			let radius = (mark.radius as f32 / 1000. * b.w.min(b.h)).min(0.5 * rect.w.min(rect.h));
			draw(rect, radius, mark.ink)
		}
	}
}
impl Samples {
	pub fn get(&self, id: u32) -> Option<&ViewSample> {
		self.0.get(&id)
	}
	/// Register only synthetic design geometry. There are no event handlers.
	pub fn register(&mut self, id: u32, height: u16, marks: &[SampleMark]) -> Result<(), String> {
		if id == 0
			|| !(8..=2048).contains(&height)
			|| marks.is_empty()
			|| marks.len() > 256
			|| self.0.len() >= 128
			|| self.0.contains_key(&id)
			|| marks.iter().any(|m| {
				let [x, y, w, h] = m.rect;
				w == 0 || h == 0 || x.saturating_add(w) > 1000 || y.saturating_add(h) > 1000 || m.radius > 1000
			}) {
			return Err("invalid preview registration".into());
		}
		self.0.insert(
			id,
			ViewSample {
				height,
				marks: marks.to_vec(),
			},
		);
		Ok(())
	}
	pub fn encode(&self) -> String {
		use std::fmt::Write;
		let mut s = String::new();
		for (k, v) in &self.0 {
			if let Some(picture) = self.picture(*k) {
				picture.encode(*k, v.height, &mut s);
				continue;
			}
			write!(s, "{k} {}", v.height).unwrap();
			for m in &v.marks {
				let [x, y, w, h] = m.rect;
				write!(s, " {x} {y} {w} {h} {} {}", m.radius, m.ink as u8).unwrap();
			}
			s.push('\n')
		}
		s
	}
	pub fn parse(s: &str) -> Option<Self> {
		let mut result = Self::default();
		for row in s.lines() {
			if let Some(line) = row.strip_prefix("v ") {
				result.read_picture(line)?;
				continue;
			}
			let mut values = row.split_whitespace();
			let id = values.next()?.parse().ok()?;
			let height = values.next()?.parse().ok()?;
			let mut marks = vec![];
			while let Some(x) = values.next() {
				if marks.len() == 256 {
					return None;
				}
				let mut num = || values.next()?.parse::<u16>().ok();
				marks.push(SampleMark {
					rect: [x.parse().ok()?, num()?, num()?, num()?],
					radius: num()?,
					ink: match num()? {
						0 => SampleInk::Accent,
						1 => SampleInk::Primary,
						2 => SampleInk::Muted,
						_ => return None,
					},
				})
			}
			result.register(id, height, &marks).ok()?;
		}
		Some(result)
	}
}
#[test]
fn moving_branches_and_samples() {
	let d = Document::parse("UNFLOW|1\nstack|1|0|4\nrow|2|1|0\nview|3|2\nview|4|2\nstack|5|1|0\nview|6|5").unwrap();
	assert_eq!(d, Document::parse(&d.encode()).unwrap());
	let n = d.moved(4, 6, false).unwrap();
	assert_eq!(n.parent(4), Some(5));
	assert_eq!(n.children[&5], [4, 6]);
	assert!(n.moved(3, 5, true).is_err());
	assert_eq!(d.moved(2, 5, true).unwrap().parent(4), Some(2));
	assert!(d.moved(1, 2, true).is_err());
	assert!(d.moved(2, 3, false).is_err());
	let mut s = Samples::default();
	s.register(
		4,
		80,
		&[SampleMark {
			rect: [0, 0, 1000, 500],
			radius: 50,
			ink: SampleInk::Primary,
		}],
	)
	.unwrap();
	assert_eq!(Samples::parse(&s.encode()), Some(s));
	assert!(Samples::parse("4 80 0 0 65535 1 5 0").is_none());
	assert!(Samples::parse("4 80 text").is_none());
}
