use super::*;

/// Product geometry can paint directly or be recorded using synthetic inputs.
/// No product state or callback is retained by Samples.
pub type Painter<'a> = dyn FnMut(Bounds, f32, SampleInk) + 'a;
impl Samples {
	pub fn record(&mut self, id: u32, width: f32, height: u16, paint: impl FnOnce(Bounds, &mut Painter<'_>)) -> Result<(), String> {
		let h = height as f32;
		if !width.is_finite() || width <= 0. || !(8..=2048).contains(&height) {
			return Err("invalid sample dimensions".into());
		}
		let mut marks = Vec::new();
		let mut invalid = false;
		paint(area(0., 0., width, h), &mut |b, r, ink| {
			if marks.len() >= 256
				|| ![b.x, b.y, b.w, b.h, r].iter().all(|v| v.is_finite())
				|| b.x < 0.
				|| b.y < 0.
				|| b.right() > width
				|| b.bottom() > h
				|| b.w <= 0.
				|| b.h <= 0.
				|| r < 0.
			{
				invalid = true;
				return;
			}
			let q = |x: f32, d: f32| (x / d * 1000.).round() as u16;
			let x = q(b.x, width);
			let y = q(b.y, h);
			marks.push(SampleMark {
				rect: [x, y, q(b.right(), width) - x, q(b.bottom(), h) - y],
				radius: q(r.min(b.w.min(b.h) * 0.5), width.min(h)),
				ink,
			});
		});
		if invalid {
			return Err("invalid sample geometry or mark limit exceeded".into());
		}
		self.register(id, height, &marks)
	}
}

#[derive(Debug, PartialEq)]
pub struct Placement {
	pub kind: Kind,
	pub parent: Option<u32>,
	pub index: usize,
}
#[derive(Debug, PartialEq)]
pub struct Difference {
	pub id: u32,
	pub before: Option<Placement>,
	pub after: Option<Placement>,
}
impl Document {
	fn placement(&self, id: u32) -> Option<Placement> {
		let kind = self.kind(id)?;
		let parent = self.parent(id);
		let index = parent.and_then(|p| self.children[&p].iter().position(|&k| k == id)).unwrap_or(0);
		Some(Placement { kind, parent, index })
	}
	pub fn differences(&self, next: &Self) -> Vec<Difference> {
		self.records
			.keys()
			.chain(next.records.keys())
			.copied()
			.collect::<BTreeSet<_>>()
			.into_iter()
			.filter_map(|id| {
				let before = self.placement(id);
				let after = next.placement(id);
				(before != after).then_some(Difference { id, before, after })
			})
			.collect()
	}
	pub fn dropped(&self, from: u32, to: u32) -> Result<Self, String> {
		let inside = self.parent(from) != self.parent(to) && matches!(self.kind(to), Some(Kind::Row(_) | Kind::Stack(_)));
		self.moved(from, to, inside)
	}
}
/// Across pages. Only approved designs enter the journal. Apply with the host
/// first; rejection leaves the cursor and redo branch untouched.
#[derive(Default)]
pub struct Journal {
	entries: Vec<(u32, Document, Document)>,
	cursor: usize,
}
impl Journal {
	pub fn record(&mut self, page: u32, old: &Document, new: &Document) {
		if old == new {
			return;
		}
		self.entries.truncate(self.cursor);
		if self.entries.len() == 32 {
			self.entries.remove(0);
		}
		self.entries.push((page, old.clone(), new.clone()));
		self.cursor = self.entries.len();
	}
	pub fn candidate(&self, redo: bool) -> Option<(u32, &Document, &Document)> {
		let (page, a, b) = self.entries.get(if redo { self.cursor } else { self.cursor.checked_sub(1)? })?;
		Some(if redo { (*page, a, b) } else { (*page, b, a) })
	}
	pub fn step(&mut self, redo: bool, mut accept: impl FnMut(u32, &Document, &Document) -> bool) -> bool {
		let Some((p, old, new)) = self.candidate(redo) else { return false };
		if !accept(p, old, new) {
			return false;
		}
		if redo {
			self.cursor += 1
		} else {
			self.cursor -= 1
		}
		true
	}
}

/// A drag is valid only for this page, measurement revision and viewport.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
	pub page: u32,
	pub revision: u64,
	pub viewport: Bounds,
	pub scroll: f32,
}
#[derive(Default)]
pub struct DirectEdit {
	press: Option<(Frame, u32)>,
}
impl DirectEdit {
	pub fn cancel(&mut self) {
		self.press = None
	}
	pub fn press<T>(&mut self, scene: &Scene<T>, frame: Frame, x: f32, y: f32) -> Option<u32> {
		self.press = scene.pick(frame, x, y).map(|id| (frame, id));
		self.press.map(|(_, id)| id)
	}
	/// The host explicitly accepts or discards this proposal, then remeasures.
	pub fn release<T>(&mut self, scene: &Scene<T>, frame: Frame, x: f32, y: f32) -> Result<Option<Document>, String> {
		let Some((start, id)) = self.press.take() else { return Ok(None) };
		if start != frame {
			return Ok(None);
		}
		let Some(to) = scene.pick(frame, x, y) else { return Ok(None) };
		if id == to {
			return Ok(None);
		}
		scene.doc.dropped(id, to).map(Some)
	}
}
impl<T> Scene<T> {
	pub fn pick(&self, f: Frame, x: f32, y: f32) -> Option<u32> {
		if !f.viewport.contains(x, y) {
			return None;
		}
		let mut hit = None;
		self.visit(f.viewport, f.scroll, |id, _, b, _| {
			if b.contains(x, y) {
				hit = Some(id)
			}
		});
		hit
	}
}
/// Compare like edges and centres in logical units. Return unclipped dimensions
/// and emit guide segments for the visible peers, to be clipped by the painter.
pub fn guides(boxes: &[(u32, Bounds)], id: u32, tolerance: f32, mut emit: impl FnMut(Bounds)) -> Option<Bounds> {
	let b = boxes.iter().find(|v| v.0 == id)?.1;
	for &(k, t) in boxes {
		if k == id {
			continue;
		}
		for a in [0., 0.5, 1.] {
			let x = b.x + a * b.w;
			let y = b.y + a * b.h;
			if (x - (t.x + a * t.w)).abs() <= tolerance {
				let top = b.y.min(t.y);
				emit(area(x, top, 1., b.bottom().max(t.bottom()) - top))
			}
			if (y - (t.y + a * t.h)).abs() <= tolerance {
				let left = b.x.min(t.x);
				emit(area(left, y, b.right().max(t.right()) - left, 1.))
			}
		}
	}
	Some(b)
}

