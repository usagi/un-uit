//! Shaped text for a host-owned canvas or the desktop adapter.
use cosmic_text::{Attrs, Buffer, Color, FontSystem, LayoutGlyph, Metrics, Shaping, SwashCache, Weight, Wrap};
use std::{collections::VecDeque, ops::Range, sync::Arc};
#[cfg(any(feature = "ellipsis", feature = "kinsoku"))]
use unicode_segmentation::UnicodeSegmentation;
use unuit::widgets::TextRole;

/// Size and baseline spacing are logical units. Weight is the OpenType weight
/// in 1..=1000. Font matching depends on the faces available on this host.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
	pub size: f32,
	pub weight: u16,
	pub line_height: f32,
}
impl From<TextRole> for TextStyle {
	fn from(role: TextRole) -> Self {
		let (size, bold) = match role {
			TextRole::Status => (13., false),
			TextRole::Button => (14., true),
			TextRole::Label => (16., false),
			TextRole::Value => (23., true),
		};
		Self {
			size,
			weight: if bold { 700 } else { 400 },
			line_height: size * 1.32,
		}
	}
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TextMode {
	Natural,
	Wrap(f32),
	/// Japanese UI labels and short paragraphs. Repair soft breaks before
	/// punctuation, closing brackets, small kana and prolonged sound marks,
	/// after opening brackets and inside paired ellipses/dashes. Assumes
	/// left-to-right runs. Hard breaks remain intact. Not full JLREQ.
	/// Returns TooNarrow if an inseparable cluster group cannot fit.
	#[cfg(feature = "kinsoku")]
	Japanese(f32),
	#[cfg(feature = "ellipsis")]
	/// Single line. Keep the start, replacing the omitted suffix with an ellipsis.
	End(f32),
	#[cfg(feature = "ellipsis")]
	/// Single line. Preserve both ends, favoring the tail for odd grapheme counts.
	Middle(f32),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextError {
	NoRaster,
	InvalidStyle,
	InvalidWidth,
	MultipleLines,
	TooNarrow,
	StalePlan,
}

/// Immutable shaped result. Retain per visible item or discard after painting.
/// Rebuild on content, style, width or scale changes. Color is independent.
pub struct TextPlan {
	owner: Arc<()>,
	scale: f32,
	original: String,
	short: Option<String>,
	size: TextSize,
	buffer: Buffer,
	missing: usize,
}

/// A checked, borrowed range of visual lines. No reshaping or text copies.
#[derive(Clone, Copy)]
pub struct TextRows<'a> {
	pub(crate) plan: &'a TextPlan,
	first: usize,
	count: usize,
	top_px: f32,
	pub(crate) missing: usize,
	pub(crate) width: f32,
	height_px: f32,
}
impl TextRows<'_> {
	pub fn top(self) -> f32 {
		self.top_px / self.plan.scale
	}
	pub fn height(self) -> f32 {
		self.height_px / self.plan.scale
	}
	pub fn width(self) -> f32 {
		self.width
	}
}
pub struct TextLine<'a> {
	/// UTF-8 bytes in TextPlan::display covering the glyphs of this visual line.
	pub bytes: Range<usize>,
	pub baseline: f32,
	pub advance: f32,
	pub top: f32,
	pub height: f32,
	offset: usize,
	scale: f32,
	glyphs: &'a [LayoutGlyph],
}
#[derive(Debug, Clone, PartialEq)]
pub struct Glyph {
	/// Several glyphs can share the same byte range.
	pub bytes: Range<usize>,
	pub x: f32,
	pub advance: f32,
}
impl TextLine<'_> {
	pub fn glyphs(&self) -> impl Iterator<Item = Glyph> + '_ {
		self.glyphs.iter().map(|g| Glyph {
			bytes: self.offset + g.start..self.offset + g.end,
			x: g.x / self.scale,
			advance: g.w / self.scale,
		})
	}
}
impl TextPlan {
	pub fn size(&self) -> TextSize {
		self.size
	}
	pub fn original(&self) -> &str {
		&self.original
	}
	pub fn display(&self) -> &str {
		self.short.as_deref().unwrap_or(&self.original)
	}
	pub fn elided(&self) -> bool {
		self.short.is_some()
	}
	pub fn missing_glyphs(&self) -> usize {
		self.missing
	}
	/// Nonempty, half-open visual row indices, including blank lines.
	pub fn rows(&self, range: Range<usize>) -> Option<TextRows<'_>> {
		if range.is_empty() {
			return None;
		}
		let mut runs = self.buffer.layout_runs().skip(range.start);
		let mut rows = TextRows {
			plan: self,
			first: range.start,
			count: range.len(),
			top_px: 0.,
			height_px: 0.,
			width: 0.,
			missing: 0,
		};
		for i in 0..rows.count {
			let run = runs.next()?;
			if i == 0 {
				rows.top_px = run.line_top
			}
			rows.height_px = run.line_top + run.line_height - rows.top_px;
			rows.width = rows.width.max(run.line_w / self.scale);
			rows.missing += run.glyphs.iter().filter(|g| g.glyph_id == 0).count();
		}
		Some(rows)
	}
	pub fn lines(&self) -> impl Iterator<Item = TextLine<'_>> {
		let z = self.scale;
		let mut index = 0;
		let mut offset = 0;
		self.buffer.layout_runs().map(move |run| {
			while index < run.line_i {
				let line = &self.buffer.lines[index];
				offset += line.text().len() + line.ending().as_str().len();
				index += 1;
			}
			let start = run.glyphs.iter().map(|g| g.start).min().unwrap_or_default();
			let end = run.glyphs.iter().map(|g| g.end).max().unwrap_or_default();
			TextLine {
				bytes: offset + start..offset + end,
				baseline: run.line_y / z,
				advance: run.line_w / z,
				top: run.line_top / z,
				height: run.line_height / z,
				offset,
				scale: z,
				glyphs: run.glyphs,
			}
		})
	}
}

