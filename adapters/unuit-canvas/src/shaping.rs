//! Optional HarfBuzz-compatible shaping (`rustybuzz`) for `Canvas`.
use crate::{Canvas, Error, Mode, Plan, Surface};
use ab_glyph::{Font, ScaleFont, point};
use unuit::Bounds;

pub(crate) fn curve([a, b, c, d]: [[f32; 2]; 4]) -> [[f32; 2]; 33] {
	std::array::from_fn(|i| {
		let t = i as f32 / 32.;
		let s = 1. - t;
		std::array::from_fn(|j| s * s * s * a[j] + 3. * s * s * t * b[j] + 3. * s * t * t * c[j] + t * t * t * d[j])
	})
}

pub(crate) fn rotate(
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

/// A single script/direction run. The same face and index are used for layout and outlines.
pub struct ShapedLine<'a> {
	faces: Vec<ab_glyph::FontRef<'a>>,
	size: f32,
	width: f32,
	glyphs: Vec<PositionedGlyph>,
}

#[derive(Clone, Copy, Debug)]
pub struct PositionedGlyph {
	pub face: usize,
	pub id: u16,
	/// UTF-8 offset in logical input; multiple glyphs may share one cluster.
	pub cluster: usize,
	pub origin: [f32; 2],
	pub advance: f32,
}

