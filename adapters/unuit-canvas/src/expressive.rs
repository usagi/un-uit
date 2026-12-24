//! Optional zero-dependency expressive primitives for [`Canvas`] (feature: `expressive`).
//!
//! Enables asymmetric rounded rectangles, elliptical radial gradients, single-blend
//! alpha-interpolated polylines, additive optical glow (`polyline_additive`,
//! `glow_disc_additive`), and deterministic anti-aliased polygon fills without
//! adding code or dependencies to Tier 0/1 `software` or `native` builds.
use super::{Canvas, blend};
use unuit::{Bounds, area};

/// Vertex for [`Canvas::polyline_alpha`] with RGB color (`0x00RRGGBB`) and opacity in `[0, 1]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PolyPoint {
	pub x: f32,
	pub y: f32,
	pub color: u32,
	pub alpha: f32,
}

fn valid_bounds(b: Bounds) -> bool {
	b.w > 0. && b.h > 0. && b.x.is_finite() && b.y.is_finite() && b.w.is_finite() && b.h.is_finite()
}

/// Sanitize and uniformly shrink corner radii `[tl, tr, br, bl]` so adjacent corners never overlap.
fn clamp_radii(w: f32, h: f32, radii: [f32; 4]) -> [f32; 4] {
	let mut r = radii.map(|v| if v.is_finite() && v > 0. { v } else { 0. });
	let mut f = 1.0_f32;
	let top = r[0] + r[1];
	let bottom = r[3] + r[2];
	let left = r[0] + r[3];
	let right = r[1] + r[2];
	if top > w && top > 0. {
		f = f.min(w / top);
	}
	if bottom > w && bottom > 0. {
		f = f.min(w / bottom);
	}
	if left > h && left > 0. {
		f = f.min(h / left);
	}
	if right > h && right > 0. {
		f = f.min(h / right);
	}
	if f < 1. {
		r = r.map(|v| v * f);
	}
	r
}

/// Signed distance to a centered rectangle with independent corner radii `[tl, tr, br, bl]`.
fn sdf_round_rect(px: f32, py: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: [f32; 4]) -> f32 {
	let (dx, dy) = (px - cx, py - cy);
	let rad = if dx < 0. {
		if dy < 0. { r[0] } else { r[3] }
	} else if dy < 0. {
		r[1]
	} else {
		r[2]
	};
	let qx = dx.abs() - hw + rad;
	let qy = dy.abs() - hh + rad;
	qx.max(0.).hypot(qy.max(0.)) + qx.max(qy).min(0.) - rad
}