#[cfg(feature = "ellipsis")]
fn elide(source: &str, middle: bool, mut fits: impl FnMut(&str) -> bool) -> Result<String, TextError> {
	if !fits("…") {
		return Err(TextError::TooNarrow);
	}
	let edges: Vec<_> = source.grapheme_indices(true).map(|(at, _)| at).chain([source.len()]).collect();
	let count = edges.len() - 1;
	let mut best = String::from("…");
	let (mut lo, mut hi) = (0, count);
	// Shape each candidate as a whole. Joining, ligatures and kerning can change widths.
	while lo + 1 < hi {
		let keep = lo + (hi - lo) / 2;
		let head = if middle { keep / 2 } else { keep };
		let tail = count - (keep - head);
		let candidate = format!("{}…{}", &source[..edges[head]], &source[edges[tail]..]);
		if fits(&candidate) {
			lo = keep;
			best = candidate
		} else {
			hi = keep
		}
	}
	Ok(best)
}
/// Measured advances and line boxes in logical units.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TextSize {
	pub width: f32,
	pub height: f32,
	pub lines: usize,
}

fn rgb(c: u32) -> Color {
	Color::rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

#[cfg(feature = "kinsoku")]
fn forbidden(left: &str, right: &str) -> bool {
	let left = left.trim_end();
	let right = right.trim_start();
	left.ends_with(|c: char| "（〔［｛〈《「『【〖〘〚‘“([{".contains(c))
		|| right.starts_with(|c: char| {
			"、。，．・：；？！‼⁇⁈⁉）〕］｝〉》」』】〗〙〛’”々ゝゞヽヾーぁぃぅぇぉっゃゅょゎゕゖァィゥェォッャュョヮヵヶ)]}!?".contains(c)
		})
		|| ['…', '‥', '―'].into_iter().any(|c| left.ends_with(c) && right.starts_with(c))
}

/// Optional LRU of shaped plans for a small visible set. Does not own a font
/// system. Colors and origins do not affect placement. Call clear when closing
/// a document. Capacity bounds entries, not bytes or outstanding handles.
pub struct TextCache {
	capacity: usize,
	entries: VecDeque<(TextStyle, TextMode, Arc<TextPlan>)>,
}
impl TextCache {
	pub fn new(capacity: usize) -> Self {
		Self {
			capacity,
			entries: VecDeque::new(),
		}
	}
	pub fn clear(&mut self) {
		self.entries.clear();
	}
	pub fn prepare(
		&mut self,
		engine: &mut TextEngine,
		style: impl Into<TextStyle>,
		source: &str,
		mode: TextMode,
	) -> Result<Arc<TextPlan>, TextError> {
		let style = style.into();
		if self.entries.front().is_some_and(|(_, _, p)| engine.validate(p).is_err()) {
			self.clear();
		}
		if let Some(i) = self
			.entries
			.iter()
			.position(|(s, m, p)| *s == style && *m == mode && p.original() == source)
		{
			let entry = self.entries.remove(i).unwrap();
			let plan = entry.2.clone();
			self.entries.push_front(entry);
			return Ok(plan);
		}
		let plan = Arc::new(engine.prepare(style, source, mode)?);
		if self.capacity > 0 {
			if self.entries.len() == self.capacity {
				self.entries.pop_back();
			}
			self.entries.push_front((style, mode, plan.clone()));
		}
		Ok(plan)
	}
}

struct FaceChoice {
	name: String,
	weights: Vec<u16>,
}

/// Shaping and glyph cache only. No window, framebuffer or event loop.
pub struct TextEngine {
	owner: Arc<()>,
	fonts: FontSystem,
	family: Option<FaceChoice>,
	cache: SwashCache,
	text: Buffer,
	scale: f32,
}
impl TextEngine {
	pub fn new(scale: f32) -> Option<Self> {
		if !scale.is_finite() || scale <= 0. {
			return None;
		}
		Some(Self::with_system(scale, FontSystem::new()))
	}
	/// Only load caller-supplied font files (including collections), without
	/// enumerating installed fonts. No fallback outside this set. Returns None
	/// on an empty set, a file without valid faces or an invalid scale.
	/// Pass owned bytes or a shared handle exposing the same stable bytes for
	/// its lifetime (for example, Arc<[u8]>). The data is not copied.
	pub fn from_font_data<T: AsRef<[u8]> + Send + Sync + 'static>(
		scale: f32,
		locale: &str,
		files: impl IntoIterator<Item = T>,
	) -> Option<Self> {
		if !scale.is_finite() || scale <= 0. {
			return None;
		}
		let mut db = cosmic_text::fontdb::Database::new();
		for data in files {
			if db.load_font_source(cosmic_text::fontdb::Source::Binary(Arc::new(data))).is_empty() {
				return None;
			}
		}
		if db.is_empty() {
			return None;
		}
		Some(Self::with_system(scale, FontSystem::new_with_locale_and_db(locale.into(), db)))
	}
	fn with_system(scale: f32, fonts: FontSystem) -> Self {
		Self {
			owner: Arc::new(()),
			fonts,
			family: None,
			cache: SwashCache::new(),
			text: Buffer::new_empty(Metrics::new(14., 20.)),
			scale,
		}
	}
	/// First installed regular-width upright family, in caller order. Unavailable
	/// lists (including empty) restore system selection. Missing glyphs can fall
	/// back to other families. Changing family invalidates existing plans.
	pub fn select_font(&mut self, names: &[&str]) -> Option<&str> {
		let choice = names.iter().find_map(|name| {
			let mut weights = Vec::new();
			let mut canonical = None;
			for face in self
				.fonts
				.db()
				.faces()
				.filter(|f| f.style == cosmic_text::Style::Normal && f.stretch == cosmic_text::Stretch::Normal)
			{
				if let Some((matched, _)) = face.families.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
					canonical = Some(matched);
					weights.push(face.weight.0);
				}
			}
			canonical.map(|n| FaceChoice { name: n.clone(), weights })
		});
		if choice.as_ref().map(|f| &f.name) != self.family.as_ref().map(|f| &f.name) {
			self.owner = Arc::new(());
			self.family = choice;
		}
		self.family.as_ref().map(|f| f.name.as_str())
	}
	/// Closest available weight for the preferred family, lighter on a tie.
	pub fn resolved_weight(&self, requested: u16) -> u16 {
		self.family
			.as_ref()
			.and_then(|f| f.weights.iter().copied().min_by_key(|w| (w.abs_diff(requested), *w)))
			.unwrap_or(requested)
	}
	pub fn scale(&self) -> f32 {
		self.scale
	}
	pub fn set_scale(&mut self, scale: f32) -> bool {
		if !scale.is_finite() || scale <= 0. {
			return false;
		}
		self.scale = scale;
		true
	}
	#[cfg(feature = "desktop")]
	pub(crate) fn draw_current(&mut self, c: u32, mut emit: impl FnMut(i32, i32, Color)) -> usize {
		self.text
			.draw(&mut self.fonts, &mut self.cache, rgb(c), |x, y, _, _, color| emit(x, y, color));
		self.text
			.layout_runs()
			.map(|r| r.glyphs.iter().filter(|g| g.glyph_id == 0).count())
			.sum()
	}
	pub fn measure(&mut self, role: TextRole, s: &str, wrap: Option<f32>) -> TextSize {
		self.shape(role.into(), s, wrap)
	}
	fn shape(&mut self, style: TextStyle, s: &str, wrap: Option<f32>) -> TextSize {
		if wrap.is_some_and(|w| !w.is_finite() || w <= 0.) {
			return TextSize::default();
		}

		let TextStyle { size, weight, line_height } = style;
		let z = self.scale;
		let lh = line_height * z;
		let mut attrs = Attrs::new().weight(Weight(self.resolved_weight(weight)));
		if let Some(f) = &self.family {
			attrs = attrs.family(cosmic_text::Family::Name(&f.name));
		}
		let mut text = self.text.borrow_with(&mut self.fonts);
		text.set_metrics(Metrics::new(size * z, lh));
		text.set_wrap(if wrap.is_some() { Wrap::WordOrGlyph } else { Wrap::None });
		text.set_size(wrap.map(|w| w * z), None);
		text.set_text(s, &attrs, Shaping::Advanced);
		text.shape_until_scroll(true);
		self.measured()
	}
	fn measured(&self) -> TextSize {
		let text = &self.text;
		let z = self.scale;
		let mut width = 0f32;
		let mut height = 0f32;
		let mut lines = 0;
		for run in text.layout_runs() {
			width = width.max(run.line_w);
			height = height.max(run.line_top + run.line_height);
			lines += 1;
		}
		TextSize {
			width: width / z,
			height: height / z,
			lines,
		}
	}

	/// Repair the first bad soft break, then let the backend reflow its suffix.
	/// A synthetic line has no ending bytes, preserving original UTF-8 offsets.
	#[cfg(feature = "kinsoku")]
	fn repair_breaks(&mut self) -> Result<(), TextError> {
		loop {
			let mut prev = None;
			let mut split = None;
			for run in self.text.layout_runs() {
				let Some(start) = run.glyphs.iter().map(|g| g.start).min() else {
					prev = None;
					continue;
				};
				let end = run.glyphs.iter().map(|g| g.end).max().unwrap();
				let text = self.text.lines[run.line_i].text();
				if let Some((i, lo, hi)) = prev
					&& i == run.line_i
					&& hi <= start
					&& forbidden(&text[lo..hi], &text[start..end])
				{
					let at = text[lo..hi]
						.grapheme_indices(true)
						.rev()
						.map(|(j, _)| lo + j)
						.find(|&j| j > lo && !forbidden(&text[lo..j], &text[j..]))
						.ok_or(TextError::TooNarrow)?;
					split = Some((i, at));
					break;
				}
				prev = Some((run.line_i, start, end));
			}
			let Some((i, at)) = split else { return Ok(()) };
			let tail = self.text.lines[i].split_off(at);
			self.text.lines[i].set_ending(cosmic_text::LineEnding::None);
			self.text.lines.insert(i + 1, tail);
			self.text.shape_until_scroll(&mut self.fonts, true);
		}
	}
	/// Measure and retain glyph placement once. No implicit cache or global font state.
	pub fn prepare(&mut self, style: impl Into<TextStyle>, source: &str, mode: TextMode) -> Result<TextPlan, TextError> {
		let style = style.into();
		if ![style.size * self.scale, style.line_height * self.scale]
			.iter()
			.all(|v| v.is_finite() && *v > 0.)
			|| !(1..=1000).contains(&style.weight)
		{
			return Err(TextError::InvalidStyle);
		}
		let limit = match mode {
			TextMode::Natural => None,
			TextMode::Wrap(w) => Some(w),
			#[cfg(feature = "kinsoku")]
			TextMode::Japanese(w) => Some(w),
			#[cfg(feature = "ellipsis")]
			TextMode::End(w) | TextMode::Middle(w) => Some(w),
		};
		if limit.is_some_and(|w| !(w > 0. && (w * self.scale).is_finite())) {
			return Err(TextError::InvalidWidth);
		}
		let (size, short) = match mode {
			TextMode::Natural => (self.shape(style, source, None), None::<String>),
			TextMode::Wrap(w) => (self.shape(style, source, Some(w)), None),
			#[cfg(feature = "kinsoku")]
			TextMode::Japanese(w) => {
				self.shape(style, source, Some(w));
				self.repair_breaks()?;
				(self.measured(), None)
			}
			#[cfg(feature = "ellipsis")]
			TextMode::End(w) | TextMode::Middle(w) => {
				if source.contains(['\n', '\r']) {
					return Err(TextError::MultipleLines);
				}
				let natural = self.shape(style, source, None);
				if natural.width > w {
					let short = elide(source, matches!(mode, TextMode::Middle(_)), |s| {
						self.shape(style, s, None).width <= w
					})?;
					(self.shape(style, &short, None), Some(short))
				} else {
					(natural, None)
				}
			}
		};
		if limit.is_some_and(|w| size.width > w + 0.001) {
			return Err(TextError::TooNarrow);
		}
		let missing = self
			.text
			.layout_runs()
			.map(|r| r.glyphs.iter().filter(|g| g.glyph_id == 0).count())
			.sum();
		let empty = Buffer::new_empty(self.text.metrics());
		let buffer = std::mem::replace(&mut self.text, empty);
		Ok(TextPlan {
			owner: self.owner.clone(),
			scale: self.scale,
			original: source.into(),
			short,
			size,
			buffer,
			missing,
		})
	}
	/// For an existing CPU canvas. Physical offsets from the plan origin, straight
	/// RGBA. The host clips and blends the pixels, including negative bearings.
	pub fn text_pixels(&mut self, plan: &TextPlan, color: u32, mut emit: impl FnMut(i32, i32, [u8; 4])) -> Result<(), TextError> {
		self.validate(plan)?;
		plan.buffer.draw(&mut self.fonts, &mut self.cache, rgb(color), |x, y, _, _, ink| {
			emit(x, y, [ink.r(), ink.g(), ink.b(), ink.a()])
		});
		Ok(())
	}
	/// Same physical RGBA convention as text_pixels, with origin at the first selected row.
	pub fn row_pixels(&mut self, rows: TextRows<'_>, color: u32, mut emit: impl FnMut(i32, i32, [u8; 4])) -> Result<(), TextError> {
		self.validate(rows.plan)?;
		let offset = rows.top_px.round() as i32;
		for run in rows.plan.buffer.layout_runs().skip(rows.first).take(rows.count) {
			for g in run.glyphs {
				let p = g.physical((0., 0.), 1.);
				let y = run.line_y as i32 - offset + p.y;
				self.cache.with_pixels(
					&mut self.fonts,
					p.cache_key,
					g.color_opt.unwrap_or_else(|| rgb(color)),
					|dx, dy, ink| emit(p.x + dx, y + dy, [ink.r(), ink.g(), ink.b(), ink.a()]),
				);
			}
		}
		Ok(())
	}
	pub(crate) fn validate(&self, plan: &TextPlan) -> Result<(), TextError> {
		if self.scale != plan.scale || !Arc::ptr_eq(&self.owner, &plan.owner) {
			return Err(TextError::StalePlan);
		}
		Ok(())
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use unuit::widgets::TextRole::Label;
	#[cfg(all(feature = "desktop", feature = "ellipsis"))]
	use {
		crate::Raster,
		unuit::{Bounds, area},
	};

	#[test]
	#[cfg(feature = "ellipsis")]
	fn complete_graphemes_and_preserved_tail() {
		let text = "Aか\u{3099}👩‍💻🇯🇵e\u{301}XYZ";
		for count in 1..8 {
			for middle in [true, false] {
				let display = elide(text, middle, |s| s.graphemes(true).count() <= count).unwrap();
				let (a, b) = display.split_once('…').unwrap();
				assert!(text.starts_with(a) && text.ends_with(b));
				let mut edges = text.grapheme_indices(true).map(|(i, _)| i).chain([text.len()]);
				assert!(edges.clone().any(|n| n == a.len()));
				assert!(edges.any(|n| n == text.len() - b.len()));
			}
		}
	}
	#[test]
	#[cfg(all(feature = "desktop", feature = "ellipsis"))]
	fn retained_runs_and_pixels() {
		let mut r = Raster::new(720, 500, 1.).unwrap();
		let path = "C:/スタジオ/メイン/配信テスト/Windows-X86_64/TOOLS-A.exe";
		for z in [1., 1.25, 1.5, 1.75, 2.] {
			r.resize(720, 500, z);
			let a = r.prepare(Label, path, TextMode::Middle(185.)).unwrap();
			let b = r.prepare(Label, &path.replace("-A", "-B"), TextMode::Middle(185.)).unwrap();
			assert!(a.elided() && a.original() == path && a.display() != b.display());
			assert!(a.display().ends_with("A.exe") && a.size().width <= 185.);
			let end = r.prepare(Label, path, TextMode::End(140.)).unwrap();
			assert!(end.elided() && end.display().ends_with('…'));
			let source = "Build 2.2.0-rc.1.test.12345\r\nBuild 2.2.0-rc.1.test.12346";
			let plan = r.prepare(Label, source, TextMode::Wrap(138.)).unwrap();
			assert!(!plan.elided() && plan.size().lines >= 4);
			let mut prev = 0.;
			for line in plan.lines() {
				assert!(line.baseline > prev && line.advance <= 138.);
				prev = line.baseline;
				assert!(!source[line.bytes.clone()].contains(['\r', '\n']));
				for g in line.glyphs() {
					assert!(source.get(g.bytes).is_some());
				}
			}
			let last = plan.lines().last().unwrap();
			assert!(source[last.bytes].ends_with("46"));
			let rect = area(0., 0., 138., plan.size().height.ceil());
			r.begin();
			r.paint_plan(rect, &plan, 0xffffff).unwrap();
			let snapshot = r.rgba().to_vec();
			r.begin();
			assert_eq!(r.paragraph(rect, Label, source, 0xffffff), plan.size());
			assert_eq!(snapshot, r.rgba());
			assert_eq!(r.overflows, 0);
			let mut right = 0;
			r.text_pixels(&plan, 0xffffff, |x, _, _| right = right.max(x)).unwrap();
			assert!(right > 0);
		}
		let old = r.prepare(Label, "abc", TextMode::Natural).unwrap();
		r.resize(720, 500, 1.);
		assert_eq!(r.paint_plan(Bounds::default(), &old, 0), Err(TextError::StalePlan));
		assert!(matches!(r.prepare(Label, "abc", TextMode::End(0.1)), Err(TextError::TooNarrow)));
		assert!(matches!(
			r.prepare(Label, "a\nb", TextMode::Middle(50.)),
			Err(TextError::MultipleLines)
		));
		assert!(matches!(
			r.prepare(Label, "abc", TextMode::Wrap(f32::NAN)),
			Err(TextError::InvalidWidth)
		));
	}
	#[test]
	fn japanese_breaks() {
		let mut r = TextEngine::new(1.).unwrap();
		let s = "候補を「確認」します。次に、選択した設定を読み込みます。";
		for width in [80., 100., 120., 155.] {
			let p = r.prepare(Label, s, TextMode::Wrap(width)).unwrap();
			for l in p.lines() {
				let line = &s[l.bytes];
				assert!(!line.starts_with(['、', '。', '」']) && !line.ends_with('「'), "{line}");
			}
		}
	}
}

