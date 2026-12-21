use crate::{TextEngine, TextError, TextMode, TextPlan, TextSize};
use cosmic_text::Color;
use tiny_skia::{FillRule, Paint as Ink, Path, PathBuilder, Pixmap, Stroke, Transform};
use unuit::{
	Bounds,
	widgets::{Paint, TextRole},
};

/// CPU reference renderer. RGB background, single-line labels and wrapped paragraphs. A single shaped run
/// supplies both the measured advance and the glyphs used for rendering.
pub struct Raster {
	pixels: Pixmap,
	engine: TextEngine,
	pub overflows: usize,
	pub missing: usize,
}
impl Raster {
	pub fn new(width: u32, height: u32, scale: f32) -> Option<Self> {
		if !scale.is_finite() || scale <= 0. {
			return None;
		}
		let pixels = Pixmap::new(width, height)?;
		Some(Self {
			pixels,
			engine: TextEngine::new(scale)?,
			overflows: 0,
			missing: 0,
		})
	}
	pub fn resize(&mut self, w: u32, h: u32, scale: f32) -> bool {
		if !scale.is_finite() || scale <= 0. {
			return false;
		}
		if w != self.pixels.width() || h != self.pixels.height() {
			let Some(p) = Pixmap::new(w, h) else { return false };
			self.pixels = p;
		}
		self.engine.set_scale(scale)
	}
	pub fn scale(&self) -> f32 {
		self.engine.scale()
	}
	pub fn begin(&mut self) {
		self.overflows = 0;
		self.missing = 0;
		self.pixels.fill(tiny_skia::Color::BLACK);
	}
	pub fn rgba(&self) -> &[u8] {
		self.pixels.data()
	}
	pub fn paint(&mut self, cmd: Paint<'_>) {
		let (path, width, c) = match cmd {
			Paint::Text(b, role, s, c) => {
				self.typeset(role, s, None, Some((b, c)));
				return;
			}
			Paint::Dot(x, y, r, c) => (PathBuilder::from_circle(x, y, r), 0., c),
			Paint::Fill(b, r, c) => (rounded(b, r), 0., c),
			Paint::Stroke(b, r, w, c) if w > 0. => (rounded(b, r), w, c),
			_ => return,
		};
		let Some(path) = path else { return };
		let mut ink = Ink::default();
		ink.set_color_rgba8((c >> 16) as u8, (c >> 8) as u8, c as u8, 255);
		let transform = Transform::from_scale(self.engine.scale(), self.engine.scale());
		if width > 0. {
			self.pixels.stroke_path(
				&path,
				&ink,
				&Stroke {
					width,
					..Default::default()
				},
				transform,
				None,
			);
		} else {
			self.pixels.fill_path(&path, &ink, FillRule::Winding, transform, None);
		}
	}
	/// None measures natural width. Pass the same positive width to paragraph.
	pub fn measure(&mut self, role: TextRole, s: &str, wrap_width: Option<f32>) -> TextSize {
		self.typeset(role, s, wrap_width, None)
	}
	/// Top-aligned, clipped, word wrap with glyph fallback. Returns full content size.
	pub fn paragraph(&mut self, b: Bounds, role: TextRole, s: &str, ink: u32) -> TextSize {
		self.typeset(role, s, Some(b.w), Some((b, ink)))
	}
	fn typeset(&mut self, role: TextRole, s: &str, wrap: Option<f32>, paint: Option<(Bounds, u32)>) -> TextSize {
		let size = self.engine.measure(role, s, wrap);
		let z = self.engine.scale();
		let width = size.width * z;
		let height = size.height * z;
		let align = if role == TextRole::Button { 0.5 } else { 0. };
		let Some((b, c)) = paint else { return size };
		if width > b.w * z + 0.5 || height > b.h * z + 0.5 {
			self.overflows += 1;
		}
		let mut blend = pixel_sink(&mut self.pixels, b, z);
		let (dx, dy) = if wrap.is_some() {
			(0, 0)
		} else {
			(
				((b.w * z - width).max(0.) * align).round() as i32,
				((b.h * z - height) * 0.5).round() as i32,
			)
		};
		self.missing += self.engine.draw_current(c, |x, y, ink| blend(x + dx, y + dy, ink));
		size
	}
	/// Reuse the same shaped plans during layout and subsequent redraws.
	pub fn prepare_cached(
		&mut self,
		cache: &mut crate::TextCache,
		style: impl Into<crate::TextStyle>,
		source: &str,
		mode: TextMode,
	) -> Result<std::sync::Arc<TextPlan>, TextError> {
		cache.prepare(&mut self.engine, style, source, mode)
	}
	/// Select a preferred installed family for measurements and painting.
	pub fn select_font(&mut self, names: &[&str]) -> Option<&str> {
		self.engine.select_font(names)
	}
	pub fn prepare(&mut self, role: impl Into<crate::TextStyle>, source: &str, mode: TextMode) -> Result<TextPlan, TextError> {
		self.engine.prepare(role, source, mode)
	}
	pub(crate) fn validate(&self, plan: &TextPlan) -> Result<(), TextError> {
		self.engine.validate(plan)
	}
	/// Top-left positioned, clipped to b. Reuses the shaped layout.
	pub fn paint_plan(&mut self, b: Bounds, plan: &TextPlan, color: u32) -> Result<(), TextError> {
		let z = self.scale();
		let mut blend = pixel_sink(&mut self.pixels, b, z);
		self.engine
			.text_pixels(plan, color, |x, y, [r, g, b, a]| blend(x, y, Color::rgba(r, g, b, a)))?;
		if plan.size().width > b.w + 0.5 / z || plan.size().height > b.h + 0.5 / z {
			self.overflows += 1;
		}
		self.missing += plan.missing_glyphs();
		Ok(())
	}
	/// Place the first visual line at dest's top and clip to dest and parent.
	/// Keep the original fractional line phase when painting consecutive slices.
	pub fn paint_rows(&mut self, dest: Bounds, parent: Bounds, rows: crate::TextRows<'_>, color: u32) -> Result<(), TextError> {
		let z = self.scale();
		let mut blend = clipped_sink(&mut self.pixels, dest, parent, z);
		let dy = (((dest.y - rows.top()) * z).round() + (rows.top() * z).round() - (dest.y * z).round()) as i32;
		self.engine
			.row_pixels(rows, color, |x, y, [r, g, b, a]| blend(x, y + dy, Color::rgba(r, g, b, a)))?;
		if rows.width() > dest.w + 0.5 / z || rows.height() > dest.h + 0.5 / z {
			self.overflows += 1
		}
		self.missing += rows.missing;
		Ok(())
	}
	pub fn text_pixels(&mut self, plan: &TextPlan, color: u32, emit: impl FnMut(i32, i32, [u8; 4])) -> Result<(), TextError> {
		self.engine.text_pixels(plan, color, emit)
	}
}
fn pixel_sink(pixels: &mut Pixmap, b: Bounds, z: f32) -> impl FnMut(i32, i32, Color) + '_ {
	clipped_sink(pixels, b, b, z)
}
fn clipped_sink(pixels: &mut Pixmap, b: Bounds, clip: Bounds, z: f32) -> impl FnMut(i32, i32, Color) + '_ {
	let left = (b.x * z).round() as i32;
	let x0 = left.max((clip.x * z).round() as i32).max(0);
	let y0 = ((b.y.max(clip.y)) * z).round().max(0.) as i32;
	let top = (b.y * z).round() as i32;
	let w = pixels.width() as i32;
	let right = ((b.right().min(clip.right()) * z).round() as i32).min(w);
	let bottom = ((b.bottom().min(clip.bottom()) * z).round() as i32).min(pixels.height() as i32);
	let data = pixels.data_mut();
	move |x, y, ink| {
		let (x, y) = (left + x, top + y);
		if x < x0 || x >= right || y < y0 || y >= bottom {
			return;
		}
		let offset = (y as usize * w as usize + x as usize) * 4;
		let a = ink.a() as u32;
		for (dst, src) in data[offset..offset + 3].iter_mut().zip([ink.r(), ink.g(), ink.b()]) {
			*dst = ((a * src as u32 + (255 - a) * (*dst as u32) + 127) / 255) as u8;
		}
	}
}
fn rounded(b: Bounds, r: f32) -> Option<Path> {
	if b.w <= 0. || b.h <= 0. {
		return None;
	}
	let r = r.max(0.).min(b.w.min(b.h) * 0.5);
	let (x, y, u, v) = (b.x, b.y, b.x + b.w, b.y + b.h);
	let mut p = PathBuilder::new();
	p.move_to(x + r, y);
	p.line_to(u - r, y);
	p.quad_to(u, y, u, y + r);
	p.line_to(u, v - r);
	p.quad_to(u, v, u - r, v);
	p.line_to(x + r, v);
	p.quad_to(x, v, x, v - r);
	p.line_to(x, y + r);
	p.quad_to(x, y, x + r, y);
	p.close();
	p.finish()
}

