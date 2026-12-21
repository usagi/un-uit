//! CPU renderer for horizontal, left-to-right text. Use a shaping backend
//! for contextual scripts. The host supplies fonts and a packed RGB surface.
//!
//! ```
//! use unuit_field::{Form, Input, software::{Canvas, Fonts}};
//! # fn example(fonts: &mut Fonts) {
//! let mut form = Form::declare([
//!     Input::new(1, "Name").required("Enter a name"),
//!     Input::new(2, "Folder").description("Local path"),
//! ]).unwrap();
//! let mut pixels = vec![0xf4f6fa; 400 * 220];
//! let mut target = Canvas::new(&mut pixels, 400, 1., fonts).unwrap();
//! let mut fields = Vec::new();
//! form.paint(unuit::area(20., 16., 360., 190.), Default::default(),
//!            &mut target, |p| fields.push(p)).unwrap();
//! // Retain these placements until the next paint.
//! assert_eq!(fields.len(), 2);
//! # }
//! ```
use crate::{
	Error, Mode, Plan,
	standard::{Prepared, Surface},
};
pub use ab_glyph::FontArc;
use ab_glyph::{Font, ScaleFont, point};
use std::{collections::VecDeque, sync::Arc};
use unuit::Bounds;

mod picture;
/// Borrowed top-down 0x00RRGGBB pixels. Stride is in pixels.
#[derive(Clone, Copy)]
pub struct Rgb<'a> {
	pixels: &'a [u32],
	width: usize,
	height: usize,
	stride: usize,
}
impl<'a> Rgb<'a> {
	pub fn new(pixels: &'a [u32], width: usize, height: usize, stride: usize) -> Result<Self, Error> {
		if width == 0
			|| height == 0
			|| stride < width
			|| (height - 1)
				.checked_mul(stride)
				.and_then(|n| n.checked_add(width))
				.is_none_or(|len| len > pixels.len())
		{
			return Err(Error::InvalidMetric);
		}
		Ok(Self {
			pixels,
			width,
			height,
			stride,
		})
	}
	pub fn crop(self, [x, y, w, h]: [usize; 4]) -> Result<Self, Error> {
		if w == 0 || h == 0 || x.checked_add(w).is_none_or(|r| r > self.width) || y.checked_add(h).is_none_or(|r| r > self.height) {
			return Err(Error::InvalidMetric);
		}
		Self::new(&self.pixels[y * self.stride + x..], w, h, self.stride)
	}
}
impl Canvas<'_> {
	/// Copy a source crop to a physical pixel origin without resampling. Negative
	/// origins are allowed; the active damage clip and surface bounds still apply.
	pub fn blit_pixels(&mut self, src: Rgb<'_>, [x, y]: [i32; 2]) {
		let [l, t, r, b] = self.scissor;
		let left = l.max(x.max(0) as usize);
		let top = t.max(y.max(0) as usize);
		let right = r.min(src.width.saturating_add_signed(x as isize));
		let bottom = b.min(src.height.saturating_add_signed(y as isize));
		if left >= right {
			return;
		}
		let offset = (left as i64 - x as i64) as usize;
		for j in top..bottom {
			let base = (j as i64 - y as i64) as usize * src.stride + offset;
			let out = &mut self.pixels[j * self.width + left..j * self.width + right];
			for (d, p) in out.iter_mut().zip(&src.pixels[base..]) {
				*d = *p & 0xffffff
			}
		}
	}
	/// Nearest-neighbour copy. Source sampling stays anchored to the unclipped destination.
	pub fn blit(&mut self, src: Rgb<'_>, dst: Bounds, opacity: u8) -> Result<(), Error> {
		let edge = |n: f32| (n * self.scale).round();
		let [x, y, end, bottom] = [dst.x, dst.y, dst.right(), dst.bottom()].map(edge);
		if dst.w <= 0. || dst.h <= 0. || ![x, y, end, bottom].iter().all(|v| v.is_finite() && v.abs() <= i32::MAX as f32) {
			return Err(Error::InvalidMetric);
		}
		let [l, t, r, b] = self.clip(dst);
		if opacity == 0 || l >= r || t >= b {
			return Ok(());
		}
		let sample = |i: usize, start: f32, extent: f32, len: usize| {
			(((i as f64 + 0.5 - start as f64) * len as f64 / extent as f64) as usize).min(len - 1)
		};
		let alpha = opacity as f32 / 255.;
		for j in t..b {
			let first = sample(j, y, bottom - y, src.height) * src.stride;
			let row = &src.pixels[first..first + src.width];
			let out = &mut self.pixels[j * self.width + l..j * self.width + r];
			if opacity == 255 && end - x == src.width as f32 {
				let start = (l as i64 - x as i64) as usize;
				for (d, v) in out.iter_mut().zip(&row[start..]) {
					*d = *v & 0xffffff
				}
			} else {
				for (i, d) in out.iter_mut().enumerate() {
					let v = row[sample(i + l, x, end - x, src.width)] & 0xffffff;
					*d = if opacity == 255 { v } else { blend(*d, v, alpha) }
				}
			}
		}
		Ok(())
	}
}
#[cfg(test)]
#[test]
fn rgb_crop_scale_and_clip() {
	let pixels = [0, 0xff123456, 2, 77, 0, 3, 4];
	assert!(Rgb::new(&pixels, 3, 3, 4).is_err());
	assert!(Rgb::new(&pixels, 3, usize::MAX, 4).is_err());
	let image = Rgb::new(&pixels, 3, 2, 4).unwrap().crop([1, 0, 2, 2]).unwrap();
	assert!(image.crop([usize::MAX, 0, 1, 1]).is_err());
	let mut out = [0; 16];
	let mut fonts = Fonts {
		faces: vec![],
		digit_em: None,
		runs: VecDeque::new(),
	};
	let mut c = Canvas::new(&mut out, 4, 2., &mut fonts).unwrap();
	c.clipped(unuit::area(0.5, 0., 1., 2.), |c| c.blit(image, unuit::area(0., 0., 2., 2.), 255))
		.unwrap()
		.unwrap();
	c.blit_pixels(image, [-1, 0]);
	c.blit(image, unuit::area(1., 1., 1., 1.), 128).unwrap();
	#[cfg(feature = "live")]
	{
		let b = unuit::area(0.5, 0., 1., 1.);
		assert!(c.snapshot_rgb(b).is_none());
		c.clipped(b, |c| {
			assert_eq!(c.snapshot_rgb(b), Some((2, vec![0x123456, 2, 0x123456, 2])));
			assert!(c.snapshot_rgb(unuit::area(0., 0., 2., 2.)).is_none())
		})
		.unwrap()
	}
	assert_eq!(out[..8], [2, 0x123456, 2, 0, 4, 0x123456, 2, 0]);
	assert_eq!(out[9], 3);
	assert_eq!(out[10], blend(4, 0x123456, 128. / 255.));
}

