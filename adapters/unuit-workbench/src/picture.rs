//! Vector `Picture` rasterizer extension for [`unuit_canvas::Canvas`].
use crate::flow_codegen::{Draw, Picture, SampleInk};
use ab_glyph::{Font, ScaleFont, point};
use unuit::Bounds;
use unuit_canvas::{Canvas, Error, Mode, Prepared, Surface, blend_rgb};

fn curve([a, b, c, d]: [[f32; 2]; 4]) -> [[f32; 2]; 33] {
	std::array::from_fn(|i| {
		let t = i as f32 / 32.;
		let s = 1. - t;
		std::array::from_fn(|j| s * s * s * a[j] + 3. * s * s * t * b[j] + 3. * s * t * t * c[j] + t * t * t * d[j])
	})
}

fn rotate(
	glyph: ab_glyph::Glyph,
	mut outline: ab_glyph::Outline,
	scale: ab_glyph::PxScaleFactor,
	cos: f32,
	sin: f32,
) -> Option<ab_glyph::OutlinedGlyph> {
	use ab_glyph::{OutlineCurve::*, OutlinedGlyph, Rect};
	let mut bounds = Rect {
		min: point(f32::INFINITY, f32::NEG_INFINITY),
		max: point(f32::NEG_INFINITY, f32::INFINITY),
	};
	let mut turn = |p: &mut ab_glyph::Point| {
		*p = point(p.x * cos + p.y * sin, p.y * cos - p.x * sin);
		bounds.min.x = bounds.min.x.min(p.x);
		bounds.max.x = bounds.max.x.max(p.x);
		bounds.min.y = bounds.min.y.max(p.y);
		bounds.max.y = bounds.max.y.min(p.y);
	};
	for c in &mut outline.curves {
		match c {
			Line(a, b) => {
				turn(a);
				turn(b)
			}
			Quad(a, b, c) => {
				turn(a);
				turn(b);
				turn(c)
			}
			Cubic(a, b, c, d) => {
				turn(a);
				turn(b);
				turn(c);
				turn(d)
			}
		}
	}
	if outline.curves.is_empty() {
		return None;
	}
	outline.bounds = bounds;
	Some(OutlinedGlyph::new(glyph, outline, scale))
}

/// Extension trait adding `flow_codegen::Picture` drawing onto [`Canvas`].
pub trait PictureCanvas {
	/// Paint in document order. The caller resolves label slots and role colours.
	/// Geometry and gradient origins are independent of the current damage clip.
	fn picture<'a>(
		&mut self,
		b: Bounds,
		p: &Picture,
		color: impl Fn(SampleInk) -> u32,
		label: impl Fn(u16) -> &'a str,
	) -> Result<(), Error>;
}

// Even/odd scanlines. Four subrows and analytical horizontal coverage.
fn fill_polygon(c: &mut Canvas<'_>, contours: &[Vec<[f32; 2]>], fill: Option<u32>, saved: &[u32]) {
	let (pixels, width, [l, t, r, b], scale) = c.pixels_mut();
	let mut xs = Vec::new();
	let mut row = vec![0f32; r - l];
	for y in t..b {
		row.fill(0.);
		for j in 0..4 {
			let scan = (y as f32 + (j as f32 + 0.5) * 0.25) / scale;
			xs.clear();
			for points in contours {
				let mut prev = points[points.len() - 1];
				for &[x1, y1] in points {
					let [x0, y0] = prev;
					if (y0 > scan) != (y1 > scan) {
						xs.push((x0 + (scan - y0) / (y1 - y0) * (x1 - x0)) * scale)
					}
					prev = [x1, y1];
				}
			}
			xs.sort_unstable_by(f32::total_cmp);
			for pair in xs.as_chunks::<2>().0 {
				for x in (pair[0] as usize).max(l)..(pair[1].ceil() as usize).min(r) {
					row[x - l] += 0.25 * (pair[1].min(x as f32 + 1.) - pair[0].max(x as f32));
				}
			}
		}
		for (i, &a) in row.iter().enumerate() {
			let px = &mut pixels[y * width + l + i];
			*px = if let Some(rgb) = fill {
				blend_rgb(*px, rgb, a)
			} else {
				blend_rgb(saved[(y - t) * (r - l) + i], *px, a)
			};
		}
	}
}

