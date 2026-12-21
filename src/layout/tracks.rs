use crate::{Bounds, area};

/// A span in logical units. The host measures content before choosing a preference.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Track {
	pub min: f32,
	pub preferred: f32,
	pub max: f32,
	pub grow: u16,
}

impl Track {
	pub const fn fixed(size: f32) -> Self {
		Self {
			min: size,
			preferred: size,
			max: size,
			grow: 0,
		}
	}
	pub const fn fill(weight: u16) -> Self {
		Self {
			min: 0.,
			preferred: 0.,
			max: f32::INFINITY,
			grow: weight,
		}
	}
}

/// No partial layout is returned. The caller can reflow or provide a scroll viewport.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LayoutError {
	InvalidBounds,
	InvalidGap,
	InvalidTrack(usize),
	TooSmall { required: f64 },
}

impl Bounds {
	/// Lay out left to right. Shrink in proportion to each track's preferred
	/// minus minimum size. Share surplus by grow weight up to each maximum.
	/// Any space left after saturation stays at the trailing edge.
	///
	/// ```
	/// use unuit::{area, layout::Track};
	/// let body = area(0., 0., 400., 120.);
	/// let [list, detail] = body.row(8., [Track::fixed(120.), Track::fill(1)]).unwrap();
	/// let [title, content] = detail.column(4., [Track::fixed(32.), Track::fill(1)]).unwrap();
	/// assert_eq!(content, area(128.,36.,272.,84.));
	/// ```
	pub fn row<const N: usize>(self, gap: f32, tracks: [Track; N]) -> Result<[Self; N], LayoutError> {
		self.tracks(gap, tracks, true)
	}

	/// Same constraints as [Self::row], from top to bottom.
	pub fn column<const N: usize>(self, gap: f32, tracks: [Track; N]) -> Result<[Self; N], LayoutError> {
		self.tracks(gap, tracks, false)
	}

	fn tracks<const N: usize>(self, gap: f32, tracks: [Track; N], horizontal: bool) -> Result<[Self; N], LayoutError> {
		if self.w < 0.
			|| self.h < 0.
			|| ![self.x, self.y, self.w, self.h, self.right(), self.bottom()]
				.iter()
				.all(|v| v.is_finite())
		{
			return Err(LayoutError::InvalidBounds);
		}
		if !gap.is_finite() || gap < 0. {
			return Err(LayoutError::InvalidGap);
		}
		let span = if horizontal { self.w } else { self.h } as f64;
		let gaps = gap as f64 * N.saturating_sub(1) as f64;
		let mut minimum = gaps;
		let mut preferred = gaps;
		for (i, t) in tracks.iter().enumerate() {
			if !(0. <= t.min && t.min <= t.preferred && t.preferred.is_finite() && t.preferred <= t.max) {
				return Err(LayoutError::InvalidTrack(i));
			}
			minimum += t.min as f64;
			preferred += t.preferred as f64;
		}
		if minimum > span {
			return Err(LayoutError::TooSmall { required: minimum });
		}
		let mut sizes = tracks.map(|t| t.preferred as f64);
		if preferred > span {
			let fraction = (span - minimum) / (preferred - minimum);
			for (size, t) in sizes.iter_mut().zip(&tracks) {
				*size = t.min as f64 + (*size - t.min as f64) * fraction;
			}
		} else {
			// Each redistribution pass freezes at least one capped track or finishes.
			let mut free = span - preferred;
			while free > 0. {
				let weight = tracks
					.iter()
					.zip(&sizes)
					.filter(|(t, s)| **s < t.max as f64)
					.map(|(t, _)| t.grow as f64)
					.sum::<f64>();
				if weight == 0. {
					break;
				}
				let share = free / weight;
				let mut capped = false;
				for (size, t) in sizes.iter_mut().zip(&tracks) {
					let room = t.max as f64 - *size;
					if room <= 0. || t.grow == 0 {
						continue;
					}
					let add = share * t.grow as f64;
					capped |= add > room;
					*size += add.min(room);
					free -= add.min(room);
				}
				if !capped {
					break;
				}
			}
		}
		let base = if horizontal { self.x } else { self.y } as f64;
		let mut cursor = base;
		Ok(sizes.map(|size| {
			let start = cursor as f32;
			cursor = (cursor + size).min(base + span);
			let extent = (cursor as f32 - start).max(0.);
			cursor = (cursor + gap as f64).min(base + span);
			if horizontal {
				area(start, self.y, extent, self.h)
			} else {
				area(self.x, start, self.w, extent)
			}
		}))
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	const A: Track = Track {
		min: 30.,
		preferred: 60.,
		max: 80.,
		grow: 2,
	};
	const B: Track = Track {
		min: 20.,
		preferred: 30.,
		max: 160.,
		grow: 1,
	};
	#[test]
	fn shrink_grow_cap() {
		for (width, expected) in [
			(54., [30., 20.]),
			(74., [45., 25.]),
			(94., [60., 30.]),
			(109., [70., 35.]),
			(154., [80., 70.]),
			(300., [80., 160.]),
		] {
			let b = area(5., 7., width, width);
			let r = b.row(4., [A, B]).unwrap();
			assert_eq!(r.map(|b| b.w), expected);
			assert_eq!(r[0].right() + 4., r[1].x);
			assert_eq!(b.column(4., [A, B]).unwrap().map(|b| b.h), expected);
		}
	}
	#[test]
	fn validation() {
		let b = area(0., 0., 53., 0.);
		assert_eq!(b.row(4., [A, B]), Err(LayoutError::TooSmall { required: 54. }));
		assert_eq!(b.row(f32::NAN, []), Err(LayoutError::InvalidGap));
		assert_eq!(b.row(0., [A, Track::fixed(-1.)]), Err(LayoutError::InvalidTrack(1)));
		assert_eq!(b.row(0., [Track { max: f32::NAN, ..A }]), Err(LayoutError::InvalidTrack(0)));
		assert_eq!(area(0., 0., f32::INFINITY, 0.).row(0., []), Err(LayoutError::InvalidBounds));
		assert_eq!(b.column(1., []), Ok([]));
		assert_eq!(b.column(1., [Track::fill(1)]).unwrap()[0], b);
	}
	#[test]
	fn fractional_edges() {
		for i in 1..2000 {
			let b = area(10.25, 5., i as f32 / 8., 10.);
			let [a, c, d] = b.row(0., [Track::fill(1), Track::fill(2), Track::fill(1)]).unwrap();
			assert_eq!((a.right(), c.right(), d.right()), (c.x, d.x, b.right()));
			assert!(!a.contains(c.x, c.y) && c.contains(c.x, c.y));
		}
	}
}
