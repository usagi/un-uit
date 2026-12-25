//! Pure-Rust CPU 2D renderer, font management, expressive primitives, and
//! cross-platform color emoji for UNUIT.
//!
//! ```
//! use unuit_canvas::{Canvas, Fonts, Mode, Surface};
//! let mut fonts = Fonts::empty();
//! let mut pixels = vec![0x101820; 64 * 32];
//! let mut canvas = Canvas::new(&mut pixels, 64, 1., &mut fonts).unwrap();
//! canvas.rect(unuit::area(4., 4., 24., 24.), 4., 0x8dd9cd, 0.);
//! assert_eq!(pixels[10 * 64 + 10], 0x8dd9cd);
//! ```
#![forbid(unsafe_code)]
pub use ab_glyph::FontArc;
use ab_glyph::{Font, ScaleFont, point};
use std::{collections::VecDeque, sync::Arc};
use unuit::Bounds;
pub use unuit_line::{Error, Mode, Plan};

pub trait Prepared {
	fn plan(&self) -> &Plan;
}
impl Prepared for Plan {
	fn plan(&self) -> &Plan {
		self
	}
}
impl<T: Prepared> Prepared for Arc<T> {
	fn plan(&self) -> &Plan {
		self.as_ref().plan()
	}
}

/// All dimensions are logical. RGB colors are 0x00RRGGBB. Prepared runs may
/// be shared cache handles. Clip text to the viewport after applying scroll.
pub trait Surface {
	type Text: Prepared;
	/// Intersect with the current clip, restoring it on return. Required only
	/// for scrollable content. Do not silently draw outside an unsupported clip.
	fn clipped<R>(&mut self, _: Bounds, _draw: impl FnOnce(&mut Self) -> R) -> Result<R, Error>
	where
		Self: Sized,
	{
		Err(Error::InvalidMetric)
	}
	fn prepare(&mut self, text: &str, size: f32, height: f32, mode: Mode) -> Result<Self::Text, Error>;
	fn text(&mut self, viewport: Bounds, run: &Self::Text, color: u32, scroll: f32);
	/// Zero stroke fills the shape. Other strokes are inside the rectangle.
	fn rect(&mut self, bounds: Bounds, radius: f32, color: u32, stroke: f32);
}

#[cfg(feature = "color-emoji")]
mod color_emoji;
#[cfg(feature = "color-emoji")]
pub use color_emoji::ColorEmojiStatus;
#[cfg(feature = "expressive")]
mod expressive;
#[cfg(feature = "expressive")]
pub use expressive::PolyPoint;
#[cfg(feature = "shaping")]
mod shaping;
#[cfg(feature = "shaping")]
pub use shaping::{PositionedGlyph, ShapedLine, ShapedParagraph};
#[cfg(feature = "system-fonts")]
mod system_fonts;
/// Snap shared edges once at the host boundary. Keep layout in logical units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PixelGrid(f32);
impl PixelGrid {
	pub fn new(scale: f32) -> Option<Self> {
		(scale.is_finite() && scale > 0.).then_some(Self(scale))
	}
	/// Use the result for both painting and hit testing. Never round widths independently.
	pub fn snap(self, b: Bounds) -> Bounds {
		let edge = |x: f32| (x * self.0).round() / self.0;
		let x = edge(b.x);
		let y = edge(b.y);
		unuit::area(x, y, (edge(b.right()) - x).max(0.), (edge(b.bottom()) - y).max(0.))
	}
}
#[test]
fn pixel_grid_snaps_shared_edges_without_drift() {
	assert!(PixelGrid::new(0.).is_none());
	assert!(PixelGrid::new(-1.).is_none());
	assert!(PixelGrid::new(f32::NAN).is_none());
	for scale in [1.25, 1.5, 1.75, 2.] {
		let g = PixelGrid::new(scale).unwrap();
		let total = unuit::area(0., 0., 401., 100.);
		let a = g.snap(unuit::area(0., 0., 401. / 3., 100.));
		let b = g.snap(unuit::area(401. / 3., 0., 401. * 2. / 3., 100.));
		assert_eq!(a.right(), b.x, "shared edge must match at scale {scale}");
		assert!((b.right() - total.right()).abs() < 1. / scale + 1e-4);
	}
}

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
	let mut fonts = Fonts::empty_for_test();
	let mut c = Canvas::new(&mut out, 4, 2., &mut fonts).unwrap();
	c.clipped(unuit::area(0.5, 0., 1., 2.), |c| c.blit(image, unuit::area(0., 0., 2., 2.), 255))
		.unwrap()
		.unwrap();
	c.blit_pixels(image, [-1, 0]);
	c.blit(image, unuit::area(1., 1., 1., 1.), 128).unwrap();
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

