//! Built-in form visuals. Supply a drawing surface or use software::Canvas.
//! Retain the emitted placements for pointer dispatch and IME positioning.
use crate::{Error, Field, Form, Mode, Part, Plan, Row, Rows};
use unuit::{
	Bounds,
	layout::{FieldRow, LayoutError},
};

pub trait Prepared {
	fn plan(&self) -> &Plan;
}
impl Prepared for Plan {
	fn plan(&self) -> &Plan {
		self
	}
}
impl<T: Prepared> Prepared for std::sync::Arc<T> {
	fn plan(&self) -> &Plan {
		self.as_ref().plan()
	}
}

/// All dimensions are logical. RGB colors are 0x00RRGGBB. Prepared runs may
/// be shared cache handles. Clip text to the viewport after applying scroll.
pub trait Surface {
	type Text: Prepared;
	/// Intersect with the current clip, restoring it on return. Required for
	/// scrollable content and clipped workspace visuals (such as
	/// `TabStyle::Folder` tabs). Do not silently draw outside an unsupported clip.
	fn clipped<R>(&mut self, _: Bounds, _draw: impl FnOnce(&mut Self) -> R) -> Result<R, Error>
	where
		Self: Sized,
	{
		Err(Error::InvalidMetric)
	}
	/// Physical-to-logical DPI scale factor of this surface (`1.0` by default).
	/// Used by fractional-DPI-aware widgets (such as `TabStyle::Folder`) to snap
	/// shared borders to physical pixel edges consistently across measure, paint, and hit-testing.
	fn scale_factor(&self) -> f32 {
		1.0
	}
	fn prepare(&mut self, text: &str, size: f32, height: f32, mode: Mode) -> Result<Self::Text, Error>;
	fn text(&mut self, viewport: Bounds, run: &Self::Text, color: u32, scroll: f32);
	/// Zero stroke fills the shape. Other strokes are inside the rectangle.
	fn rect(&mut self, bounds: Bounds, radius: f32, color: u32, stroke: f32);
}

#[derive(Clone, Copy, Debug)]
pub struct Colors {
	pub fill: u32,
	pub border: u32,
	pub text: u32,
	pub muted: u32,
	pub focus: u32,
	pub selection: u32,
	pub error: u32,
	pub alert: u32,
}
impl Default for Colors {
	fn default() -> Self {
		Self {
			fill: 0xffffff,
			border: 0x7b8494,
			text: 0x182330,
			muted: 0x4d5b70,
			focus: 0x144dba,
			selection: 0xc0d9ff,
			error: 0xa72b14,
			alert: 0xffeee7,
		}
	}
}
#[derive(Clone, Copy, Debug)]
pub struct Style {
	pub rows: Rows,
	pub colors: Colors,
	pub radius: f32,
	pub inset_left: f32,
	pub inset_right: f32,
	pub size: f32,
	pub line_height: f32,
	pub show_caret: bool,
	pub outline: bool,
}
impl Default for Style {
	fn default() -> Self {
		Self {
			rows: Rows::default(),
			colors: Colors::default(),
			radius: 7.,
			inset_left: 10.,
			inset_right: 10.,
			size: 15.,
			line_height: 24.,
			show_caret: true,
			outline: true,
		}
	}
}
#[derive(Debug, PartialEq)]
pub enum PaintError {
	Layout(LayoutError),
	Text(Error),
}
impl From<Error> for PaintError {
	fn from(e: Error) -> Self {
		Self::Text(e)
	}
}