#[cfg(feature = "shaping")]
pub use picture::{PositionedGlyph, ShapedLine, ShapedParagraph};
pub struct Run {
	plan: Plan,
	size: f32,
	height: f32,
	mode: Mode,
}
impl Prepared for Run {
	fn plan(&self) -> &Plan {
		&self.plan
	}
}
/// Retain per window. Up to 32 recent runs, including input, are cached.
/// Clear on context changes. Keep sensitive text out of this cache.
pub struct Fonts {
	faces: Vec<FontArc>,
	digit_em: Option<f32>,
	runs: VecDeque<Arc<Run>>,
}
impl Fonts {
	#[cfg(all(test, feature = "shell"))]
	pub(crate) fn shapes_only() -> Self {
		Self {
			faces: Vec::new(),
			digit_em: None,
			runs: VecDeque::new(),
		}
	}
	pub fn new(primary: FontArc) -> Self {
		Self {
			faces: vec![primary],
			digit_em: None,
			runs: VecDeque::new(),
		}
	}
	pub fn add_fallback(&mut self, font: FontArc) {
		self.faces.push(font);
		if self.digit_em.is_some() {
			self.tabular_digits(true);
		}
		self.clear();
	}
	/// Return the first uncovered visible character, without substituting it.
	pub fn missing(&self, text: &str) -> Option<char> {
		text.chars()
			.find(|&c| !c.is_control() && self.faces.iter().all(|f| f.glyph_id(c).0 == 0))
	}
	/// Align ASCII digits even in a proportional font. Metrics and drawing
	/// use the same advance. Invalidate previously painted placements on change.
	pub fn tabular_digits(&mut self, on: bool) {
		self.digit_em = on.then(|| {
			('0'..='9')
				.map(|ch| {
					let f = self.face(ch, 1.);
					f.h_advance(f.glyph_id(ch))
				})
				.fold(0., f32::max)
		});
		self.clear();
	}
	fn advance(&self, ch: char, size: f32, natural: f32) -> f32 {
		if ch.is_ascii_digit()
			&& let Some(w) = self.digit_em
		{
			w * size
		} else {
			natural
		}
	}
	pub fn clear(&mut self) {
		self.runs.clear();
	}
	fn face(&self, c: char, size: f32) -> ab_glyph::PxScaleFont<&FontArc> {
		let f = self.faces.iter().find(|f| f.glyph_id(c).0 != 0).unwrap_or(&self.faces[0]);
		f.as_scaled(size * f.height_unscaled() / f.units_per_em().unwrap_or(f.height_unscaled()))
	}
}
pub struct Canvas<'a> {
	pixels: &'a mut [u32],
	scissor: [usize; 4],
	width: usize,
	scale: f32,
	fonts: &'a mut Fonts,
}
impl<'a> Canvas<'a> {
	/// Width is in physical pixels. Logical units are multiplied by scale.
	pub fn new(pixels: &'a mut [u32], width: usize, scale: f32, fonts: &'a mut Fonts) -> Result<Self, Error> {
		if width == 0 || pixels.is_empty() || !pixels.len().is_multiple_of(width) || !scale.is_finite() || scale <= 0. {
			return Err(Error::InvalidMetric);
		}
		Ok(Self {
			scissor: [0, 0, width, pixels.len() / width],
			pixels,
			width,
			scale,
			fonts,
		})
	}
	/// Render at a relative pixel density using the same font cache and physical clip.
	/// Divide logical coordinates by the factor to keep the viewport stationary.
	#[cfg(feature = "shell")]
	pub fn scaled<R>(&mut self, factor: f32, draw: impl FnOnce(&mut Canvas<'_>) -> R) -> Result<R, Error> {
		let mut child = Canvas::new(self.pixels, self.width, self.scale * factor, self.fonts)?;
		child.scissor = self.scissor;
		Ok(draw(&mut child))
	}
	#[cfg(feature = "shell")]
	/// Current half-open physical clip [left, top, right, bottom].
	pub fn clip_pixels(&self) -> [usize; 4] {
		self.scissor
	}
	#[cfg(feature = "shell")]
	pub fn geometry(&self) -> (usize, usize, f32) {
		(self.width, self.pixels.len() / self.width, self.scale)
	}
	#[cfg(feature = "shell")]
	/// Physical half-open edges [left, top, right, bottom] before damage clipping.
	pub fn region(&self, b: Bounds) -> [usize; 4] {
		let (w, h, z) = self.geometry();
		let edge = |v: f32, max: usize| ((v * z).round() as usize).min(max);
		[edge(b.x, w), edge(b.y, h), edge(b.right(), w), edge(b.bottom(), h)]
	}
	#[cfg(feature = "shell")]
	/// Copy an explicitly approved, fully rendered view, never adjacent surfaces.
	/// Partial damage and off-canvas views yield None. Pixels may contain private
	/// information: only call on a surface whose contents are safe to share.
	#[cfg(feature = "live")]
	pub fn snapshot_rgb(&self, b: Bounds) -> Option<(usize, Vec<u32>)> {
		let raw = [b.x, b.y, b.right(), b.bottom()].map(|v| (v * self.scale).round());
		if raw.iter().any(|v| !v.is_finite() || *v < 0.) {
			return None;
		}
		let [x, y, r, d] = raw.map(|v| v as usize);
		if [x, y, r, d] != self.scissor || x >= r || y >= d || r - x > 4096 || d - y > 4096 || (r - x) * (d - y) > 4_194_304 {
			return None;
		}
		let mut data = Vec::with_capacity((r - x) * (d - y));
		for row in y..d {
			data.extend(
				self.pixels[row * self.width + x..row * self.width + r]
					.iter()
					.map(|pixel| pixel & 0xffffff),
			)
		}
		Some((r - x, data))
	}
	#[cfg(feature = "shell")]
	pub(crate) fn repaint<R>(&mut self, rect: [usize; 4], bg: u32, f: impl FnOnce(&mut Self) -> R) -> R {
		let old = self.scissor;
		let [l, t, r, b] = rect;
		self.scissor = [l.max(old[0]), t.max(old[1]), r.min(old[2]), b.min(old[3])];
		let [l, t, r, b] = self.scissor;
		if r > l {
			for y in t..b {
				self.pixels[y * self.width + l..y * self.width + r].fill(bg)
			}
		}
		let result = f(self);
		self.scissor = old;
		result
	}
	/// Darken the existing frame before painting a modal dialog.
	#[cfg(feature = "native")]
	pub(crate) fn shade(&mut self) {
		let [l, t, r, b] = self.scissor;
		if r <= l {
			return;
		}
		for y in t..b {
			for pixel in &mut self.pixels[y * self.width + l..y * self.width + r] {
				*pixel = blend(*pixel, 0x0b1425, 0.35);
			}
		}
	}
	fn clip(&self, b: Bounds) -> [usize; 4] {
		let edge = |p: f32| (p * self.scale).round() as usize;
		let height = self.pixels.len() / self.width;
		[
			edge(b.x).min(self.width).max(self.scissor[0]),
			edge(b.y).min(height).max(self.scissor[1]),
			edge(b.right()).min(self.scissor[2]),
			edge(b.bottom()).min(self.scissor[3]),
		]
	}
}
fn blend(bg: u32, fg: u32, a: f32) -> u32 {
	let n = (a.clamp(0., 1.) * 255.).round() as u32;
	let channel = |s: u32| ((((bg >> s) & 255) * (255 - n) + ((fg >> s) & 255) * n + 127) / 255) << s;
	channel(16) | channel(8) | channel(0)
}
impl Surface for Canvas<'_> {
	fn clipped<R>(&mut self, b: Bounds, draw: impl FnOnce(&mut Self) -> R) -> Result<R, Error> {
		let old = self.scissor;
		self.scissor = self.clip(b);
		let result = draw(self);
		self.scissor = old;
		Ok(result)
	}
	type Text = Arc<Run>;
	fn prepare(&mut self, text: &str, size: f32, height: f32, mode: Mode) -> Result<Self::Text, Error> {
		self.fonts.prepare(text, size, height, mode)
	}
	fn text(&mut self, b: Bounds, run: &Self::Text, ink: u32, scroll: f32) {
		let [l, t, r, bottom] = self.clip(b);
		let z = self.scale;
		for (i, line) in run.plan.lines().enumerate() {
			let y = b.y + (i as f32 + 0.5) * run.height;
			if y - run.height * 0.5 >= b.bottom() {
				break;
			}
			for (range, offset) in line.cells() {
				let mut x = (b.x + offset - scroll) * z;
				if x >= r as f32 {
					break;
				}
				for ch in run.plan.display()[range].chars() {
					let f = self.fonts.face(ch, run.size * z);
					let mut glyph = f.scaled_glyph(ch);
					let natural = f.h_advance(glyph.id);
					let advance = self.fonts.advance(ch, run.size * z, natural);
					glyph.position = point(
						(x + (advance - natural) * 0.5).round(),
						(y * z + (f.ascent() + f.descent()) * 0.5).round(),
					);
					x += advance;
					if let Some(outline) = f.outline_glyph(glyph) {
						if outline.px_bounds().max.x <= l as f32 {
							continue;
						}
						let origin = outline.px_bounds().min;
						outline.draw(|dx, dy, a| {
							let px = origin.x as i64 + dx as i64;
							let py = origin.y as i64 + dy as i64;
							if (l as i64..r as i64).contains(&px) && (t as i64..bottom as i64).contains(&py) {
								let pixel = &mut self.pixels[py as usize * self.width + px as usize];
								*pixel = blend(*pixel, ink, a);
							}
						});
					}
				}
			}
		}
	}
	fn rect(&mut self, b: Bounds, radius: f32, color: u32, stroke: f32) {
		let [l, t, r, bottom] = self.clip(b);
		if l >= r || t >= bottom {
			return;
		}
		let (cx, cy) = b.center();
		let rad = radius.min(b.w * 0.5).min(b.h * 0.5);
		// Keep the original coverage calculation around corners, outlines
		// and fractional edges. The interior needs no per-pixel distance.
		let margin = rad.max(stroke) + 1. / self.scale;
		let left = (((b.x + margin) * self.scale).ceil() as usize).clamp(l, r);
		let right = (((b.right() - margin) * self.scale).floor() as usize).clamp(left, r);
		for y in t..bottom {
			let dy = ((y as f32 + 0.5) / self.scale - cy).abs() - b.h * 0.5 + rad;
			let end = if dy - rad < -margin {
				if stroke <= 0. {
					self.pixels[y * self.width + left..y * self.width + right].fill(color & 0xffffff);
				}
				left
			} else {
				right
			};
			for x in (l..end).chain(right..r) {
				let dx = ((x as f32 + 0.5) / self.scale - cx).abs() - b.w * 0.5 + rad;
				let distance = dx.max(0.).hypot(dy.max(0.)) + dx.max(dy).min(0.) - rad;
				let d = if stroke > 0. { distance.max(-stroke - distance) } else { distance };
				if d * self.scale < 0.5 {
					let p = &mut self.pixels[y * self.width + x];
					*p = blend(*p, color, 0.5 - d * self.scale);
				}
			}
		}
	}
}

impl Fonts {
	pub(crate) fn prepare(&mut self, text: &str, size: f32, height: f32, mode: Mode) -> Result<Arc<Run>, Error> {
		if let Some(hit) = self
			.runs
			.iter()
			.find(|r| r.size == size && r.height == height && r.mode == mode && r.plan.original() == text)
		{
			return Ok(hit.clone());
		}
		let plan = Plan::new(text, mode, |s| {
			s.chars()
				.map(|c| {
					let face = self.face(c, size);
					self.advance(c, size, face.h_advance(face.glyph_id(c)))
				})
				.sum()
		})?;
		let run = Arc::new(Run { plan, size, height, mode });
		if self.runs.len() == 32 {
			self.runs.pop_front();
		}
		self.runs.push_back(run.clone());
		Ok(run)
	}
}