#[cfg(test)]
#[test]
fn expressive_primitives_blend_clip_and_validate() {
	assert_eq!(mix_rgb(0x000000, 0xff8040, 0.), 0x000000);
	assert_eq!(mix_rgb(0x000000, 0xff8040, 1.), 0xff8040);
	assert_eq!(mix_rgb(0x000000, 0xff0000, 0.5), 0x800000);
	assert_eq!(mix_rgb(0x102030, 0x405060, -2.), 0x102030);
	assert_eq!(mix_rgb(0x102030, 0x405060, 2.), 0x405060);

	let mut out = vec![0u32; 20 * 20];
	let mut fonts = Fonts::empty_for_test();
	let mut c = Canvas::new(&mut out, 20, 1., &mut fonts).unwrap();
	c.fill_bg(0x101010);
	assert!(c.pixels.iter().all(|&p| p == 0x101010));

	// Alpha rect fill + scissor clipping.
	c.clipped(unuit::area(2., 2., 4., 4.), |c| {
		c.rect_alpha(unuit::area(0., 0., 10., 10.), 0., 0xffffff, 0.5, 0.);
	})
	.unwrap();
	assert_eq!(c.pixels[0], 0x101010);
	assert_eq!(c.pixels[3 * 20 + 3], blend(0x101010, 0xffffff, 0.5));
	assert_eq!(c.pixels[8 * 20 + 8], 0x101010);

	// Horizontal gradient progresses from black to red.
	c.rect_gradient(unuit::area(0., 10., 20., 4.), 0., 0x000000, 0xff0000, 0., 1.);
	let left_r = (c.pixels[12 * 20 + 1] >> 16) & 255;
	let right_r = (c.pixels[12 * 20 + 18] >> 16) & 255;
	assert!(right_r > left_r + 120);

	// Outer glow tints just outside rect while leaving inside untouched.
	c.fill_bg(0x000000);
	c.glow(unuit::area(8., 8., 4., 4.), 0., 4., 0x00ff00, 0.5);
	assert_eq!(c.pixels[9 * 20 + 9], 0x000000);
	assert!((c.pixels[9 * 20 + 7] >> 8) & 255 > 0);
	assert_eq!(c.pixels[0], 0x000000);

	// Circle and line touch expected centers.
	c.fill_bg(0x000000);
	c.circle(10., 10., 3., 0x0000ff, 1., 0.);
	assert_eq!(c.pixels[10 * 20 + 10], 0x0000ff);
	c.line(0., 18., 19., 18., 2., 0xff00ff, 1.);
	assert_eq!(c.pixels[18 * 20 + 10], 0xff00ff);

	// RGBA blit alpha handling and invalid input checks.
	let rgba = [255, 0, 0, 255, 0, 255, 0, 0, 0, 0, 255, 128, 255, 255, 255, 255];
	c.fill_bg(0x000000);
	c.blit_rgba(&rgba, 2, 2, unuit::area(2., 2., 4., 4.), 255).unwrap();
	assert!((c.pixels[2 * 20 + 2] >> 16) & 255 > 200);
	assert_eq!(c.pixels[2 * 20 + 5], 0x000000);
	assert!(c.blit_rgba(&rgba, 0, 2, unuit::area(0., 0., 2., 2.), 255).is_err());
	assert!(c.blit_rgba(&rgba[..4], 2, 2, unuit::area(0., 0., 2., 2.), 255).is_err());
	assert!(c.blit_rgba(&rgba, 2, 2, unuit::area(0., 0., 0., 2.), 255).is_err());
}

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
#[cfg(feature = "color-emoji")]
enum GlyphSource {
	Outline(usize, u16),
	Bitmap(usize, u16),
}