fn draw_curve_text(c: &mut Canvas<'_>, path: &[[f32; 2]; 33], text: &str, size: f32, ink: u32) -> Result<(), Error> {
	let mut distance = [0.; 33];
	for (j, p) in path.windows(2).enumerate() {
		distance[j + 1] = distance[j] + (p[1][0] - p[0][0]).hypot(p[1][1] - p[0][1]);
	}
	let total = distance[32];
	if total <= 0. {
		return Ok(());
	}
	let run = c.prepare(text, size, size, Mode::End(total))?;
	let Some(line) = run.plan().lines().next() else { return Ok(()) };
	let (_, _, _, z) = c.pixels();
	for (range, offset) in line.cells() {
		let mut at = offset;
		for ch in run.plan().display()[range].chars() {
			let fonts = c.fonts();
			let face = fonts.scaled_face_for(ch, size * z);
			let mut glyph = face.scaled_glyph(ch);
			let advance = fonts.char_advance(ch, size * z, face.h_advance(glyph.id)) / z;
			let center = at + advance * 0.5;
			at += advance;
			let i = distance.partition_point(|&d| d <= center);
			if i == 0 || i >= path.len() {
				continue;
			}
			let len = distance[i] - distance[i - 1];
			let [x, y] = path[i - 1];
			let (cos, sin) = ((path[i][0] - x) / len, (path[i][1] - y) / len);
			glyph.position = point(
				(x + (at - advance - distance[i - 1]) * cos) * z,
				(y + (at - advance - distance[i - 1]) * sin) * z,
			);
			let Some(outline) = face.font.outline(glyph.id) else { continue };
			if let Some(out) = rotate(glyph, outline, face.scale_factor(), cos, sin) {
				c.blend_outlined(out, ink)
			}
		}
	}
	Ok(())
}

fn draw_segment(c: &mut Canvas<'_>, [x, y]: [f32; 2], [u, v]: [f32; 2], width: f32, color: u32) {
	let (dx, dy) = (u - x, v - y);
	let rr = width * 0.5;
	let (_, _, _, scale) = c.pixels();
	let pad = rr + 1. / scale;
	let [l, t, r, b] = c.clip_bounds(unuit::area(
		x.min(u) - pad,
		y.min(v) - pad,
		dx.abs() + 2. * pad,
		dy.abs() + 2. * pad,
	));
	let length = dx * dx + dy * dy;
	let (pixels, stride, _, scale) = c.pixels_mut();
	for j in t..b {
		for i in l..r {
			let px = (i as f32 + 0.5) / scale - x;
			let py = (j as f32 + 0.5) / scale - y;
			let a = if length > 0. {
				((px * dx + py * dy) / length).clamp(0., 1.)
			} else {
				0.
			};
			let (ox, oy) = (px - a * dx, py - a * dy);
			let coverage = 0.5 + scale * (rr - (ox * ox + oy * oy).sqrt());
			if coverage > 0. {
				let pix = &mut pixels[j * stride + i];
				*pix = blend_rgb(*pix, color, coverage)
			}
		}
	}
}

