use super::{ChoiceKind, Control, Form, Hit, Kind, Row, controls::Visual};
use crate::{
	Error, Mode,
	standard::{PaintError, Placement, Prepared, Style, Surface, caption},
};
use unuit::{Bounds, layout::LayoutError};

/// Shared metrics and transient pointer feedback. Use the same logical units
/// as the text fields. The host owns capture and invalidation.
#[derive(Clone, Copy)]
pub struct PanelStyle<K> {
	pub field: Style,
	pub primary: u32,
	pub on_primary: u32,
	pub hot: Option<Hit<K>>,
	pub pressed: Option<Hit<K>>,
}
impl<K> Default for PanelStyle<K> {
	fn default() -> Self {
		let field = Style::default();
		Self {
			primary: field.colors.focus,
			on_primary: field.colors.fill,
			field,
			hot: None,
			pressed: None,
		}
	}
}
pub enum Placed<K, T> {
	Field(Placement<K, T>),
	Widget {
		target: Hit<K>,
		bounds: Bounds,
		enabled: bool,
		selected: bool,
		focused: bool,
	},
}
impl<K: Copy + Eq, T: Prepared> Placed<K, T> {
	pub fn hit(&self, x: f32, y: f32) -> Option<Hit<K>> {
		match self {
			Self::Field(p) => p.hit(x, y).then_some(Hit { id: p.id, item: None }),
			Self::Widget {
				target, bounds, enabled, ..
			} => (*enabled && bounds.contains(x, y)).then_some(*target),
		}
	}
}
impl crate::LayoutCapture {
	/// Snapshot the same placements used for hit testing, relative to parent.
	/// Map each target to a stable document ID, or return None to leave it host-owned.
	pub fn from_placements<K: Copy, T>(
		parent: Bounds,
		placed: &[Placed<K, T>],
		mut map: impl FnMut(Hit<K>) -> Option<u32>,
	) -> Result<Self, String> {
		let mut capture = Self::new([parent.w, parent.h])?;
		for p in placed {
			let (hit, b) = match p {
				Placed::Field(p) => (Hit { id: p.id, item: None }, p.bounds.frame),
				Placed::Widget { target, bounds, .. } => (*target, *bounds),
			};
			if let Some(id) = map(hit) {
				capture.record(id, [b.x - parent.x, b.y - parent.y, b.w, b.h])?;
			}
		}
		Ok(capture)
	}
}
/// A retained form in a host-owned, clipped rectangle. Coordinates are logical
/// and relative to the host. Keep one mount per region. The host owns keyboard,
/// IME, drag gestures and focus across regions. Use Router for full winit input.
pub struct MountedForm<K, T> {
	form: Form<K>,
	area: Option<Bounds>,
	placed: Vec<Placed<K, T>>,
	captured: bool,
	style: PanelStyle<K>,
}
impl<K: Copy + Eq, T: Prepared> MountedForm<K, T> {
	pub fn new(form: Form<K>) -> Self {
		Self {
			form,
			area: None,
			placed: Vec::new(),
			captured: false,
			style: PanelStyle::default(),
		}
	}
	pub fn form(&self) -> &Form<K> {
		&self.form
	}
	/// External changes may replace rows or move controls. Repaint before input.
	pub fn edit(&mut self) -> &mut Form<K> {
		self.invalidate();
		&mut self.form
	}
	pub fn placements(&self) -> &[Placed<K, T>] {
		&self.placed
	}
	/// Call on hide, DPI/metric change or capture loss. Does not reset the editor.
	/// A pending release remains consumed, so cancellation cannot click through.
	pub fn invalidate(&mut self) {
		self.area = None;
		self.placed.clear();
		self.style.cancel();
	}
	/// Requires Surface::clipped. Pointer state belongs to this mount, not the
	/// supplied palette. A failed paint leaves no usable targets.
	pub fn paint(&mut self, area: Bounds, mut style: PanelStyle<K>, surface: &mut impl Surface<Text = T>) -> Result<f32, PaintError> {
		if self.area != Some(area) {
			self.invalidate()
		}
		style.hot = self.style.hot;
		style.pressed = self.style.pressed;
		self.style = style;
		self.placed.clear();
		let result = surface
			.clipped(area, |s| self.form.paint_all(area, style, s, |p| self.placed.push(p)))
			.map_err(PaintError::from)
			.and_then(|v| v);
		if result.is_ok() {
			self.area = Some(area);
		} else {
			self.invalidate();
		}
		result
	}
	pub fn hit(&self, x: f32, y: f32) -> Option<Hit<K>> {
		if !self.area?.contains(x, y) {
			return None;
		}
		self.placed.iter().rev().find_map(|p| p.hit(x, y))
	}
	/// Return whether hover feedback changed. Supply None on pointer leave.
	pub fn hover(&mut self, at: Option<(f32, f32)>) -> bool {
		let hit = at.and_then(|(x, y)| self.hit(x, y));
		std::mem::replace(&mut self.style.hot, hit) != hit
	}
	/// True asks the host to deliver the matching release, even outside.
	pub fn press(&mut self, x: f32, y: f32) -> bool {
		let hit = self.hit(x, y);
		self.style.press(hit);
		self.captured = hit.is_some();
		self.captured
	}
	/// None means no captured press. A release elsewhere consumes the gesture.
	pub fn release(&mut self, x: f32, y: f32) -> Result<Option<crate::Outcome<K>>, Error> {
		if !std::mem::take(&mut self.captured) {
			return Ok(None);
		}
		let Some(target) = self.style.pressed else {
			return Ok(Some(crate::Outcome::Consumed));
		};
		let hit = self.hit(x, y);
		if hit == Some(target)
			&& let Some(Placed::Field(field)) = self.placed.iter().rev().find(|p| p.hit(x, y) == hit)
		{
			self.style.cancel();
			field.point(&mut self.form, x, false)?;
			return Ok(Some(crate::Outcome::Focus(Some(target.id))));
		}
		Ok(Some(self.style.release(&mut self.form, hit)))
	}
}
fn tint(a: u32, b: u32, weight: u32) -> u32 {
	let ch = |s: u32| ((((a >> s) & 255) * (16 - weight) + ((b >> s) & 255) * weight) / 16) << s;
	ch(16) | ch(8) | ch(0)
}
pub(super) fn tick(s: &mut impl Surface, b: Bounds, ink: u32) {
	for i in 0..=10 {
		let y = if i < 4 { 7 + i } else { 15 - i };
		s.rect(b.local((i + 3) as f32, y as f32, 2., 2.), 0.6, ink, 0.);
	}
}
impl<K: Eq + Copy> PanelStyle<K> {
	/// Supply the current hit from the painted placements on each edge.
	pub fn press(&mut self, hit: Option<Hit<K>>) {
		self.hot = hit;
		self.pressed = hit;
	}
	pub fn cancel(&mut self) {
		self.hot = None;
		self.pressed = None;
	}
	pub fn release(&mut self, form: &mut Form<K>, hit: Option<Hit<K>>) -> crate::Outcome<K> {
		self.hot = hit;
		match self.pressed.take() {
			Some(target) if Some(target) == hit => form.click(target),
			_ => crate::Outcome::Consumed,
		}
	}
	pub(super) fn fill(&self, target: Hit<K>, enabled: bool, base: u32, ink: u32) -> u32 {
		if !enabled {
			return tint(self.field.colors.fill, self.field.colors.muted, 2);
		}
		if self.hot == Some(target) {
			tint(base, ink, if self.pressed == Some(target) { 4 } else { 2 })
		} else {
			base
		}
	}
	pub(super) fn ring(&self, s: &mut impl Surface, b: Bounds, ink: u32) {
		s.rect(b.inset(3., 3.), (self.field.radius - 2.).max(1.), ink, 1.5)
	}
}
fn centered(s: &mut impl Surface, b: Bounds, label: &str, size: f32, ink: u32) -> Result<(), Error> {
	let h = (size * 1.35).min(b.h);
	let run = s.prepare(label, size, h, Mode::End(b.w))?;
	let w = run.plan().lines().next().map_or(0., |l| l.width());
	let offset = ((b.w - w) * 0.5).max(0.);
	s.text(b.local(offset, (b.h - h) * 0.5, b.w - offset, h), &run, ink, 0.);
	Ok(())
}
impl<K: Eq + Copy> Control<K> {
	pub(super) fn joins(&self, other: Option<&Self>, top: bool) -> bool {
		let Some(other) = other else { return false };
		matches!(self.visual.as_deref(),Some(Visual::Action{join:Some((id,t)),..}) if *id==other.id && *t==top)
			&& matches!(other.visual.as_deref(),Some(Visual::Action{join:Some((id,t)),..}) if *id==self.id && *t!=top)
	}
	fn fitted(&self, mut rows: crate::Rows) -> crate::Rows {
		if let Some(spec) = &self.spec {
			if rows.label_height > 0. {
				rows.label_height = rows.label_height.max(spec.measured[0]);
			}
			if let unuit::layout::Feedback::Below(h) = &mut rows.feedback {
				*h = h.max(spec.measured[1]);
			}
		}
		rows
	}
	fn height(&self, rows: crate::Rows) -> f32 {
		let rows = self.fitted(rows);
		#[cfg(feature = "data")]
		if let Some(Visual::Choices(g)) = self.visual.as_deref()
			&& let Some(d) = &g.data
		{
			return rows.input_height * (g.limit as f32 + if d.header() { 1. } else { 0. });
		}
		match self.visual.as_deref() {
			Some(Visual::Action { height, .. }) => *height,
			#[cfg(feature = "routing")]
			Some(Visual::Choices(g)) if g.palette => rows.input_height * g.limit as f32,
			Some(Visual::Choices(g)) => g
				.flow
				.as_ref()
				.map_or_else(|| rows.input_height * g.options.len().min(g.limit).max(1) as f32, |f| f.size.height),
			Some(Visual::Check(_)) => rows.input_height,
			None if self.spec.is_some() => rows.label_height + rows.label_gap() + rows.body_height(),
			None => 0.,
		}
	}
}
use unuit::layout::Track;
/// A stored row solver. Track arrays and resolved edges stay on the stack
/// during measurement and painting.
pub(super) type Columns =
	Box<dyn Fn(Bounds, &mut dyn FnMut(&[Bounds]) -> Result<f32, PaintError>) -> Result<f32, PaintError> + Send + Sync>;