#[cfg(test)]
mod tests {
	use super::*;
	fn data() -> Document {
		Document::parse("UNFLOW|1\nstack|1|0|2\nrow|2|1|0\nview|3|2\nview|4|2\nrow|5|1|0\nview|6|5").unwrap()
	}
	#[test]
	fn capture_reuses_geometry_and_rejects_partial_draws() {
		let mut samples = Samples::default();
		let paint = |b: Bounds, p: &mut Painter<'_>| p(b.local(0., 0., b.w * 0.5, b.h), 4., SampleInk::Accent);
		samples.record(1, 200., 100, paint).unwrap();
		let mut count = 0;
		samples.get(1).unwrap().visit(area(5., 10., 400., 200.), |b, r, _| {
			assert_eq!(b, area(5., 10., 200., 200.));
			assert_eq!(r, 8.);
			count += 1;
		});
		assert_eq!(count, 1);
		for v in [f32::NAN, -1., 500.] {
			assert!(
				samples
					.record(2, 100., 100, |b, p| {
						paint(b, p);
						p(area(v, 0., 1., 1.), 0., SampleInk::Primary)
					})
					.is_err()
			);
			assert!(samples.get(2).is_none());
		}
		assert!(
			samples
				.record(2, 100., 100, |b, p| for _ in 0..257 {
					paint(b, p)
				})
				.is_err()
		);
	}
	#[test]
	fn cross_page_undo_is_conditional() {
		let a = data();
		let b = a.dropped(4, 6).unwrap();
		let c = a.dropped(3, 4).unwrap();
		let mut h = Journal::default();
		h.record(1, &a, &b);
		h.record(2, &a, &c);
		assert!(!h.step(false, |_, _, _| false));
		assert!(h.step(false, |id, old, new| id == 2 && old == &c && new == &a));
		assert!(h.step(false, |id, old, new| id == 1 && old == &b && new == &a));
		assert!(h.step(true, |id, _, _| id == 1));
		h.record(3, &a, &b);
		assert!(h.candidate(true).is_none());
		let changes = a.differences(&b);
		assert_eq!(changes[0].id, 4);
		assert_eq!(changes[0].after.as_ref().unwrap().parent, Some(5));
		for i in 0..40 {
			h.record(i, &a, &b);
		}
		assert_eq!(h.entries.len(), 32);
	}
	#[test]
	fn drag_is_bound_to_presented_geometry() {
		let scene = Scene::new(data(), 200., |_, _, _| Ok(((), 30.))).unwrap();
		let mut edit = DirectEdit::default();
		let f = Frame {
			page: 1,
			revision: 4,
			viewport: area(10., 20., 200., 60.),
			scroll: 5.,
		};
		for bad in [Frame { revision: 5, ..f }, Frame { page: 2, ..f }, Frame { scroll: 0., ..f }] {
			assert_eq!(edit.press(&scene, f, 160., 22.), Some(4));
			assert!(edit.release(&scene, bad, 12., 55.).unwrap().is_none());
		}
		edit.press(&scene, f, 160., 22.);
		edit.cancel();
		assert!(edit.release(&scene, f, 12., 55.).unwrap().is_none());
		edit.press(&scene, f, 160., 22.);
		assert_eq!(edit.release(&scene, f, 12., 55.).unwrap().unwrap().parent(4), Some(5));
		assert_eq!(scene.pick(f, 160., 19.), None);
		let mut boxes = vec![];
		scene.visit(f.viewport, f.scroll, |id, _, b, leaf| {
			if leaf.is_some() {
				boxes.push((id, b))
			}
		});
		let mut lines = Vec::new();
		assert_eq!(guides(&boxes, 4, 0.5, |g| lines.push(g)).unwrap().h, 30.);
		assert!(lines.contains(&area(10., 15., 200., 1.)));
	}
}