impl PictureCanvas for Canvas<'_> {
	fn picture<'a>(
		&mut self,
		b: Bounds,
		p: &Picture,
		color: impl Fn(SampleInk) -> u32,
		label: impl Fn(u16) -> &'a str,
	) -> Result<(), Error> {
		if ![b.x, b.y, b.w, b.h, b.right(), b.bottom()].iter().all(|v| v.is_finite()) || b.w <= 0. || b.h <= 0. {
			return Err(Error::InvalidMetric);
		}
		let q = |v: u16| v as f32 / 1000.;
		let rect = |[x, y, w, h]: [u16; 4]| b.local(b.w * q(x), b.h * q(y), b.w * q(w), b.h * q(h));
		let pt = |[x, y]: [u16; 2]| [b.x + b.w * q(x), b.y + b.h * q(y)];
		let scale = |v| q(v) * b.w.min(b.h);
		self.clipped(b, |c| {
			let [l, t, right, bottom] = c.clip_pixels();
			if right <= l || bottom <= t {
				return Ok(());
			}
			let mut clips = Vec::new();
			let save = |c: &Self| -> Vec<u32> {
				let (pixels, width, _, _) = c.pixels();
				(t..bottom)
					.flat_map(|y| pixels[y * width + l..y * width + right].iter().copied())
					.collect()
			};
			let convert = |pts: &Vec<[u16; 2]>| pts.iter().copied().map(pt).collect::<Vec<_>>();
			let result = (|| {
				for op in p.commands() {
					match op {
						Draw::Fill { points, ink } => {
							fill_polygon(c, &[convert(points)], Some(color(*ink)), &[]);
						}
						Draw::Compound { contours, ink } => {
							let paths = contours.iter().map(convert).collect::<Vec<_>>();
							if let Some(i) = ink {
								fill_polygon(c, &paths, Some(color(*i)), &[])
							} else {
								clips.push((paths, save(c)))
							}
						}
						Draw::Clip { points } => {
							clips.push((vec![convert(points)], save(c)));
						}
						Draw::EndClip => {
							let (pts, saved) = clips.pop().ok_or(Error::InvalidMetric)?;
							fill_polygon(c, &pts, None, &saved);
						}
						Draw::CurveText { points, size, slot, ink } => {
							draw_curve_text(c, &curve(points.map(pt)), label(*slot), scale(*size), color(*ink))?
						}
						Draw::Box { rect: r, radius, ink } => c.rect(rect(*r), scale(*radius), color(*ink), 0.),
						Draw::Label { rect: r, size, slot, ink } => {
							let a = rect(*r);
							let run = c.prepare(label(*slot), scale(*size).min(a.h), a.h, Mode::End(a.w))?;
							c.text(a, &run, color(*ink), 0.);
						}
						Draw::Gradient {
							rect: r,
							from,
							to,
							vertical,
							opacity,
						} => {
							let a = rect(*r);
							let [l, t, right, end] = c.clip_bounds(a);
							let (start, finish) = (color(*from), color(*to));
							let (pixels, width, _, z) = c.pixels_mut();
							for y in t..end {
								for x in l..right {
									let (pixel, base, extent) = if *vertical { (y, a.y, a.h) } else { (x, a.x, a.w) };
									let value = blend_rgb(start, finish, ((pixel as f32 + 0.5) / z - base) / extent);
									let pix = &mut pixels[y * width + x];
									*pix = blend_rgb(*pix, value, *opacity as f32 / 255.);
								}
							}
						}
						Draw::Path { points, width, ink } => {
							for pair in points.windows(2) {
								draw_segment(c, pt(pair[0]), pt(pair[1]), scale(*width), color(*ink))
							}
						}
						Draw::Cubic { points, width, ink } => {
							for segment in curve(points.map(pt)).windows(2) {
								draw_segment(c, segment[0], segment[1], scale(*width), color(*ink));
							}
						}
					}
				}
				Ok(())
			})();
			// Do not expose unmasked pixels if a label inside a clip fails.
			if let Some((_, saved)) = clips.first() {
				let (pixels, width, _, _) = c.pixels_mut();
				for (y, row) in (t..bottom).zip(saved.chunks_exact(right - l)) {
					pixels[y * width + l..y * width + right].copy_from_slice(row)
				}
			}
			result
		})?
	}
}

