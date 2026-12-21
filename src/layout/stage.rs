//! Responsive work areas. Resolve the frame first, then overlay instruments
//! without moving the underlying camera. All coordinates are logical.
use super::{Bounds, LayoutError, area};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
	Left,
	Right,
	Top,
	Bottom,
}
impl Edge {
	fn horizontal(self) -> bool {
		matches!(self, Self::Left | Self::Right)
	}
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dock {
	pub(super) edge: Edge,
	pub(super) min: f32,
	pub(super) preferred: f32,
	pub(super) fold: Option<(u16, f32)>,
}
impl Dock {
	pub(super) fn valid(self) -> bool {
		0. <= self.min
			&& self.min <= self.preferred
			&& self.preferred.is_finite()
			&& self.fold.is_none_or(|(_, r)| 0. <= r && r <= self.min)
	}
	/// The preferred extent shrinks to min before any panels fold.
	pub const fn new(edge: Edge, min: f32, preferred: f32) -> Self {
		Self {
			edge,
			min,
			preferred,
			fold: None,
		}
	}
	pub const fn fixed(edge: Edge, size: f32) -> Self {
		Self::new(edge, size, size)
	}
	/// Lower priorities fold first. Zero rail removes the panel entirely.
	pub const fn collapse(mut self, priority: u16, rail: f32) -> Self {
		self.fold = Some((priority, rail));
		self
	}
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slot {
	pub bounds: Bounds,
	pub folded: bool,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stage<const N: usize> {
	pub center: Bounds,
	pub panels: [Slot; N],
}

fn valid(b: Bounds) -> bool {
	b.w > 0. && b.h > 0. && [b.x, b.y, b.right(), b.bottom()].into_iter().all(f32::is_finite)
}

impl Bounds {
	/// Reserve central space, shrink flexible panels proportionally and fold
	/// optional ones if necessary. Panels consume edges in declaration order.
	/// Empty rails do not consume space. TooSmall reports the required extent
	/// on the first infeasible axis (width before height).
	///
	/// ```
	/// use unuit::{area,layout::{Dock,Edge}};
	/// let stage=area(0.,0.,850.,600.).stage([480.,300.],[
	///     Dock::fixed(Edge::Top,48.),
	///     Dock::new(Edge::Left,160.,240.).collapse(2,36.),
	///     Dock::new(Edge::Right,260.,340.).collapse(1,0.),
	/// ]).unwrap();
	/// assert!(stage.panels[2].folded);
	/// assert_eq!(stage.center,area(240.,48.,610.,552.));
	/// ```
	pub fn stage<const N: usize>(self, minimum: [f32; 2], docks: [Dock; N]) -> Result<Stage<N>, LayoutError> {
		if !valid(self) || minimum.iter().any(|v| !v.is_finite() || *v <= 0.) {
			return Err(LayoutError::InvalidBounds);
		}
		for (i, d) in docks.iter().enumerate() {
			if !d.valid() {
				return Err(LayoutError::InvalidTrack(i));
			}
		}
		let mut folded = [false; N];
		let mut sizes = [0.; N];
		for (x, span, reserve) in [(true, self.w, minimum[0]), (false, self.h, minimum[1])] {
			let axis = || docks.iter().enumerate().filter(|(_, d)| d.edge.horizontal() == x);
			let free = f64::from(span) - f64::from(reserve);
			let mut need = axis().map(|(_, d)| f64::from(d.min)).sum::<f64>();
			while need > free {
				let Some((_, i, rail)) = axis()
					.filter_map(|(i, d)| {
						let (priority, r) = d.fold?;
						(!folded[i] && r < d.min).then_some((priority, i, r))
					})
					.min_by_key(|&(priority, i, _)| (priority, i))
				else {
					return Err(LayoutError::TooSmall {
						required: need + f64::from(reserve),
					});
				};
				folded[i] = true;
				sizes[i] = f64::from(rail);
				need -= f64::from(docks[i].min) - sizes[i];
			}
			let room = axis()
				.filter(|(i, _)| !folded[*i])
				.map(|(_, d)| f64::from(d.preferred) - f64::from(d.min))
				.sum::<f64>();
			let ratio = if room > 0. { ((free - need) / room).clamp(0., 1.) } else { 0. };
			for (i, d) in axis() {
				if !folded[i] {
					sizes[i] = f64::from(d.min) + (f64::from(d.preferred) - f64::from(d.min)) * ratio
				}
			}
		}
		let (mut l, mut t, mut r, mut b) = (self.x as f64, self.y as f64, self.right() as f64, self.bottom() as f64);
		let rect = |l: f64, t: f64, r: f64, b: f64| area(l as f32, t as f32, r as f32 - l as f32, b as f32 - t as f32);
		// Independent f32 rounding of the two edges can steal a fraction
		// of the promised minimum. Constrain the shared boundary before
		// emitting either neighbour, including subsequent orthogonal docks.
		let lower = |edge: f64, end: f64, min: f32| {
			if (end as f32) - (edge as f32) >= min {
				return edge;
			}
			let limit = (end as f32) as f64 - min as f64;
			let n = limit as f32;
			if n as f64 > limit { n.next_down() as f64 } else { n as f64 }
		};
		let upper = |edge: f64, start: f64, min: f32| -lower(-edge, -start, min);
		let panels = core::array::from_fn(|i| {
			let n = sizes[i];
			let bounds = match docks[i].edge {
				Edge::Left => {
					let start = l;
					l = lower(l + n, r, minimum[0]);
					rect(start, t, l, b)
				}
				Edge::Right => {
					let end = r;
					r = upper(r - n, l, minimum[0]);
					rect(r, t, end, b)
				}
				Edge::Top => {
					let start = t;
					t = lower(t + n, b, minimum[1]);
					rect(l, start, r, t)
				}
				Edge::Bottom => {
					let end = b;
					b = upper(b - n, t, minimum[1]);
					rect(l, b, r, end)
				}
			};
			Slot { bounds, folded: folded[i] }
		});
		Ok(Stage {
			center: rect(l, t, r, b),
			panels,
		})
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Corner {
	TopLeft,
	TopRight,
	BottomLeft,
	BottomRight,
}
/// Try anchors in preference order. Pinned entries go first, then popups, in declaration order.
#[derive(Clone, Copy, Debug)]
pub struct Hud<'a> {
	pub size: [f32; 2],
	pub anchors: &'a [Corner],
	pub pinned: bool,
	pub blocks_input: bool,
}
impl<'a> Hud<'a> {
	pub const fn new(size: [f32; 2], anchors: &'a [Corner]) -> Self {
		Self {
			size,
			anchors,
			pinned: true,
			blocks_input: true,
		}
	}
	/// A popup blocks hits but does not cause existing markers to move.
	pub const fn transient(mut self) -> Self {
		self.pinned = false;
		self
	}
	pub const fn pass_through(mut self) -> Self {
		self.blocks_input = false;
		self
	}
}
#[derive(Clone, Copy, Debug)]
pub struct Overlays<const N: usize> {
	slots: [Option<Bounds>; N],
	pinned: [bool; N],
	blocks: [bool; N],
}
fn overlaps(a: Bounds, b: Bounds) -> bool {
	a.x < b.right() && a.right() > b.x && a.y < b.bottom() && a.bottom() > b.y
}
impl<const N: usize> Overlays<N> {
	/// None means no requested anchor fits. The host can offer a compact alternative.
	pub fn slots(&self) -> &[Option<Bounds>; N] {
		&self.slots
	}
	pub fn hit(&self, x: f32, y: f32) -> Option<usize> {
		self.slots
			.iter()
			.enumerate()
			.rev()
			.find(|(i, b)| self.blocks[*i] && b.is_some_and(|r| r.contains(x, y)))
			.map(|(i, _)| i)
	}
	pub fn occlusions(&self) -> impl Iterator<Item = Bounds> + '_ {
		self.slots.iter().zip(self.pinned).filter_map(|(b, p)| if p { *b } else { None })
	}
	pub fn obscures(&self, item: Bounds) -> bool {
		self.occlusions().any(|b| overlaps(item, b))
	}
}
impl Bounds {
	/// Place overlays inside this rectangle. Use inset for an outer margin.
	/// Protected targets (e.g. a sight or an error) are never covered.
	pub fn hud<const N: usize>(self, protected: &[Bounds], items: [Hud<'_>; N]) -> Result<Overlays<N>, LayoutError> {
		if !valid(self) || protected.iter().any(|b| !valid(*b)) {
			return Err(LayoutError::InvalidBounds);
		}
		let mut slots: [Option<Bounds>; N] = [None; N];
		for pinned in [true, false] {
			for (i, h) in items.iter().enumerate() {
				if h.pinned != pinned {
					continue;
				}
				let [w, d] = h.size;
				if !w.is_finite() || !d.is_finite() || w <= 0. || d <= 0. {
					return Err(LayoutError::InvalidTrack(i));
				}
				if w > self.w || d > self.h {
					continue;
				}
				for anchor in h.anchors {
					let x = match anchor {
						Corner::TopLeft | Corner::BottomLeft => self.x,
						_ => self.right() - w,
					};
					let y = match anchor {
						Corner::TopLeft | Corner::TopRight => self.y,
						_ => self.bottom() - d,
					};
					let b = area(x, y, w, d);
					if !protected.iter().chain(slots.iter().flatten()).any(|&a| overlaps(a, b)) {
						slots[i] = Some(b);
						break;
					}
				}
			}
		}
		Ok(Overlays {
			slots,
			pinned: items.map(|i| i.pinned),
			blocks: items.map(|i| i.blocks_input),
		})
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
	Horizontal,
	Vertical,
}
/// One source of truth for a strip and its detail. Model coordinates are
/// doubles, independent of the current monitor, DPI and viewport dimensions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Overview {
	axis: Axis,
	domain: [f64; 2],
	detail: [f64; 2],
}
impl Overview {
	pub fn new(axis: Axis, domain: [f64; 2], detail: [f64; 2]) -> Option<Self> {
		let [a, b] = domain;
		let [lo, hi] = detail;
		((b - a).is_finite() && a <= lo && lo < hi && hi <= b).then_some(Self { axis, domain, detail })
	}
	pub fn detail(self) -> [f64; 2] {
		self.detail
	}
	pub fn domain(self) -> [f64; 2] {
		self.domain
	}
	fn endpoints(self, b: Bounds) -> (f32, f32) {
		match self.axis {
			Axis::Horizontal => (b.x, b.w),
			Axis::Vertical => (b.y, b.h),
		}
	}
	/// The highlighted portion of the overview strip.
	pub fn indicator(self, strip: Bounds) -> Option<Bounds> {
		if !valid(strip) {
			return None;
		}
		let [a, b] = self.domain;
		let (base, n) = self.endpoints(strip);
		let [l, r] = self.detail.map(|v| base + (((v - a) / (b - a)) * n as f64) as f32);
		Some(match self.axis {
			Axis::Horizontal => area(l, strip.y, r - l, strip.h),
			Axis::Vertical => area(strip.x, l, strip.w, r - l),
		})
	}
	/// Reject a press outside the strip. After capture, clamp drags to its ends.
	pub fn value_at(self, strip: Bounds, x: f32, y: f32, captured: bool) -> Option<f64> {
		if !valid(strip) || !x.is_finite() || !y.is_finite() || (!captured && !strip.contains(x, y)) {
			return None;
		}
		let (base, n) = self.endpoints(strip);
		let v = match self.axis {
			Axis::Horizontal => x,
			Axis::Vertical => y,
		};
		let [a, b] = self.domain;
		Some(a + (b - a) * ((v as f64 - base as f64) / n as f64).clamp(0., 1.))
	}
	/// Keep an arbitrary location in the detail under the anchor (0.5 centers it).
	/// Use the same operation for navigation, panning and zooming.
	pub fn place(self, value: f64, fraction: f64, length: f64) -> Option<Self> {
		if !value.is_finite() || !(0.0..=1.0).contains(&fraction) || !length.is_finite() || length <= 0. {
			return None;
		}
		let [a, b] = self.domain;
		if length >= b - a {
			return Self::new(self.axis, self.domain, self.domain);
		}
		let start = (value - fraction * length).max(a);
		let detail = if start >= b - length {
			[(b - length).max(a), b]
		} else {
			[start, (start + length).min(b)]
		};
		Self::new(self.axis, self.domain, detail)
	}
	pub fn center_on(self, value: f64) -> Option<Self> {
		self.place(value, 0.5, self.detail[1] - self.detail[0])
	}
	/// Detail coordinate to physical or logical axis position in the given plot.
	pub fn project(self, plot: Bounds, value: f64) -> Option<f32> {
		let [a, b] = self.detail;
		if !valid(plot) || !(a..=b).contains(&value) {
			return None;
		}
		let (base, n) = self.endpoints(plot);
		Some(base + ((value - a) / (b - a) * n as f64) as f32)
	}
	pub fn detail_at(self, plot: Bounds, x: f32, y: f32) -> Option<f64> {
		Self {
			domain: self.detail,
			..self
		}
		.value_at(plot, x, y, false)
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn mixed_edges_respect_fold_order_and_required_space() {
		let docks = [
			Dock::fixed(Edge::Top, 50.),
			Dock::fixed(Edge::Bottom, 28.),
			Dock::new(Edge::Left, 220., 286.).collapse(3, 36.),
			Dock::new(Edge::Right, 250., 346.).collapse(2, 36.),
			Dock::new(Edge::Right, 180., 300.).collapse(1, 0.),
		];
		for w in 0..=1600 {
			let result = area(0., 0., w as f32, 680.).stage([360., 280.], docks);
			if w == 0 {
				assert_eq!(result.unwrap_err(), LayoutError::InvalidBounds);
				continue;
			}
			if w < 432 {
				assert_eq!(result.unwrap_err(), LayoutError::TooSmall { required: 432. });
				continue;
			}
			let Stage {
				center,
				panels: [head, foot, l, r, refs],
			} = result.unwrap();
			assert_eq!([refs.folded, r.folded, l.folded], [w < 1010, w < 830, w < 616]);
			assert!(center.w >= 360. - 0.001);
			assert_eq!(center.y, head.bounds.bottom());
			assert_eq!(center.bottom(), foot.bounds.y);
			for scale in [1., 1.25, 1.5, 1.75, 2.] {
				let mut x = 0;
				for slot in [l.bounds, center, refs.bounds, r.bounds] {
					assert_eq!((slot.x * scale + 0.5) as i32, x);
					x = (slot.right() * scale + 0.5) as i32;
				}
				assert_eq!(x, (w as f32 * scale + 0.5) as i32);
			}
		}
	}
	#[test]
	fn hud_blocks_input_without_reflowing_pinned_markers() {
		use Corner::*;
		let b = area(0., 10., 200., 100.);
		let protected = area(0., 10., 45., 45.);
		let anchors = [TopLeft, TopRight, BottomLeft, BottomRight];
		let h = Hud::new([50., 40.], &anchors);
		let set = b.hud(&[protected], [h.transient(), h, h.pass_through(), h]).unwrap();
		assert_eq!(set.slots()[1], Some(area(150., 10., 50., 40.)));
		assert_eq!(set.slots()[0], None);
		assert_eq!(set.hit(150., 10.), Some(1));
		assert_eq!(set.hit(20., 90.), None);
		assert!(set.obscures(area(20., 90., 4., 4.)));
		let set = b.hud(&[protected], [h.transient(), h]).unwrap();
		assert_eq!(set.hit(20., 90.), Some(0));
		assert!(!set.obscures(area(20., 90., 4., 4.)));
		assert!(!set.obscures(protected));
	}
	#[test]
	fn vertical_depth_and_horizontal_history_use_the_same_model() {
		let b = area(100., 40., 240., 600.);
		let m = Overview::new(Axis::Vertical, [1000., 4000.], [1500., 1800.]).unwrap();
		assert_eq!(m.indicator(b), Some(area(100., 140., 240., 60.)));
		assert_eq!(m.value_at(b, 80., 140., false), None);
		assert_eq!(m.value_at(b, 10., 800., true), Some(4000.));
		assert_eq!(m.center_on(4000.).unwrap().detail(), [3700., 4000.]);
		assert_eq!(m.detail_at(b, 102., 340.), Some(1650.));
		assert_eq!(m.project(b, 1650.), Some(340.));
		let n = Overview::new(Axis::Horizontal, [-120., 120.], [-5., 5.]).unwrap();
		assert_eq!(n.place(10., 0.25, 20.).unwrap().detail(), [5., 25.]);
		assert_eq!(n.value_at(b, 220., 70., false), Some(0.));
		assert_eq!(n.center_on(-250.).unwrap().detail(), [-120., -110.]);
		assert!(n.center_on(f64::NAN).is_none());
		assert!(n.place(0., 0., 0.).is_none());
	}
	#[test]
	fn invalid_geometry_is_diagnosed() {
		let b = area(1., 1., 40., 50.);
		assert_eq!(
			b.stage([1., 1.], [Dock::new(Edge::Right, 20., 10.)]).unwrap_err(),
			LayoutError::InvalidTrack(0)
		);
		assert!(b.stage([1., 1.], [Dock::fixed(Edge::Top, f32::NAN)]).is_err());
		assert!(b.hud(&[], [Hud::new([-1., 20.], &[])]).is_err());
		assert_eq!(
			b.stage([20., 30.], [Dock::fixed(Edge::Bottom, 21.)]).unwrap_err(),
			LayoutError::TooSmall { required: 51. }
		);
	}
}
