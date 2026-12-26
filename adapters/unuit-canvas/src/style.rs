//! Text styles: font roles, alignment, line limits and shortening in one call.
use crate::{Canvas, Error, Fonts, Mode, Prepared, Run};
use std::sync::Arc;
use unuit::Bounds;

/// Which of an application's typefaces draws a text. Roles that were never set use the body face.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum FontRole {
	#[default]
	Body,
	Strong,
	Heading,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
	#[default]
	Start,
	Center,
	End,
}
impl Align {
	fn share(self) -> f32 {
		match self {
			Self::Start => 0.,
			Self::Center => 0.5,
			Self::End => 1.,
		}
	}
}
/// What gives way when text does not fit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Cut {
	#[default]
	End,
	/// Keep both ends, as for file paths. Applies to one-line text.
	Middle,
}

/// How to draw a text in a box. Starts as one line of body text in the top left corner.
///
/// Lengths are in the logical units of the [`Canvas`], so do not multiply them by its scale.
/// To put text in the middle of a box, use [`TextStyle::valign`] and leave
/// [`TextStyle::line_height`] for the distance between lines.
///
/// ```
/// use unuit_canvas::{Align, FontRole, TextStyle};
/// const TITLE: TextStyle = TextStyle::new(20.).role(FontRole::Heading).valign(Align::Center);
/// const NOTE: TextStyle = TextStyle::new(13.).lines(3).line_height(19.);
/// assert_eq!(TITLE.size, 20.);
/// assert_eq!(NOTE.lines, 3);
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct TextStyle {
	pub role: FontRole,
	pub size: f32,
	pub line_height: f32,
	pub align: Align,
	pub valign: Align,
	/// The most lines to draw. More than one wraps the text.
	pub lines: usize,
	pub cut: Cut,
}
impl TextStyle {
	pub const fn new(size: f32) -> Self {
		Self {
			role: FontRole::Body,
			size,
			line_height: size * 1.4,
			align: Align::Start,
			valign: Align::Start,
			lines: 1,
			cut: Cut::End,
		}
	}
	pub const fn role(mut self, role: FontRole) -> Self {
		self.role = role;
		self
	}
	pub const fn line_height(mut self, height: f32) -> Self {
		self.line_height = height;
		self
	}
	pub const fn align(mut self, align: Align) -> Self {
		self.align = align;
		self
	}
	pub const fn valign(mut self, align: Align) -> Self {
		self.valign = align;
		self
	}
	/// Both ways in the middle, as on a button.
	pub const fn centered(self) -> Self {
		self.align(Align::Center).valign(Align::Center)
	}
	/// Use `usize::MAX` for text of any length.
	pub const fn lines(mut self, most: usize) -> Self {
		self.lines = most;
		self
	}
	pub const fn cut(mut self, cut: Cut) -> Self {
		self.cut = cut;
		self
	}
}

impl Fonts {
	/// Install the faces of a role. Setting [`FontRole::Body`] replaces the body faces
	/// and keeps the other roles.
	pub fn set_role(&mut self, role: FontRole, mut fonts: Fonts) {
		let mut roles = std::mem::take(&mut self.roles);
		// Roles do not nest.
		fonts.roles.clear();
		if role == FontRole::Body {
			*self = fonts;
		} else {
			roles.retain(|(r, _)| *r != role);
			roles.push((role, fonts));
		}
		self.roles = roles;
	}
	/// The faces that draw `role`, for measuring or for [`Surface::prepare`].
	pub fn role_mut(&mut self, role: FontRole) -> &mut Fonts {
		match self.roles.iter().position(|(r, _)| *r == role) {
			Some(i) => &mut self.roles[i].1,
			None => self,
		}
	}
	/// Width and height that `text` takes in `style`, given at most `width`, all in the units
	/// of `style.size`. Use `f32::INFINITY` for no limit.
	/// A width without room for even one character, such as zero, gives zero.
	pub fn text_extent(&mut self, text: &str, style: &TextStyle, width: f32) -> Result<(f32, f32), Error> {
		Ok(self.role_mut(style.role).styled(text, style, width)?.map_or((0., 0.), |run| {
			let lines = run.plan().lines();
			let height = lines.len() as f32 * style.line_height;
			(lines.map(|l| l.width()).fold(0., f32::max), height)
		}))
	}
	fn styled(&mut self, text: &str, style: &TextStyle, width: f32) -> Result<Option<Arc<Run>>, Error> {
		// Modes take finite widths only.
		let width = if width == f32::INFINITY { f32::MAX } else { width };
		let mode = match (style.lines, style.cut) {
			(0, _) => return Ok(None),
			(1, Cut::End) => Mode::End(width),
			(1, Cut::Middle) => Mode::Middle(width),
			_ => Mode::Wrap(width),
		};
		if width <= 0. || text.is_empty() {
			return Ok(None);
		}
		match self.prepare_lines(text, style.size, style.line_height, mode, style.lines) {
			Err(Error::TooNarrow) => Ok(None),
			run => run.map(Some),
		}
	}
}

