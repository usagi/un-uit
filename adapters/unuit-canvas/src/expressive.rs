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

#[derive(Clone, Copy)]
struct PolyCell {
	stamp: u32,
	seg: u32,
	d2: f32,
	u: f32,
}

impl PolyCell {
	const EMPTY: Self = Self {
		stamp: 0,
		seg: 0,
		d2: 0.,
		u: 0.,
	};
}

#[derive(Default)]
pub(crate) struct PolyScratch {
	cells: Vec<PolyCell>,
	stamp: u32,
	small_streak: u8,
}

impl PolyScratch {
	fn begin(&mut self, len: usize) -> (&mut [PolyCell], u32) {
		if self.cells.capacity() > 1_048_576 && len <= 262_144 {
			self.small_streak = self.small_streak.saturating_add(1);
			if self.small_streak >= 32 {
				self.cells.truncate(len);
				self.cells.shrink_to_fit();
				self.small_streak = 0;
			}
		} else {
			self.small_streak = 0;
		}
		if self.cells.len() < len {
			self.cells.resize(len, PolyCell::EMPTY);
		}
		self.stamp = self.stamp.wrapping_add(1);
		if self.stamp == 0 {
			self.cells.fill(PolyCell::EMPTY);
			self.stamp = 1;
		}
		(&mut self.cells[..len], self.stamp)
	}

	pub(crate) fn clear(&mut self) {
		self.cells.clear();
		self.cells.shrink_to_fit();
		self.stamp = 0;
		self.small_streak = 0;
	}
}

/// Map a logical interval `[lo, hi]` to a clamped half-open physical pixel span `[p0, p1)`
/// inside `[clip_lo, clip_hi)` without signed-integer overflow for any finite coordinates.
fn px_span(lo: f64, hi: f64, scale: f64, clip_lo: usize, clip_hi: usize) -> (usize, usize) {
	if clip_lo >= clip_hi || !lo.is_finite() || !hi.is_finite() || lo > hi {
		return (clip_lo, clip_lo);
	}
	let c_lo = clip_lo as f64;
	let c_hi = clip_hi as f64;
	let lo_px = (lo * scale - 0.5).floor();
	let hi_px = (hi * scale - 0.5).ceil();
	if hi_px < c_lo || lo_px >= c_hi {
		return (clip_lo, clip_lo);
	}
	let p0 = lo_px.clamp(c_lo, c_hi) as usize;
	let p1 = (hi_px.clamp(p0 as f64, c_hi) as usize).saturating_add(1).min(clip_hi);
	(p0, p1)
}

/// Clamp the polyline's logical bounding box to the backing surface before clipping
/// so extreme finite coordinates cannot overflow `max - min` to `INFINITY`.
fn polyline_clip_bounds(canvas: &Canvas<'_>, points: &[PolyPoint], pad: f32) -> Option<[usize; 4]> {
	let (w, h, scale) = canvas.geometry();
	let inv_s = 1.0_f64 / scale as f64;
	let w_log = w as f64 * inv_s;
	let h_log = h as f64 * inv_s;
	let pad64 = pad as f64;
	let mut min_x = f64::INFINITY;
	let mut min_y = f64::INFINITY;
	let mut max_x = f64::NEG_INFINITY;
	let mut max_y = f64::NEG_INFINITY;
	for pt in points {
		min_x = min_x.min(pt.x as f64);
		min_y = min_y.min(pt.y as f64);
		max_x = max_x.max(pt.x as f64);
		max_y = max_y.max(pt.y as f64);
	}
	let x0 = (min_x - pad64).max(0.0);
	let y0 = (min_y - pad64).max(0.0);
	let x1 = (max_x + pad64).min(w_log);
	let y1 = (max_y + pad64).min(h_log);
	if x0 >= x1 || y0 >= y1 {
		return None;
	}
	let [l, t, r, bottom] = canvas.clip(area(x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32));
	(l < r && t < bottom).then_some([l, t, r, bottom])
}