#[test]
fn wrapped_measurement_matches_paint_and_resets() {
	let mut r = Raster::new(700, 500, 1.).unwrap();
	for scale in [1., 1.25, 1.5, 1.75, 2.] {
		assert!(r.resize(700, 500, scale));
		r.begin();
		let s = "Preview release 2026.12.19 build 8175";
		let natural = r.measure(TextRole::Label, s, None);
		let size = r.measure(TextRole::Label, s, Some(104.));
		assert!(size.lines > 1 && size.height > natural.height);
		assert_eq!(
			size,
			r.paragraph(unuit::area(0., 0., 104., size.height), TextRole::Label, s, 0xffffff)
		);
		assert_eq!(natural, r.measure(TextRole::Label, s, None));
		assert_eq!(r.overflows, 0);
	}
}

#[test]
fn split_rows_clip_and_preserve_phase() {
	use unuit::area;
	let mut r = Raster::new(420, 340, 1.).unwrap();
	for z in [1., 1.25, 1.5, 1.75, 2.] {
		r.resize(420, 340, z);
		let p = r
			.prepare(TextRole::Label, "First row\n\n日本語 ABC\nlast", TextMode::Wrap(160.))
			.unwrap();
		assert!(p.rows(2..2).is_none() && p.rows(0..5).is_none());
		let b = area(3.2, 4.3, 170., 140.);
		r.begin();
		r.paint_plan(b, &p, 0xffffff).unwrap();
		let full = r.rgba().to_vec();
		r.begin();
		let clip = area(6., 2., 42., 140.);
		for range in [0..2, 2..4] {
			let rows = p.rows(range).unwrap();
			let d = area(b.x, b.y + rows.top(), b.w, b.h - rows.top());
			r.paint_rows(d, clip, rows, 0xffffff).unwrap();
		}
		let mut visible = false;
		for (i, (a, v)) in full.as_chunks::<4>().0.iter().zip(r.rgba().as_chunks::<4>().0).enumerate() {
			let x = i % 420;
			if x >= (6. * z).round() as usize && x < (48. * z).round() as usize {
				assert_eq!(a, v, "{z} at {i}");
				visible |= v[0] != 0 && i / 420 > 60;
			} else {
				assert_eq!(*v, [0, 0, 0, 255])
			}
		}
		assert!(visible);
		r.resize(420, 340, z + 0.1);
		assert_eq!(r.paint_rows(b, b, p.rows(0..1).unwrap(), 0), Err(TextError::StalePlan));
	}
}
