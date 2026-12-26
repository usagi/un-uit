//! Font files behind one opaque type, so that the parser is not part of the public API.
use ab_glyph_rasterizer::{Point, Rasterizer, point};
use read_fonts::{
	model::{
		Font,
		glyph::outline::{DrawMemory, DrawOptions, PathSink},
	},
	types::GlyphId,
};
use std::fmt;

/// A loaded font face. Clones share the data.
#[derive(Clone)]
pub struct FontArc(pub(crate) Font);

/// The data holds no readable font at the requested index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvalidFont;
impl fmt::Display for InvalidFont {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str("invalid font")
	}
}
impl std::error::Error for InvalidFont {}
impl fmt::Debug for FontArc {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "FontArc({} glyphs)", self.0.num_glyphs())
	}
}

impl FontArc {
	/// Load a font file that holds one face.
	pub fn try_from_vec(data: Vec<u8>) -> Result<Self, InvalidFont> {
		Self::try_from_vec_and_index(data, 0)
	}
	/// Load one face of a font collection.
	pub fn try_from_vec_and_index(data: Vec<u8>, index: u32) -> Result<Self, InvalidFont> {
		let font = Font::new(data, index).ok_or(InvalidFont)?;
		let m = font.metrics();
		// A face without a size or a line cannot be laid out.
		(m.raw_units_per_em != 0 && m.h_line().is_some())
			.then_some(Self(font))
			.ok_or(InvalidFont)
	}
	/// The same face at another point of a variable font, such as `[("wght", 600.)]`.
	/// Axes that the face does not have are ignored.
	pub fn with_variations(&self, axes: &[(&str, f32)]) -> Self {
		Self(self.0.instance_builder().variations(axes).build())
	}
	/// Glyph for `c`, or 0 when the face does not cover it.
	pub fn glyph_id(&self, c: char) -> u16 {
		self.0
			.charmap()
			.map_unicode(c)
			.and_then(|g| u16::try_from(g.to_u32()).ok())
			.unwrap_or(0)
	}
	fn upem(&self) -> f32 {
		self.0.units_per_em() as f32
	}
	/// Ascent and descent in ems. Descent is negative.
	pub(crate) fn line(&self) -> (f32, f32) {
		let m = self.0.metrics().h_line().unwrap_or_default();
		(m.ascender.to_f64() as f32 / self.upem(), m.descender.to_f64() as f32 / self.upem())
	}
	/// Advance width at `size` pixels per em.
	pub fn advance(&self, glyph: u16, size: f32) -> f32 {
		self.0.glyph_metrics().h_advance(GlyphId::from(glyph)) * size / self.upem()
	}
	pub(crate) fn outline(&self, glyph: u16) -> Option<Outline> {
		let mut pen = Pen::default();
		self.0
			.outline_glyphs()
			.get(GlyphId::from(glyph))?
			.draw(&DrawOptions::new(), DrawMemory::default(), &mut pen)
			.ok()?;
		pen.close();
		(!pen.curves.is_empty()).then_some(Outline {
			curves: pen.curves,
			upem: self.upem(),
		})
	}
}

#[test]
fn unreadable_data_is_an_error() {
	for data in [vec![], vec![0; 64], b"OTTO\0\x01".to_vec()] {
		assert_eq!(FontArc::try_from_vec(data).unwrap_err(), InvalidFont);
	}
}

/// Points of one line, quadratic or cubic segment, in font units.
enum Curve {
	Line([Point; 2]),
	Quad([Point; 3]),
	Cubic([Point; 4]),
}
#[derive(Default)]
struct Pen {
	curves: Vec<Curve>,
	last: Point,
	start: Option<Point>,
}
impl PathSink for Pen {
	fn move_to(&mut self, x: f32, y: f32) {
		self.close();
		self.last = point(x, y);
		self.start = Some(self.last);
	}
	fn line_to(&mut self, x: f32, y: f32) {
		let from = std::mem::replace(&mut self.last, point(x, y));
		self.curves.push(Curve::Line([from, self.last]));
	}
	fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
		let from = std::mem::replace(&mut self.last, point(x, y));
		self.curves.push(Curve::Quad([from, point(a, b), self.last]));
	}
	fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
		let from = std::mem::replace(&mut self.last, point(x, y));
		self.curves.push(Curve::Cubic([from, point(a, b), point(c, d), self.last]));
	}
	fn close(&mut self) {
		if let Some(start) = self.start.take() {
			self.curves.push(Curve::Line([self.last, start]));
		}
	}
}

pub(crate) struct Outline {
	curves: Vec<Curve>,
	upem: f32,
}
impl Outline {
	/// Coverage of the outline at `size` pixels per em, with its origin at `at` in pixels and
	/// its baseline along `dir` (cosine, sine). `put` receives pixel columns, rows and coverage.
	pub(crate) fn draw(mut self, size: f32, at: [f32; 2], [cos, sin]: [f32; 2], clip: [usize; 4], mut put: impl FnMut(usize, usize, f32)) {
		let scale = size / self.upem;
		let (mut min, mut max) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
		for c in &mut self.curves {
			let points: &mut [Point] = match c {
				Curve::Line(p) => p,
				Curve::Quad(p) => p,
				Curve::Cubic(p) => p,
			};
			for p in points {
				*p = point((p.x * cos + p.y * sin) * scale, (p.x * sin - p.y * cos) * scale);
				min = [min[0].min(p.x), min[1].min(p.y)];
				max = [max[0].max(p.x), max[1].max(p.y)];
			}
		}
		// Whole pixels stay out of the sums, so equal subpixel positions draw equally.
		let whole = at.map(f32::trunc);
		let part = at.map(f32::fract);
		let lo: [f32; 2] = std::array::from_fn(|i| (min[i] + part[i]).floor());
		let hi: [f32; 2] = std::array::from_fn(|i| (max[i] + part[i]).ceil());
		let origin: [i64; 2] = std::array::from_fn(|i| (lo[i] + whole[i]) as i64);
		let [l, t, r, b] = clip.map(|v| v as i64);
		let (w, h) = ((hi[0] - lo[0]) as usize, (hi[1] - lo[1]) as usize);
		if w == 0 || h == 0 || origin[0] >= r || origin[1] >= b || origin[0] + w as i64 <= l || origin[1] + h as i64 <= t {
			return;
		}
		let shift = point(part[0] - lo[0], part[1] - lo[1]);
		let mut raster = Rasterizer::new(w, h);
		for c in &self.curves {
			match *c {
				Curve::Line([a, b]) => raster.draw_line(a + shift, b + shift),
				Curve::Quad([a, b, c]) => raster.draw_quad(a + shift, b + shift, c + shift),
				Curve::Cubic([a, b, c, d]) => raster.draw_cubic(a + shift, b + shift, c + shift, d + shift),
			}
		}
		raster.for_each_pixel_2d(|dx, dy, a| {
			let (x, y) = (origin[0] + dx as i64, origin[1] + dy as i64);
			if a > 0. && (l..r).contains(&x) && (t..b).contains(&y) {
				put(x as usize, y as usize, a);
			}
		});
	}
}