impl Canvas<'_> {
	/// Draw with the faces of `role`. Everything inside, including [`Surface::prepare`], uses them.
	pub fn with_role<R>(&mut self, role: FontRole, draw: impl FnOnce(&mut Canvas<'_>) -> R) -> R {
		draw(&mut Canvas {
			pixels: self.pixels,
			scissor: self.scissor,
			width: self.width,
			scale: self.scale,
			fonts: self.fonts.role_mut(role),
		})
	}
	/// [`Fonts::text_extent`] with the fonts of this canvas, to measure while drawing.
	pub fn text_extent(&mut self, text: &str, style: &TextStyle, width: f32) -> Result<(f32, f32), Error> {
		self.fonts.text_extent(text, style, width)
	}
	/// Draw `text` inside `b` and return the height it took. Nothing is drawn outside the box.
	/// A box too narrow for even one character stays empty.
	pub fn styled_text(&mut self, b: Bounds, text: &str, style: &TextStyle, ink: u32) -> Result<f32, Error> {
		self.with_role(style.role, |c| {
			let Some(run) = c.fonts.styled(text, style, b.w)? else {
				return Ok(0.);
			};
			let height = run.plan().lines().len() as f32 * style.line_height;
			let top = b.y + ((b.h - height) * style.valign.share()).max(0.);
			c.run(b, [b.x, top], &run, ink, style.align.share());
			Ok(height)
		})
	}
}

#[cfg(all(test, feature = "system-fonts", windows))]
mod tests {
	use super::*;
	use crate::Typeface;
	use unuit::area;

	/// Columns and rows between which ink lies.
	fn ink(fonts: &mut Fonts, b: Bounds, text: &str, style: &TextStyle) -> Option<[usize; 4]> {
		let mut px = vec![0; 200 * 80];
		Canvas::new(&mut px, 200, 1., fonts)
			.unwrap()
			.styled_text(b, text, style, 0xffffff)
			.unwrap();
		let lit = || (0..px.len()).filter(|&i| px[i] != 0).map(|i| (i % 200, i / 200));
		Some([
			lit().map(|p| p.0).min()?,
			lit().map(|p| p.1).min()?,
			lit().map(|p| p.0).max()?,
			lit().map(|p| p.1).max()?,
		])
	}

	#[test]
	fn styles_place_shorten_and_choose_faces() {
		let mut fonts = Fonts::system().unwrap();
		let b = area(10., 10., 120., 60.);
		let style = TextStyle::new(16.);
		let start = ink(&mut fonts, b, "Wide", &style).unwrap();
		let center = ink(&mut fonts, b, "Wide", &style.centered()).unwrap();
		let end = ink(&mut fonts, b, "Wide", &style.align(Align::End).valign(Align::End)).unwrap();
		assert!(start[0] < 14 && start[1] < 20);
		assert!((center[0] + center[2]).abs_diff(140) <= 3, "{center:?}");
		assert!((center[1] + center[3]).abs_diff(80) <= 4, "{center:?}");
		assert!(end[2] > 124 && end[3] > 56);

		let long = "むかしむかし、あるところに、うさぎが住んでいました。うさぎは月を見ていました。";
		let two = style.lines(2);
		assert_eq!(fonts.text_extent(long, &two, 120.).unwrap().1, two.line_height * 2.);
		assert!(fonts.text_extent(long, &style.lines(usize::MAX), 120.).unwrap().1 > two.line_height * 3.);
		let free = fonts.text_extent(long, &style, f32::INFINITY).unwrap();
		assert!(free.0 > 400. && free.1 == style.line_height);
		assert_eq!(fonts.text_extent(long, &two, f32::INFINITY).unwrap(), free);
		assert_eq!(fonts.text_extent(long, &style, 0.).unwrap(), (0., 0.));
		assert!(fonts.text_extent(long, &style, f32::NAN).is_err());
		let run = fonts.styled(long, &two, 120.).unwrap().unwrap();
		assert!(run.plan().elided() && run.plan().display().ends_with('…'));
		assert_eq!(run.plan().original(), long);
		let path = fonts
			.styled("C:/a/very/long/way/to/file.txt", &style.cut(Cut::Middle), 120.)
			.unwrap()
			.unwrap();
		assert!(path.plan().display().starts_with("C:/") && path.plan().display().ends_with(".txt"));
		assert_eq!(ink(&mut fonts, area(10., 10., 2., 20.), "Wide", &style), None);

		// An unset role uses the body face. A bold one is wider and does not disturb the body.
		let strong = style.role(FontRole::Strong);
		let body = fonts.text_extent("Wide", &style, 120.).unwrap();
		assert_eq!(fonts.text_extent("Wide", &strong, 120.).unwrap(), body);
		let bold = Typeface {
			bold: true,
			..Default::default()
		};
		fonts.set_role(FontRole::Strong, Fonts::system_typeface(bold).unwrap());
		assert!(fonts.text_extent("Wide", &strong, 120.).unwrap().0 > body.0);
		assert_eq!(fonts.text_extent("Wide", &style, 120.).unwrap(), body);
		fonts.set_role(FontRole::Body, Fonts::system().unwrap());
		assert!(fonts.text_extent("Wide", &strong, 120.).unwrap().0 > body.0);
	}

	#[test]
	fn every_system_typeface_covers_latin_and_japanese() {
		for (serif, bold) in [(false, false), (false, true), (true, false), (true, true)] {
			let fonts = Fonts::system_typeface(Typeface { serif, bold }).unwrap();
			assert_eq!(fonts.missing(r"C:\ ¥ Aa あカ日本語"), None, "serif {serif} bold {bold}");
			let f = &fonts.faces()[0];
			assert!(serif || f.glyph_id('\\') != f.glyph_id('¥'));
		}
	}
}
