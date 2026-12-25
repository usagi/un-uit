use super::{Choice, ChoiceError, Control, Form, controls::Visual};
use crate::{
	Error, Mode,
	scroll::Scroll,
	standard::{Prepared, Surface},
};
use std::ops::Range;
use unuit::Bounds;

/// Fixed viewport and per-entry height limits, in logical units. Reserve
/// room for padding and at least one line. Taller entries are ellipsized.
#[derive(Debug, Clone, Copy)]
pub struct ListSize {
	pub(super) height: f32,
	pub(super) min: f32,
	max: f32,
}
impl ListSize {
	pub fn new(height: f32, min: f32, max: f32) -> Result<Self, Error> {
		if ![height, min, max].into_iter().all(f32::is_finite) || min < 28. || min > max || max > height - 2. {
			return Err(Error::InvalidMetric);
		}
		Ok(Self { height, min, max })
	}
}

// Prefix sums of corrections to the minimum estimate. Point updates and
// jumps to distant offsets never walk the preceding labels.
struct Heights {
	min: f32,
	values: Vec<f32>,
	tree: Vec<f64>,
}
impl Heights {
	fn new(n: usize, min: f32) -> Self {
		Self {
			min,
			values: vec![0.; n],
			tree: vec![0.; n + 1],
		}
	}
	fn set(&mut self, i: usize, h: f32) {
		let delta = f64::from(h - self.values[i].max(self.min));
		self.values[i] = h;
		let mut j = i + 1;
		while j < self.tree.len() {
			self.tree[j] += delta;
			j += j.isolate_lowest_one();
		}
	}
	fn y(&self, mut i: usize) -> f32 {
		let mut y = i as f64 * f64::from(self.min);
		while i > 0 {
			y += self.tree[i];
			i &= i - 1;
		}
		y as f32
	}
	fn at(&self, y: f32) -> usize {
		let mut lo = 0;
		let mut hi = self.values.len();
		while lo < hi {
			let mid = lo + (hi - lo) / 2;
			if self.y(mid + 1) <= y { lo = mid + 1 } else { hi = mid }
		}
		lo.min(self.values.len().saturating_sub(1))
	}
}