impl<K> Control<K> {
	/// Use the next n columns, wrapping before this control when necessary.
	/// Compound actions take their span from the upper button.
	pub fn span(mut self, n: usize) -> Self {
		self.span = n.max(1);
		self
	}
	pub fn full_row(self) -> Self {
		self.span(usize::MAX)
	}
}
#[derive(Default)]
struct Cursor {
	second: bool,
	col: usize,
	top: f32,
	height: f32,
	last: Bounds,
}
pub(super) struct Panel<K> {
	height: f32,
	pub(super) scroll: crate::scroll::Scroll,
	preferred_offset: f32,
	pub(super) frame: Option<Bounds>,
	focus: Option<K>,
}
impl<K> Panel<K> {
	// A taller satellite can temporarily clamp the offset. Respect any
	// intervening scroll or focus change when the panel returns.
	fn resize_view(&mut self, frame: Bounds, height: f32) -> Result<(), Error> {
		let previous = self.scroll.offset();
		let changed = previous != self.preferred_offset.min(self.scroll.limit());
		let content_changed = self.frame.is_some_and(|old| (height - old.h).max(0.) != self.scroll.limit());
		self.scroll.layout(frame, height)?;
		if changed {
			self.preferred_offset = previous;
		}
		if content_changed {
			self.preferred_offset = self.scroll.offset();
		}
		self.frame = Some(frame);
		self.scroll.seek(self.preferred_offset);
		Ok(())
	}
}
#[test]
fn temporary_resize_preserves_scroll_unless_user_moves() {
	let mut panel = Panel::<u32> {
		height: 100.,
		scroll: Default::default(),
		preferred_offset: 0.,
		frame: None,
		focus: None,
	};
	let frame = |h| unuit::area(0., 0., 120., h);
	panel.resize_view(frame(100.), 300.).unwrap();
	panel.scroll.seek(180.);
	panel.resize_view(frame(320.), 300.).unwrap();
	assert_eq!(panel.scroll.offset(), 0.);
	panel.resize_view(frame(150.), 300.).unwrap();
	assert_eq!(panel.scroll.offset(), 150.);
	panel.resize_view(frame(100.), 300.).unwrap();
	assert_eq!(panel.scroll.offset(), 180.);
	panel.resize_view(frame(150.), 300.).unwrap();
	panel.scroll.by(-10.);
	panel.resize_view(frame(100.), 300.).unwrap();
	assert_eq!(panel.scroll.offset(), 140.);
}
impl Cursor {
	fn next<K: Copy + Eq>(
		&mut self,
		controls: &[Control<K>],
		i: usize,
		columns: &[Bounds],
		rows: crate::Rows,
		split: Option<super::Split<K>>,
	) -> Option<Bounds> {
		let a = &controls[i];
		if a.visual.is_none() && a.spec.is_none() {
			return None;
		}
		let h = a.height(rows);
		if a.joins(i.checked_sub(1).map(|j| &controls[j]), false) {
			if self.second || split.is_some_and(|s| s.layout(columns[0]).is_some()) {
				self.top += h;
				self.height = self.height.max(self.top - rows.row_gap);
			}
			self.last = Bounds {
				y: self.last.bottom(),
				h,
				..self.last
			};
			return Some(self.last);
		}
		if let Some(split) = split
			&& let Some([left, _, right]) = split.layout(columns[0])
		{
			if split.before == a.id {
				self.second = true;
				self.top = 0.;
			}
			let pane = if self.second { right } else { left };
			self.last = pane.local(0., self.top, pane.w, h);
			self.top += h + rows.row_gap;
			self.height = self.height.max(self.top - rows.row_gap);
			return Some(self.last);
		}
		#[cfg(feature = "repeat")]
		if a.row_start && self.col > 0 {
			self.top = self.height + rows.row_gap;
			self.col = 0
		}
		let n = a.span.min(columns.len());
		if self.col + n > columns.len() {
			self.top = self.height + rows.row_gap;
			self.col = 0;
		}
		let start = columns[self.col];
		self.col += n;
		let end = columns[self.col - 1];
		let pair = if a.joins(controls.get(i + 1), true) {
			controls[i + 1].height(rows)
		} else {
			0.
		};
		self.height = self.height.max(self.top + h + pair);
		self.last = start.local(0., self.top, end.right() - start.x, h);
		Some(self.last)
	}
}
fn resolve(cols: &Option<Columns>, area: Bounds, mut f: impl FnMut(&[Bounds]) -> Result<f32, PaintError>) -> Result<f32, PaintError> {
	match cols {
		Some(solve) => solve(area, &mut f),
		None => f(&[area]),
	}
}
impl<K: Copy + Eq> Form<K> {
	/// Use Track minima, preferences and growth weights. When the complete
	/// row cannot fit, stack in declaration order. No editor is recreated.
	pub fn columns<const N: usize>(&mut self, gap: f32, tracks: [Track; N]) -> Result<(), LayoutError> {
		if N == 0 {
			return Err(LayoutError::InvalidBounds);
		}
		// Reject invalid constraints before applying the control minimum.
		unuit::area(0., 0., f32::MAX, 1.).row(gap, tracks)?;
		let tracks = tracks.map(|mut t| {
			if t.min < 56. {
				t.min = 56.;
				t.preferred = t.preferred.max(56.);
			}
			t
		});
		unuit::area(0., 0., f32::MAX, 1.).row(gap, tracks)?;
		self.split = None;
		self.columns = Some(Box::new(move |area, visit| match area.row(gap, tracks) {
			Ok(cells) => visit(&cells),
			Err(LayoutError::TooSmall { .. }) => visit(&[area]),
			Err(e) => Err(PaintError::Layout(e)),
		}));
		Ok(())
	}
	/// Effective track count after the same minimum-width fallback used by paint.
	pub fn resolved_columns(&self, area: Bounds) -> Result<usize, PaintError> {
		let mut count = 0;
		resolve(&self.columns, area, |cells| {
			count = cells.len();
			Ok(0.)
		})?;
		Ok(count)
	}
	pub fn single_column(&mut self) {
		self.columns = None;
		self.split = None;
	}
	/// Grow stacked labels, descriptions and validation messages up to this
	/// many lines each. Zero restores the fixed metrics. Editors stay single-line.
	pub fn auto_text(&mut self, lines: usize) {
		self.auto_lines = lines;
		for c in &mut self.controls {
			if let Some(spec) = &mut c.spec {
				spec.measured = [0.; 2]
			}
		}
	}
	fn fit(&mut self, b: Bounds, field: Style, s: &mut impl Surface) -> Result<(), PaintError> {
		if self.auto_lines == 0 {
			return Ok(());
		}
		let rows = field.checked_rows()?;
		let controls = &mut self.controls;
		resolve(&self.columns, b, |cells| {
			let mut cursor = Cursor::default();
			for i in 0..controls.len() {
				let Some(cell) = cursor.next(controls, i, cells, rows, self.split) else {
					continue;
				};
				let a = &mut controls[i];
				let (Some(spec), Kind::Text(editor)) = (&mut a.spec, &a.kind) else {
					continue;
				};
				let height = |s: &mut _, text: &str, width: f32, size: f32| -> Result<f32, Error> {
					if text.is_empty() {
						return Ok(0.);
					}
					Ok(crate::scroll::fit_text(s, text, size, [0., 0.], [width, (self.auto_lines as f32 * size * 1.28).ceil()])?[1])
				};
				let issue = editor.issue();
				spec.measured = [
					if rows.label_height > 0. {
						height(s, spec.owned_label.as_deref().unwrap_or(spec.caption.label), cell.w, 15.)?
					} else {
						0.
					},
					if matches!(rows.feedback, unuit::layout::Feedback::Below(_)) {
						height(
							s,
							issue.unwrap_or(spec.caption.description),
							cell.w - if issue.is_some() { 9. } else { 0. },
							14.,
						)?
					} else {
						0.
					},
				];
			}
			Ok(0.)
		})?;
		Ok(())
	}
	/// Constrain the whole form to a scrollable frame. Header/footer controls
	/// can also be hosted separately or placed around a variable_list.
	pub fn scrollable(&mut self, height: f32) -> Result<(), Error> {
		if !height.is_finite() || height < 36. {
			return Err(Error::InvalidMetric);
		}
		if let Some(panel) = &mut self.panel {
			panel.height = height
		} else {
			self.panel = Some(Box::new(Panel {
				height,
				scroll: Default::default(),
				preferred_offset: 0.,
				frame: None,
				focus: None,
			}));
		}
		Ok(())
	}
	pub fn scroll_panel(&mut self, dy: f32) -> bool {
		self.active && self.panel.as_mut().is_some_and(|p| p.scroll.by(dy))
	}
	#[cfg(any(feature = "workspace", feature = "forms"))]
	pub(crate) fn reveal_focus(&mut self) {
		if let Some(panel) = &mut self.panel {
			panel.focus = None;
		}
	}
	/// Reveal the current table selection within both scrolling levels at next paint.
	/// A removed or superseded selection cancels the request. No focus transfer.
	#[cfg(feature = "data")]
	pub fn reveal_selected(&mut self, id: K) -> bool {
		self.reveal_row = None;
		let Some(g) = self.group_mut(id) else { return false };
		if g.table().is_none() {
			return false;
		}
		let Some(key) = g.selected else { return false };
		if !g.options.iter().any(|o| o.id == key) {
			return false;
		}
		self.reveal_row = Some((id, key));
		true
	}
	pub fn panel_offset(&self) -> Option<f32> {
		self.panel.as_ref().map(|p| p.scroll.offset())
	}
	/// Measure for the specified backend before reserving space.
	pub fn measure_panel(&mut self, width: f32, field: Style, s: &mut impl Surface) -> Result<f32, PaintError> {
		let b = unuit::area(0., 0., width - if self.panel.is_some() { 12. } else { 0. }, 1e7);
		self.fit(b, field, s)?;
		self.panel_height(unuit::area(0., 0., width, 1e7), field)
	}
	/// Fixed metrics or the last measurements from measure_panel / paint_all.
	pub fn panel_height(&self, area: Bounds, field: Style) -> Result<f32, PaintError> {
		#[cfg(feature = "routing")]
		if self.guide.is_some() {
			let total = self.body_height(area, field)? + self.guide_height();
			if total > area.h {
				return Err(PaintError::Layout(LayoutError::TooSmall { required: total as f64 }));
			}
			return Ok(total);
		}
		self.body_height(area, field)
	}
	fn body_height(&self, area: Bounds, field: Style) -> Result<f32, PaintError> {
		if let Some(p) = &self.panel {
			if area.h < p.height {
				return Err(PaintError::Layout(LayoutError::TooSmall { required: p.height as f64 }));
			}
			let content = area.local(0., 0., area.w - 12., 1e7);
			resolve(&self.columns, content, |cells| {
				Self::measure(&self.controls, content, field, cells, self.split)
			})?;
			return Ok(p.height);
		}
		resolve(&self.columns, area, |cells| {
			Self::measure(&self.controls, area, field, cells, self.split)
		})
	}
	fn measure(
		controls: &[Control<K>],
		area: Bounds,
		field: Style,
		cells: &[Bounds],
		split: Option<super::Split<K>>,
	) -> Result<f32, PaintError> {
		let rows = field.checked_rows()?;

		let bad = PaintError::Layout(LayoutError::InvalidBounds);
		if ![
			area.x,
			area.y,
			area.right(),
			area.bottom(),
			area.w,
			area.h,
			rows.row_gap,
			rows.input_height,
		]
		.iter()
		.all(|v| v.is_finite())
			|| area.w < 56.
			|| area.h < 0.
			|| rows.row_gap < 0.
			|| rows.input_height < 22.
		{
			return Err(bad);
		}
		let mut cursor = Cursor::default();
		for (i, a) in controls.iter().enumerate() {
			let Some(b) = cursor.next(controls, i, cells, rows, split) else {
				continue;
			};
			if !b.h.is_finite() || b.h < 22. || b.w <= 0. || !b.bottom().is_finite() {
				return Err(bad);
			}
			if a.spec.is_some() {
				a.fitted(rows).place(b).map_err(PaintError::Layout)?;
			}
		}
		let required = cursor.height;
		if required > area.h {
			return Err(PaintError::Layout(LayoutError::TooSmall { required: required as f64 }));
		}
		Ok(required)
	}
	/// Draw labeled controls and declared fields in tab order. Unlabeled host
	/// controls are skipped. Keep the emitted placements until the next layout.
	/// Discard partial output on a backend error. Does not run validation.
	pub fn paint_all<S: Surface>(
		&mut self,
		area: Bounds,
		style: PanelStyle<K>,
		s: &mut S,
		place: impl FnMut(Placed<K, S::Text>),
	) -> Result<f32, PaintError> {
		#[cfg(feature = "routing")]
		if self.guide.is_some() {
			let extra = self.guide_height();
			if area.w < 132. || area.h < extra {
				return Err(PaintError::Layout(LayoutError::InvalidBounds));
			}
			let height = self.paint_body(Bounds { h: area.h - extra, ..area }, style, s, place)?;
			let band = self.has_band();
			let total = if band { area.h } else { height + extra };
			let line = area.local(0., total - 34., area.w, 34.);
			self.draw_guide(area.local(0., height, area.w, extra), line, style, s)?;
			return Ok(total);
		}
		self.paint_body(area, style, s, place)
	}
	fn paint_body<S: Surface>(
		&mut self,
		area: Bounds,
		style: PanelStyle<K>,
		s: &mut S,
		mut place: impl FnMut(Placed<K, S::Text>),
	) -> Result<f32, PaintError> {
		let Some(panel) = self.panel.as_ref() else {
			return self.paint_content(area, style, s, place);
		};
		let height = panel.height;
		let frame = area.local(0., 0., area.w - 12., height);
		if area.h < height {
			return Err(PaintError::Layout(LayoutError::TooSmall { required: height as f64 }));
		}
		let full = frame.local(0., 0., frame.w, 1e7);
		self.fit(full, style.field, s)?;
		let panel = self.panel.as_mut().unwrap();
		let rows = style.field.checked_rows()?;
		let extent = resolve(&self.columns, full, |cells| {
			let h = Self::measure(&self.controls, full, style.field, cells, self.split)?;
			panel.resize_view(frame, h)?;
			#[cfg(feature = "data")]
			if let Some((id, key)) = self.reveal_row.take() {
				let mut cursor = Cursor::default();
				for i in 0..self.controls.len() {
					let Some(b) = cursor.next(&self.controls, i, cells, rows, self.split) else {
						continue;
					};
					if self.controls[i].id != id {
						continue;
					}
					let Some(Visual::Choices(g)) = self.controls[i].visual.as_deref_mut() else {
						break;
					};
					if g.selected != Some(key) || g.table().is_none() {
						break;
					}
					let Some(index) = g.options.iter().position(|o| o.id == key) else {
						break;
					};
					let saved = g.cursor;
					g.cursor = Some(index);
					g.reveal();
					g.cursor = saved;
					let table = g.table().unwrap();
					let unit = style.field.rows.input_height;
					let mut start = b.y - frame.y + if g.data.as_ref().unwrap().header() { unit } else { 0. };
					for option in &g.options[g.first..index] {
						start += unit * table.factor(option.id, g.limit)
					}
					let end = start + unit * table.factor(key, g.limit);
					panel.scroll.seek(panel.scroll.offset().max(end - frame.h).min(start));
					panel.preferred_offset = panel.scroll.offset();
					panel.focus = self.focus;
					break;
				}
			}
			if self.focus != panel.focus {
				let mut cursor = Cursor::default();
				for i in 0..self.controls.len() {
					if let Some(b) = cursor.next(&self.controls, i, cells, rows, self.split)
						&& Some(self.controls[i].id) == self.focus
					{
						let start = b.y - frame.y;
						panel.scroll.seek(panel.scroll.offset().max(start + b.h - frame.h).min(start));
						break;
					}
				}
				panel.preferred_offset = panel.scroll.offset();
				panel.focus = self.focus;
			}
			Ok(h)
		})?;
		let view = panel.scroll.layout(frame, extent)?;
		let bar = frame.local(frame.w, 0., 12., frame.h);
		let thumb = panel.scroll.thumb(bar);
		s.clipped(frame, |s| {
			self.paint_content(view.content(), style, s, |mut p| {
				match &mut p {
					Placed::Widget { bounds, .. } => {
						let Some(b) = view.visible(*bounds) else { return };
						*bounds = b
					}
					Placed::Field(f) => {
						if view.visible(f.bounds.frame).is_none() {
							return;
						}
						f.clip = Some(frame);
					}
				}
				place(p)
			})
		})??;
		if let Some(t) = thumb {
			s.rect(t.inset(3., 0.), 3., style.field.colors.border, 0.)
		}
		Ok(height)
	}
	fn paint_content<S: Surface>(
		&mut self,
		area: Bounds,
		style: PanelStyle<K>,
		s: &mut S,
		mut place: impl FnMut(Placed<K, S::Text>),
	) -> Result<f32, PaintError> {
		let field = style.field;
		if self.panel.is_none() {
			self.fit(area, field, s)?;
		}
		let rows = field.checked_rows()?;
		let c = field.colors;
		let focus = self.active_focus();
		let controls = &mut self.controls;
		resolve(&self.columns, area, |cells| {
			let required = Self::measure(controls, area, field, cells, self.split)?;
			let mut cursor = Cursor::default();
			for i in 0..controls.len() {
				let Some(b) = cursor.next(controls, i, cells, rows, self.split) else {
					continue;
				};
				if let Some(frame) = self.panel.as_ref().and_then(|p| p.frame)
					&& (b.bottom() < frame.y || b.y > frame.bottom())
				{
					#[cfg(feature = "forms")]
					if let Some(n) = controls[i].spec.as_mut().and_then(|s| s.number.as_mut()) {
						n.track = None;
					}
					#[cfg(feature = "data")]
					if let Some(Visual::Choices(g)) = controls[i].visual.as_deref_mut()
						&& let Some(d) = &mut g.data
					{
						d.hide()
					}
					if let Some(Visual::Choices(g)) = controls[i].visual.as_deref_mut()
						&& let Some(f) = g.flow.as_mut()
					{
						f.frame = None
					}
					continue;
				}
				let h = b.h;
				let control = &mut controls[i];
				let id = control.id;
				#[cfg(feature = "data")]
				if let Some(Visual::Choices(g)) = control.visual.as_deref_mut()
					&& g.data.is_some()
				{
					g.draw_data(id, b, (control.enabled, focus == Some(id)), style, s, &mut place)?;
					continue;
				}
				if let Some(Visual::Choices(g)) = control.visual.as_deref_mut()
					&& let Some(flow) = g.flow.as_mut()
				{
					let frame = b.inset(1., 1.);
					flow.prepare(&g.options, g.cursor, frame, field.size, g.middle, s)?;
					let view = flow.scroll.layout(frame, flow.top(g.options.len()))?;
					s.rect(b, field.radius, c.fill, 0.);
					let bar = frame.local(frame.w - 12., 0., 12., frame.h);
					s.clipped(frame, |s| -> Result<(), Error> {
						for j in flow.visible.clone() {
							let o = &g.options[j];
							let line = view.content().local(0., flow.top(j), frame.w - 12., flow.top(j + 1) - flow.top(j));
							let Some(bounds) = view.visible(line) else { continue };
							let target = Hit { id, item: Some(o.id) };
							let enabled = control.enabled && o.enabled;
							let selected = g.selected == Some(o.id);
							let focused = focus == Some(id) && g.cursor == Some(j);
							let ink = if enabled { c.text } else { c.muted };
							let fill = style.fill(target, enabled, if selected { c.selection } else { c.fill }, c.focus);
							s.rect(line.inset(1., 1.), 4., fill, 0.);
							if selected {
								tick(
									s,
									line.local(5., (line.h - 18.) / 2., 18., 18.),
									if enabled { c.focus } else { c.muted },
								);
							}
							let mut y = 5.;
							let lh = field.size * 1.28;
							for (k, part) in o.label.split('\n').enumerate() {
								let w = frame.w - 42.;
								let mode = if k == 1 && g.middle { Mode::Middle(w) } else { Mode::Wrap(w) };
								let run = s.prepare(part, field.size, lh, mode)?;
								let h = lh * run.plan().lines().len().max(1) as f32;
								let color = if k == 0 { ink } else { c.muted };
								if y + h > line.h - 4. {
									let tail = s.prepare(part, field.size, lh, Mode::End(w))?;
									s.text(line.local(25., y, w, (line.h - y - 2.).min(lh)), &tail, color, 0.);
									break;
								}
								s.text(line.local(25., y, w, h), &run, color, 0.);
								y += h;
								if y + lh > line.h - 4. {
									break;
								}
							}
							if focused {
								style.ring(s, line, c.focus)
							}
							place(Placed::Widget {
								target,
								bounds,
								enabled,
								selected,
								focused,
							});
						}
						Ok(())
					})??;
					if let Some(thumb) = flow.scroll.thumb(bar) {
						s.rect(thumb.inset(3., 0.), 3., c.border, 0.);
					}
					s.rect(b, field.radius, c.border, 1.);
					continue;
				}
				let a = &controls[i];
				let bottom = a.joins(i.checked_sub(1).map(|j| &controls[j]), false);
				let top = a.joins(controls.get(i + 1), true);
				let id = a.id;
				let target = Hit { id, item: None };
				let enabled = a.enabled;
				let focused = focus == Some(id);
				let ink = if enabled { c.text } else { c.muted };
				let r = field.radius.min(h * 0.5).min(b.w * 0.5);
				let mut selected = false;
				match a.visual.as_deref() {
					None => {
						let a = &mut controls[i];
						let rows = a.fitted(rows);
						if let (Some(spec), Kind::Text(editor)) = (&mut a.spec, &mut a.kind) {
							let (label, bounds) = rows.place(b).map_err(PaintError::Layout)?;
							#[cfg(feature = "forms")]
							let (bounds, unit, editor, display) = if let Some(n) = spec.number.as_mut() {
								let mut b = bounds;
								let unit = n.arrange(&mut b);
								let value = if n.track().is_some() {
									n.display_value(editor.value())
								} else {
									n.value()
								};
								(b, unit, n.display(editor), value)
							} else {
								(bounds, None, &mut **editor, 0)
							};
							let row = Row {
								id,
								caption: super::Caption {
									label: spec.owned_label.as_deref().unwrap_or(spec.caption.label),
									..spec.caption
								},
								label,
								bounds,
								enabled,
								focused,
								field: editor,
							};
							place(Placed::Field(field.draw(row, s)?));
							#[cfg(feature = "forms")]
							if let Some(n) = &spec.number {
								n.draw(s, field, unit, enabled, display)?
							}
						}
						continue;
					}
					Some(Visual::Action { label, primary, .. }) => {
						let primary = *primary && enabled;
						let ink = if primary { style.on_primary } else { ink };
						let fill = style.fill(target, enabled, if primary { style.primary } else { c.fill }, ink);
						s.rect(b, r, fill, 0.);
						if top || bottom {
							s.rect(b.local(0., if top { h - r } else { 0. }, b.w, r), 0., fill, 0.);
						}
						if !top {
							let border = if bottom {
								let above = controls[i - 1].height(rows);
								b.local(0., -above, b.w, h + above)
							} else {
								b
							};
							s.rect(border, r, c.border, 1.);
							if bottom {
								s.rect(b.local(0., 0., b.w, 1.), 0., c.border, 0.)
							}
						}
						centered(s, b.inset(9., 2.), label, field.size, ink)?;
						if focused {
							style.ring(s, b, if primary { ink } else { c.focus })
						}
					}
					Some(Visual::Check(label)) => {
						selected = matches!(a.kind, Kind::Toggle(true));
						s.rect(b, r, style.fill(target, enabled, c.fill, c.focus), 0.);
						let mark = b.local(10., (h - 18.) / 2., 18., 18.);
						if selected {
							s.rect(mark, 4., if enabled { c.focus } else { c.muted }, 0.);
							tick(s, mark, c.fill)
						} else {
							s.rect(mark, 4., c.border, 1.5)
						}
						caption(s, b.split_left(36., 0.).1.inset(2., 1.), label, field.size, ink, false)?;
						if focused {
							style.ring(s, b, c.focus)
						}
					}
					Some(Visual::Choices(g)) => {
						let count = g.options.len().min(g.limit);
						s.rect(b, r, c.fill, 0.);
						for (j, o) in g.options.iter().skip(g.first).take(count).enumerate() {
							let line = b.local(0., rows.input_height * j as f32, b.w, rows.input_height);
							let target = Hit { id, item: Some(o.id) };
							let enabled = enabled && o.enabled;
							let focused = focused && g.cursor == Some(j + g.first);
							let selected = g.selected == Some(o.id);
							let ink = if enabled { c.text } else { c.muted };
							let accent = if enabled { c.focus } else { c.muted };
							let fill = style.fill(target, enabled, if selected { c.selection } else { c.fill }, c.focus);
							s.rect(line.inset(2., 1.), r.min(5.), fill, 0.);
							let content = if count < g.options.len() {
								line.local(0., 0., line.w - 6., line.h)
							} else {
								line
							};
							let mark = content.local(10., (line.h - 18.) / 2., 18., 18.);
							match g.kind {
								ChoiceKind::Radio => {
									s.rect(mark, 9., if selected { accent } else { c.border }, 1.5);
									if selected {
										s.rect(mark.inset(4.5, 4.5), 4.5, accent, 0.)
									}
								}
								#[cfg(feature = "routing")]
								ChoiceKind::List if g.palette => {
									if selected {
										s.rect(mark.inset(7., 0.), 2., accent, 0.)
									}
								}
								ChoiceKind::List => {
									if selected {
										tick(s, mark, accent)
									}
								}
							}
							let text = content.inset(9., 1.).split_left(29., 0.).1;
							if g.middle {
								let h = (field.size * 1.28).min(text.h);
								let run = s.prepare(&o.label, field.size, h, Mode::Middle(text.w))?;
								s.text(text.local(0., (text.h - h) * 0.5, text.w, h), &run, ink, 0.);
							} else {
								caption(s, text, &o.label, field.size, ink, false)?;
							}
							if focused {
								style.ring(s, content, c.focus)
							}
							place(Placed::Widget {
								target,
								bounds: line,
								enabled,
								selected,
								focused,
							});
						}
						if count < g.options.len() {
							let track = b.h - 8.;
							let thumb = (track * count as f32 / g.options.len() as f32).max(8.).min(track);
							let offset = (track - thumb) * g.first as f32 / (g.options.len() - count) as f32;
							s.rect(b.local(b.w - 5., 4. + offset, 3., thumb), 1.5, c.border, 0.);
						}
						s.rect(b, r, c.border, 1.);
						continue;
					}
				}
				place(Placed::Widget {
					target,
					bounds: b,
					enabled,
					focused,
					selected,
				});
			}
			Ok(required)
		})
	}
}