/// Distance and clamped interpolation factor `u` in `[0, 1]` from `(px, py)` to segment `a -> b`.
fn segment_dist_param(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> (f32, f32) {
	let vx = bx - ax;
	let vy = by - ay;
	let len_sq = vx * vx + vy * vy;
	let u = if len_sq > 1e-6 {
		(((px - ax) * vx + (py - ay) * vy) / len_sq).clamp(0., 1.)
	} else {
		0.
	};
	let d = (px - (ax + vx * u)).hypot(py - (ay + vy * u));
	(d, u)
}

/// Deterministic even-odd ray-casting test for point-in-polygon coverage.
fn inside_even_odd(points: &[[f32; 2]], px: f32, py: f32) -> bool {
	let mut inside = false;
	let mut j = points.len() - 1;
	for (i, &[xi, yi]) in points.iter().enumerate() {
		let [xj, yj] = points[j];
		if (yi > py) != (yj > py) {
			let x_intersect = (xj - xi) * (py - yi) / (yj - yi) + xi;
			if px < x_intersect {
				inside = !inside;
			}
		}
		j = i;
	}
	inside
}

/// Saturating additive RGB blend weighted by `weight` clamped to `[0, 2]`.
fn blend_add(dst: u32, fg: u32, weight: f32) -> u32 {
	let w = weight.clamp(0., 2.);
	let dr = (dst >> 16) & 255;
	let dg = (dst >> 8) & 255;
	let db = dst & 255;
	let nr = (dr + (((fg >> 16) & 255) as f32 * w).round() as u32).min(255);
	let ng = (dg + (((fg >> 8) & 255) as f32 * w).round() as u32).min(255);
	let nb = (db + ((fg & 255) as f32 * w).round() as u32).min(255);
	(nr << 16) | (ng << 8) | nb
}

impl Canvas<'_> {
	/// Anti-aliased rectangle with independent corner radii `[tl, tr, br, bl]`.
	/// `stroke <= 0.` fills the shape; positive `stroke` draws an inset border.
	pub fn rect_radii_alpha(&mut self, b: Bounds, radii: [f32; 4], color: u32, alpha: f32, stroke: f32) {
		let a_base = alpha.clamp(0., 1.);
		if a_base <= 0. || !valid_bounds(b) {
			return;
		}
		let [l, t, r, bottom] = self.clip(b);
		if l >= r || t >= bottom {
			return;
		}
		let rad = clamp_radii(b.w, b.h, radii);
		let max_r = rad.into_iter().fold(0., f32::max);
		let stroke_w = if stroke.is_finite() { stroke.max(0.) } else { 0. };
		let (cx, cy) = b.center();
		let (hw, hh) = (b.w * 0.5, b.h * 0.5);
		let c = color & 0xffffff;
		let inv_scale = 1. / self.scale;
		let margin = max_r.max(stroke_w) + inv_scale;
		let left = (((b.x + margin) * self.scale).ceil() as usize).clamp(l, r);
		let right = (((b.right() - margin) * self.scale).floor() as usize).clamp(left, r);
		for y in t..bottom {
			let py = (y as f32 + 0.5) * inv_scale;
			let in_band = (py - cy).abs() < hh - margin;
			let end_x = if in_band {
				if stroke_w <= 0. {
					let row = &mut self.pixels[y * self.width + left..y * self.width + right];
					if a_base >= 1. {
						row.fill(c);
					} else {
						for p in row {
							*p = blend(*p, c, a_base);
						}
					}
				}
				left
			} else {
				right
			};
			for x in (l..end_x).chain(right..r) {
				let px = (x as f32 + 0.5) * inv_scale;
				let dist = sdf_round_rect(px, py, cx, cy, hw, hh, rad);
				let d = if stroke_w > 0. { dist.max(-stroke_w - dist) } else { dist };
				let cov = (0.5 - d * self.scale).clamp(0., 1.);
				if cov > 0. {
					let p = &mut self.pixels[y * self.width + x];
					*p = blend(*p, c, cov * a_base);
				}
			}
		}
	}

	/// Anti-aliased rectangle with independent corner radii `[tl, tr, br, bl]` filled with a
	/// linear RGB gradient along `angle_deg` (`0` = left-to-right, `45` = top-left to bottom-right,
	/// `90` = top-to-bottom, `135` = top-right to bottom-left; matches `Canvas::rect_gradient`).
	#[allow(clippy::too_many_arguments)]
	pub fn rect_radii_gradient(&mut self, b: Bounds, radii: [f32; 4], start: u32, end: u32, angle_deg: f32, alpha: f32) {
		let a_base = alpha.clamp(0., 1.);
		if a_base <= 0. || !valid_bounds(b) || !angle_deg.is_finite() {
			return;
		}
		let [l, t, r, bottom] = self.clip(b);
		if l >= r || t >= bottom {
			return;
		}
		let rad = clamp_radii(b.w, b.h, radii);
		let max_r = rad.into_iter().fold(0., f32::max);
		let (cx, cy) = b.center();
		let (hw, hh) = (b.w * 0.5, b.h * 0.5);
		let theta = angle_deg.to_radians();
		let (dx_dir, dy_dir) = (theta.cos(), theta.sin());
		let half_span = (hw * dx_dir.abs() + hh * dy_dir.abs()).max(1e-5);
		let inv_scale = 1. / self.scale;
		let margin = max_r + inv_scale;
		let left = (((b.x + margin) * self.scale).ceil() as usize).clamp(l, r);
		let right = (((b.right() - margin) * self.scale).floor() as usize).clamp(left, r);
		let sr = ((start >> 16) & 255) as f32;
		let sg = ((start >> 8) & 255) as f32;
		let sb = (start & 255) as f32;
		let dr = ((end >> 16) & 255) as f32 - sr;
		let dg = ((end >> 8) & 255) as f32 - sg;
		let db = (end & 255) as f32 - sb;
		let grad_color = |px: f32, py: f32| -> u32 {
			let proj = (px - cx) * dx_dir + (py - cy) * dy_dir;
			let u = ((proj / half_span) * 0.5 + 0.5).clamp(0., 1.);
			let cr = (sr + dr * u).round().clamp(0., 255.) as u32;
			let cg = (sg + dg * u).round().clamp(0., 255.) as u32;
			let cb = (sb + db * u).round().clamp(0., 255.) as u32;
			(cr << 16) | (cg << 8) | cb
		};
		for y in t..bottom {
			let py = (y as f32 + 0.5) * inv_scale;
			let in_band = (py - cy).abs() < hh - margin;
			let end_x = if in_band {
				if a_base >= 1. {
					for x in left..right {
						let px = (x as f32 + 0.5) * inv_scale;
						self.pixels[y * self.width + x] = grad_color(px, py);
					}
				} else {
					for x in left..right {
						let px = (x as f32 + 0.5) * inv_scale;
						let p = &mut self.pixels[y * self.width + x];
						*p = blend(*p, grad_color(px, py), a_base);
					}
				}
				left
			} else {
				right
			};
			for x in (l..end_x).chain(right..r) {
				let px = (x as f32 + 0.5) * inv_scale;
				let dist = sdf_round_rect(px, py, cx, cy, hw, hh, rad);
				let cov = (0.5 - dist * self.scale).clamp(0., 1.);
				if cov > 0. {
					let p = &mut self.pixels[y * self.width + x];
					*p = blend(*p, grad_color(px, py), cov * a_base);
				}
			}
		}
	}

	/// Soft outer ambient glow around a rectangle with independent corner radii `[tl, tr, br, bl]`,
	/// using quadratic falloff outside the shape boundary.
	pub fn glow_radii(&mut self, b: Bounds, radii: [f32; 4], spread: f32, color: u32, alpha: f32) {
		let a_base = alpha.clamp(0., 1.);
		if a_base <= 0. || spread <= 0. || !spread.is_finite() || !valid_bounds(b) {
			return;
		}
		let outer = area(b.x - spread, b.y - spread, b.w + spread * 2., b.h + spread * 2.);
		let [l, t, r, bottom] = self.clip(outer);
		if l >= r || t >= bottom {
			return;
		}
		let rad = clamp_radii(b.w, b.h, radii);
		let (cx, cy) = b.center();
		let (hw, hh) = (b.w * 0.5, b.h * 0.5);
		let c = color & 0xffffff;
		let inv_scale = 1. / self.scale;
		let inv_spread = 1. / spread;
		for y in t..bottom {
			let py = (y as f32 + 0.5) * inv_scale;
			for x in l..r {
				let px = (x as f32 + 0.5) * inv_scale;
				let d = sdf_round_rect(px, py, cx, cy, hw, hh, rad);
				if d > 0. && d < spread {
					let f = 1. - d * inv_spread;
					let p = &mut self.pixels[y * self.width + x];
					*p = blend(*p, c, f * f * a_base);
				}
			}
		}
	}

	/// Elliptical radial gradient centered at `(cx, cy)` with radii `(rx, ry)`.
	/// Linearly interpolates RGB color and opacity from center to boundary, clipped to the active scissor.
	#[allow(clippy::too_many_arguments)]
	pub fn radial_gradient(
		&mut self,
		cx: f32,
		cy: f32,
		rx: f32,
		ry: f32,
		inner_color: u32,
		inner_alpha: f32,
		outer_color: u32,
		outer_alpha: f32,
	) {
		if ![cx, cy, rx, ry, inner_alpha, outer_alpha].iter().all(|v| v.is_finite()) || rx <= 0. || ry <= 0. {
			return;
		}
		let ia = inner_alpha.clamp(0., 1.);
		let oa = outer_alpha.clamp(0., 1.);
		if ia <= 0. && oa <= 0. {
			return;
		}
		let outer = area(cx - rx, cy - ry, rx * 2., ry * 2.);
		let [l, t, r, bottom] = self.clip(outer);
		if l >= r || t >= bottom {
			return;
		}
		let inv_scale = 1. / self.scale;
		let inv_rx = 1. / rx;
		let inv_ry = 1. / ry;
		let ir = ((inner_color >> 16) & 255) as f32;
		let ig = ((inner_color >> 8) & 255) as f32;
		let ib = (inner_color & 255) as f32;
		let dr = ((outer_color >> 16) & 255) as f32 - ir;
		let dg = ((outer_color >> 8) & 255) as f32 - ig;
		let db = (outer_color & 255) as f32 - ib;
		let da = oa - ia;
		for y in t..bottom {
			let ny = ((y as f32 + 0.5) * inv_scale - cy) * inv_ry;
			let ny2 = ny * ny;
			if ny2 >= 1. {
				continue;
			}
			for x in l..r {
				let nx = ((x as f32 + 0.5) * inv_scale - cx) * inv_rx;
				let d2 = nx * nx + ny2;
				if d2 >= 1. {
					continue;
				}
				let u = d2.sqrt();
				let a = ia + da * u;
				if a > 0. {
					let cr = (ir + dr * u).round().clamp(0., 255.) as u32;
					let cg = (ig + dg * u).round().clamp(0., 255.) as u32;
					let cb = (ib + db * u).round().clamp(0., 255.) as u32;
					let p = &mut self.pixels[y * self.width + x];
					*p = blend(*p, (cr << 16) | (cg << 8) | cb, a);
				}
			}
		}
	}

	/// Anti-aliased polyline with per-vertex color and alpha interpolation.
	/// Evaluates the nearest segment per pixel and blends once to prevent double-darkening at joints.
	pub fn polyline_alpha(&mut self, points: &[PolyPoint], thickness: f32, closed: bool) {
		if points.len() < 2 || !thickness.is_finite() || thickness <= 0. {
			return;
		}
		if points.iter().any(|p| ![p.x, p.y, p.alpha].iter().all(|v| v.is_finite())) {
			return;
		}
		let half = thickness * 0.5;
		let pad = half + 1.5 / self.scale;
		let mut min_x = f32::INFINITY;
		let mut min_y = f32::INFINITY;
		let mut max_x = f32::NEG_INFINITY;
		let mut max_y = f32::NEG_INFINITY;
		for pt in points {
			min_x = min_x.min(pt.x);
			min_y = min_y.min(pt.y);
			max_x = max_x.max(pt.x);
			max_y = max_y.max(pt.y);
		}
		let bounds = area(min_x - pad, min_y - pad, (max_x - min_x) + pad * 2., (max_y - min_y) + pad * 2.);
		let [l, t, r, bottom] = self.clip(bounds);
		if l >= r || t >= bottom {
			return;
		}
		let seg_count = if closed { points.len() } else { points.len() - 1 };
		let inv_scale = 1. / self.scale;
		let cutoff = half + 0.5 * inv_scale;
		for y in t..bottom {
			let py = (y as f32 + 0.5) * inv_scale;
			for x in l..r {
				let px = (x as f32 + 0.5) * inv_scale;
				let mut best_d = cutoff;
				let mut best_seg = None;
				for i in 0..seg_count {
					let a = points[i];
					let b = points[(i + 1) % points.len()];
					let (d, u) = segment_dist_param(px, py, a.x, a.y, b.x, b.y);
					if d < best_d {
						best_d = d;
						best_seg = Some((a, b, u));
					}
				}
				if let Some((a, b, u)) = best_seg {
					let cov = (0.5 - (best_d - half) * self.scale).clamp(0., 1.);
					let aa = a.alpha.clamp(0., 1.);
					let ba = b.alpha.clamp(0., 1.);
					let alpha = (aa + (ba - aa) * u) * cov;
					if alpha > 0. {
						let cr = (((a.color >> 16) & 255) as f32 + (((b.color >> 16) & 255) as f32 - ((a.color >> 16) & 255) as f32) * u)
							.round()
							.clamp(0., 255.) as u32;
						let cg = (((a.color >> 8) & 255) as f32 + (((b.color >> 8) & 255) as f32 - ((a.color >> 8) & 255) as f32) * u)
							.round()
							.clamp(0., 255.) as u32;
						let cb = ((a.color & 255) as f32 + ((b.color & 255) as f32 - (a.color & 255) as f32) * u)
							.round()
							.clamp(0., 255.) as u32;
						let p = &mut self.pixels[y * self.width + x];
						*p = blend(*p, (cr << 16) | (cg << 8) | cb, alpha);
					}
				}
			}
		}
	}

	/// Single-pass additive optical polyline with per-vertex color and alpha interpolation.
	/// Evaluates the nearest segment per pixel with quadratic falloff (`f²`) and saturating
	/// addition (`intensity` scaled weights clamped to `[0, 2]`) so joints never double-brighten.
	pub fn polyline_additive(&mut self, points: &[PolyPoint], radius: f32, intensity: f32, closed: bool) {
		if points.len() < 2 || !radius.is_finite() || radius <= 0. || !intensity.is_finite() || intensity <= 0. {
			return;
		}
		if points.iter().any(|p| ![p.x, p.y, p.alpha].iter().all(|v| v.is_finite())) {
			return;
		}
		let pad = radius + 1. / self.scale;
		let mut min_x = f32::INFINITY;
		let mut min_y = f32::INFINITY;
		let mut max_x = f32::NEG_INFINITY;
		let mut max_y = f32::NEG_INFINITY;
		for pt in points {
			min_x = min_x.min(pt.x);
			min_y = min_y.min(pt.y);
			max_x = max_x.max(pt.x);
			max_y = max_y.max(pt.y);
		}
		let bounds = area(min_x - pad, min_y - pad, (max_x - min_x) + pad * 2., (max_y - min_y) + pad * 2.);
		let [l, t, r, bottom] = self.clip(bounds);
		if l >= r || t >= bottom {
			return;
		}
		let seg_count = if closed { points.len() } else { points.len() - 1 };
		let inv_scale = 1. / self.scale;
		let inv_r = 1. / radius;
		for y in t..bottom {
			let py = (y as f32 + 0.5) * inv_scale;
			for x in l..r {
				let px = (x as f32 + 0.5) * inv_scale;
				let mut best_d = radius;
				let mut best_seg = None;
				for i in 0..seg_count {
					let a = points[i];
					let b = points[(i + 1) % points.len()];
					let (d, u) = segment_dist_param(px, py, a.x, a.y, b.x, b.y);
					if d < best_d {
						best_d = d;
						best_seg = Some((a, b, u));
					}
				}
				if let Some((a, b, u)) = best_seg {
					let f = (1. - best_d * inv_r).clamp(0., 1.);
					let aa = a.alpha.clamp(0., 1.);
					let ba = b.alpha.clamp(0., 1.);
					let weight = f * f * (aa + (ba - aa) * u) * intensity;
					if weight > 0. {
						let cr = (((a.color >> 16) & 255) as f32 + (((b.color >> 16) & 255) as f32 - ((a.color >> 16) & 255) as f32) * u)
							.round()
							.clamp(0., 255.) as u32;
						let cg = (((a.color >> 8) & 255) as f32 + (((b.color >> 8) & 255) as f32 - ((a.color >> 8) & 255) as f32) * u)
							.round()
							.clamp(0., 255.) as u32;
						let cb = ((a.color & 255) as f32 + ((b.color & 255) as f32 - (a.color & 255) as f32) * u)
							.round()
							.clamp(0., 255.) as u32;
						let p = &mut self.pixels[y * self.width + x];
						*p = blend_add(*p, (cr << 16) | (cg << 8) | cb, weight);
					}
				}
			}
		}
	}

	/// Smooth quadratic additive glow disc centered at `(cx, cy)`, clipped to the active scissor.
	pub fn glow_disc_additive(&mut self, cx: f32, cy: f32, radius: f32, color: u32, intensity: f32) {
		if ![cx, cy, radius, intensity].iter().all(|v| v.is_finite()) || radius <= 0. || intensity <= 0. {
			return;
		}
		let outer = area(cx - radius, cy - radius, radius * 2., radius * 2.);
		let [l, t, r, bottom] = self.clip(outer);
		if l >= r || t >= bottom {
			return;
		}
		let c = color & 0xffffff;
		let inv_scale = 1. / self.scale;
		let inv_r = 1. / radius;
		for y in t..bottom {
			let dy = (y as f32 + 0.5) * inv_scale - cy;
			for x in l..r {
				let dx = (x as f32 + 0.5) * inv_scale - cx;
				let d = dx.hypot(dy);
				if d < radius {
					let f = 1. - d * inv_r;
					let p = &mut self.pixels[y * self.width + x];
					*p = blend_add(*p, c, f * f * intensity);
				}
			}
		}
	}

	/// Filled polygon using deterministic even-odd coverage with 4×4 supersampled anti-aliasing.
	pub fn polygon_alpha(&mut self, points: &[[f32; 2]], color: u32, alpha: f32) {
		let a_base = alpha.clamp(0., 1.);
		if a_base <= 0. || points.len() < 3 || points.iter().any(|p| !p[0].is_finite() || !p[1].is_finite()) {
			return;
		}
		let mut min_x = f32::INFINITY;
		let mut min_y = f32::INFINITY;
		let mut max_x = f32::NEG_INFINITY;
		let mut max_y = f32::NEG_INFINITY;
		for &[x, y] in points {
			min_x = min_x.min(x);
			min_y = min_y.min(y);
			max_x = max_x.max(x);
			max_y = max_y.max(y);
		}
		let pad = 1. / self.scale;
		let bounds = area(min_x - pad, min_y - pad, (max_x - min_x) + pad * 2., (max_y - min_y) + pad * 2.);
		let [l, t, r, bottom] = self.clip(bounds);
		if l >= r || t >= bottom {
			return;
		}
		const SAMPLES: [f32; 4] = [0.125, 0.375, 0.625, 0.875];
		let c = color & 0xffffff;
		let inv_scale = 1. / self.scale;
		for y in t..bottom {
			for x in l..r {
				let mut hits = 0_u32;
				for sy in SAMPLES {
					let py = (y as f32 + sy) * inv_scale;
					for sx in SAMPLES {
						let px = (x as f32 + sx) * inv_scale;
						if inside_even_odd(points, px, py) {
							hits += 1;
						}
					}
				}
				if hits > 0 {
					let cov = hits as f32 / 16.;
					let p = &mut self.pixels[y * self.width + x];
					*p = blend(*p, c, cov * a_base);
				}
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::{Fonts, Surface};

	fn empty_fonts() -> Fonts {
		Fonts::empty_for_test()
	}

	#[test]
	fn clamp_radii_sanitizes_and_scales_uniformly() {
		assert_eq!(clamp_radii(100., 50., [-5., f32::NAN, 10., 20.]), [0., 0., 10., 20.]);
		let scaled = clamp_radii(20., 10., [10., 10., 10., 10.]);
		assert!(scaled.iter().all(|&r| (r - 5.).abs() < 1e-5));
	}

	#[test]
	fn rect_radii_alpha_and_stroke_handle_asymmetric_corners() {
		let mut out = vec![0x000000; 30 * 30];
		let mut fonts = empty_fonts();
		let mut c = Canvas::new(&mut out, 30, 1., &mut fonts).unwrap();
		// Top-left sharp (0), top-right rounded (12), bottom corners sharp (0).
		c.rect_radii_alpha(area(0., 0., 30., 30.), [0., 12., 0., 0.], 0xffffff, 1., 0.);
		assert_eq!(c.pixels[0], 0xffffff, "sharp top-left corner should be filled");
		assert_eq!(c.pixels[29], 0x000000, "rounded top-right corner should be outside");
		assert_eq!(c.pixels[29 * 30], 0xffffff, "sharp bottom-left corner should be filled");
		assert_eq!(c.pixels[29 * 30 + 29], 0xffffff, "sharp bottom-right corner should be filled");

		// Scissor clipping and stroke leave interior untouched.
		c.fill_bg(0x101010);
		c.clipped(area(5., 5., 10., 10.), |c| {
			c.rect_radii_alpha(area(2., 2., 20., 20.), [6., 2., 6., 2.], 0x00ff00, 1., 2.);
		})
		.unwrap();
		assert_eq!(c.pixels[2 * 30 + 10], 0x101010);
		assert_eq!(c.pixels[10 * 30 + 10], 0x101010);

		// Invalid inputs are no-ops.
		c.rect_radii_alpha(area(0., 0., 0., 10.), [4.; 4], 0xff0000, 1., 0.);
		c.rect_radii_alpha(area(0., 0., 10., 10.), [4.; 4], 0xff0000, 0., 0.);
		c.rect_radii_alpha(area(f32::NAN, 0., 10., 10.), [4.; 4], 0xff0000, 1., 0.);
		assert_eq!(c.pixels[0], 0x101010);
	}

	#[test]
	fn rect_radii_gradient_matches_angle_deg_and_radii() {
		let mut out = vec![0x000000; 24 * 24];
		let mut fonts = empty_fonts();
		let mut c = Canvas::new(&mut out, 24, 1., &mut fonts).unwrap();
		c.rect_radii_gradient(area(0., 0., 24., 24.), [0., 10., 0., 0.], 0x000000, 0xff0000, 0., 1.);
		assert_eq!(c.pixels[23], 0x000000, "top-right rounded corner clipped");
		let left_r = (c.pixels[12 * 24 + 1] >> 16) & 255;
		let right_r = (c.pixels[12 * 24 + 22] >> 16) & 255;
		assert!(right_r > left_r + 150);

		// 90 deg runs top-to-bottom.
		c.fill_bg(0x000000);
		c.rect_radii_gradient(area(0., 0., 24., 24.), [0.; 4], 0x000000, 0x00ff00, 90., 1.);
		let top_g = (c.pixels[24 + 12] >> 8) & 255;
		let bot_g = (c.pixels[22 * 24 + 12] >> 8) & 255;
		assert!(bot_g > top_g + 150);

		// 45 deg runs top-left to bottom-right; 135 deg runs top-right to bottom-left.
		c.fill_bg(0x000000);
		c.rect_radii_gradient(area(0., 0., 24., 24.), [0.; 4], 0x000000, 0x0000ff, 45., 1.);
		let tl_b = c.pixels[24 + 1] & 255;
		let br_b = c.pixels[22 * 24 + 22] & 255;
		assert!(br_b > tl_b + 150);

		c.fill_bg(0x000000);
		c.rect_radii_gradient(area(0., 0., 24., 24.), [0.; 4], 0x000000, 0x0000ff, 135., 1.);
		let tr_b = c.pixels[24 + 22] & 255;
		let bl_b = c.pixels[22 * 24 + 1] & 255;
		assert!(bl_b > tr_b + 150);
	}

	#[test]
	fn glow_radii_tints_only_outside_boundary() {
		let mut out = vec![0x000000; 24 * 24];
		let mut fonts = empty_fonts();
		let mut c = Canvas::new(&mut out, 24, 1., &mut fonts).unwrap();
		c.glow_radii(area(8., 8., 8., 8.), [0., 4., 0., 0.], 4., 0x00ff00, 0.8);
		assert_eq!(c.pixels[12 * 24 + 12], 0x000000, "interior must stay untouched");
		assert!(((c.pixels[12 * 24 + 7] >> 8) & 255) > 0, "left exterior should glow");
		assert_eq!(c.pixels[0], 0x000000, "far corner stays untouched");
	}

	#[test]
	fn radial_gradient_interpolates_elliptically_and_clips() {
		let mut out = vec![0x000000; 40 * 24];
		let mut fonts = empty_fonts();
		let mut c = Canvas::new(&mut out, 40, 1., &mut fonts).unwrap();
		c.clipped(area(0., 0., 30., 24.), |c| {
			c.radial_gradient(20.5, 12.5, 16., 8., 0xff0000, 1., 0x0000ff, 0.);
		})
		.unwrap();
		let center_r = (c.pixels[12 * 40 + 20] >> 16) & 255;
		let mid_r = (c.pixels[12 * 40 + 28] >> 16) & 255;
		assert_eq!(center_r, 255);
		assert!(mid_r > 20 && mid_r < center_r);
		assert_eq!(c.pixels[12 * 40 + 35], 0x000000, "scissor clip respected");
		assert_eq!(c.pixels[12 * 40 + 2], 0x000000, "outside ellipse untouched");
	}

	#[test]
	fn polyline_alpha_avoids_joint_double_blending_and_supports_closed() {
		let mut out = vec![0x000000; 30 * 30];
		let mut fonts = empty_fonts();
		let mut c = Canvas::new(&mut out, 30, 1., &mut fonts).unwrap();
		let pts = [
			PolyPoint {
				x: 5.,
				y: 15.,
				color: 0xffffff,
				alpha: 0.5,
			},
			PolyPoint {
				x: 15.,
				y: 15.,
				color: 0xffffff,
				alpha: 0.5,
			},
			PolyPoint {
				x: 15.,
				y: 25.,
				color: 0xffffff,
				alpha: 0.5,
			},
		];
		c.polyline_alpha(&pts, 4., false);
		let mid = c.pixels[15 * 30 + 10];
		let joint = c.pixels[15 * 30 + 15];
		assert_eq!(joint, mid, "joint must blend once, matching segment interior");
		assert_eq!(mid, blend(0x000000, 0xffffff, 0.5));

		// Color/alpha fade from transparent red to opaque blue.
		c.fill_bg(0x000000);
		c.polyline_alpha(
			&[
				PolyPoint {
					x: 2.,
					y: 10.,
					color: 0xff0000,
					alpha: 0.,
				},
				PolyPoint {
					x: 26.,
					y: 10.,
					color: 0x0000ff,
					alpha: 1.,
				},
			],
			3.,
			false,
		);
		let start_b = c.pixels[10 * 30 + 3] & 255;
		let end_b = c.pixels[10 * 30 + 25] & 255;
		assert!(end_b > 220 && start_b < 40);

		// Closed polyline draws closing edge back to start.
		c.fill_bg(0x000000);
		c.polyline_alpha(
			&[
				PolyPoint {
					x: 5.,
					y: 5.,
					color: 0x00ff00,
					alpha: 1.,
				},
				PolyPoint {
					x: 25.,
					y: 5.,
					color: 0x00ff00,
					alpha: 1.,
				},
				PolyPoint {
					x: 15.,
					y: 25.,
					color: 0x00ff00,
					alpha: 1.,
				},
			],
			2.,
			true,
		);
		assert!(((c.pixels[15 * 30 + 10] >> 8) & 255) > 100);
	}

	#[test]
	fn polygon_alpha_fills_star_and_matches_partial_repaint() {
		let star = [
			[15., 3.],
			[18., 12.],
			[27., 15.],
			[18., 18.],
			[15., 27.],
			[12., 18.],
			[3., 15.],
			[12., 12.],
		];
		let mut full = vec![0x101020; 30 * 30];
		let mut partial = full.clone();
		let mut fonts = empty_fonts();
		{
			let mut c = Canvas::new(&mut full, 30, 1., &mut fonts).unwrap();
			c.polygon_alpha(&star, 0xffd060, 0.75);
			assert_eq!(c.pixels[15 * 30 + 15], blend(0x101020, 0xffd060, 0.75));
			assert_eq!(c.pixels[0], 0x101020);
		}
		{
			let mut c = Canvas::new(&mut partial, 30, 1., &mut fonts).unwrap();
			c.clipped(area(10., 10., 12., 12.), |c| {
				c.polygon_alpha(&star, 0xffd060, 0.75);
			})
			.unwrap();
		}
		for y in 10..22 {
			for x in 10..22 {
				assert_eq!(partial[y * 30 + x], full[y * 30 + x], "mismatch at ({x},{y})");
			}
		}
		assert_eq!(partial[15 * 30 + 5], 0x101020, "outside scissor stays untouched");
	}

	#[test]
	fn polyline_additive_prevents_joint_double_brightening_and_matches_partial_repaint() {
		let pts = [
			PolyPoint {
				x: 6.,
				y: 16.,
				color: 0x4080ff,
				alpha: 0.7,
			},
			PolyPoint {
				x: 16.,
				y: 16.,
				color: 0x4080ff,
				alpha: 0.7,
			},
			PolyPoint {
				x: 16.,
				y: 26.,
				color: 0x4080ff,
				alpha: 0.7,
			},
		];
		let mut out = vec![0x080c14; 32 * 32];
		let mut fonts = empty_fonts();
		{
			let mut c = Canvas::new(&mut out, 32, 1., &mut fonts).unwrap();
			c.polyline_additive(&pts, 4., 1., false);
			// Pixel centers are at (x + 0.5, y + 0.5), so evaluate offset samples equally:
			// compare joint-adjacent (15, 16) vs interior (10, 16) — both sit 0.5px off the centerline.
			let mid = c.pixels[16 * 32 + 10];
			let joint = c.pixels[16 * 32 + 15];
			assert_eq!(joint, mid, "joint must not double-brighten relative to segment interior");
			assert!(mid > 0x080c14, "additive stroke must brighten dark background");
			// Closed polyline illuminates closing edge between start and end.
			c.fill_bg(0x080c14);
			c.polyline_additive(
				&[
					PolyPoint {
						x: 6.,
						y: 6.,
						color: 0x00ff80,
						alpha: 1.,
					},
					PolyPoint {
						x: 26.,
						y: 6.,
						color: 0x00ff80,
						alpha: 1.,
					},
					PolyPoint {
						x: 16.,
						y: 26.,
						color: 0x00ff80,
						alpha: 1.,
					},
				],
				3.,
				1.,
				true,
			);
			assert!(((c.pixels[16 * 32 + 11] >> 8) & 255) > 0x0c);
			// Invalid inputs are no-ops.
			c.fill_bg(0x080c14);
			c.polyline_additive(&pts[..1], 4., 1., false);
			c.polyline_additive(&pts, 0., 1., false);
			c.polyline_additive(&pts, 4., -1., false);
			c.polyline_additive(&pts, 4., f32::NAN, false);
			assert_eq!(c.pixels[16 * 32 + 10], 0x080c14);
		}
		for scale in [1.0_f32, 1.25, 1.5, 2.] {
			let w = (32. * scale).ceil() as usize;
			let h = (32. * scale).ceil() as usize;
			let mut full = vec![0x080c14; w * h];
			let mut partial = full.clone();
			Canvas::new(&mut full, w, scale, &mut fonts)
				.unwrap()
				.polyline_additive(&pts, 4., 1.2, false);
			let clip = area(10., 10., 12., 12.);
			Canvas::new(&mut partial, w, scale, &mut fonts)
				.unwrap()
				.clipped(clip, |c| c.polyline_additive(&pts, 4., 1.2, false))
				.unwrap();
			let (l, t, r, b) = (
				(clip.x * scale).round() as usize,
				(clip.y * scale).round() as usize,
				(clip.right() * scale).round() as usize,
				(clip.bottom() * scale).round() as usize,
			);
			for y in t..b.min(h) {
				for x in l..r.min(w) {
					assert_eq!(partial[y * w + x], full[y * w + x], "scale {scale} mismatch at ({x},{y})");
				}
			}
			assert_eq!(partial[0], 0x080c14);
		}
	}

	#[test]
	fn glow_disc_additive_falls_off_quadratically_saturates_and_clips() {
		let mut fonts = empty_fonts();
		let mut out = vec![0x101010; 32 * 32];
		{
			let mut c = Canvas::new(&mut out, 32, 1., &mut fonts).unwrap();
			c.glow_disc_additive(16.5, 16.5, 8., 0x00ff00, 1.);
			let center_g = (c.pixels[16 * 32 + 16] >> 8) & 255;
			let mid_g = (c.pixels[16 * 32 + 20] >> 8) & 255;
			let outside = c.pixels[16 * 32 + 2];
			assert_eq!(center_g, 255);
			assert!(mid_g > 0x10 && mid_g < center_g);
			assert_eq!(outside, 0x101010);

			// Intensity 2.0 saturates cleanly without overflow or wrap-around.
			c.fill_bg(0x404040);
			c.glow_disc_additive(16.5, 16.5, 6., 0xffffff, 2.);
			assert_eq!(c.pixels[16 * 32 + 16], 0xffffff);

			// Invalid inputs are no-ops.
			c.fill_bg(0x101010);
			c.glow_disc_additive(f32::NAN, 16., 6., 0xff0000, 1.);
			c.glow_disc_additive(16., 16., 0., 0xff0000, 1.);
			c.glow_disc_additive(16., 16., 6., 0xff0000, 0.);
			assert_eq!(c.pixels[16 * 32 + 16], 0x101010);
		}
		for scale in [1.0_f32, 1.25, 1.5, 2.] {
			let w = (32. * scale).ceil() as usize;
			let h = (32. * scale).ceil() as usize;
			let mut full = vec![0x080c14; w * h];
			let mut partial = full.clone();
			Canvas::new(&mut full, w, scale, &mut fonts)
				.unwrap()
				.glow_disc_additive(16., 16., 8., 0x80c0ff, 1.4);
			let clip = area(12., 12., 10., 10.);
			Canvas::new(&mut partial, w, scale, &mut fonts)
				.unwrap()
				.clipped(clip, |c| c.glow_disc_additive(16., 16., 8., 0x80c0ff, 1.4))
				.unwrap();
			let l = (clip.x * scale).round() as usize;
			let t = (clip.y * scale).round() as usize;
			let r = (clip.right() * scale).round() as usize;
			let b = (clip.bottom() * scale).round() as usize;
			for y in t..b.min(h) {
				for x in l..r.min(w) {
					assert_eq!(partial[y * w + x], full[y * w + x], "scale {scale} mismatch at ({x},{y})");
				}
			}
			assert_eq!(partial[0], 0x080c14);
		}
	}
}