/// Rasterize nearest-segment squared distance and parameter `u` using exact convex
/// capsule scanline spans in `f64` geometry and a generation-stamped scratch buffer
/// (zero per-frame allocations once warmed up and zero full-buffer clears).
fn rasterize_polyline(points: &[PolyPoint], seg_count: usize, cutoff: f32, scale: f32, clip: [usize; 4], scratch: &mut PolyScratch) -> u32 {
	let [l, t, r, bottom] = clip;
	let bw = r - l;
	let bh = bottom - t;
	let scale64 = scale as f64;
	let inv_scale = 1.0_f64 / scale64;
	let cutoff64 = cutoff as f64;
	let cutoff_sq = cutoff64 * cutoff64;
	let min_px_x = (l as f64 + 0.5) * inv_scale;
	let max_px_x = ((r - 1) as f64 + 0.5) * inv_scale;
	let (cells, cur_gen) = scratch.begin(bw * bh);

	for i in 0..seg_count {
		let a = points[i];
		let b = points[(i + 1) % points.len()];
		let (ax, ay) = (a.x as f64, a.y as f64);
		let (bx, by) = (b.x as f64, b.y as f64);
		if ax.max(bx) + cutoff64 < min_px_x || ax.min(bx) - cutoff64 > max_px_x {
			continue;
		}
		let (y0, y1) = px_span(ay.min(by) - cutoff64, ay.max(by) + cutoff64, scale64, t, bottom);
		if y0 >= y1 {
			continue;
		}

		let vx = bx - ax;
		let vy = by - ay;
		let len_sq = vx * vx + vy * vy;
		let has_span = len_sq > 1e-6;
		let is_horiz = has_span && vy == 0.0;
		let is_vert = has_span && vx == 0.0;
		let (tx, ty, nx, ny, c_line) = if has_span {
			let len = len_sq.sqrt();
			let tx = vx / len;
			let ty = vy / len;
			let nx = -ty;
			let ny = tx;
			// Finite f32 coordinates have 24-bit significands, so ay*bx and ax*by are
			// exact in 53-bit f64, eliminating catastrophic cancellation for huge symmetric
			// segments such as (-1e35, -9e20) -> (1e35, 9e20).
			let c_line = (ay * bx - ax * by) / len;
			(tx, ty, nx, ny, c_line)
		} else {
			(0.0, 0.0, 0.0, 0.0, 0.0)
		};

		for y in y0..y1 {
			let py = (y as f64 + 0.5) * inv_scale;
			let mut x_min = f64::INFINITY;
			let mut x_max = f64::NEG_INFINITY;

			let day = py - ay;
			if day.abs() <= cutoff64 {
				let dx = (cutoff_sq - day * day).max(0.0).sqrt();
				x_min = x_min.min(ax - dx);
				x_max = x_max.max(ax + dx);
			}
			let dby = py - by;
			if dby.abs() <= cutoff64 {
				let dx = (cutoff_sq - dby * dby).max(0.0).sqrt();
				x_min = x_min.min(bx - dx);
				x_max = x_max.max(bx + dx);
			}
			if has_span {
				if nx.abs() > 1e-12 {
					let base = c_line - py * ny;
					for sign in [-1.0_f64, 1.0_f64] {
						let ix = (base + sign * cutoff64) / nx;
						let sa = (ix - ax) * tx + (py - ay) * ty;
						let sb = (ix - bx) * tx + (py - by) * ty;
						if sa >= -1e-6 && sb <= 1e-6 {
							x_min = x_min.min(ix);
							x_max = x_max.max(ix);
						}
					}
				} else if py >= ay.min(by) - cutoff64 && py <= ay.max(by) + cutoff64 {
					x_min = x_min.min(ax.min(bx));
					x_max = x_max.max(ax.max(bx));
				}
			}
			if x_min > x_max {
				continue;
			}
			let (x0, x1) = px_span(x_min, x_max, scale64, l, r);
			if x0 >= x1 {
				continue;
			}
			let dy_a_dot = day * vy;
			let dy_b_dot = dby * vy;
			let row = &mut cells[(y - t) * bw..(y - t + 1) * bw];
			for x in x0..x1 {
				let px = (x as f64 + 0.5) * inv_scale;
				let (d2, u) = if is_horiz {
					let lo = ax.min(bx);
					let hi = ax.max(bx);
					let cx = px.clamp(lo, hi);
					let dx = px - cx;
					let dy = py - ay;
					let u = ((cx - ax) / vx).clamp(0.0, 1.0);
					(dx * dx + dy * dy, u)
				} else if is_vert {
					let lo = ay.min(by);
					let hi = ay.max(by);
					let cy = py.clamp(lo, hi);
					let dx = px - ax;
					let dy = py - cy;
					let u = ((cy - ay) / vy).clamp(0.0, 1.0);
					(dx * dx + dy * dy, u)
				} else if !has_span {
					let dx = px - ax;
					(dx * dx + day * day, 0.0)
				} else {
					let dot_a = (px - ax) * vx + dy_a_dot;
					if dot_a <= 0.0 {
						let dx = px - ax;
						(dx * dx + day * day, 0.0)
					} else {
						let dot_b = (px - bx) * vx + dy_b_dot;
						if dot_b >= 0.0 {
							let dx = px - bx;
							(dx * dx + dby * dby, 1.0)
						} else {
							let d_perp = px * nx + py * ny - c_line;
							let u = (dot_a / len_sq).clamp(0.0, 1.0);
							(d_perp * d_perp, u)
						}
					}
				};
				if d2 < cutoff_sq {
					let d2_f32 = d2 as f32;
					let cell = &mut row[x - l];
					if cell.stamp != cur_gen || d2_f32 < cell.d2 {
						*cell = PolyCell {
							stamp: cur_gen,
							seg: i as u32,
							d2: d2_f32,
							u: u as f32,
						};
					}
				}
			}
		}
	}
	cur_gen
}

/// Sample positions within a pixel, on both axes.
const SAMPLES: [f32; 4] = [0.125, 0.375, 0.625, 0.875];