impl<'a> ShapedLine<'a> {
	pub fn new(data: &'a [u8], index: u32, text: &str, size: f32) -> Result<Self, &'static str> {
		Self::with_fallbacks(&[(data, index)], text, size)
	}
	/// Horizontal text. Fallback is chosen per extended grapheme, before shaping adjacent
	/// clusters together. Resolve bidirectional paragraphs before calling this API.
	pub fn with_fallbacks(sources: &[(&'a [u8], u32)], text: &str, size: f32) -> Result<Self, &'static str> {
		use unicode_segmentation::UnicodeSegmentation;
		if sources.is_empty() || !size.is_finite() || size <= 0. || text.contains(['\n', '\r']) {
			return Err("expected a font, single line and positive size");
		}
		let mut faces = Vec::new();
		let mut fonts = Vec::new();
		for &(data, index) in sources {
			let face = ab_glyph::FontRef::try_from_slice_and_index(data, index).map_err(|_| "invalid font")?;
			let scale = size / face.height_unscaled();
			if !scale.is_finite() || scale <= 0. {
				return Err("invalid face metrics");
			}
			faces.push(face);
			fonts.push((rustybuzz::Face::from_slice(data, index).ok_or("invalid shaping face")?, scale));
		}
		let mut width = 0.;
		let mut glyphs = Vec::new();
		let mut graphemes = text.grapheme_indices(true).peekable();
		let select = |g: &str| faces.iter().position(|f| g.chars().all(|c| f.glyph_id(c).0 != 0)).unwrap_or(0);
		while let Some((start, g)) = graphemes.next() {
			let face = select(g);
			while graphemes.peek().is_some_and(|(_, n)| select(n) == face) {
				graphemes.next();
			}
			let end = graphemes.peek().map_or(text.len(), |v| v.0);
			let (font, scale) = &fonts[face];
			let mut buf = rustybuzz::UnicodeBuffer::new();
			buf.push_str(&text[start..end]);
			buf.guess_segment_properties();
			if buf.direction() == rustybuzz::Direction::RightToLeft && (start != 0 || end != text.len()) {
				return Err("split directional runs before shaping");
			}
			let result = rustybuzz::shape(font, &[], buf);
			for (info, pos) in result.glyph_infos().iter().zip(result.glyph_positions()) {
				if info.glyph_id == 0 {
					return Err("uncovered cluster");
				}
				let advance = pos.x_advance as f32 * scale;
				glyphs.push(PositionedGlyph {
					face,
					id: info.glyph_id as u16,
					cluster: start + info.cluster as usize,
					origin: [width + pos.x_offset as f32 * scale, -(pos.y_offset as f32) * scale],
					advance,
				});
				width += advance;
			}
		}
		if !width.is_finite() {
			return Err("invalid advance");
		}
		Ok(Self {
			faces,
			size,
			width,
			glyphs,
		})
	}
	pub fn width(&self) -> f32 {
		self.width
	}
	pub fn glyphs(&self) -> &[PositionedGlyph] {
		&self.glyphs
	}
}

impl Canvas<'_> {
	/// Baseline in logical coordinates. Reject overflow before drawing any part of a cluster.
	pub fn shaped_curve(&mut self, line: &ShapedLine<'_>, controls: [[f32; 2]; 4], ink: u32) -> Result<(), Error> {
		if !controls.iter().flatten().all(|v| v.is_finite()) {
			return Err(Error::InvalidMetric);
		}
		let path = curve(controls);
		let mut distances = [0.; 33];
		for (j, p) in path.windows(2).enumerate() {
			distances[j + 1] = distances[j] + (p[1][0] - p[0][0]).hypot(p[1][1] - p[0][1])
		}
		if !distances[32].is_finite() {
			return Err(Error::InvalidMetric);
		}
		if line.width > distances[32] {
			return Err(Error::TooNarrow);
		}

		let mut start = 0.;
		let mut glyphs = line.glyphs.as_slice();
		while let Some(first) = glyphs.first() {
			let n = glyphs.iter().take_while(|g| g.cluster == first.cluster).count();
			let (cluster, rest) = glyphs.split_at(n);
			glyphs = rest;
			let span = cluster.iter().map(|g| g.advance).sum::<f32>();
			let mid = start + span * 0.5;
			start += span;
			let i = distances.partition_point(|&d| d <= mid).clamp(1, 32);
			let len = distances[i] - distances[i - 1];
			if len <= 0. {
				continue;
			}
			let [x, y] = path[i - 1];
			let (cos, sin) = ((path[i][0] - x) / len, (path[i][1] - y) / len);
			let z = self.scale;
			for g in cluster {
				let id = ab_glyph::GlyphId(g.id);
				let face = line.faces[g.face].as_scaled(line.size * z);
				let Some(outline) = face.font.outline(id) else { continue };
				let dx = g.origin[0] - distances[i - 1];
				let dy = g.origin[1];
				let at = point((x + dx * cos - dy * sin) * z, (y + dx * sin + dy * cos) * z);
				if let Some(out) = rotate(id.with_scale_and_position(face.scale(), at), outline, face.scale_factor(), cos, sin) {
					self.blend_outlined(out, ink)
				}
			}
		}
		Ok(())
	}
	pub fn shaped_text(&mut self, line: &ShapedLine<'_>, [x, y]: [f32; 2], ink: u32) -> Result<(), Error> {
		let w = line.width.max(1.) + 0.01;
		self.shaped_curve(line, [[x, y], [x + w / 3., y], [x + w * 2. / 3., y], [x + w, y]], ink)
	}
}

/// Wrapped horizontal LTR text. Byte positions stay relative to the UTF-8 source.
/// Within ligatures, advance is shared equally between complete graphemes.
pub struct ShapedParagraph<'a> {
	rows: Vec<(usize, ShapedLine<'a>, Plan)>,
	height: f32,
}

impl ShapedLine<'_> {
	fn metrics(&self, text: &str, mode: Mode) -> Result<Plan, &'static str> {
		use unicode_segmentation::UnicodeSegmentation;
		let mut starts: Vec<_> = text.grapheme_indices(true).map(|(i, _)| i).collect();
		let mut widths = vec![0.; starts.len()];
		starts.push(text.len());
		let mut first = 0;
		let mut glyphs = self.glyphs.iter().peekable();
		while let Some(g) = glyphs.next() {
			let mut dx = g.advance;
			while glyphs.peek().is_some_and(|n| n.cluster == g.cluster) {
				dx += glyphs.next().unwrap().advance
			}
			let end = glyphs.peek().map_or(text.len(), |n| n.cluster);
			let last = starts.partition_point(|i| *i < end);
			if last <= first || starts[first] != g.cluster || starts[last] != end {
				return Err("unsupported grapheme cluster order");
			}
			widths[first..last].fill(dx / (last - first) as f32);
			first = last;
		}
		if first != widths.len() {
			return Err("missing clusters");
		}
		let mut iter = widths.into_iter();
		Plan::new(text, mode, |_| iter.next().unwrap_or(f32::NAN)).map_err(|_| "invalid advances or insufficient line width")
	}
}

impl<'a> ShapedParagraph<'a> {
	/// Wrap at Unicode opportunities with emergency grapheme breaks. LF is explicit.
	pub fn new(sources: &[(&'a [u8], u32)], text: &str, size: f32, height: f32, width: f32) -> Result<Self, &'static str> {
		if !height.is_finite() || height <= 0. || !width.is_finite() || width <= 0. {
			return Err("invalid paragraph dimensions");
		}
		let mut rows = Vec::new();
		let mut offset = 0;
		for block in text.split('\n') {
			let full = ShapedLine::with_fallbacks(sources, block, size)?;
			let wrap = full.metrics(block, Mode::Wrap(width))?;
			if wrap.lines().len() == 1 {
				rows.push((offset, full, wrap));
			} else {
				for row in wrap.lines() {
					let range = row.bytes();
					let mut start = range.start;
					// Re-shape at each break, including ligatures split by emergency wrapping.
					while start < range.end {
						let mut end = range.end;
						loop {
							let part = &block[start..end];
							let line = ShapedLine::with_fallbacks(sources, part, size)?;
							if line.width() <= width {
								let plan = line.metrics(part, Mode::Natural)?;
								rows.push((offset + start, line, plan));
								start = end;
								break;
							}
							let cut = line
								.metrics(part, Mode::Wrap(width))?
								.lines()
								.next()
								.ok_or("empty wrap")?
								.bytes()
								.end;
							if cut == 0 || cut >= part.len() {
								return Err("insufficient line width");
							}
							end = start + cut;
						}
					}
				}
			}
			offset += block.len() + 1;
		}
		Ok(Self { rows, height })
	}
	pub fn height(&self) -> f32 {
		self.rows.len() as f32 * self.height
	}
	pub fn lines(&self) -> impl ExactSizeIterator<Item = (usize, &ShapedLine<'a>)> {
		self.rows.iter().map(|(i, l, _)| (*i, l))
	}
	pub fn hit(&self, x: f32, y: f32) -> usize {
		let (start, _, plan) = &self.rows[((y / self.height) as usize).min(self.rows.len() - 1)];
		start + plan.lines().next().unwrap().hit(x)
	}
	/// Local DIP at the top of the caret. Soft breaks prefer the following row.
	pub fn caret(&self, byte: usize) -> Option<[f32; 2]> {
		let i = self.rows.partition_point(|r| r.0 <= byte).checked_sub(1)?;
		let (start, _, plan) = &self.rows[i];
		Some([plan.lines().next()?.x(byte - start)?, i as f32 * self.height])
	}
}

impl Canvas<'_> {
	pub fn shaped_paragraph(&mut self, p: &ShapedParagraph<'_>, b: Bounds, scroll_y: f32, ink: u32) -> Result<(), Error> {
		if !scroll_y.is_finite() {
			return Err(Error::InvalidMetric);
		}
		self.clipped(b, |c| {
			for (i, (_, line, _)) in p.rows.iter().enumerate().skip((scroll_y / p.height) as usize) {
				let top = b.y + i as f32 * p.height - scroll_y;
				if top >= b.bottom() {
					break;
				}
				c.shaped_text(line, [b.x, top + 0.5 * p.height + 0.3 * line.size], ink)?;
			}
			Ok(())
		})?
	}
}

#[cfg(all(test, feature = "system-fonts"))]
#[test]
#[ignore = "requires installed outline fonts"]
fn shape_clusters_and_draw() {
	use crate::Fonts;
	let mut fonts = Fonts::system().unwrap();
	let font = fonts.faces()[0].clone();
	let data = font.font_data();
	let line = ShapedLine::new(data, 0, "e\u{301} office", 22.).unwrap();
	let text = "e\u{301} office office\n\nend\n";
	for width in [68., 300.] {
		let para = ShapedParagraph::new(&[(data, 0)], text, 22., 27., width).unwrap();
		assert!(para.lines().all(|(_, l)| l.width() <= width));
		assert!(para.caret(1).is_none());
		for byte in [0, 3, 4, 6, 7, text.len()] {
			let [x, y] = para.caret(byte).unwrap();
			assert_eq!(para.hit(x, y), byte);
		}
	}
	assert_eq!(line.glyphs()[0].cluster, 0);
	assert!(line.glyphs().iter().all(|g| g.cluster != 1));
	assert!(line.width() > 0.);
	assert!(ShapedLine::new(data, 0, "\u{10ffff}", 22.).is_err());
	assert!(ShapedLine::new(data, u32::MAX, "abc", 22.).is_err());
	#[cfg(target_os = "linux")]
	if let Some(japanese) = fonts.faces().get(1) {
		let sources = [(data, 0), (japanese.font_data(), 0)];
		let text = "日本語（表示）と office の折り返し。";
		let offset = text.find("office").unwrap();
		for w in [115., 320.] {
			let para = ShapedParagraph::new(&sources, text, 18., 24., w).unwrap();
			let [x, y] = para.caret(offset).unwrap();
			assert_eq!(para.hit(x, y), offset);
		}
		let mixed = ShapedLine::with_fallbacks(&[(data, 0), (japanese.font_data(), 0)], "がくせい・ＡＢＣ・ABC", 32.).unwrap();
		assert!(mixed.glyphs().iter().all(|g| g.cluster != 3));
		assert!(mixed.glyphs().iter().any(|g| g.face == 1));
		assert_eq!(mixed.glyphs().last().unwrap().face, 0);
	}
	let mut rgb = vec![0; 400 * 160];
	let mut c = Canvas::new(&mut rgb, 400, 1.5, &mut fonts).unwrap();
	let para = ShapedParagraph::new(&[(data, 0)], "office office", 18., 24., 80.).unwrap();
	c.shaped_paragraph(&para, unuit::area(0., 0., 80., 20.), 8., 0xffffff).unwrap();
	assert!(c.pixels().0.iter().any(|&v| v != 0));
	assert!(c.pixels().0[400 * 30..].iter().all(|&v| v == 0));
	c.pixels_mut().0.fill(0);
	assert!(matches!(c.shaped_curve(&line, [[0., 0.]; 4], 1), Err(Error::TooNarrow)));
	c.shaped_text(&line, [4., 30.], 0xffffff).unwrap();
	c.shaped_curve(&line, [[4., 85.], [55., 58.], [95., 78.], [230., 88.]], 0xffffff)
		.unwrap();
	assert!(rgb[..400 * 64].iter().any(|&v| v != 0) && rgb[400 * 64..].iter().any(|&v| v != 0));
}