/// The editable value, not the placeholder, supplies hit testing. The
/// leading area belongs to the editor; trailing actions belong to the host.
pub struct Placement<K, T> {
	/// The measured label area, separate from the interactive editor.
	pub label: Option<Bounds>,
	pub id: K,
	pub bounds: FieldRow,
	pub viewport: Bounds,
	pub scroll: f32,
	pub anchor: f32,
	pub enabled: bool,
	pub focused: bool,
	run: T,
	pub(crate) clip: Option<Bounds>,
}
impl<K: Eq + Copy, T: Prepared> Placement<K, T> {
	pub fn hit(&self, x: f32, y: f32) -> bool {
		self.enabled && self.clip.is_none_or(|c| c.contains(x, y)) && self.bounds.frame.contains(x, y) && !self.bounds.action.contains(x, y)
	}
	/// Call after a hit, or during a captured drag. Stale text is rejected.
	pub fn point(&self, form: &mut Form<K>, x: f32, extend: bool) -> Result<(), Error> {
		if !self.enabled || !form.enabled(self.id) || !form.is_active() {
			return Err(Error::InvalidBoundary);
		}
		let field = form.field_mut(self.id).ok_or(Error::InvalidBoundary)?;
		field.point(self.run.plan(), x - self.viewport.x, self.scroll, extend)?;
		form.focus_on(self.id);
		Ok(())
	}
}
pub(crate) fn caption<S: Surface>(canvas: &mut S, b: Bounds, s: &str, size: f32, ink: u32, wrap: bool) -> Result<(), Error> {
	if s.is_empty() || b.w <= 0. || b.h <= 0. {
		return Ok(());
	}
	let h = (size * 1.28).min(b.h);
	// Avoid cutting through a line. Hosts can increase Rows feedback height
	// to show the full message or expose it separately for accessibility.
	let run = if wrap && b.h >= 2. * h {
		let wrapped = canvas.prepare(s, size, h, Mode::Wrap(b.w))?;
		if h * wrapped.plan().lines().len() as f32 <= b.h {
			wrapped
		} else {
			canvas.prepare(s, size, h, Mode::End(b.w))?
		}
	} else {
		canvas.prepare(s, size, h, Mode::End(b.w))?
	};
	let height = (h * run.plan().lines().len() as f32).min(b.h);
	canvas.text(b.local(0., (b.h - height) * 0.5, b.w, height), &run, ink, 0.);
	Ok(())
}
impl Style {
	pub(crate) fn draw<K: Copy, S: Surface>(self, r: Row<'_, K>, canvas: &mut S) -> Result<Placement<K, S::Text>, Error> {
		let b = r.bounds;
		let c = self.colors;
		let ink = if r.enabled { c.text } else { c.muted };
		let invalid = r.field.issue().is_some();
		let viewport = b.text.local(
			self.inset_left,
			((b.text.h - self.line_height) * 0.5).floor(),
			b.text.w - self.inset_left - self.inset_right,
			self.line_height,
		);
		let shown = r.field.display();
		let run = canvas.prepare(&shown.text, self.size, self.line_height, Mode::Natural)?;
		let g = Field::geometry_for(shown, run.plan(), viewport.w - 2., r.field.scroll)?;
		if !r.field.composing() {
			r.field.scroll = g.scroll;
		}
		if let Some(label) = r.label {
			caption(canvas, label, r.caption.label, 15., ink, true)?;
		}
		if let Some(message) = r.message() {
			let note = b.feedback;
			let mut content = note;
			if invalid {
				if r.label.is_none() && note.w >= 60. {
					canvas.rect(note, 9., c.alert, 0.);
					let dot = note.local(9., (note.h - 17.) * 0.5, 17., 17.);
					canvas.rect(dot, 8.5, c.error, 1.5);
					caption(canvas, dot.local(6., 0., 10., 17.), "!", 13., c.error, false)?;
					content = note.local(34., 0., note.w - 41., note.h);
				} else {
					canvas.rect(note.local(0., 2., 3f32.min(note.w), (note.h - 4.).max(0.)), 1., c.error, 0.);
					content = note.split_left(9., 0.).1;
				}
			}
			caption(
				canvas,
				content,
				message,
				if r.label.is_none() { 12.5 } else { 14. },
				if invalid { c.error } else { c.muted },
				true,
			)?;
		}
		canvas.rect(b.frame, self.radius, c.fill, 0.);
		if r.focused || invalid || self.outline {
			canvas.rect(
				b.frame,
				self.radius,
				if r.focused {
					c.focus
				} else if invalid {
					c.error
				} else {
					c.border
				},
				if r.focused { 1.5 } else { 1. },
			);
		}
		if let Some(s) = r.placeholder() {
			let mut hint = viewport;
			if !r.caption.shortcut.is_empty() && viewport.w >= 120. {
				let width = 64.;
				hint.w -= width + 6.;
				caption(
					canvas,
					viewport.local(viewport.w - width, 0., width, viewport.h),
					r.caption.shortcut,
					13.,
					c.muted,
					false,
				)?;
			}
			caption(canvas, hint, s, 13., c.muted, false)?;
		} else {
			let h = viewport.h;
			g.paint(r.focused, self.show_caret, |part| match part {
				Part::Selection(range) => canvas.rect(viewport.local(range.start, 0., range.end - range.start, h), 2., c.selection, 0.),
				Part::Text { scroll } => canvas.text(viewport, &run, ink, scroll),
				Part::Underline(range) => canvas.rect(viewport.local(range.start, h - 1., range.end - range.start, 1.), 0., c.focus, 0.),
				Part::Caret(x) => canvas.rect(viewport.local(x, 2., 1., h - 4.), 0., c.focus, 0.),
			});
		}
		Ok(Placement {
			label: r.label,
			id: r.id,
			bounds: b,
			viewport,
			scroll: g.scroll,
			anchor: viewport.x + g.anchor,
			clip: None,
			enabled: r.enabled,
			focused: r.focused,
			run,
		})
	}
}
impl<K: Copy + Eq> Form<K> {
	/// Paint declared text inputs **only**. Use [Form::paint_all] for mixed forms.
	/// Neither reruns validation. Reserve optional
	/// leading/trailing slots in Rows and draw custom affordances afterwards.
	/// Discard the frame and its placements on a backend error.
	pub fn paint<S: Surface>(
		&mut self,
		area: Bounds,
		style: Style,
		surface: &mut S,
		mut placed: impl FnMut(Placement<K, S::Text>),
	) -> Result<f32, PaintError> {
		let rows = style.checked_rows()?;
		let mut result = Ok(());
		let h = self
			.rows(area, rows, |r| {
				if result.is_ok() {
					result = style.draw(r, surface).map(&mut placed);
				}
			})
			.map_err(PaintError::Layout)?;
		result?;
		Ok(h)
	}
}
impl Style {
	pub(crate) fn checked_rows(self) -> Result<Rows, PaintError> {
		let style = self;
		if [style.radius, style.inset_left, style.inset_right, style.size, style.line_height]
			.iter()
			.any(|n| !n.is_finite() || *n < 0.)
			|| style.size == 0.
			|| style.line_height <= 4.
			|| style.line_height > style.rows.input_height
		{
			return Err(PaintError::Layout(LayoutError::InvalidBounds));
		}
		let mut rows = style.rows;
		if !rows.min_text.is_finite() || rows.min_text < 0. {
			return Err(PaintError::Layout(LayoutError::InvalidBounds));
		}
		rows.min_text = rows.min_text.max(style.inset_left + style.inset_right + 3.);
		Ok(rows)
	}
}