/// Sorted places where the outline crosses the row `py`. Their number is always even.
fn crossings(points: &[[f32; 2]], py: f32, out: &mut Vec<f32>) {
	out.clear();
	let mut j = points.len() - 1;
	for (i, &[xi, yi]) in points.iter().enumerate() {
		let [xj, yj] = points[j];
		if (yi > py) != (yj > py) {
			out.push((xj - xi) * (py - yi) / (yj - yi) + xi);
		}
		j = i;
	}
	out.sort_unstable_by(f32::total_cmp);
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
		let Some([l, t, r, bottom]) = polyline_clip_bounds(self, points, pad) else {
			return;
		};
		let seg_count = if closed { points.len() } else { points.len() - 1 };
		let inv_scale = 1. / self.scale;
		let cutoff = half + 0.5 * inv_scale;
		let cur_gen = rasterize_polyline(
			points,
			seg_count,
			cutoff,
			self.scale,
			[l, t, r, bottom],
			&mut self.fonts.poly_scratch,
		);
		let bw = r - l;
		let cells = &self.fonts.poly_scratch.cells;
		for y in t..bottom {
			let row_cells = &cells[(y - t) * bw..(y - t + 1) * bw];
			let row_px = &mut self.pixels[y * self.width + l..y * self.width + r];
			for (cell, p) in row_cells.iter().zip(row_px.iter_mut()) {
				if cell.stamp != cur_gen {
					continue;
				}
				let best_d = cell.d2.sqrt();
				let a = points[cell.seg as usize];
				let b = points[(cell.seg as usize + 1) % points.len()];
				let u = cell.u;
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
					*p = blend(*p, (cr << 16) | (cg << 8) | cb, alpha);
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
		let Some([l, t, r, bottom]) = polyline_clip_bounds(self, points, pad) else {
			return;
		};
		let seg_count = if closed { points.len() } else { points.len() - 1 };
		let inv_r = 1. / radius;
		let cur_gen = rasterize_polyline(
			points,
			seg_count,
			radius,
			self.scale,
			[l, t, r, bottom],
			&mut self.fonts.poly_scratch,
		);
		let bw = r - l;
		let cells = &self.fonts.poly_scratch.cells;
		for y in t..bottom {
			let row_cells = &cells[(y - t) * bw..(y - t + 1) * bw];
			let row_px = &mut self.pixels[y * self.width + l..y * self.width + r];
			for (cell, p) in row_cells.iter().zip(row_px.iter_mut()) {
				if cell.stamp != cur_gen {
					continue;
				}
				let best_d = cell.d2.sqrt();
				let a = points[cell.seg as usize];
				let b = points[(cell.seg as usize + 1) % points.len()];
				let u = cell.u;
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
					*p = blend_add(*p, (cr << 16) | (cg << 8) | cb, weight);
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
		let c = color & 0xffffff;
		let inv_scale = 1. / self.scale;
		let mut hits = vec![0_u8; r - l];
		let mut cross = Vec::new();
		for y in t..bottom {
			// Pixel columns that any sample row touches. The rest of the buffer stays zero.
			let (mut from, mut to) = (r, l);
			for sy in SAMPLES {
				crossings(points, (y as f32 + sy) * inv_scale, &mut cross);
				// Samples between an odd and the next even crossing are inside.
				for pair in cross.as_chunks::<2>().0 {
					let inside = |x: usize| {
						SAMPLES
							.iter()
							.filter(|&&sx| (pair[0]..pair[1]).contains(&((x as f32 + sx) * inv_scale)))
							.count() as u8
					};
					// One pixel of slack keeps rounding from hiding a sample. The samples decide.
					let first = ((pair[0] * self.scale).floor() - 1.).clamp(l as f32, r as f32) as usize;
					let end = ((pair[1] * self.scale).ceil() + 1.).clamp(first as f32, r as f32) as usize;
					let solid = (first + 3).min(end)..end.saturating_sub(3).max((first + 3).min(end));
					for x in (first..solid.start).chain(solid.end..end) {
						hits[x - l] += inside(x);
					}
					for n in &mut hits[solid.start - l..solid.end - l] {
						*n += 4;
					}
					(from, to) = (from.min(first), to.max(end));
				}
			}
			for x in from..to {
				let n = std::mem::take(&mut hits[x - l]);
				if n > 0 {
					let p = &mut self.pixels[y * self.width + x];
					*p = blend(*p, c, n as f32 / 16. * a_base);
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

	fn ref_segment_dist_param(px: f64, py: f64, ax: f32, ay: f32, bx: f32, by: f32) -> (f32, f32) {
		let (ax, ay, bx, by) = (ax as f64, ay as f64, bx as f64, by as f64);
		let vx = bx - ax;
		let vy = by - ay;
		let len_sq = vx * vx + vy * vy;
		let raw_u = if len_sq > 1e-6 {
			((px - ax) * vx + (py - ay) * vy) / len_sq
		} else {
			0.
		};
		let (cx, cy, u) = if raw_u <= 0. {
			(ax, ay, 0.)
		} else if raw_u >= 1. {
			(bx, by, 1.)
		} else {
			(ax + vx * raw_u, ay + vy * raw_u, raw_u)
		};
		let d = (px - cx).hypot(py - cy);
		(d as f32, u as f32)
	}

	fn ref_polyline_alpha(
		pixels: &mut [u32],
		width: usize,
		scale: f32,
		clip: [usize; 4],
		points: &[PolyPoint],
		thickness: f32,
		closed: bool,
	) {
		let [l, t, r, bottom] = clip;
		let half = thickness * 0.5;
		let seg_count = if closed { points.len() } else { points.len() - 1 };
		let inv_scale = 1.0_f64 / scale as f64;
		let cutoff = half + 0.5 / scale;
		for y in t..bottom {
			let py = (y as f64 + 0.5) * inv_scale;
			for x in l..r {
				let px = (x as f64 + 0.5) * inv_scale;
				let mut best_d = cutoff;
				let mut best_seg = None;
				for i in 0..seg_count {
					let a = points[i];
					let b = points[(i + 1) % points.len()];
					let (d, u) = ref_segment_dist_param(px, py, a.x, a.y, b.x, b.y);
					if d < best_d {
						best_d = d;
						best_seg = Some((a, b, u));
					}
				}
				if let Some((a, b, u)) = best_seg {
					let cov = (0.5 - (best_d - half) * scale).clamp(0., 1.);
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
						let p = &mut pixels[y * width + x];
						*p = blend(*p, (cr << 16) | (cg << 8) | cb, alpha);
					}
				}
			}
		}
	}

	#[allow(clippy::too_many_arguments)]
	fn ref_polyline_additive(
		pixels: &mut [u32],
		width: usize,
		scale: f32,
		clip: [usize; 4],
		points: &[PolyPoint],
		radius: f32,
		intensity: f32,
		closed: bool,
	) {
		let [l, t, r, bottom] = clip;
		let seg_count = if closed { points.len() } else { points.len() - 1 };
		let inv_scale = 1.0_f64 / scale as f64;
		let inv_r = 1. / radius;
		for y in t..bottom {
			let py = (y as f64 + 0.5) * inv_scale;
			for x in l..r {
				let px = (x as f64 + 0.5) * inv_scale;
				let mut best_d = radius;
				let mut best_seg = None;
				for i in 0..seg_count {
					let a = points[i];
					let b = points[(i + 1) % points.len()];
					let (d, u) = ref_segment_dist_param(px, py, a.x, a.y, b.x, b.y);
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
						let p = &mut pixels[y * width + x];
						*p = blend_add(*p, (cr << 16) | (cg << 8) | cb, weight);
					}
				}
			}
		}
	}

	fn max_channel_diff(a: u32, b: u32) -> u32 {
		let dr = ((a >> 16) & 255).abs_diff((b >> 16) & 255);
		let dg = ((a >> 8) & 255).abs_diff((b >> 8) & 255);
		let db = (a & 255).abs_diff(b & 255);
		dr.max(dg).max(db)
	}

	#[test]
	fn polyline_handles_large_coords_extreme_span_crossing_tie_and_clear() {
		let mut fonts = empty_fonts();

		// 1. Astra counterexample: (-16777216.0, 0.5) -> (1.4, 0.5) at scale 1.0.
		let large = [
			PolyPoint {
				x: -16_777_216.0,
				y: 0.5,
				color: 0xffffff,
				alpha: 1.,
			},
			PolyPoint {
				x: 1.4,
				y: 0.5,
				color: 0xffffff,
				alpha: 1.,
			},
		];
		let mut full_a = vec![0x000000; 8 * 4];
		let mut part_a = vec![0x000000; 8 * 4];
		Canvas::new(&mut full_a, 8, 1., &mut fonts)
			.unwrap()
			.polyline_alpha(&large, 0.8, false);
		Canvas::new(&mut part_a, 8, 1., &mut fonts)
			.unwrap()
			.clipped(area(2., 0., 6., 4.), |c| c.polyline_alpha(&large, 0.8, false))
			.unwrap();
		assert_eq!(part_a[2], full_a[2], "alpha full vs partial mismatch at (2,0)");

		let mut full_d = vec![0x000000; 8 * 4];
		let mut part_d = vec![0x000000; 8 * 4];
		Canvas::new(&mut full_d, 8, 1., &mut fonts)
			.unwrap()
			.polyline_additive(&large, 0.9, 1., false);
		Canvas::new(&mut part_d, 8, 1., &mut fonts)
			.unwrap()
			.clipped(area(2., 0., 6., 4.), |c| c.polyline_additive(&large, 0.9, 1., false))
			.unwrap();
		assert_eq!(part_d[2], full_d[2], "additive full vs partial mismatch at (2,0)");

		// 2. Extreme finite coordinates crossing canvas must not panic or drop visible pixels.
		let extreme = [
			PolyPoint {
				x: -1.0e20,
				y: 10.5,
				color: 0x00ff00,
				alpha: 1.,
			},
			PolyPoint {
				x: 1.0e20,
				y: 10.5,
				color: 0x00ff00,
				alpha: 1.,
			},
		];
		let mut full_e = vec![0x000000; 24 * 24];
		let mut part_e = vec![0x000000; 24 * 24];
		Canvas::new(&mut full_e, 24, 1., &mut fonts)
			.unwrap()
			.polyline_alpha(&extreme, 2., false);
		Canvas::new(&mut part_e, 24, 1., &mut fonts)
			.unwrap()
			.clipped(area(6., 6., 10., 10.), |c| c.polyline_alpha(&extreme, 2., false))
			.unwrap();
		assert_eq!(full_e[10 * 24 + 10], 0x00ff00);
		for y in 6..16 {
			for x in 6..16 {
				assert_eq!(part_e[y * 24 + x], full_e[y * 24 + x]);
			}
		}

		// 2b. Astra diagonal counterexample: (-1e20, -1e20) -> (1e20, 1e20) and reversed.
		for diag in [
			[
				PolyPoint {
					x: -1.0e20,
					y: -1.0e20,
					color: 0x00ff00,
					alpha: 1.,
				},
				PolyPoint {
					x: 1.0e20,
					y: 1.0e20,
					color: 0x00ff00,
					alpha: 1.,
				},
			],
			[
				PolyPoint {
					x: 1.0e20,
					y: 1.0e20,
					color: 0x00ff00,
					alpha: 1.,
				},
				PolyPoint {
					x: -1.0e20,
					y: -1.0e20,
					color: 0x00ff00,
					alpha: 1.,
				},
			],
		] {
			let mut fd = vec![0x000000; 24 * 24];
			let mut pd = vec![0x000000; 24 * 24];
			Canvas::new(&mut fd, 24, 1., &mut fonts).unwrap().polyline_alpha(&diag, 2., false);
			Canvas::new(&mut pd, 24, 1., &mut fonts)
				.unwrap()
				.clipped(area(6., 6., 10., 10.), |c| c.polyline_alpha(&diag, 2., false))
				.unwrap();
			assert_eq!(fd[10 * 24 + 10], 0x00ff00, "diagonal ±1e20 must paint (10,10)");
			for y in 6..16 {
				for x in 6..16 {
					assert_eq!(pd[y * 24 + x], fd[y * 24 + x]);
				}
			}
		}

		// 3. Exact crossing tie-break: first segment (red) wins over later segment (blue).
		let cross = [
			PolyPoint {
				x: -0.5,
				y: 2.5,
				color: 0xff0000,
				alpha: 1.,
			},
			PolyPoint {
				x: 4.5,
				y: 2.5,
				color: 0xff0000,
				alpha: 1.,
			},
			PolyPoint {
				x: 1.5,
				y: 0.5,
				color: 0x0000ff,
				alpha: 1.,
			},
			PolyPoint {
				x: 1.5,
				y: 4.5,
				color: 0x0000ff,
				alpha: 1.,
			},
		];
		let mut cross_px = vec![0x000000; 6 * 6];
		Canvas::new(&mut cross_px, 6, 1., &mut fonts)
			.unwrap()
			.polyline_alpha(&cross, 1., false);
		assert_eq!(cross_px[2 * 6 + 1], 0xff0000, "first segment must win exact tie");

		// 4. Fonts::clear() releases scratch buffer memory.
		assert!(fonts.poly_scratch.cells.capacity() > 0);
		fonts.clear();
		assert_eq!(fonts.poly_scratch.cells.capacity(), 0);
	}

	#[test]
	fn polyline_shallow_extreme_diagonal_renders_and_clips_consistently() {
		let mut fonts = Fonts::empty_for_test();
		let pts_fwd = [
			PolyPoint {
				x: -1.0e20,
				y: 0.0,
				color: 0xff0000,
				alpha: 1.0,
			},
			PolyPoint {
				x: 1.0e20,
				y: 20.0,
				color: 0x00ff00,
				alpha: 1.0,
			},
		];
		let pts_rev = [
			PolyPoint {
				x: 1.0e20,
				y: 20.0,
				color: 0x00ff00,
				alpha: 1.0,
			},
			PolyPoint {
				x: -1.0e20,
				y: 0.0,
				color: 0xff0000,
				alpha: 1.0,
			},
		];
		let clip = area(6.0, 6.0, 12.0, 12.0);
		for pts in [&pts_fwd[..], &pts_rev[..]] {
			let mut full_alpha = vec![0x101010u32; 24 * 24];
			let mut part_alpha = vec![0x101010u32; 24 * 24];
			let mut full_add = vec![0x101010u32; 24 * 24];
			let mut part_add = vec![0x101010u32; 24 * 24];

			Canvas::new(&mut full_alpha, 24, 1.0, &mut fonts)
				.unwrap()
				.polyline_alpha(pts, 2.0, false);
			Canvas::new(&mut part_alpha, 24, 1.0, &mut fonts)
				.unwrap()
				.clipped(clip, |c| c.polyline_alpha(pts, 2.0, false))
				.unwrap();
			Canvas::new(&mut full_add, 24, 1.0, &mut fonts)
				.unwrap()
				.polyline_additive(pts, 2.0, 1.0, false);
			Canvas::new(&mut part_add, 24, 1.0, &mut fonts)
				.unwrap()
				.clipped(clip, |c| c.polyline_additive(pts, 2.0, 1.0, false))
				.unwrap();

			// Pixel (10, 10) has center (10.5, 10.5), distance ~0.5 from y = 10.
			assert_ne!(full_alpha[10 * 24 + 10], 0x101010);
			assert_ne!(full_add[10 * 24 + 10], 0x101010);
			for y in 6..18 {
				for x in 6..18 {
					let idx = y * 24 + x;
					assert_eq!(part_alpha[idx], full_alpha[idx], "alpha mismatch at ({x}, {y})");
					assert_eq!(part_add[idx], full_add[idx], "add mismatch at ({x}, {y})");
				}
			}
		}
	}

	#[test]
	fn poly_scratch_small_streak_hysteresis() {
		let mut scratch = PolyScratch::default();
		let _ = scratch.begin(1_048_577);
		let initial_cap = scratch.cells.capacity();
		assert!(initial_cap > 1_048_576);
		// 31 small calls keep capacity (avoids intra-frame thrash).
		for _ in 0..31 {
			let _ = scratch.begin(1024);
			assert!(scratch.cells.capacity() > 1_048_576);
		}
		// Large call resets the streak.
		let _ = scratch.begin(300_000);
		assert!(scratch.cells.capacity() > 1_048_576);
		// 31 more small calls still keep capacity.
		for _ in 0..31 {
			let _ = scratch.begin(1024);
			assert!(scratch.cells.capacity() > 1_048_576);
		}
		// 32nd small call shrinks capacity down to the requested size.
		let _ = scratch.begin(1024);
		assert!(scratch.cells.capacity() <= 1024);
	}

	#[test]
	fn fonts_shrink_scratch_reclaims_polyline_buffer_only() {
		let mut fonts = Fonts::empty_for_test();
		let pts = [
			PolyPoint {
				x: 1.,
				y: 1.,
				color: 0xff0000,
				alpha: 1.,
			},
			PolyPoint {
				x: 12.,
				y: 12.,
				color: 0x00ff00,
				alpha: 1.,
			},
		];
		let mut px = vec![0u32; 16 * 16];
		Canvas::new(&mut px, 16, 1., &mut fonts).unwrap().polyline_alpha(&pts, 2., false);
		assert!(fonts.poly_scratch.cells.capacity() > 0);
		let runs_before = fonts.runs.len();
		fonts.shrink_scratch();
		assert_eq!(fonts.poly_scratch.cells.capacity(), 0);
		assert_eq!(fonts.runs.len(), runs_before);
	}

	#[test]
	fn polyline_huge_symmetric_coords_do_not_cancel() {
		let a = PolyPoint {
			x: -1e35,
			y: -9e20,
			color: 0x40c0ff,
			alpha: 1.0,
		};
		let b = PolyPoint {
			x: 1e35,
			y: 9e20,
			color: 0x40c0ff,
			alpha: 1.0,
		};
		let mut fonts = Fonts::empty_for_test();
		let bg = 0x101418;
		let mut fwd_alpha = vec![bg; 4 * 4];
		Canvas::new(&mut fwd_alpha, 4, 1., &mut fonts)
			.unwrap()
			.polyline_alpha(&[a, b], 2., false);
		let mut rev_alpha = vec![bg; 4 * 4];
		Canvas::new(&mut rev_alpha, 4, 1., &mut fonts)
			.unwrap()
			.polyline_alpha(&[b, a], 2., false);
		assert_ne!(fwd_alpha[0], bg, "alpha pixel (0,0) must not cancel out");
		assert_eq!(fwd_alpha, rev_alpha);

		let mut fwd_add = vec![bg; 4 * 4];
		Canvas::new(&mut fwd_add, 4, 1., &mut fonts)
			.unwrap()
			.polyline_additive(&[a, b], 2., 1.0, false);
		let mut rev_add = vec![bg; 4 * 4];
		Canvas::new(&mut rev_add, 4, 1., &mut fonts)
			.unwrap()
			.polyline_additive(&[b, a], 2., 1.0, false);
		assert_ne!(fwd_add[0], bg, "additive pixel (0,0) must not cancel out");
		assert_eq!(fwd_add, rev_add);
	}

	#[test]
	fn polyline_scanline_matches_bruteforce_oracle() {
		let bg = 0x0b1018;
		let smooth: Vec<PolyPoint> = (0..48)
			.map(|i| {
				let t = i as f32 / 47.;
				PolyPoint {
					x: 6. + t * 68.,
					y: 30. + 22. * (t * std::f32::consts::TAU * 2.5).sin(),
					color: (((60. + 180. * t) as u32) << 16) | (((220. - 100. * t) as u32) << 8) | 0xff,
					alpha: 0.3 + 0.7 * (t * std::f32::consts::PI).sin(),
				}
			})
			.collect();
		let degenerate = [
			PolyPoint {
				x: 10.,
				y: 10.,
				color: 0xff4040,
				alpha: 1.,
			},
			PolyPoint {
				x: 10.,
				y: 10.,
				color: 0x40ff40,
				alpha: 0.8,
			},
			PolyPoint {
				x: 40.,
				y: 10.,
				color: 0x4040ff,
				alpha: 0.9,
			},
			PolyPoint {
				x: 40.,
				y: 40.,
				color: 0xffff40,
				alpha: 0.7,
			},
			PolyPoint {
				x: 15.,
				y: 35.,
				color: 0x40ffff,
				alpha: 1.,
			},
		];
		let mut state: u64 = 0x1234_5678_9abc_def0;
		let mut next_f32 = || -> f32 {
			state ^= state << 13;
			state ^= state >> 7;
			state ^= state << 17;
			(state >> 40) as f32 / ((1u64 << 24) as f32)
		};
		let chaotic: Vec<PolyPoint> = (0..60)
			.map(|_| PolyPoint {
				x: 4. + next_f32() * 72.,
				y: 4. + next_f32() * 52.,
				color: (((next_f32() * 255.) as u32) << 16) | (((next_f32() * 255.) as u32) << 8) | ((next_f32() * 255.) as u32),
				alpha: 0.25 + 0.75 * next_f32(),
			})
			.collect();
		let cases: &[(&str, &[PolyPoint], bool)] = &[
			("smooth_open", &smooth, false),
			("smooth_closed", &smooth, true),
			("degenerate_open", &degenerate, false),
			("degenerate_closed", &degenerate, true),
			("chaotic_open", &chaotic, false),
			("chaotic_closed", &chaotic, true),
		];
		let mut fonts = empty_fonts();
		for scale in [1.0_f32, 1.25, 1.5, 1.75, 2.0] {
			let w = (80. * scale).ceil() as usize;
			let h = (60. * scale).ceil() as usize;
			let clip_bounds = area(11.3, 8.7, 51.4, 39.2);
			let clips = [None, Some(clip_bounds)];
			for &(name, pts, closed) in cases {
				for &clip_opt in &clips {
					let (l, t, r, bt) = match clip_opt {
						Some(b) => (
							((b.x * scale).round() as usize).min(w),
							((b.y * scale).round() as usize).min(h),
							((b.right() * scale).round() as usize).min(w),
							((b.bottom() * scale).round() as usize).min(h),
						),
						None => (0, 0, w, h),
					};
					// polyline_alpha
					let mut got_a = vec![bg; w * h];
					let mut exp_a = vec![bg; w * h];
					{
						let mut c = Canvas::new(&mut got_a, w, scale, &mut fonts).unwrap();
						if let Some(cb) = clip_opt {
							c.clipped(cb, |c| c.polyline_alpha(pts, 2.2, closed)).unwrap();
						} else {
							c.polyline_alpha(pts, 2.2, closed);
						}
					}
					ref_polyline_alpha(&mut exp_a, w, scale, [l, t, r, bt], pts, 2.2, closed);
					for i in 0..w * h {
						assert!(
							max_channel_diff(got_a[i], exp_a[i]) <= 1,
							"alpha {name} scale={scale} clip={clip_opt:?} px=({},{}) got={:#08x} exp={:#08x}",
							i % w,
							i / w,
							got_a[i],
							exp_a[i]
						);
					}

					// polyline_additive
					let mut got_d = vec![bg; w * h];
					let mut exp_d = vec![bg; w * h];
					{
						let mut c = Canvas::new(&mut got_d, w, scale, &mut fonts).unwrap();
						if let Some(cb) = clip_opt {
							c.clipped(cb, |c| c.polyline_additive(pts, 4.5, 0.9, closed)).unwrap();
						} else {
							c.polyline_additive(pts, 4.5, 0.9, closed);
						}
					}
					ref_polyline_additive(&mut exp_d, w, scale, [l, t, r, bt], pts, 4.5, 0.9, closed);
					for i in 0..w * h {
						assert!(
							max_channel_diff(got_d[i], exp_d[i]) <= 1,
							"add {name} scale={scale} clip={clip_opt:?} px=({},{}) got={:#08x} exp={:#08x}",
							i % w,
							i / w,
							got_d[i],
							exp_d[i]
						);
					}
				}
			}
		}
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

	/// Every sample against every edge: the definition of the coverage.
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

	#[test]
	fn polygon_alpha_equals_every_sample_against_every_edge() {
		let mut seed = 0x2545_f491_u32;
		let mut next = move |max: f32| {
			seed ^= seed << 13;
			seed ^= seed >> 17;
			seed ^= seed << 5;
			(seed % 100_000) as f32 / 100_000. * max
		};
		let (w, h) = (90_usize, 60_usize);
		for scale in [1., 1.25, 1.5, 2.] {
			for round in 0..60 {
				let far = if round % 5 == 0 { 1e6 } else { 1. };
				let mut shape: Vec<_> = (0..3 + round % 40)
					.map(|_| [(next(140.) - 25.) * far, (next(100.) - 20.) * far])
					.collect();
				if round % 3 == 0 {
					// Pixel edges, samples and level edges hit the comparisons exactly.
					shape.iter_mut().flatten().for_each(|v| *v = (*v * 8.).round() / 8.);
				}
				let clip = area(4., 3., 38., 24.);
				let bg: Vec<u32> = (0..w * h).map(|i| (i as u32).wrapping_mul(0x010307) & 0xffffff).collect();
				let mut fast = bg.clone();
				let mut fonts = empty_fonts();
				let mut c = Canvas::new(&mut fast, w, scale, &mut fonts).unwrap();
				let [l, t, r, b] = c.clip_bounds(clip);
				c.clipped(clip, |c| c.polygon_alpha(&shape, 0x3399cc, 0.8)).unwrap();
				for y in 0..h {
					for x in 0..w {
						let mut n = 0;
						for (sx, sy) in SAMPLES.iter().flat_map(|x| SAMPLES.map(|y| (*x, y))) {
							let at = |v: usize, s: f32| (v as f32 + s) * (1. / scale);
							n += u32::from(inside_even_odd(&shape, at(x, sx), at(y, sy)));
						}
						let inside = (l..r).contains(&x) && (t..b).contains(&y);
						let i = y * w + x;
						let want = if inside && n > 0 {
							blend(bg[i], 0x3399cc, n as f32 / 16. * 0.8)
						} else {
							bg[i]
						};
						assert_eq!(fast[i], want, "scale {scale} round {round} at {x},{y}");
					}
				}
			}
		}
	}
	/// By hand: cargo test --release --all-features polygon_cost -- --ignored --nocapture
	#[test]
	#[ignore = "measurement"]
	fn polygon_cost() {
		let mut shape: Vec<_> = (0..64).map(|i| [i as f32 * 16., 200. + (i as f32 * 0.7).sin() * 90.]).collect();
		shape.extend([[1010., 600.], [0., 600.]]);
		let mut out = vec![0; 2048 * 1200];
		let mut fonts = empty_fonts();
		let mut c = Canvas::new(&mut out, 2048, 2., &mut fonts).unwrap();
		let start = std::time::Instant::now();
		for _ in 0..20 {
			c.polygon_alpha(&shape, 0x335577, 0.8);
		}
		println!("polygon {:.2} ms", start.elapsed().as_secs_f32() * 50.);
		let start = std::time::Instant::now();
		let mut n = 0;
		for y in 0..1200 {
			for x in 0..2020 {
				for (sx, sy) in SAMPLES.iter().flat_map(|x| SAMPLES.map(|y| (*x, y))) {
					n += u32::from(inside_even_odd(&shape, (x as f32 + sx) * 0.5, (y as f32 + sy) * 0.5));
				}
			}
		}
		println!(
			"every sample against every edge {:.2} ms ({n})",
			start.elapsed().as_secs_f32() * 1000.
		);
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

	#[test]
	fn all_primitives_match_partial_repaint_across_five_scales() {
		let bg = 0x0c1118;
		let poly = [
			PolyPoint {
				x: 10.,
				y: 52.,
				color: 0x4fd6c4,
				alpha: 0.9,
			},
			PolyPoint {
				x: 42.,
				y: 26.,
				color: 0xffd060,
				alpha: 0.85,
			},
			PolyPoint {
				x: 78.,
				y: 56.,
				color: 0xff6b8b,
				alpha: 0.75,
			},
			PolyPoint {
				x: 108.,
				y: 28.,
				color: 0x6ea8ff,
				alpha: 0.95,
			},
		];
		let star = [
			[60., 16.],
			[66., 32.],
			[82., 34.],
			[70., 44.],
			[74., 60.],
			[60., 51.],
			[46., 60.],
			[50., 44.],
			[38., 34.],
			[54., 32.],
		];
		let draw_scene = |c: &mut Canvas<'_>| {
			c.rect(area(6., 6., 40., 28.), 6., 0x1c2838, 0.);
			c.rect_gradient(area(52., 8., 60., 22.), 5., 0x223344, 0x3a5a78, 45., 0.9);
			c.circle(24., 46., 14., 0x3f88c5, 0.85, 0.);
			c.rect_radii_alpha(area(12., 12., 36., 24.), [0., 10., 4., 10.], 0x26384d, 0.9, 0.);
			c.rect_radii_alpha(area(12., 12., 36., 24.), [0., 10., 4., 10.], 0x6fe4cc, 1., 1.5);
			c.rect_radii_gradient(area(54., 14., 54., 30.), [12., 0., 12., 4.], 0x182538, 0x456080, 135., 0.85);
			c.glow_radii(area(20., 22., 30., 18.), [4., 8., 2., 6.], 8., 0x6fe4cc, 0.45);
			c.radial_gradient(64., 42., 34., 22., 0x3090ff, 0.5, 0x102030, 0.);
			c.polygon_alpha(&star, 0xffc857, 0.55);
			c.polyline_alpha(&poly, 2.5, false);
			c.polyline_additive(&poly, 6., 0.8, true);
			c.glow_disc_additive(78., 56., 14., 0xff80a0, 0.9);
		};
		let clips = [
			area(0., 0., 48., 40.),
			area(31.3, 19.7, 51.4, 34.6),
			area(64., 28., 46., 38.),
			area(14.5, 36.2, 60., 28.),
		];
		let mut fonts = empty_fonts();
		for scale in [1.0_f32, 1.25, 1.5, 1.75, 2.0] {
			let w = (120. * scale).ceil() as usize;
			let h = (80. * scale).ceil() as usize;
			let mut full = vec![bg; w * h];
			{
				let mut c = Canvas::new(&mut full, w, scale, &mut fonts).unwrap();
				draw_scene(&mut c);
			}
			for clip in clips {
				let mut partial = vec![bg; w * h];
				{
					let mut c = Canvas::new(&mut partial, w, scale, &mut fonts).unwrap();
					c.clipped(clip, |c| draw_scene(c)).unwrap();
				}
				let l = ((clip.x * scale).round() as usize).min(w);
				let t = ((clip.y * scale).round() as usize).min(h);
				let r = ((clip.right() * scale).round() as usize).min(w);
				let bt = ((clip.bottom() * scale).round() as usize).min(h);
				for y in 0..h {
					for x in 0..w {
						let expected = if x >= l && x < r && y >= t && y < bt { full[y * w + x] } else { bg };
						assert_eq!(partial[y * w + x], expected, "scale {scale} clip {clip:?} mismatch at ({x},{y})");
					}
				}
			}
		}
	}
}
