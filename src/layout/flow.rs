use super::{LayoutError, Track};
use crate::{Bounds, area};

/// A measured row, or a stack when the minimum widths do not fit.
/// Stores the caller's measurements (for example, shaped text) alongside each cell.
/// No widgets, callbacks, or allocations are retained by the toolkit.
#[derive(Debug)]
pub struct Flow<T, const N: usize> {
	pub height: f32,
	pub stacked: bool,
	cells: [(Bounds, T); N],
}
impl<T, const N: usize> Flow<T, N> {
	/// Choose the direction before measuring heights. Each callback receives
	/// (item index, final width) exactly once on success and returns (height, payload).
	/// The horizontal layout stretches all cells to the tallest item.
	/// Stacked items keep their own heights and respect their maximum widths.
	///
	/// ```
	/// use unuit::layout::{Flow,Track};
	/// let labels=["Previous","Continue"];
	/// let widths=[90.,110.].map(Track::content);
	/// let group=Flow::fit(180.,12.,6.,widths,|i,_| (36.,labels[i])).unwrap();
	/// assert!(group.stacked);
	/// assert_eq!(group.height,78.);
	/// group.place(10.,20.,|b,label| assert_eq!(b.x,10.));
	/// ```
	pub fn fit(
		width: f32,
		gap: f32,
		stack_gap: f32,
		tracks: [Track; N],
		mut measure: impl FnMut(usize, f32) -> (f32, T),
	) -> Result<Self, LayoutError> {
		if !stack_gap.is_finite() || stack_gap < 0. {
			return Err(LayoutError::InvalidGap);
		}
		let row = area(0., 0., width, 0.);
		let (slots, stacked) = match row.row(gap, tracks) {
			Ok(slots) => (slots, false),
			Err(LayoutError::TooSmall { .. }) => {
				let required = tracks.iter().map(|t| t.min).fold(0f32, f32::max);
				if required > width {
					return Err(LayoutError::TooSmall { required: required as f64 });
				}
				(tracks.map(|t| area(0., 0., width.min(t.max), 0.)), true)
			}
			Err(e) => return Err(e),
		};
		let mut cells = core::array::from_fn(|i| {
			let mut b = slots[i];
			let (height, item) = measure(i, b.w);
			b.h = height;
			(b, item)
		});
		let mut height = 0f32;
		for (i, (b, _)) in cells.iter_mut().enumerate() {
			if !b.h.is_finite() || b.h < 0. {
				return Err(LayoutError::InvalidTrack(i));
			}
			if stacked {
				b.y = height + if i == 0 { 0. } else { stack_gap };
				height = b.bottom();
			} else {
				height = height.max(b.h)
			}
		}
		if !height.is_finite() {
			return Err(LayoutError::InvalidBounds);
		}
		if !stacked {
			for (b, _) in &mut cells {
				b.h = height
			}
		}
		Ok(Self { height, stacked, cells })
	}

	/// Visit final rectangles in source order. Placement can change without remeasuring.
	pub fn place(&self, x: f32, y: f32, mut emit: impl FnMut(Bounds, &T)) {
		for (b, item) in &self.cells {
			emit(area(b.x + x, b.y + y, b.w, b.h), item)
		}
	}
}

impl Track {
	/// Measured content including padding, with equal weight for any surplus.
	pub const fn content(width: f32) -> Self {
		Self {
			min: width,
			preferred: width,
			..Self::fill(1)
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn measure_once_after_reflow() {
		let tracks = [Track::content(110.), Track::content(80.)];
		for (w, stacked, expected) in [(200., false, [110., 80.]), (199., true, [199., 199.])] {
			let mut seen = [0.; 2];
			let mut calls = 0;
			let flow = Flow::fit(w, 10., 5., tracks, |i, width| {
				calls += 1;
				seen[i] = width;
				(20. + 10. * i as f32, i)
			})
			.unwrap();
			assert_eq!(calls, 2);
			assert_eq!(seen, expected);
			assert_eq!(flow.stacked, stacked);
			assert_eq!(flow.height, if stacked { 55. } else { 30. });
			for top in [5., 50.] {
				flow.place(0., top, |b, i| {
					if *i == 1 {
						assert_eq!(b.bottom(), top + flow.height)
					}
				});
			}
		}
		assert!(matches!(
			Flow::<(), 2>::fit(109., 0., 0., tracks, |_, _| panic!()),
			Err(LayoutError::TooSmall { required: 110. })
		));
	}
	#[test]
	fn invalid_and_empty() {
		assert_eq!(Flow::<(), 0>::fit(0., 0., 0., [], |_, _| panic!()).unwrap().height, 0.);
		assert!(matches!(
			Flow::fit(30., 0., 0., [Track::fill(1)], |_, _| (f32::NAN, ())),
			Err(LayoutError::InvalidTrack(0))
		));
	}
}
