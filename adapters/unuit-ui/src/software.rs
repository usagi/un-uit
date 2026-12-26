//! CPU renderer re-exported from [`unuit_canvas`] with `standard::Surface` adapters.
//!
//! ```
//! use unuit_ui::{Form, Input, software::{Canvas, Fonts}};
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
//! assert_eq!(fields.len(), 2);
//! # }
//! ```
//!
//! Everything needed for styled text is here too, without depending on `unuit-canvas`.
//!
//! ```
//! use unuit_ui::software::{Align, Canvas, Cut, FontRole, Fonts, TextStyle};
//! const TITLE: TextStyle = TextStyle::new(20.).role(FontRole::Heading).valign(Align::Center);
//! const PATH: TextStyle = TextStyle::new(13.).cut(Cut::Middle);
//! # fn example(canvas: &mut Canvas<'_>, heading: Fonts, fonts: &mut Fonts) -> Result<(), unuit_ui::Error> {
//! fonts.set_role(FontRole::Heading, heading);
//! canvas.styled_text(unuit::area(20., 16., 360., 40.), "Backup", &TITLE, 0x202020)?;
//! canvas.styled_text(unuit::area(20., 56., 360., 20.), "C:/data/2026/backup.zip", &PATH, 0x606060)?;
//! # Ok(())
//! # }
//! ```
use crate::{
	Error, Mode, Plan,
	standard::{Prepared, Surface},
};
use std::sync::Arc;
use unuit::Bounds;

#[cfg(feature = "color-emoji")]
pub use unuit_canvas::ColorEmojiStatus;
#[cfg(feature = "expressive")]
pub use unuit_canvas::PolyPoint;
#[cfg(feature = "system-fonts")]
pub use unuit_canvas::Typeface;
pub use unuit_canvas::{
	Align, Canvas, Cut, FontArc, FontRole, Fonts, InvalidFont, Measure, PixelGrid, Rgb, Run, TextStyle, blend_rgb, mix_rgb, shrink_rgba,
};
#[cfg(feature = "shaping")]
pub use unuit_canvas::{PositionedGlyph, ShapedLine, ShapedParagraph};

impl Prepared for Run {
	fn plan(&self) -> &Plan {
		<Run as unuit_canvas::Prepared>::plan(self)
	}
}

impl Surface for Canvas<'_> {
	type Text = Arc<Run>;
	fn scale_factor(&self) -> f32 {
		self.scale()
	}
	fn clipped<R>(&mut self, b: Bounds, draw: impl FnOnce(&mut Self) -> R) -> Result<R, Error> {
		<Canvas<'_> as unuit_canvas::Surface>::clipped(self, b, draw)
	}
	fn prepare(&mut self, text: &str, size: f32, height: f32, mode: Mode) -> Result<Self::Text, Error> {
		<Canvas<'_> as unuit_canvas::Surface>::prepare(self, text, size, height, mode)
	}
	fn text(&mut self, b: Bounds, run: &Self::Text, ink: u32, scroll: f32) {
		<Canvas<'_> as unuit_canvas::Surface>::text(self, b, run, ink, scroll)
	}
	fn rect(&mut self, b: Bounds, radius: f32, color: u32, stroke: f32) {
		<Canvas<'_> as unuit_canvas::Surface>::rect(self, b, radius, color, stroke)
	}
}

impl Surface for Measure<'_> {
	type Text = Arc<Run>;
	fn clipped<R>(&mut self, b: Bounds, draw: impl FnOnce(&mut Self) -> R) -> Result<R, Error> {
		<Measure<'_> as unuit_canvas::Surface>::clipped(self, b, draw)
	}
	fn prepare(&mut self, text: &str, size: f32, height: f32, mode: Mode) -> Result<Self::Text, Error> {
		<Measure<'_> as unuit_canvas::Surface>::prepare(self, text, size, height, mode)
	}
	fn rect(&mut self, b: Bounds, radius: f32, color: u32, stroke: f32) {
		<Measure<'_> as unuit_canvas::Surface>::rect(self, b, radius, color, stroke)
	}
	fn text(&mut self, b: Bounds, run: &Self::Text, ink: u32, scroll: f32) {
		<Measure<'_> as unuit_canvas::Surface>::text(self, b, run, ink, scroll)
	}
}

#[cfg(all(test, feature = "system-fonts"))]
#[test]
fn fonts_measure_computes_form_height() {
	let Ok(mut fonts) = Fonts::system() else {
		return;
	};
	let mut form = crate::Form::declare([crate::Input::new(1, "Name"), crate::Input::new(2, "Path")]).unwrap();
	let h = form.measure_panel(320., Default::default(), &mut fonts.measure()).unwrap();
	assert!(h > 0.);
}