/// Retain per window. Up to 32 recent runs, including input, are cached.
/// Clear on context changes. Keep sensitive text out of this cache.
pub struct Fonts {
	faces: Vec<FontArc>,
	#[cfg(feature = "color-emoji")]
	color_tables: Vec<Option<color_emoji::ColrTable>>,
	#[cfg(feature = "color-emoji")]
	bitmap_faces: Vec<color_emoji::BitmapEmojiFace>,
	digit_em: Option<f32>,
	runs: VecDeque<Arc<Run>>,
	#[cfg(feature = "expressive")]
	pub(crate) poly_scratch: expressive::PolyScratch,
}
impl Fonts {
	/// Create an empty font set for shape-only rendering or tests.
	pub fn empty() -> Self {
		Self {
			faces: Vec::new(),
			#[cfg(feature = "color-emoji")]
			color_tables: Vec::new(),
			#[cfg(feature = "color-emoji")]
			bitmap_faces: Vec::new(),
			digit_em: None,
			runs: VecDeque::new(),
			#[cfg(feature = "expressive")]
			poly_scratch: expressive::PolyScratch::default(),
		}
	}
	#[cfg(test)]
	pub(crate) fn empty_for_test() -> Self {
		Self::empty()
	}
	/// Loaded outline faces in fallback priority order.
	pub fn faces(&self) -> &[FontArc] {
		&self.faces
	}
	/// Scaled face selected for `c` at `size` physical pixels.
	pub fn scaled_face_for(&self, c: char, size: f32) -> ab_glyph::PxScaleFont<&FontArc> {
		self.face(c, size)
	}
	/// Effective advance for `ch`, honoring `tabular_digits` for ASCII digits.
	pub fn char_advance(&self, ch: char, size: f32, natural: f32) -> f32 {
		self.advance(ch, size, natural)
	}
	pub fn new(primary: FontArc) -> Self {
		Self {
			faces: vec![primary],
			#[cfg(feature = "color-emoji")]
			color_tables: vec![None],
			#[cfg(feature = "color-emoji")]
			bitmap_faces: Vec::new(),
			digit_em: None,
			runs: VecDeque::new(),
			#[cfg(feature = "expressive")]
			poly_scratch: expressive::PolyScratch::default(),
		}
	}
	pub fn add_fallback(&mut self, font: FontArc) {
		self.faces.push(font);
		#[cfg(feature = "color-emoji")]
		self.color_tables.push(None);
		if self.digit_em.is_some() {
			self.tabular_digits(true);
		}
		self.clear();
	}
	/// Register a fallback font from raw SFNT/TTC bytes, enabling `COLR` v0 + `CPAL`
	/// vector color emoji or `CBDT`/`CBLC`/`sbix` PNG bitmap color emoji if present.
	#[cfg(feature = "color-emoji")]
	pub fn add_color_fallback(&mut self, data: Vec<u8>, index: u32) -> std::io::Result<()> {
		if let Some(colr) = color_emoji::ColrTable::parse(&data, index) {
			let font = ab_glyph::FontVec::try_from_vec_and_index(data, index)
				.map(FontArc::from)
				.map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "Unreadable color font"))?;
			self.faces.push(font);
			self.color_tables.push(Some(colr));
		} else if color_emoji::BitmapEmojiFace::has_bitmap_table(&data, index) {
			let face = color_emoji::BitmapEmojiFace::parse(data, index)
				.ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "Unreadable bitmap emoji font"))?;
			self.bitmap_faces.push(face);
		} else {
			let font = ab_glyph::FontVec::try_from_vec_and_index(data, index)
				.map(FontArc::from)
				.map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "Unreadable color font"))?;
			self.faces.push(font);
			self.color_tables.push(None);
		}
		if self.digit_em.is_some() {
			self.tabular_digits(true);
		}
		self.clear();
		Ok(())
	}
	/// Report which color emoji capabilities are currently active in this font set.
	///
	/// Useful after `Fonts::system` (where missing OS emoji fonts are non-fatal) to
	/// distinguish active vector/bitmap emoji support from monochrome fallback.
	#[cfg(feature = "color-emoji")]
	pub fn color_emoji_status(&self) -> ColorEmojiStatus {
		let colr = self.color_tables.iter().any(Option::is_some);
		let bitmap = !self.bitmap_faces.is_empty();
		let ligatures = self.color_tables.iter().flatten().any(color_emoji::ColrTable::has_ligatures)
			|| self.bitmap_faces.iter().any(color_emoji::BitmapEmojiFace::has_ligatures);
		ColorEmojiStatus { colr, bitmap, ligatures }
	}
	#[cfg(all(feature = "color-emoji", feature = "system-fonts"))]
	pub(crate) fn has_color_emoji(&self) -> bool {
		self.color_tables.iter().any(Option::is_some) || !self.bitmap_faces.is_empty()
	}
	#[cfg(all(feature = "color-emoji", feature = "system-fonts"))]
	pub(crate) fn has_color_emoji_bytes(data: &[u8], index: u32) -> bool {
		color_emoji::ColrTable::parse(data, index).is_some() || color_emoji::BitmapEmojiFace::has_bitmap_table(data, index)
	}
	/// Return the first uncovered visible character, without substituting it.
	pub fn missing(&self, text: &str) -> Option<char> {
		#[cfg(not(feature = "color-emoji"))]
		{
			text.chars()
				.find(|&c| !c.is_control() && self.faces.iter().all(|f| f.glyph_id(c).0 == 0))
		}
		#[cfg(feature = "color-emoji")]
		{
			let mut iter = text.char_indices().peekable();
			while let Some((i, c)) = iter.next() {
				if c.is_control() || color_emoji::is_ignored_emoji_format(c) {
					continue;
				}
				// Regional indicator pair (country flag ligature).
				if ('\u{1f1e6}'..='\u{1f1ff}').contains(&c)
					&& let Some(&(ni, nc)) = iter.peek()
					&& ('\u{1f1e6}'..='\u{1f1ff}').contains(&nc)
				{
					let end = ni + nc.len_utf8();
					if self.resolve_cluster(&text[i..end]).is_some() {
						iter.next();
						continue;
					}
				}
				// ZWJ / tag / VS-decorated sequence ligature (e.g. subdivision & ZWJ flags).
				if iter
					.peek()
					.is_some_and(|&(_, nc)| matches!(nc, '\u{fe0e}' | '\u{fe0f}' | '\u{200d}' | '\u{e0020}'..='\u{e007f}'))
				{
					let mut look = iter.clone();
					let mut end = i + c.len_utf8();
					let mut saw_seq = false;
					while let Some((ni, nc)) = look.next() {
						if matches!(nc, '\u{fe0e}' | '\u{fe0f}' | '\u{e0020}'..='\u{e007f}') {
							end = ni + nc.len_utf8();
							saw_seq |= matches!(nc, '\u{e0020}'..='\u{e007f}');
						} else if nc == '\u{200d}' {
							end = ni + nc.len_utf8();
							saw_seq = true;
							if let Some((ji, jc)) = look.next() {
								end = ji + jc.len_utf8();
							}
						} else {
							break;
						}
					}
					if saw_seq && self.resolve_cluster(&text[i..end]).is_some() {
						while iter.peek().is_some_and(|&(pi, _)| pi < end) {
							iter.next();
						}
						continue;
					}
				}
				if self.faces.iter().any(|f| f.glyph_id(c).0 != 0) {
					continue;
				}
				if self.bitmap_faces.iter().any(|b| b.glyph_id(c).is_some()) {
					continue;
				}
				return Some(c);
			}
			None
		}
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
		#[cfg(feature = "expressive")]
		self.poly_scratch.clear();
	}
	/// Release the polyline rasterization scratch buffer without evicting cached font glyphs.
	/// Useful when hiding a resident window or after transient high-resolution renders.
	#[cfg(feature = "expressive")]
	pub fn shrink_scratch(&mut self) {
		self.poly_scratch.clear();
	}
	#[cfg(feature = "color-emoji")]
	fn resolve_cluster(&self, cluster: &str) -> Option<GlyphSource> {
		cluster.chars().nth(1)?;
		for (i, f) in self.faces.iter().enumerate() {
			if let Some(colr) = self.color_tables.get(i).and_then(Option::as_ref)
				&& let Some(gid) = colr.resolve_ligature(cluster, |c| Some(f.glyph_id(c).0).filter(|&g| g != 0))
				&& gid != 0
			{
				return Some(GlyphSource::Outline(i, gid));
			}
		}
		for (bi, b) in self.bitmap_faces.iter().enumerate() {
			if let Some(gid) = b.resolve_ligature(cluster) {
				return Some(GlyphSource::Bitmap(bi, gid));
			}
		}
		None
	}
	#[cfg(feature = "color-emoji")]
	fn resolve_char(&self, c: char, prefer_color: bool) -> GlyphSource {
		if prefer_color {
			if let Some((idx, gid)) = self.faces.iter().enumerate().find_map(|(i, f)| {
				let gid = f.glyph_id(c).0;
				(gid != 0 && self.color_tables.get(i).and_then(Option::as_ref).is_some_and(|t| t.contains(gid))).then_some((i, gid))
			}) {
				return GlyphSource::Outline(idx, gid);
			}
			if let Some((bi, gid)) = self
				.bitmap_faces
				.iter()
				.enumerate()
				.find_map(|(i, b)| b.glyph_id(c).map(|g| (i, g)))
			{
				return GlyphSource::Bitmap(bi, gid);
			}
		}
		if let Some((idx, gid)) = self.faces.iter().enumerate().find_map(|(i, f)| {
			let gid = f.glyph_id(c).0;
			(gid != 0).then_some((i, gid))
		}) {
			return GlyphSource::Outline(idx, gid);
		}
		if let Some((bi, gid)) = self
			.bitmap_faces
			.iter()
			.enumerate()
			.find_map(|(i, b)| b.glyph_id(c).map(|g| (i, g)))
		{
			return GlyphSource::Bitmap(bi, gid);
		}
		GlyphSource::Outline(0, 0)
	}
	fn face_index(&self, c: char) -> usize {
		self.faces.iter().position(|f| f.glyph_id(c).0 != 0).unwrap_or(0)
	}
	fn scaled_face(&self, index: usize, size: f32) -> ab_glyph::PxScaleFont<&FontArc> {
		let f = &self.faces[index];
		f.as_scaled(size * f.height_unscaled() / f.units_per_em().unwrap_or(f.height_unscaled()))
	}
	/// Distance from the middle of a line down to its baseline. The primary face sets it for
	/// every glyph, so that fallback faces with other metrics share one baseline.
	fn rise(&self, size: f32) -> f32 {
		if self.faces.is_empty() {
			return 0.;
		}
		let f = self.scaled_face(0, size);
		(f.ascent() + f.descent()) * 0.5
	}
	fn face(&self, c: char, size: f32) -> ab_glyph::PxScaleFont<&FontArc> {
		self.scaled_face(self.face_index(c), size)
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
	pub fn scaled<R>(&mut self, factor: f32, draw: impl FnOnce(&mut Canvas<'_>) -> R) -> Result<R, Error> {
		let mut child = Canvas::new(self.pixels, self.width, self.scale * factor, self.fonts)?;
		child.scissor = self.scissor;
		Ok(draw(&mut child))
	}
	/// Current half-open physical clip `[left, top, right, bottom]`.
	pub fn clip_pixels(&self) -> [usize; 4] {
		self.scissor
	}
	pub fn geometry(&self) -> (usize, usize, f32) {
		(self.width, self.pixels.len() / self.width, self.scale)
	}
	/// Physical-to-logical DPI scale factor of this canvas.
	pub fn scale(&self) -> f32 {
		self.scale
	}
	/// Physical half-open edges `[left, top, right, bottom]` before damage clipping.
	pub fn region(&self, b: Bounds) -> [usize; 4] {
		let (w, h, z) = self.geometry();
		let edge = |v: f32, max: usize| ((v * z).round() as usize).min(max);
		[edge(b.x, w), edge(b.y, h), edge(b.right(), w), edge(b.bottom(), h)]
	}
	/// Copy an explicitly approved, fully rendered view, never adjacent surfaces.
	/// Partial damage and off-canvas views yield `None`. Pixels may contain private
	/// information: only call on a surface whose contents are safe to share.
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
	/// Fill `rect` (intersected with the active scissor) with `bg` and run `f` clipped to it.
	pub fn repaint<R>(&mut self, rect: [usize; 4], bg: u32, f: impl FnOnce(&mut Self) -> R) -> R {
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
	/// Intersect logical bounds with the active physical scissor `[left, top, right, bottom]`.
	pub fn clip_bounds(&self, b: Bounds) -> [usize; 4] {
		self.clip(b)
	}
	/// Borrow the backing RGB surface `(pixels, width, scissor, scale)`.
	pub fn pixels(&self) -> (&[u32], usize, [usize; 4], f32) {
		(self.pixels, self.width, self.scissor, self.scale)
	}
	/// Mutably borrow the backing RGB surface `(pixels, width, scissor, scale)`.
	pub fn pixels_mut(&mut self) -> (&mut [u32], usize, [usize; 4], f32) {
		(self.pixels, self.width, self.scissor, self.scale)
	}
	/// Borrow the associated font collection.
	pub fn fonts(&self) -> &Fonts {
		self.fonts
	}
	/// Blend a rasterized `ab_glyph::OutlinedGlyph` into the active scissor region.
	pub fn blend_outlined(&mut self, out: ab_glyph::OutlinedGlyph, ink: u32) {
		let [l, t, r, b] = self.scissor;
		let width = self.width;
		let pixels = &mut self.pixels;
		let origin = out.px_bounds().min;
		out.draw(|dx, dy, a| {
			let x = origin.x as i64 + dx as i64;
			let y = origin.y as i64 + dy as i64;
			if (l as i64..r as i64).contains(&x) && (t as i64..b as i64).contains(&y) {
				let p = &mut pixels[y as usize * width + x as usize];
				*p = blend(*p, ink, a);
			}
		});
	}
	/// Darken the active scissor region with a tinted scrim before painting a modal dialog.
	pub fn shade(&mut self) {
		self.shade_with(0x0b1425, 0.35);
	}
	/// Blend the active scissor region toward a `0x00RRGGBB` color with `alpha` clamped to `[0, 1]`.
	pub fn shade_with(&mut self, color: u32, alpha: f32) {
		let [l, t, r, b] = self.scissor;
		if r <= l || t >= b || !alpha.is_finite() || alpha <= 0. {
			return;
		}
		let color = color & 0xffffff;
		for y in t..b {
			for pixel in &mut self.pixels[y * self.width + l..y * self.width + r] {
				*pixel = blend(*pixel, color, alpha);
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
	/// Fill the active scissor rectangle with an opaque 0x00RRGGBB color.
	pub fn fill_bg(&mut self, color: u32) {
		let [l, t, r, b] = self.scissor;
		if l >= r || t >= b {
			return;
		}
		let c = color & 0xffffff;
		for y in t..b {
			self.pixels[y * self.width + l..y * self.width + r].fill(c);
		}
	}
	/// Anti-aliased rounded rectangle fill (`stroke <= 0`) or outline with alpha blending.
	pub fn rect_alpha(&mut self, b: Bounds, radius: f32, color: u32, alpha: f32, stroke: f32) {
		let a_base = alpha.clamp(0., 1.);
		if a_base <= 0. || b.w <= 0. || b.h <= 0. || !b.x.is_finite() || !b.y.is_finite() || !b.w.is_finite() || !b.h.is_finite() {
			return;
		}
		if a_base >= 1. && stroke <= 0. {
			self.rect(b, radius, color, 0.);
			return;
		}
		let [l, t, r, bottom] = self.clip(b);
		if l >= r || t >= bottom {
			return;
		}
		let (cx, cy) = b.center();
		let rad = radius.max(0.).min(b.w * 0.5).min(b.h * 0.5);
		let c = color & 0xffffff;
		let margin = rad.max(stroke.max(0.)) + 1. / self.scale;
		let left = (((b.x + margin) * self.scale).ceil() as usize).clamp(l, r);
		let right = (((b.right() - margin) * self.scale).floor() as usize).clamp(left, r);
		for y in t..bottom {
			let dy = ((y as f32 + 0.5) / self.scale - cy).abs() - b.h * 0.5 + rad;
			let end = if dy - rad < -margin {
				if stroke <= 0. {
					let row = &mut self.pixels[y * self.width + left..y * self.width + right];
					for p in row {
						*p = blend(*p, c, a_base);
					}
				}
				left
			} else {
				right
			};
			for x in (l..end).chain(right..r) {
				let dx = ((x as f32 + 0.5) / self.scale - cx).abs() - b.w * 0.5 + rad;
				let distance = dx.max(0.).hypot(dy.max(0.)) + dx.max(dy).min(0.) - rad;
				let d = if stroke > 0. { distance.max(-stroke - distance) } else { distance };
				let cov = (0.5 - d * self.scale).clamp(0., 1.);
				if cov > 0. {
					let p = &mut self.pixels[y * self.width + x];
					*p = blend(*p, c, cov * a_base);
				}
			}
		}
	}
	/// Anti-aliased rounded rectangle filled with a linear RGB gradient along `angle_deg`
	/// (`0` = left-to-right, `90` = top-to-bottom, `135` = top-left to bottom-right).
	pub fn rect_gradient(&mut self, b: Bounds, radius: f32, start: u32, end: u32, angle_deg: f32, alpha: f32) {
		let a_base = alpha.clamp(0., 1.);
		if a_base <= 0.
			|| b.w <= 0.
			|| b.h <= 0.
			|| !b.x.is_finite()
			|| !b.y.is_finite()
			|| !b.w.is_finite()
			|| !b.h.is_finite()
			|| !angle_deg.is_finite()
		{
			return;
		}
		let [l, t, r, bottom] = self.clip(b);
		if l >= r || t >= bottom {
			return;
		}
		let (cx, cy) = b.center();
		let rad = radius.max(0.).min(b.w * 0.5).min(b.h * 0.5);
		let theta = angle_deg.to_radians();
		let (dx_dir, dy_dir) = (theta.cos(), theta.sin());
		let half_span = (b.w * 0.5 * dx_dir.abs() + b.h * 0.5 * dy_dir.abs()).max(1e-5);
		let margin = rad + 1. / self.scale;
		let left = (((b.x + margin) * self.scale).ceil() as usize).clamp(l, r);
		let right = (((b.right() - margin) * self.scale).floor() as usize).clamp(left, r);
		let inv_scale = 1. / self.scale;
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
			let dy = (py - cy).abs() - b.h * 0.5 + rad;
			let end_x = if dy - rad < -margin {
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
				let dx = (px - cx).abs() - b.w * 0.5 + rad;
				let distance = dx.max(0.).hypot(dy.max(0.)) + dx.max(dy).min(0.) - rad;
				let cov = (0.5 - distance * self.scale).clamp(0., 1.);
				if cov > 0. {
					let p = &mut self.pixels[y * self.width + x];
					*p = blend(*p, grad_color(px, py), cov * a_base);
				}
			}
		}
	}
	/// Soft outer ambient glow/halo around a rounded rectangle using quadratic falloff.
	pub fn glow(&mut self, b: Bounds, radius: f32, spread: f32, color: u32, alpha: f32) {
		let a_base = alpha.clamp(0., 1.);
		if a_base <= 0.
			|| spread <= 0.
			|| !spread.is_finite()
			|| b.w <= 0.
			|| b.h <= 0.
			|| !b.x.is_finite()
			|| !b.y.is_finite()
			|| !b.w.is_finite()
			|| !b.h.is_finite()
		{
			return;
		}
		let outer = unuit::area(b.x - spread, b.y - spread, b.w + spread * 2., b.h + spread * 2.);
		let [l, t, r, bottom] = self.clip(outer);
		if l >= r || t >= bottom {
			return;
		}
		let (cx, cy) = b.center();
		let rad = radius.max(0.).min(b.w * 0.5).min(b.h * 0.5);
		let c = color & 0xffffff;
		let inv_scale = 1. / self.scale;
		let inv_spread = 1. / spread;
		for y in t..bottom {
			let py = (y as f32 + 0.5) * inv_scale;
			let dy = (py - cy).abs() - b.h * 0.5 + rad;
			for x in l..r {
				let px = (x as f32 + 0.5) * inv_scale;
				let dx = (px - cx).abs() - b.w * 0.5 + rad;
				let d = dx.max(0.).hypot(dy.max(0.)) + dx.max(dy).min(0.) - rad;
				if d > 0. && d < spread {
					let f = 1. - d * inv_spread;
					let p = &mut self.pixels[y * self.width + x];
					*p = blend(*p, c, f * f * a_base);
				}
			}
		}
	}
	/// Anti-aliased filled circle (`stroke <= 0`) or ring with alpha blending.
	pub fn circle(&mut self, cx: f32, cy: f32, radius: f32, color: u32, alpha: f32, stroke: f32) {
		let a_base = alpha.clamp(0., 1.);
		if a_base <= 0. || radius <= 0. || !cx.is_finite() || !cy.is_finite() || !radius.is_finite() {
			return;
		}
		let pad = stroke.max(0.) * 0.5 + 1.5 / self.scale;
		let box_b = unuit::area(cx - radius - pad, cy - radius - pad, (radius + pad) * 2., (radius + pad) * 2.);
		let [l, t, r, bottom] = self.clip(box_b);
		if l >= r || t >= bottom {
			return;
		}
		let c = color & 0xffffff;
		let inv_scale = 1. / self.scale;
		let half_stroke = stroke * 0.5;
		for y in t..bottom {
			let dy = (y as f32 + 0.5) * inv_scale - cy;
			for x in l..r {
				let dx = (x as f32 + 0.5) * inv_scale - cx;
				let dist = dx.hypot(dy);
				let d = if stroke > 0. {
					(dist - radius).abs() - half_stroke
				} else {
					dist - radius
				};
				let cov = (0.5 - d * self.scale).clamp(0., 1.);
				if cov > 0. {
					let p = &mut self.pixels[y * self.width + x];
					*p = blend(*p, c, cov * a_base);
				}
			}
		}
	}
	/// Anti-aliased line segment with rounded caps.
	#[allow(clippy::too_many_arguments)]
	pub fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, thickness: f32, color: u32, alpha: f32) {
		let a_base = alpha.clamp(0., 1.);
		if a_base <= 0. || thickness <= 0. || ![x0, y0, x1, y1, thickness].iter().all(|v| v.is_finite()) {
			return;
		}
		let half = thickness * 0.5;
		let pad = half + 1.5 / self.scale;
		let min_x = x0.min(x1) - pad;
		let min_y = y0.min(y1) - pad;
		let max_x = x0.max(x1) + pad;
		let max_y = y0.max(y1) + pad;
		let [l, t, r, bottom] = self.clip(unuit::area(min_x, min_y, max_x - min_x, max_y - min_y));
		if l >= r || t >= bottom {
			return;
		}
		let vx = x1 - x0;
		let vy = y1 - y0;
		let len_sq = vx * vx + vy * vy;
		let c = color & 0xffffff;
		let inv_scale = 1. / self.scale;
		for y in t..bottom {
			let py = (y as f32 + 0.5) * inv_scale;
			for x in l..r {
				let px = (x as f32 + 0.5) * inv_scale;
				let u = if len_sq > 1e-6 {
					(((px - x0) * vx + (py - y0) * vy) / len_sq).clamp(0., 1.)
				} else {
					0.
				};
				let dist = (px - (x0 + vx * u)).hypot(py - (y0 + vy * u)) - half;
				let cov = (0.5 - dist * self.scale).clamp(0., 1.);
				if cov > 0. {
					let p = &mut self.pixels[y * self.width + x];
					*p = blend(*p, c, cov * a_base);
				}
			}
		}
	}
	/// Bilinear-filtered straight-alpha RGBA8888 image blit onto the RGB canvas.
	pub fn blit_rgba(&mut self, rgba: &[u8], width: usize, height: usize, dst: Bounds, opacity: u8) -> Result<(), Error> {
		let needed = width
			.checked_mul(height)
			.and_then(|n| n.checked_mul(4))
			.ok_or(Error::InvalidMetric)?;
		if width == 0
			|| height == 0
			|| rgba.len() < needed
			|| dst.w <= 0.
			|| dst.h <= 0.
			|| ![dst.x, dst.y, dst.w, dst.h, dst.right(), dst.bottom()]
				.iter()
				.all(|v| v.is_finite())
		{
			return Err(Error::InvalidMetric);
		}
		if opacity == 0 {
			return Ok(());
		}
		let [l, t, r, bottom] = self.clip(dst);
		if l >= r || t >= bottom {
			return Ok(());
		}
		let dst_x0 = dst.x * self.scale;
		let dst_y0 = dst.y * self.scale;
		let dst_w = (dst.w * self.scale).max(1e-5);
		let dst_h = (dst.h * self.scale).max(1e-5);
		let op = opacity as f32 / 255.;
		let sample = |ix: usize, iy: usize| -> [f32; 4] {
			let idx = (iy * width + ix) * 4;
			[
				rgba[idx] as f32,
				rgba[idx + 1] as f32,
				rgba[idx + 2] as f32,
				rgba[idx + 3] as f32 / 255.,
			]
		};
		for y in t..bottom {
			let v = (((y as f32 + 0.5 - dst_y0) / dst_h) * height as f32 - 0.5).clamp(0., (height - 1) as f32);
			let iy0 = v.floor() as usize;
			let iy1 = (iy0 + 1).min(height - 1);
			let fy = v - iy0 as f32;
			for x in l..r {
				let u = (((x as f32 + 0.5 - dst_x0) / dst_w) * width as f32 - 0.5).clamp(0., (width - 1) as f32);
				let ix0 = u.floor() as usize;
				let ix1 = (ix0 + 1).min(width - 1);
				let fx = u - ix0 as f32;
				let p00 = sample(ix0, iy0);
				let p10 = sample(ix1, iy0);
				let p01 = sample(ix0, iy1);
				let p11 = sample(ix1, iy1);
				let w00 = (1. - fx) * (1. - fy) * p00[3];
				let w10 = fx * (1. - fy) * p10[3];
				let w01 = (1. - fx) * fy * p01[3];
				let w11 = fx * fy * p11[3];
				let a = ((1. - fx) * (1. - fy) * p00[3] + fx * (1. - fy) * p10[3] + (1. - fx) * fy * p01[3] + fx * fy * p11[3]) * op;
				let w_sum = w00 + w10 + w01 + w11;
				if a > 0. && w_sum > 1e-6 {
					let cr = ((p00[0] * w00 + p10[0] * w10 + p01[0] * w01 + p11[0] * w11) / w_sum)
						.round()
						.clamp(0., 255.) as u32;
					let cg = ((p00[1] * w00 + p10[1] * w10 + p01[1] * w01 + p11[1] * w11) / w_sum)
						.round()
						.clamp(0., 255.) as u32;
					let cb = ((p00[2] * w00 + p10[2] * w10 + p01[2] * w01 + p11[2] * w11) / w_sum)
						.round()
						.clamp(0., 255.) as u32;
					let p = &mut self.pixels[y * self.width + x];
					*p = blend(*p, (cr << 16) | (cg << 8) | cb, a);
				}
			}
		}
		Ok(())
	}
	/// Measure single-line text width (clamped to `max_width` if elided) and line height in logical units.
	pub fn text_size(&mut self, text: &str, size: f32, max_width: f32) -> Result<(f32, f32), Error> {
		let height = size * 1.4;
		let mode = if max_width.is_finite() && max_width > 0. {
			Mode::End(max_width)
		} else {
			Mode::Natural
		};
		let run = self.fonts.prepare(text, size, height, mode)?;
		let width = run.plan.lines().next().map_or(0., |l| l.width());
		Ok((width, height))
	}
}
/// Linearly interpolate between two 0x00RRGGBB colors with `t` clamped to `[0, 1]`.
pub fn mix_rgb(a: u32, b: u32, t: f32) -> u32 {
	let u = t.clamp(0., 1.);
	let chan = |s: u32| {
		let ca = ((a >> s) & 255) as f32;
		let cb = ((b >> s) & 255) as f32;
		((ca + (cb - ca) * u).round().clamp(0., 255.) as u32) << s
	};
	chan(16) | chan(8) | chan(0)
}
/// Alpha-blend `fg` over `bg` (both `0x00RRGGBB`) with `a` clamped to `[0, 1]`.
pub fn blend_rgb(bg: u32, fg: u32, a: f32) -> u32 {
	blend(bg, fg, a)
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
		let rise = self.fonts.rise(run.size * z);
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
				let text_slice = &run.plan.display()[range];
				#[cfg(feature = "color-emoji")]
				if let Some(src) = self.fonts.resolve_cluster(text_slice) {
					match src {
						GlyphSource::Bitmap(bi, gid) => {
							let p_adv = self.fonts.bitmap_faces[bi].advance(gid, run.size * z);
							let l_adv = p_adv / z;
							let lx = x / z;
							if let Some(bmp) = self.fonts.bitmap_faces[bi].decode(gid, run.size * z)
								&& bmp.height > 0
							{
								let max_h = run.size.min(run.height);
								let aspect = bmp.width as f32 / bmp.height as f32;
								let (dw, dh) = if max_h * aspect > l_adv {
									(l_adv, (l_adv / aspect).min(max_h))
								} else {
									(max_h * aspect, max_h)
								};
								let dst = unuit::area(lx + (l_adv - dw) * 0.5, y - dh * 0.5, dw, dh);
								let _ = self.clipped(b, |c| c.blit_rgba(&bmp.rgba, bmp.width, bmp.height, dst, 255));
							}
						}
						GlyphSource::Outline(fi, gid) => {
							let f = self.fonts.scaled_face(fi, run.size * z);
							let glyph = ab_glyph::Glyph {
								id: ab_glyph::GlyphId(gid),
								scale: f.scale(),
								position: point(x.round(), (y * z + rise).round()),
							};
							if let Some(layers) = self.fonts.color_tables.get(fi).and_then(Option::as_ref).and_then(|t| t.layers(gid)) {
								for layer in layers {
									let layer_glyph = ab_glyph::Glyph {
										id: ab_glyph::GlyphId(layer.glyph_id),
										scale: glyph.scale,
										position: glyph.position,
									};
									let (layer_rgb, layer_alpha) = match layer.color {
										Some((rgb, alpha)) => (rgb, alpha as f32 / 255.),
										None => (ink, 1.),
									};
									if layer_alpha <= 0. {
										continue;
									}
									if let Some(outline) = f.outline_glyph(layer_glyph) {
										if outline.px_bounds().max.x <= l as f32 {
											continue;
										}
										let origin = outline.px_bounds().min;
										outline.draw(|dx, dy, a| {
											let px = origin.x as i64 + dx as i64;
											let py = origin.y as i64 + dy as i64;
											if (l as i64..r as i64).contains(&px) && (t as i64..bottom as i64).contains(&py) {
												let pixel = &mut self.pixels[py as usize * self.width + px as usize];
												*pixel = blend(*pixel, layer_rgb, a * layer_alpha);
											}
										});
									}
								}
							} else if let Some(outline) = f.outline_glyph(glyph)
								&& outline.px_bounds().max.x > l as f32
							{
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
					continue;
				}
				for (idx, ch) in text_slice.char_indices() {
					#[cfg(feature = "color-emoji")]
					let face_idx = {
						if color_emoji::is_ignored_emoji_format(ch) {
							continue;
						}
						let prefer_color = text_slice[idx + ch.len_utf8()..].starts_with('\u{fe0f}');
						match self.fonts.resolve_char(ch, prefer_color) {
							GlyphSource::Outline(fi, _) => fi,
							GlyphSource::Bitmap(bi, gid) => {
								let p_adv = self.fonts.bitmap_faces[bi].advance(gid, run.size * z);
								let l_adv = p_adv / z;
								let lx = x / z;
								x += p_adv;
								if let Some(bmp) = self.fonts.bitmap_faces[bi].decode(gid, run.size * z)
									&& bmp.height > 0
								{
									let max_h = run.size.min(run.height);
									let aspect = bmp.width as f32 / bmp.height as f32;
									let (dw, dh) = if max_h * aspect > l_adv {
										(l_adv, (l_adv / aspect).min(max_h))
									} else {
										(max_h * aspect, max_h)
									};
									let dst = unuit::area(lx + (l_adv - dw) * 0.5, y - dh * 0.5, dw, dh);
									let _ = self.clipped(b, |c| c.blit_rgba(&bmp.rgba, bmp.width, bmp.height, dst, 255));
								}
								continue;
							}
						}
					};
					#[cfg(not(feature = "color-emoji"))]
					let face_idx = {
						let _ = idx;
						self.fonts.face_index(ch)
					};
					let f = self.fonts.scaled_face(face_idx, run.size * z);
					let mut glyph = f.scaled_glyph(ch);
					let natural = f.h_advance(glyph.id);
					let advance = self.fonts.advance(ch, run.size * z, natural);
					glyph.position = point((x + (advance - natural) * 0.5).round(), (y * z + rise).round());
					x += advance;
					#[cfg(feature = "color-emoji")]
					if let Some(layers) = self
						.fonts
						.color_tables
						.get(face_idx)
						.and_then(Option::as_ref)
						.and_then(|t| t.layers(glyph.id.0))
					{
						for layer in layers {
							let layer_glyph = ab_glyph::Glyph {
								id: ab_glyph::GlyphId(layer.glyph_id),
								scale: glyph.scale,
								position: glyph.position,
							};
							let (layer_rgb, layer_alpha) = match layer.color {
								Some((rgb, alpha)) => (rgb, alpha as f32 / 255.),
								None => (ink, 1.),
							};
							if layer_alpha <= 0. {
								continue;
							}
							if let Some(outline) = f.outline_glyph(layer_glyph) {
								if outline.px_bounds().max.x <= l as f32 {
									continue;
								}
								let origin = outline.px_bounds().min;
								outline.draw(|dx, dy, a| {
									let px = origin.x as i64 + dx as i64;
									let py = origin.y as i64 + dy as i64;
									if (l as i64..r as i64).contains(&px) && (t as i64..bottom as i64).contains(&py) {
										let pixel = &mut self.pixels[py as usize * self.width + px as usize];
										*pixel = blend(*pixel, layer_rgb, a * layer_alpha);
									}
								});
							}
						}
						continue;
					}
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

/// Measurement-only [`Surface`] backed by [`Fonts`], requiring no pixel buffer.
pub struct Measure<'a>(&'a mut Fonts);
impl Surface for Measure<'_> {
	type Text = Arc<Run>;
	fn clipped<R>(&mut self, _: Bounds, draw: impl FnOnce(&mut Self) -> R) -> Result<R, Error> {
		Ok(draw(self))
	}
	fn prepare(&mut self, text: &str, size: f32, height: f32, mode: Mode) -> Result<Self::Text, Error> {
		self.0.prepare(text, size, height, mode)
	}
	fn rect(&mut self, _: Bounds, _: f32, _: u32, _: f32) {}
	fn text(&mut self, _: Bounds, _: &Self::Text, _: u32, _: f32) {}
}

impl Fonts {
	/// Return a measurement-only [`Surface`] that computes layout metrics without a pixel buffer.
	pub fn measure(&mut self) -> Measure<'_> {
		Measure(self)
	}
	/// Shape and cache a single text run for measurement or drawing via [`Surface`].
	pub fn prepare(&mut self, text: &str, size: f32, height: f32, mode: Mode) -> Result<Arc<Run>, Error> {
		if let Some(hit) = self
			.runs
			.iter()
			.find(|r| r.size == size && r.height == height && r.mode == mode && r.plan.original() == text)
		{
			return Ok(hit.clone());
		}
		let plan = Plan::new(text, mode, |s| {
			#[cfg(feature = "color-emoji")]
			if let Some(src) = self.resolve_cluster(s) {
				return match src {
					GlyphSource::Outline(fi, gid) => {
						let face = self.scaled_face(fi, size);
						face.h_advance(ab_glyph::GlyphId(gid))
					}
					GlyphSource::Bitmap(bi, gid) => self.bitmap_faces[bi].advance(gid, size),
				};
			}
			let mut total = 0.;
			for (idx, c) in s.char_indices() {
				#[cfg(feature = "color-emoji")]
				{
					if color_emoji::is_ignored_emoji_format(c) {
						continue;
					}
					let prefer_color = s[idx + c.len_utf8()..].starts_with('\u{fe0f}');
					match self.resolve_char(c, prefer_color) {
						GlyphSource::Outline(fi, gid) => {
							let face = self.scaled_face(fi, size);
							total += self.advance(c, size, face.h_advance(ab_glyph::GlyphId(gid)));
						}
						GlyphSource::Bitmap(bi, gid) => {
							total += self.bitmap_faces[bi].advance(gid, size);
						}
					}
				}
				#[cfg(not(feature = "color-emoji"))]
				{
					let _ = idx;
					let face = self.scaled_face(self.face_index(c), size);
					total += self.advance(c, size, face.h_advance(face.glyph_id(c)));
				}
			}
			total
		})?;
		let run = Arc::new(Run { plan, size, height, mode });
		if self.runs.len() == 32 {
			self.runs.pop_front();
		}
		self.runs.push_back(run.clone());
		Ok(run)
	}
}

#[cfg(test)]
mod api_tests {
	use super::*;

	#[test]
	fn shade_and_shade_with_respect_clip_and_alpha() {
		let bg = 0xf0f2f5;
		let mut out = vec![bg; 10 * 10];
		let mut fonts = Fonts::empty_for_test();
		let mut c = Canvas::new(&mut out, 10, 1., &mut fonts).unwrap();
		c.clipped(unuit::area(2., 2., 4., 4.), |c| c.shade()).unwrap();
		assert_eq!(c.pixels[0], bg);
		assert_eq!(c.pixels[3 * 10 + 3], blend(bg, 0x0b1425, 0.35));
		assert_eq!(c.pixels[6 * 10 + 6], bg);

		// Non-positive and non-finite alpha leave pixels unchanged.
		c.shade_with(0x000000, 0.);
		c.shade_with(0x000000, -0.5);
		c.shade_with(0x000000, f32::NAN);
		assert_eq!(c.pixels[0], bg);
		assert_eq!(c.pixels[3 * 10 + 3], blend(bg, 0x0b1425, 0.35));

		// Alpha > 1 clamps to 1 and masks high byte of color.
		c.clipped(unuit::area(0., 0., 2., 2.), |c| c.shade_with(0xff112233, 2.0)).unwrap();
		assert_eq!(c.pixels[0], 0x112233);
		assert_eq!(c.pixels[2], bg);
	}

	#[cfg(all(feature = "system-fonts", any(target_os = "windows", target_os = "linux")))]
	#[test]
	fn fallback_faces_share_the_primary_baseline() {
		let mut fonts = Fonts::system().unwrap();
		for size in [12., 14., 16., 21., 24., 30.] {
			let mut bottom = |text: &str| {
				let mut out = vec![0; 100 * 100];
				let mut c = Canvas::new(&mut out, 100, 1., &mut fonts).unwrap();
				let run = c.prepare(text, size, 100., Mode::Natural).unwrap();
				c.text(unuit::area(10., 0., 80., 100.), &run, 0xffffff, 0.);
				(0..100).rev().find(|y| out[y * 100..][..100].iter().any(|p| p & 255 > 96)).unwrap() as f32
			};
			// Kanji reach a little below the baseline that digits stand on.
			let below = bottom("国") - bottom("1");
			assert!((0. ..=size * 0.15).contains(&below), "{size}: {below}");
		}
	}

	#[test]
	fn fonts_prepare_and_measure_work_without_pixel_buffer() {
		let mut fonts = Fonts::empty_for_test();
		let run = fonts.prepare("", 14., 20., Mode::Natural).unwrap();
		assert_eq!(run.plan().original(), "");
		let mut measure = fonts.measure();
		let prepared = measure.prepare("", 14., 20., Mode::Natural).unwrap();
		assert_eq!(prepared.plan().original(), "");
		measure
			.clipped(unuit::area(0., 0., 10., 10.), |m| {
				m.rect(unuit::area(0., 0., 5., 5.), 0., 0, 0.);
				m.text(unuit::area(0., 0., 5., 5.), &prepared, 0, 0.);
			})
			.unwrap();
	}
}
