use super::Form;
use crate::Error;
use unuit::Bounds;

/// Horizontal split in logical units. Below the combined minima, stack
/// both sections in declaration order without changing the saved position.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Width {
	Ratio(f32),
	Pixels(f32),
}
#[derive(Clone, Copy, Debug)]
pub struct Split<K> {
	pub(super) before: K,
	min: [f32; 2],
	initial: Width,
	preferred: Width,
}
impl<K: Copy> Split<K> {
	pub fn new(before: K, min: [f32; 2], initial: Width) -> Result<Self, Error> {
		let valid = match initial {
			Width::Ratio(r) => (0.0..=1.0).contains(&r),
			Width::Pixels(w) => w.is_finite() && w >= 0.,
		};
		if !valid || min.iter().any(|w| !w.is_finite() || *w < 56.) {
			return Err(Error::InvalidMetric);
		}
		Ok(Self {
			before,
			min,
			initial,
			preferred: initial,
		})
	}
	pub fn preferred(&self) -> Width {
		self.preferred
	}
	pub fn reset(&mut self) {
		self.preferred = self.initial
	}
	/// Left pane, separator hit area and right pane. None means stacked.
	pub fn layout(&self, b: Bounds) -> Option<[Bounds; 3]> {
		let w = b.w - 16.;
		if !w.is_finite() || w < self.min[0] + self.min[1] {
			return None;
		}
		let x = match self.preferred {
			Width::Ratio(r) => r * w,
			Width::Pixels(x) => x,
		}
		.clamp(self.min[0], (w - self.min[1]).max(self.min[0]));
		Some([b.local(0., 0., x, b.h), b.local(x, 0., 16., b.h), b.local(x + 16., 0., w - x, b.h)])
	}
	/// Set the separator center. Preserve ratio or absolute width across resizes.
	pub fn move_to(&mut self, b: Bounds, x: f32) -> bool {
		let Some([_, old, _]) = self.layout(b) else { return false };
		if !x.is_finite() {
			return false;
		}
		let w = b.w - 16.;
		let left = (x - b.x - 8.).clamp(self.min[0], (w - self.min[1]).max(self.min[0]));
		if old.x == b.x + left {
			return false;
		}
		self.preferred = match self.initial {
			Width::Ratio(_) => Width::Ratio(left / w),
			Width::Pixels(_) => Width::Pixels(left),
		};
		true
	}
}
impl<K: Copy + Eq> Form<K> {
	/// The named control begins the second pane. Replaces columns.
	pub fn split(&mut self, split: Split<K>) -> Result<(), K> {
		let i = self.index(split.before).ok_or(split.before)?;
		if i == 0
			|| (self.controls[i].spec.is_none() && self.controls[i].visual.is_none())
			|| self.controls[i].joins(Some(&self.controls[i - 1]), false)
		{
			return Err(split.before);
		}
		self.columns = None;
		self.split = Some(split);
		Ok(())
	}
	pub fn divider(&mut self) -> Option<&mut Split<K>> {
		self.split.as_mut()
	}
	pub fn pane_bounds(&self, mut b: Bounds) -> Option<[Bounds; 3]> {
		if self.panel.is_some() {
			b.w -= 12.;
		}
		#[cfg(feature = "routing")]
		if self.has_band() {
			b.h = (b.h - self.reserved_height()).max(0.);
		}
		self.split?.layout(b)
	}
}