/// Startup presentation for a Workbench project and its native windows.
/// Font selection stays with the host. Symbols only extend its fallback chain.
/// The optional UNAPP record consists of five tab-separated fields: @ui,
/// dark or light, font size (10..=24 DIP), natural or tabular digits and
/// up to 64 fallback characters (a single dash means none).
/// Startup settings are applied before the window's configure hook.
/// With no record the host keeps its own defaults.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Presentation<'a> {
	pub dark: bool,
	pub size: u8,
	pub tabular: bool,
	pub symbols: &'a str,
}
#[cfg(feature = "live")]
impl<'a> From<unuit_workbench::Presentation<'a>> for Presentation<'a> {
	fn from(p: unuit_workbench::Presentation<'a>) -> Self {
		Self {
			dark: p.dark,
			size: p.size,
			tabular: p.tabular,
			symbols: p.symbols,
		}
	}
}
impl Presentation<'_> {
	pub fn background(self) -> u32 {
		if self.dark { 0x11151d } else { 0xf2f5fa }
	}
	pub fn style<K>(self) -> crate::PanelStyle<K> {
		let mut s = crate::PanelStyle::default();
		s.field.size = self.size as f32;
		s.field.line_height = s.field.line_height.max(s.field.size * 1.4);
		if self.dark {
			s.field.colors = Colors {
				fill: 0x1b212c,
				border: 0x52657e,
				text: 0xedf2fa,
				muted: 0xaab9cf,
				focus: 0xffdcac,
				selection: 0x345054,
				error: 0xffa89d,
				alert: 0x48272b,
			};
			s.primary = 0x8dd9cd;
			s.on_primary = 0x112a27;
		}
		s
	}
	#[cfg(feature = "system-fonts")]
	pub fn apply_fonts(self, fonts: &mut crate::software::Fonts) -> std::io::Result<()> {
		fonts.tabular_digits(self.tabular);
		for ch in self.symbols.chars() {
			fonts.ensure_symbol(ch)?;
		}
		Ok(())
	}
}
