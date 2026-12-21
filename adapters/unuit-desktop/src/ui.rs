use crate::Wake;
use crate::{Raster, TextError, TextMode, TextPlan};
use std::time::Instant;
use unuit::{
	Bounds,
	input::{Interaction, Regions},
	theme::Surface,
	widgets::{ButtonState, Paint, surface},
};
pub trait View {
	type Id: Copy + Eq;
	fn view(&self, ui: &mut Ui<'_, Self::Id>);
	fn activate(&mut self, id: Self::Id);
	/// Called once before opening. Workers may retain a clone; keep data in the product.
	fn connected(&mut self, _wake: Wake) {}
	/// Drain published state, or advance a due timer. True requests a new frame.
	/// A due deadline must advance or be cleared, even if nothing changed.
	fn refresh(&mut self, _now: Instant) -> bool {
		false
	}
	/// Absolute monotonic deadline for visible UI only. None means event-driven idle.
	fn next_update(&self) -> Option<Instant> {
		None
	}
	/// Escape, distinct from pointer capture loss. Return true if the model changed.
	fn escape(&mut self) -> bool {
		false
	}
	fn visibility(&mut self, _visible: bool) {}
	/// Diagnostic hook after successful presentation. Not a physical display timestamp.
	fn presented(&mut self, _at: Instant) {}
}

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

enum Target<'a> {
	Commands(&'a mut dyn FnMut(Paint<'_>)),
	Raster(&'a mut Raster, bool),
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum ActionError {
	NoRaster,
	Layout(unuit::layout::LayoutError),
	Height { required: f32 },
}
pub struct Ui<'a, K> {
	pub grid: Option<PixelGrid>,
	input: &'a Interaction<K>,
	controls: &'a mut Vec<(K, Bounds)>,
	target: Target<'a>,
	pub bounds: Bounds,
}
impl<K: Copy + Eq> Ui<'_, K> {
	/// Split the current scope and visit each cell once, in order. No callback
	/// is made if the constraints do not fit. Nest with column or use the bounds directly.
	pub fn row<const N: usize>(
		&mut self,
		gap: f32,
		tracks: [unuit::layout::Track; N],
		emit: impl FnMut(&mut Self, usize),
	) -> Result<(), unuit::layout::LayoutError> {
		let cells = self.bounds.row(gap, tracks)?;
		self.visit(cells, emit);
		Ok(())
	}
	pub fn column<const N: usize>(
		&mut self,
		gap: f32,
		tracks: [unuit::layout::Track; N],
		emit: impl FnMut(&mut Self, usize),
	) -> Result<(), unuit::layout::LayoutError> {
		let cells = self.bounds.column(gap, tracks)?;
		self.visit(cells, emit);
		Ok(())
	}
	fn visit<const N: usize>(&mut self, cells: [Bounds; N], mut emit: impl FnMut(&mut Self, usize)) {
		let outer = self.bounds;
		for (i, b) in cells.into_iter().enumerate() {
			self.bounds = b;
			emit(self, i)
		}
		self.bounds = outer;
	}
	pub fn paint(&mut self, cmd: Paint<'_>) {
		match &mut self.target {
			Target::Commands(emit) => emit(cmd),
			Target::Raster(r, true) => r.paint(cmd),
			Target::Raster(_, false) => {}
		}
	}
	/// Available on the standard host and Screen::{draw_on,layout_on}.
	pub fn prepare(&mut self, role: impl Into<crate::TextStyle>, source: &str, mode: TextMode) -> Result<TextPlan, TextError> {
		match &mut self.target {
			Target::Raster(r, _) => r.prepare(role, source, mode),
			Target::Commands(_) => Err(TextError::NoRaster),
		}
	}
	/// Use the same shaped result for measurement and paint.
	pub fn paint_plan(&mut self, b: Bounds, plan: &TextPlan, ink: u32) -> Result<(), TextError> {
		match &mut self.target {
			Target::Raster(r, true) => r.paint_plan(b, plan, ink),
			Target::Raster(r, false) => r.validate(plan),
			Target::Commands(_) => Err(TextError::NoRaster),
		}
	}
	/// Reuse a visual row range inside a parent clip.
	pub fn paint_rows(&mut self, dest: Bounds, parent: Bounds, rows: crate::TextRows<'_>, ink: u32) -> Result<(), TextError> {
		match &mut self.target {
			Target::Raster(r, true) => r.paint_rows(dest, parent, rows, ink),
			Target::Raster(r, false) => r.validate(rows.plan),
			Target::Commands(_) => Err(TextError::NoRaster),
		}
	}
	/// Measure labels and place actions in source order, wrapping the whole group
	/// into a vertical stack when necessary. Returns the used height. No partial
	/// registration on layout failure. Use draw_on/layout_on in an embedded host.
	pub fn actions<const N: usize>(&mut self, gap: f32, items: [(Option<K>, &str, bool); N], s: Surface) -> Result<f32, ActionError> {
		use unuit::layout::{Flow, Track};
		let Target::Raster(r, _) = &mut self.target else {
			return Err(ActionError::NoRaster);
		};
		let plans = items.map(|(_, label, _)| {
			r.prepare(unuit::widgets::TextRole::Button, label, TextMode::Natural)
				.expect("natural width is unconstrained")
		});
		let widths = plans.each_ref().map(|p| Track::content(p.size().width.ceil() + 32.));
		let flow = Flow::fit(self.bounds.w, gap, gap, widths, |i, _| {
			((plans[i].size().height.ceil() + 16.).max(40.), i)
		})
		.map_err(ActionError::Layout)?;
		if flow.height > self.bounds.h {
			return Err(ActionError::Height { required: flow.height });
		}
		flow.place(self.bounds.x, self.bounds.y, |b, &i| {
			let b = self.grid.map_or(b, |g| g.snap(b));
			let (id, label, primary) = items[i];
			let state = self.button_state(id, b, s);
			surface::button(b, 7., label, primary, state, s, |cmd| match cmd {
				Paint::Text(_, _, _, ink) => {
					let plan = &plans[i];
					let size = plan.size();
					let rect = b.local(
						((b.w - size.width) * 0.5).floor(),
						((b.h - size.height) * 0.5).floor(),
						size.width.ceil() + 2.,
						size.height.ceil() + 2.,
					);
					self.paint_plan(rect, plan, ink)
						.expect("the plans were just prepared on this raster");
				}
				other => self.paint(other),
			});
		});
		Ok(flow.height)
	}
	pub fn control(&mut self, id: K, b: Bounds) -> (ButtonState, bool) {
		debug_assert!(Regions(self.controls).get(id).is_none(), "two controls have the same ID");
		self.controls.push((id, b));
		(
			ButtonState::resolve(true, self.input.hot(id), self.input.pressed() == Some(id)),
			self.input.visible_focus() == Some(id),
		)
	}
	pub fn button(&mut self, b: Bounds, id: Option<K>, label: &str, primary: bool, s: Surface) {
		let b = self.grid.map_or(b, |g| g.snap(b));
		let state = self.button_state(id, b, s);
		surface::button(b, 7., label, primary, state, s, |cmd| self.paint(cmd));
	}
	fn button_state(&mut self, id: Option<K>, b: Bounds, s: Surface) -> ButtonState {
		let (state, focus) = id.map(|k| self.control(k, b)).unwrap_or((ButtonState::Disabled, false));
		if focus {
			surface::focus(b, 7., s, |cmd| self.paint(cmd));
		}
		state
	}
}

