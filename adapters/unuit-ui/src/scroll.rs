//! Vertical scroll state in logical units. Keep fixed controls outside the frame.
use crate::{
	Error, Mode,
	standard::{Prepared, Surface},
};
use unuit::{Bounds, layout::Viewport};

#[derive(Clone, Copy, Debug, Default)]
pub struct Scroll {
	offset: f32,
	limit: f32,
}
impl Scroll {
	pub fn offset(&self) -> f32 {
		self.offset
	}
	pub fn limit(&self) -> f32 {
		self.limit
	}
	pub fn seek(&mut self, position: f32) -> bool {
		if !position.is_finite() {
			return false;
		}
		let old = self.offset;
		self.offset = position.clamp(0., self.limit);
		self.offset != old
	}
	pub fn by(&mut self, delta: f32) -> bool {
		self.seek(self.offset + delta)
	}
	pub fn layout(&mut self, frame: Bounds, height: f32) -> Result<Viewport, Error> {
		let view = Viewport::new(frame, height, self.offset).ok_or(Error::InvalidMetric)?;
		self.offset = view.offset();
		self.limit = (height - frame.h).max(0.);
		Ok(view)
	}
	/// Use view.content() for layout and view.visible(bounds) for each hit box.
	pub fn paint<S: Surface, R>(
		&mut self,
		s: &mut S,
		frame: Bounds,
		height: f32,
		draw: impl FnOnce(&mut S, Viewport) -> R,
	) -> Result<R, Error> {
		let view = self.layout(frame, height)?;
		s.clipped(frame, |s| draw(s, view))
	}
	pub fn thumb(&self, track: Bounds) -> Option<Bounds> {
		if self.limit <= 0. || track.h <= 0. {
			return None;
		}
		let h = (track.h * track.h / (track.h + self.limit)).max(18.).min(track.h);
		Some(track.local(0., (track.h - h) * self.offset / self.limit, track.w, h))
	}
}

/// Measure using the same backend as paint. Width and height limits are
/// content dimensions (padding is the caller's responsibility).
pub fn fit_text(s: &mut impl Surface, text: &str, size: f32, min: [f32; 2], max: [f32; 2]) -> Result<[f32; 2], Error> {
	if !size.is_finite()
		|| size <= 0.
		|| (0..2).any(|i| !min[i].is_finite() || !max[i].is_finite() || min[i] < 0. || max[i] < min[i] || max[i] <= 0.)
	{
		return Err(Error::InvalidMetric);
	}
	let h = size * 1.28;
	let run = s.prepare(text, size, h, Mode::Natural)?;
	let natural = run.plan().lines().map(|l| l.width()).fold(0., f32::max);
	let w = natural.ceil().clamp(min[0], max[0]);
	let lines = if w < natural {
		s.prepare(text, size, h, Mode::Wrap(w))?.plan().lines().len()
	} else {
		1
	};
	Ok([w, (lines as f32 * h).ceil().clamp(min[1], max[1])])
}