pub(super) struct Flow {
	pub size: ListSize,
	pub scroll: Scroll,
	pub frame: Option<Bounds>,
	heights: Heights,
	pub visible: Range<usize>,
	metrics: Option<(f32, f32)>,
	pub reveal: bool,
	pub anchor: Option<(usize, f32)>,
}
impl Flow {
	pub fn new(size: ListSize, n: usize) -> Self {
		Self {
			size,
			scroll: Scroll::default(),
			frame: None,
			heights: Heights::new(n, size.min),
			visible: 0..0,
			metrics: None,
			reveal: true,
			anchor: None,
		}
	}
	pub fn position(&self) -> (usize, f32) {
		if let Some(a) = self.anchor {
			return a;
		}
		let y = self.scroll.offset();
		let i = self.heights.at(y);
		(i, y - self.heights.y(i))
	}
	pub fn page(&self, i: usize, down: bool) -> usize {
		let distance = (self.size.height - self.size.min).max(self.size.min);
		self.heights.at(self.heights.y(i) + if down { distance } else { -distance })
	}
	pub fn top(&self, i: usize) -> f32 {
		self.heights.y(i)
	}
	pub fn prepare<K>(
		&mut self,
		items: &[Choice<K>],
		cursor: Option<usize>,
		frame: Bounds,
		size: f32,
		middle: bool,
		s: &mut impl Surface,
	) -> Result<(), Error> {
		let n = items.len();
		let width = frame.w - 42.;
		if width <= 0. {
			return Err(Error::TooNarrow);
		}
		let (first, inset) = self.position();
		if self.metrics != Some((width, size)) {
			self.heights = Heights::new(n, self.size.min);
			self.metrics = Some((width, size));
		}
		let target = cursor.filter(|_| self.reveal);
		let center = target.unwrap_or(first);
		let radius = (frame.h / self.size.min).ceil() as usize + 2;
		let start = center.saturating_sub(radius);
		let end = center.saturating_add(radius).min(n);
		for (i, item) in items.iter().enumerate().take(end).skip(start) {
			if self.heights.values[i] == 0. {
				let mut lines = 0;
				for (j, part) in item.label.split('\n').enumerate() {
					if middle && j == 1 {
						lines += 1;
						continue;
					}
					lines += s.prepare(part, size, size * 1.28, Mode::Wrap(width))?.plan().lines().len().max(1);
				}
				let h = (lines as f32 * size * 1.28 + 10.).ceil().clamp(self.size.min, self.size.max);
				self.heights.set(i, h);
			}
		}
		let mut y = self.top(first) + inset.min((self.top((first + 1).min(n)) - self.top(first) - 0.01).max(0.));
		if let Some(i) = target {
			y = y.min(self.top(i)).max(self.top(i + 1) - frame.h);
		}
		self.scroll.layout(frame, self.top(n))?;
		self.scroll.seek(y);
		self.frame = Some(frame);
		self.anchor = None;
		self.reveal = false;
		self.visible = if n == 0 {
			0..0
		} else {
			let from = self.heights.at(self.scroll.offset());
			let mut to = from;
			while to < n && self.top(to) < self.scroll.offset() + frame.h {
				to += 1;
			}
			from..to
		};
		Ok(())
	}
}
impl<K: Copy + Eq> Control<K> {
	/// Paragraphs separated by LF are laid out independently. With
	/// middle_ellipsis(), the second paragraph is a single path line.
	pub fn variable_list(
		id: K,
		items: impl IntoIterator<Item = Choice<K>>,
		selected: Option<K>,
		size: ListSize,
	) -> Result<Self, ChoiceError<K>> {
		let mut c = Self::list(id, items, selected, 1)?;
		if let Some(Visual::Choices(g)) = c.visual.as_deref_mut() {
			g.flow = Some(Box::new(Flow::new(size, g.options.len())))
		}
		Ok(c)
	}
}
impl<K: Copy + Eq> Form<K> {
	#[cfg(feature = "routing")]
	pub(crate) fn scroll_at(&self, x: f32, y: f32) -> Option<(Option<K>, Bounds, Option<Bounds>)> {
		if let Some(p) = &self.panel {
			let b = p.frame?;
			let bar = b.local(b.w, 0., 12., b.h);
			if bar.contains(x, y) {
				return Some((None, bar, p.scroll.thumb(bar)));
			}
			if !b.contains(x, y) {
				return None;
			}
		}
		self.controls.iter().rev().find_map(|a| {
			let Visual::Choices(g) = a.visual.as_deref()? else { return None };
			let flow = g.flow.as_ref()?;
			let b = flow.frame?;
			if !a.enabled || !b.contains(x, y) {
				return None;
			}
			let track = b.local(b.w - 12., 0., 12., b.h);
			Some((Some(a.id), track, flow.scroll.thumb(track)))
		})
	}
	#[cfg(feature = "routing")]
	pub(crate) fn panel_contains(&self, x: f32, y: f32) -> bool {
		self.panel.as_ref().and_then(|p| p.frame).is_some_and(|b| b.contains(x, y))
	}
	#[cfg(feature = "routing")]
	pub(crate) fn drag_thumb(&mut self, id: Option<K>, y: f32, grab: f32) -> bool {
		let Some(id) = id else {
			let Some(p) = &mut self.panel else { return false };
			let Some(frame) = p.frame else { return false };
			let Some(t) = p.scroll.thumb(frame) else { return false };
			return p.scroll.seek((y - frame.y - grab * t.h) / (frame.h - t.h) * p.scroll.limit());
		};
		let Some(f) = self.group_mut(id).and_then(|g| g.flow.as_mut()) else {
			return false;
		};
		let Some(frame) = f.frame else { return false };
		let Some(thumb) = f.scroll.thumb(frame) else { return false };
		f.scroll
			.seek((y - frame.y - grab * thumb.h) / (frame.h - thumb.h) * f.scroll.limit())
	}
	/// Update a single row without rebuilding the list or moving the reader.
	pub fn set_choice_label(&mut self, id: K, item: K, label: impl Into<std::borrow::Cow<'static, str>>) -> Result<(), ChoiceError<K>> {
		let g = self.group_mut(id).ok_or(ChoiceError::NotGroup(id))?;
		#[cfg(feature = "data")]
		if g.data.is_some() {
			return Err(ChoiceError::NotGroup(id));
		}
		let i = g.options.iter().position(|o| o.id == item).ok_or(ChoiceError::Missing(item))?;
		g.options[i].label = label.into();
		if let Some(f) = g.flow.as_mut() {
			let anchor = f.position();
			f.heights.set(i, f.size.min);
			f.heights.values[i] = 0.;
			f.anchor = Some(anchor);
		}
		Ok(())
	}
	/// Explicit user navigation, independent of background label refreshes.
	pub fn reveal_candidate(&mut self, id: K) {
		if let Some(g) = self.group_mut(id) {
			g.reveal()
		}
	}
	pub fn list_position(&self, id: K) -> Option<(K, f32)> {
		let g = self.group(id)?;
		let (i, dy) = g.flow.as_ref()?.position();
		Some((g.options.get(i)?.id, dy))
	}
	/// Call after changing the font metrics at the same logical size.
	pub fn invalidate_list_metrics(&mut self, id: K) {
		if let Some(flow) = self.group_mut(id).and_then(|g| g.flow.as_mut()) {
			flow.metrics = None;
		}
	}
	/// Shell wheel routing is independent of the keyboard owner.
	#[cfg(feature = "routing")]
	#[doc(hidden)]
	#[deprecated(since = "2.2.0", note = "internal unuit-shell bridge; removed in 3.0")]
	pub fn wheel_at(&mut self, x: f32, y: f32, dy: f32) -> bool {
		if let Some((Some(id), _, _)) = self.scroll_at(x, y) {
			return self.group_mut(id).and_then(|g| g.flow.as_mut()).is_some_and(|f| f.scroll.by(dy));
		}
		self.panel.as_mut().is_some_and(|p| p.scroll.by(dy))
	}
	pub fn scroll_pixels(&mut self, id: K, delta: f32) -> bool {
		if !self.is_active() || !self.enabled(id) {
			return false;
		}
		self.group_mut(id).and_then(|g| g.flow.as_mut()).is_some_and(|f| f.scroll.by(delta))
	}
	pub fn page_list(&mut self, id: K, down: bool) -> bool {
		if !self.is_active() || !self.enabled(id) {
			return false;
		}
		let Some(g) = self.group_mut(id) else { return false };
		let Some(i) = g.cursor else { return false };
		let j = if let Some(f) = &g.flow {
			f.page(i, down)
		} else if down {
			i.saturating_add(g.limit).min(g.options.len() - 1)
		} else {
			i.saturating_sub(g.limit)
		};
		let next = if down {
			(i + 1..=j.max(i + 1).min(g.options.len() - 1))
				.rev()
				.find(|&k| g.options[k].enabled)
				.or_else(|| (i + 1..g.options.len()).find(|&k| g.options[k].enabled))
		} else {
			(j.min(i.saturating_sub(1))..i)
				.find(|&k| g.options[k].enabled)
				.or_else(|| (0..i).rev().find(|&k| g.options[k].enabled))
		};
		if let Some(k) = next {
			g.cursor = Some(k)
		}
		g.reveal();
		true
	}
}