/// Embedded input router. Reconcile controls after a model change before the next input.
/// The native host does this even when the compositor coalesces several redraws.
pub struct Screen<K> {
	grid: Option<PixelGrid>,
	input: Interaction<K>,
	controls: Vec<(K, Bounds)>,
	cursor: Option<(f32, f32)>,
}
impl<K> Default for Screen<K> {
	fn default() -> Self {
		Self {
			grid: None,
			input: Interaction::default(),
			controls: Vec::new(),
			cursor: None,
		}
	}
}
impl<K: Copy + Eq> Screen<K> {
	/// Set before layout and drawing. Embedded views default to unsnapped coordinates.
	pub fn set_grid(&mut self, grid: Option<PixelGrid>) {
		if self.grid != grid {
			self.cancel();
			self.grid = grid;
		}
	}
	pub fn draw(&mut self, view: &impl View<Id = K>, bounds: Bounds, mut sink: impl FnMut(Paint<'_>)) {
		self.render(view, bounds, Target::Commands(&mut sink))
	}
	/// Render with the built-in text backend, including prepared paragraphs.
	pub fn draw_on(&mut self, view: &impl View<Id = K>, bounds: Bounds, raster: &mut Raster) {
		self.set_grid(PixelGrid::new(raster.scale()));
		self.render(view, bounds, Target::Raster(raster, true))
	}
	/// Use the same text metrics for hit targets without writing any pixels.
	pub fn layout_on(&mut self, view: &impl View<Id = K>, bounds: Bounds, raster: &mut Raster) {
		self.set_grid(PixelGrid::new(raster.scale()));
		self.render(view, bounds, Target::Raster(raster, false))
	}
	fn render(&mut self, view: &impl View<Id = K>, bounds: Bounds, mut target: Target<'_>) {
		self.controls.clear();
		view.view(&mut Ui {
			grid: self.grid,
			input: &self.input,
			controls: &mut self.controls,
			target: match &mut target {
				Target::Commands(sink) => Target::Commands(*sink),
				Target::Raster(r, draw) => Target::Raster(r, *draw),
			},
			bounds,
		});
		self.input.reconcile(Regions(&self.controls));
		self.input.hover(self.hit());
	}
	/// Refresh hit targets without rasterizing or waiting for presentation.
	pub fn layout(&mut self, view: &impl View<Id = K>, bounds: Bounds) {
		self.draw(view, bounds, |_| {});
	}
	pub fn focus(&self) -> Option<K> {
		self.input.focus()
	}
	pub fn pointer(&mut self, pos: Option<(f32, f32)>) -> bool {
		self.cursor = pos;
		self.input.hover(self.hit())
	}
	fn hit(&self) -> Option<K> {
		self.cursor.and_then(|(x, y)| Regions(&self.controls).hit(x, y))
	}
	pub fn press(&mut self) {
		self.input.press(self.hit())
	}
	pub fn release(&mut self) -> Option<K> {
		self.input.release(self.hit())
	}
	/// Cancel a click on a displaced, removed or replaced target and report both
	/// damage regions. Call before updating retained geometry. For capture loss
	/// or replacement at the same bounds pass the same rectangle twice.
	/// Pure model/paint updates do not need this call. Redraw all intersecting
	/// content, including the background, in the host.
	pub fn invalidate_target(&mut self, id: K, next: Option<Bounds>, mut damage: impl FnMut(Bounds)) {
		let old = self.controls.iter().find(|c| c.0 == id).map(|c| c.1);
		if self.input.pressed() == Some(id) {
			self.cancel_press()
		}
		if let Some(b) = old {
			damage(b)
		}
		if next != old
			&& let Some(b) = next
		{
			damage(b)
		}
	}
	pub fn cancel_press(&mut self) {
		self.input.cancel();
	}
	pub fn cancel(&mut self) {
		self.cancel_press();
		self.pointer(None);
	}
	/// Restore keyboard focus after layout, without traversing unrelated controls.
	pub fn focus_id(&mut self, id: K) -> bool {
		if Regions(&self.controls).get(id).is_none() {
			return false;
		}
		self.cancel_press();
		self.input.keyboard_focus(Some(id));
		true
	}
	pub fn tab(&mut self, back: bool) {
		self.input.keyboard_focus(Regions(&self.controls).step(self.focus(), back));
	}
}
#[cfg(test)]
mod tests {
	use super::*;
	use unuit::area;
	struct Pair(bool);
	impl View for Pair {
		type Id = u8;
		fn view(&self, ui: &mut Ui<'_, u8>) {
			if self.0 {
				ui.control(1, area(0., 0., 10., 10.));
			}
			ui.control(2, area(10., 0., 10., 10.));
		}
		fn activate(&mut self, _: u8) {}
	}
	#[test]
	fn invalidate_only_the_displaced_press() {
		let mut ui = Screen::default();
		ui.layout(&Pair(true), Bounds::default());
		ui.pointer(Some((6., 5.)));
		ui.press();
		ui.invalidate_target(2, None, |_| {});
		assert_eq!(ui.release(), Some(1));
		ui.press();
		let mut damage = vec![];
		let b = area(5., 0., 10., 10.);
		ui.invalidate_target(1, Some(b), |r| damage.push(r));
		assert_eq!(damage, [area(0., 0., 10., 10.), b]);
		assert_eq!(ui.release(), None);
		assert_eq!(ui.focus(), Some(1));
	}
	#[test]
	fn restore_visible_id_after_layout() {
		let mut ui = Screen::default();
		assert!(!ui.focus_id(2));
		ui.layout(&Pair(true), Bounds::default());
		ui.pointer(Some((1., 1.)));
		ui.press();
		assert!(ui.focus_id(2));
		assert_eq!(ui.release(), None);
		assert_eq!(ui.input.visible_focus(), Some(2));
		ui.layout(&Pair(false), Bounds::default());
		assert!(!ui.focus_id(1));
		assert_eq!(ui.focus(), Some(2));
	}
	#[test]
	fn rapid_relayout_before_present() {
		let mut ui = Screen::default();
		ui.layout(&Pair(true), Bounds::default());
		ui.pointer(Some((2., 3.)));
		ui.press();
		ui.layout(&Pair(false), Bounds::default());
		ui.layout(&Pair(true), Bounds::default());
		assert_eq!(ui.release(), None);
		ui.press();
		ui.cancel_press();
		assert_eq!(ui.release(), None);
		for _ in 0..40 {
			ui.press();
			ui.layout(&Pair(true), Bounds::default());
			assert_eq!(ui.release(), Some(1));
		}
		ui.cancel();
		ui.press();
		assert_eq!(ui.release(), None);
	}
	#[test]
	fn scale_change_cancels_press_and_retargets() {
		use winit::dpi::PhysicalPosition;
		let mut ui = Screen::default();
		let mut scale = 1.;
		for next in [1.25, 1.5, 1.75, 2., 1.] {
			ui.layout(&Pair(true), Bounds::default());
			let p = PhysicalPosition::new(12. * scale, 4. * scale).to_logical::<f32>(scale);
			ui.pointer(Some((p.x, p.y)));
			ui.press();
			ui.cancel();
			scale = next;
			ui.layout(&Pair(true), Bounds::default());
			let p = PhysicalPosition::new(12. * scale, 4. * scale).to_logical::<f32>(scale);
			ui.pointer(Some((p.x, p.y)));
			assert_eq!(ui.release(), None);
			ui.press();
			assert_eq!(ui.release(), Some(2));
		}
	}
	#[test]
	fn focus_capture_cancel_and_removal() {
		let mut ui = Screen::default();
		ui.draw(&Pair(true), Bounds::default(), |_| {});
		ui.tab(true);
		assert_eq!(ui.focus(), Some(2));
		ui.pointer(Some((2., 3.)));
		ui.press();
		ui.pointer(Some((11., 3.)));
		assert_eq!(ui.release(), None);
		ui.press();
		ui.cancel();
		assert_eq!(ui.release(), None);
		ui.pointer(Some((2., 3.)));
		ui.press();
		ui.draw(&Pair(false), Bounds::default(), |_| {});
		assert_eq!(ui.release(), None);
		assert_eq!(ui.focus(), None);
		ui.tab(false);
		assert_eq!(ui.focus(), Some(2));
	}
}