#[cfg(all(test, feature = "system-fonts"))]
#[test]
#[ignore = "requires installed Japanese and Latin UI fonts"]
fn tiled_picture_matches_full_at_fractional_scale() {
	use SampleInk::*;
	use unuit_canvas::Fonts;
	let picture = Picture::new(vec![
		Draw::Clip {
			points: vec![[10, 10], [890, 60], [930, 804], [110, 920]],
		},
		Draw::Compound {
			ink: None,
			contours: vec![
				vec![[0, 0], [1000, 0], [1000, 1000], [0, 1000]],
				vec![[250, 250], [750, 250], [750, 750], [250, 750]],
			],
		},
		Draw::Compound {
			ink: Some(Accent),
			contours: vec![vec![[0, 0], [400, 0], [400, 600]]],
		},
		Draw::Fill {
			points: vec![[10, 310], [950, 610], [120, 410]],
			ink: Primary,
		},
		Draw::CurveText {
			points: [[10, 460], [350, 170], [640, 710], [980, 490]],
			slot: 1,
			size: 121,
			ink: Accent,
		},
		Draw::Gradient {
			rect: [0, 0, 1000, 1000],
			from: Muted,
			to: Accent,
			vertical: false,
			opacity: 80,
		},
		Draw::Gradient {
			rect: [0, 0, 700, 800],
			from: Accent,
			to: Primary,
			vertical: true,
			opacity: 21,
		},
		Draw::Cubic {
			points: [[0, 400], [250, 0], [580, 980], [970, 110]],
			width: 19,
			ink: Primary,
		},
		Draw::Label {
			rect: [50, 140, 900, 300],
			slot: 1,
			size: 180,
			ink: Accent,
		},
		Draw::Path {
			points: vec![[0, 240], [980, 810], [130, 650]],
			width: 9,
			ink: Muted,
		},
		Draw::EndClip,
		Draw::EndClip,
	])
	.unwrap();
	let mut fonts = Fonts::system().unwrap();
	for z in [1., 1.25, 1.5, 1.75, 2.] {
		let mut render = |tiles: bool| {
			let mut pixels = vec![0x112233; 480 * 240];
			let mut c = Canvas::new(&mut pixels, 480, z, &mut fonts).unwrap();
			let area = unuit::area(7.3, 8.7, 217.1, 95.2);
			let paint = |c: &mut Canvas<'_>| {
				c.picture(
					area,
					&picture,
					|i| match i {
						Muted => 0x364955,
						Accent => 0x83eeac,
						Primary => 0xffaa00,
					},
					|_| "検査 / Signal",
				)
				.unwrap()
			};
			if tiles {
				for (x, w) in [(0., 69.5), (69.5, 170.5)] {
					for (y, h) in [(0., 39.5), (39.5, 80.5)] {
						c.clipped(unuit::area(x, y, w, h), paint).unwrap();
					}
				}
			} else {
				paint(&mut c)
			}
			pixels
		};
		let a = render(false);
		let b = render(true);
		assert!(a.iter().any(|&v| v != 0x112233));
		assert_eq!(a.iter().zip(b).filter(|(x, y)| **x != *y).count(), 0, "scale {z}");
	}
}

#[cfg(all(test, feature = "system-fonts"))]
#[test]
#[ignore = "needs system fonts"]
fn nested_hole_and_restore() {
	use unuit_canvas::Fonts;
	let mut fonts = Fonts::system().unwrap();
	let mut rgb = vec![0; 10000];
	let mut c = Canvas::new(&mut rgb, 100, 1., &mut fonts).unwrap();
	let full = vec![[0, 0], [1000, 0], [1000, 1000], [0, 1000]];
	let path = Picture::new(vec![
		Draw::Clip {
			points: vec![[0, 0], [800, 0], [800, 1000], [0, 1000]],
		},
		Draw::Compound {
			contours: vec![full.clone(), vec![[400, 400], [600, 400], [600, 600], [400, 600]]],
			ink: None,
		},
		Draw::Fill {
			points: full,
			ink: SampleInk::Accent,
		},
		Draw::EndClip,
		Draw::Box {
			rect: [400, 400, 60, 60],
			ink: SampleInk::Muted,
			radius: 0,
		},
		Draw::EndClip,
	])
	.unwrap();
	c.picture(unuit::area(0., 0., 100., 100.), &path, |_| 0xffffff, |_| "").unwrap();
	assert_eq!([rgb[1010], rgb[5050], rgb[4242], rgb[9090]], [0xffffff, 0, 0xffffff, 0])
}
