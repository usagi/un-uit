//! Image preparation outside the paint path.
use unuit_line::Error;

/// Shrink straight-alpha RGBA8888 pixels by averaging the whole area under each result pixel.
///
/// [`Canvas::blit_rgba`](crate::Canvas::blit_rgba) reads four source pixels per result pixel,
/// which skips detail below about half size. Shrink once to the physical size that is drawn,
/// keep the result, and blit that. A target may not be larger than its source.
///
/// ```
/// // A black and white checkerboard turns gray instead of keeping one of both colors.
/// let board: Vec<u8> = (0..64).flat_map(|i| [[0, 0, 0, 255], [255; 4]][(i + i / 8) % 2]).collect();
/// let small = unuit_canvas::shrink_rgba(&board, [8, 8], [2, 2]).unwrap();
/// assert_eq!(small, [[128, 128, 128, 255]; 4].concat());
/// ```
pub fn shrink_rgba(rgba: &[u8], from: [usize; 2], to: [usize; 2]) -> Result<Vec<u8>, Error> {
	let [w, h] = from;
	let len = w.checked_mul(h).and_then(|n| n.checked_mul(4));
	if to.contains(&0) || to[0] > w || to[1] > h || len.is_none_or(|n| rgba.len() < n) {
		return Err(Error::InvalidMetric);
	}
	// Transparent pixels must not tint their neighbors, so colors are weighted by alpha.
	let columns = shares(w, to[0]);
	let mut sums = vec![[0_f32; 4]; to[0]];
	let mut out = Vec::with_capacity(to[0] * to[1] * 4);
	for (top, weights) in shares(h, to[1]) {
		sums.fill([0.; 4]);
		for (y, wy) in (top..).zip(weights) {
			let row = &rgba[y * w * 4..(y + 1) * w * 4];
			for (sum, (left, weights)) in sums.iter_mut().zip(&columns) {
				for (p, wx) in row[left * 4..].as_chunks::<4>().0.iter().zip(weights) {
					let a = f32::from(p[3]) * wx * wy;
					for i in 0..3 {
						sum[i] += f32::from(p[i]) * a;
					}
					sum[3] += a;
				}
			}
		}
		for &[r, g, b, a] in &sums {
			let color = |v: f32| if a > 0. { (v / a).round() as u8 } else { 0 };
			out.extend([color(r), color(g), color(b), a.round() as u8]);
		}
	}
	Ok(out)
}

/// For each of `to` cells: the first source index and the share of every index it covers.
fn shares(from: usize, to: usize) -> Vec<(usize, Vec<f32>)> {
	(0..to)
		.map(|i| {
			// Cell edges in units of 1/to source pixels stay exact.
			let (lo, hi) = (i * from, (i + 1) * from);
			let first = lo / to;
			let weights = (first..hi.div_ceil(to))
				.map(|s| (hi.min((s + 1) * to) - lo.max(s * to)) as f32 / from as f32)
				.collect();
			(first, weights)
		})
		.collect()
}

#[test]
fn shrinking_keeps_the_mean_and_ignores_transparent_colors() {
	// 5 to 3 covers source pixels partly.
	let ramp: Vec<u8> = (0..5).flat_map(|x| [x * 50, 0, 0, 255]).collect();
	let out = shrink_rgba(&ramp, [5, 1], [3, 1]).unwrap();
	assert_eq!([out[0], out[4], out[8]], [20, 100, 180]);
	let hidden = [[255, 0, 0, 0], [0, 0, 200, 255]].concat();
	assert_eq!(shrink_rgba(&hidden, [2, 1], [1, 1]).unwrap(), [0, 0, 200, 128]);
	assert_eq!(shrink_rgba(&ramp, [5, 1], [5, 1]).unwrap(), ramp);
	for (from, to) in [([5, 1], [6, 1]), ([5, 1], [0, 1]), ([5, 2], [1, 1]), ([usize::MAX, 2], [1, 1])] {
		assert!(shrink_rgba(&ramp, from, to).is_err());
	}
}