#[cfg(test)]
mod reuse {
	use super::*;
	use TextRole::Label;
	#[test]
	fn bounded_reuse() {
		assert!(TextEngine::from_font_data::<Vec<u8>>(1., "ja-JP", []).is_none());
		assert!(TextEngine::from_font_data(1., "ja-JP", [vec![0; 20]]).is_none());
		let mut engine = TextEngine::new(1.).unwrap();
		let mut cache = TextCache::new(2);
		let mut get = |s| cache.prepare(&mut engine, Label, s, TextMode::Natural).unwrap();
		let a = get("a");
		let b = get("b");
		assert!(Arc::ptr_eq(&a, &get("a")));
		let _c = get("c");
		assert!(!Arc::ptr_eq(&b, &get("b")));
		assert_eq!(cache.entries.len(), 2);
		engine.set_scale(1.5);
		let p = cache.prepare(&mut engine, Label, "b", TextMode::Natural).unwrap();
		assert_eq!(cache.entries.len(), 1);
		assert_eq!(engine.validate(&b), Err(TextError::StalePlan));
		assert!(
			engine
				.select_font(&[
					"Missing-Family-UNUIT",
					"Yu Gothic UI",
					"Meiryo",
					"Noto Sans CJK JP",
					"DejaVu Sans",
					"Arial"
				])
				.is_some()
		);
		assert_eq!(engine.validate(&p), Err(TextError::StalePlan));
		assert!(engine.family.as_ref().unwrap().weights.contains(&engine.resolved_weight(500)));
		let new = cache.prepare(&mut engine, Label, "b", TextMode::Natural).unwrap();
		assert!(!Arc::ptr_eq(&p, &new));
		let other = cache.prepare(&mut engine, Label, "b", TextMode::Wrap(40.)).unwrap();
		assert!(!Arc::ptr_eq(&other, &new));
		assert!(engine.select_font(&[]).is_none());
		assert_eq!(engine.validate(&new), Err(TextError::StalePlan));
		cache.clear();
		assert!(cache.entries.is_empty());
	}
	#[cfg(feature = "kinsoku")]
	#[test]
	fn japanese_soft_breaks() {
		for (l, r) in [
			("「", "設定"),
			("設定", "」"),
			("ユ", "ーザー"),
			("キ", "ャ"),
			("…", "…"),
			("後", "。"),
		] {
			assert!(forbidden(l, r));
		}
		assert!(!forbidden("改", "行"));
		let mut engine = TextEngine::new(1.).unwrap();
		let s =
			"更新先「ユーザー設定」を確認してください。バージョンアップ…確認中です！\r\n『きゃっち』テスト（詳細）、ファイルをチェック。";
		for z in [1., 1.25, 1.5, 1.75, 2.] {
			engine.set_scale(z);
			for w in [88., 99., 110., 132., 150., 180.] {
				let p = engine.prepare(Label, s, TextMode::Japanese(w)).unwrap();
				assert_eq!(p.original(), s);
				let mut last = 0;
				for line in p.lines() {
					assert!(line.advance <= w + 0.001);
					assert!(s[last..line.bytes.start].trim().is_empty());
					if last != 0 && last == line.bytes.start {
						assert!(!forbidden(&s[..last], &s[last..]), "{w} {last}");
					}
					last = line.bytes.end;
					for g in line.glyphs() {
						assert!(s.get(g.bytes).is_some())
					}
				}
				assert_eq!(last, s.len());
			}
		}
		// Force wrapping between paired marks; the prefix must move with
		// them, without introducing byte offsets from artificial newlines.
		let sample = "ああ……本文";
		let limit = engine.measure(Label, "ああ…", None).width + 0.25;
		let repaired = engine.prepare(Label, sample, TextMode::Japanese(limit)).unwrap();
		for l in repaired.lines() {
			assert_ne!(sample[l.bytes].matches('…').count(), 1);
		}
		let w = engine.measure(Label, "あ", None).width + 0.5;
		assert!(matches!(
			engine.prepare(Label, "あ。", TextMode::Japanese(w)),
			Err(TextError::TooNarrow)
		));
		assert!(engine.prepare(Label, "あ\n。", TextMode::Japanese(w)).is_ok());
	}
}
