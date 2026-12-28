//! Base for screens that draw themselves.
//!
//! Draw with a [`Canvas`] as usual and register each part in the same place, through
//! [`Frame`]. [`Stage`] then looks after hovering, pressing, keyboard focus, sliders,
//! scrolling, text fields with IME, and text that can be selected and copied. It never
//! opens a window: feed it `winit` events from any event loop, or use
//! `unuit_shell::run_screen`.
//!
//! ```
//! use unuit::area;
//! use unuit_ui::{standard::Surface, software::{Canvas, Fonts, TextStyle}, stage::{TextLook, Signal, Stage}};
//! #[derive(Clone, Copy, PartialEq, Eq)]
//! enum Act { Page, Name, Volume, Save }
//! let (mut name, mut volume) = (String::new(), 0.5);
//! let mut stage = Stage::new();
//! # let mut fonts = Fonts::empty();
//! # let mut pixels = vec![0u32; 400 * 300];
//! let mut canvas = Canvas::new(&mut pixels, 400, 1., &mut fonts).unwrap();
//! stage.paint(&mut canvas, |f| {
//!     f.scroll(Act::Page, area(0., 0., 400., 300.), |f, top| {
//!         let look = TextLook::new(TextStyle::new(14.), 0x202020, 0xb0d0ff);
//!         f.field(Act::Name, area(20., top + 20., 200., 28.), &name, &look);
//!         f.slider(Act::Volume, area(20., top + 60., 200., 20.));
//!         let save = area(20., top + 100., 80., 28.);
//!         let color = if f.hot(Act::Save) { 0x4080ff } else { 0x3060c0 };
//!         f.canvas.rect(save, 6., color, 0.);
//!         f.press(Act::Save, save);
//!         if f.focused(Act::Save) { /* draw a focus ring */ }
//!         140. // the height of the content
//!     });
//! });
//! while let Some(signal) = stage.next_signal() {
//!     match signal {
//!         Signal::Done { act: Act::Name, text, .. } => name = text,
//!         Signal::Slide(Act::Volume, to) => volume = to,
//!         Signal::Press(Act::Save) => { /* save */ }
//!         _ => {}
//!     }
//! }
//! # let _ = volume;
//! ```
use crate::{
	Clipboard, Editor, Error, Failure, Field, ImeAnchor, Mode, Part, Reply, Selection,
	scroll::Scroll,
	software::{Canvas, Run, TextStyle},
	standard::{Prepared, Surface},
};
use std::{collections::VecDeque, sync::Arc, time::Instant};
use unuit::{
	Bounds, area,
	input::{Interaction, Regions},
};
use winit::{
	event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent},
	keyboard::{Key, ModifiersState, NamedKey},
	window::{CursorIcon, Window},
};

/// Logical distance of one wheel notch or arrow key.
const STEP: f32 = 42.;

/// What the user did. `A` is the application's own name for a part of the screen.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Signal<A> {
	/// Clicked, or Enter or Space on the focused part.
	Press(A),
	/// A slider moved to this share of its track, from 0 to 1.
	Slide(A, f32),
	/// The pointer let go of a slider.
	SlideEnd(A),
	/// An arrow key on a focused slider: -1 or 1.
	Nudge(A, f32),
	/// The text of a field changed. Ignore this to take the text only when editing ends.
	Edited { act: A, text: String },
	/// Editing ended. Every edit ends with exactly one of these, also when the field is
	/// no longer drawn.
	Done { act: A, text: String, by: Ending },
	/// Input that the field cannot take, such as pasted text of several lines.
	Rejected(A),
	/// Escape, when no field was being edited.
	Escape,
}
/// Why editing ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Ending {
	Enter,
	Escape,
	/// Moved elsewhere, or the field disappeared.
	Leave,
}
/// Result of [`Stage::event`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Reaction {
	pub redraw: bool,
	/// The event was used. Leave used keys alone, and treat the others as shortcuts.
	pub used: bool,
}
/// Colors and text style of a field or selectable text. The application draws any frame.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct TextLook {
	pub text: TextStyle,
	pub ink: u32,
	/// Behind selected text.
	pub mark: u32,
	/// Space between the box that takes clicks and the text, left and right.
	pub pad: f32,
}
impl TextLook {
	pub const fn new(text: TextStyle, ink: u32, mark: u32) -> Self {
		Self { text, ink, mark, pad: 0. }
	}
	pub const fn pad(mut self, pad: f32) -> Self {
		self.pad = pad;
		self
	}
}

#[derive(Clone)]
enum Kind {
	Press,
	/// Takes clicks without joining the Tab order.
	Backdrop,
	Slide,
	Field {
		run: Arc<Run>,
		inner: Bounds,
		scroll: f32,
	},
	Text {
		run: Arc<Run>,
		at: Bounds,
		line: f32,
	},
	Scroll,
}
#[derive(Clone)]
struct Item<A> {
	full: Bounds,
	kind: Kind,
	/// The scrolled area it lies in.
	region: Option<A>,
	act: A,
}
struct Region<A> {
	act: A,
	scroll: Scroll,
	/// Offset at the last paint, where the items were registered.
	drawn: f32,
}
struct Edit<A> {
	act: A,
	field: Field,
	scroll: f32,
}
struct Pick<A> {
	act: A,
	run: Arc<Run>,
	range: Selection,
}
struct State<A> {
	pointer: Interaction<A>,
	regions: Vec<Region<A>>,
	edit: Option<Edit<A>>,
	pick: Option<Pick<A>>,
	active: bool,
	/// Same as in `pointer`, which can only be asked about one part.
	hover: Option<A>,
	/// Goes up whenever something changes that drawing can see.
	turn: u64,
}
struct Book<A> {
	/// Visible part of each item, in step with `items`.
	areas: Vec<(A, Bounds)>,
	items: Vec<Item<A>>,
	floor: usize,
	scrolled: Vec<(A, Bounds, f32)>,
	edit_scroll: Option<f32>,
	caret: Option<[f32; 3]>,
	again: Option<Instant>,
}
/// What [`Frame::record`] registered.
pub struct Record<A> {
	areas: Vec<(A, Bounds)>,
	items: Vec<Item<A>>,
	/// Items put out of reach by a modal layer inside.
	floor: Option<usize>,
	scrolled: Vec<(A, Bounds, f32)>,
	edit_scroll: Option<f32>,
	caret: Option<[f32; 3]>,
	/// Turn, clip and scale it was drawn with.
	drawn: (u64, Bounds, f32),
}
/// Drawing surface that also records what can be used, under the same clip.
/// Parts registered later lie on top of earlier ones.
///
/// To pass it around inside a drawing helper of your own, store `Frame<'a, A>` by value and
/// fill it with [`Frame::reborrow`].
pub struct Frame<'a, A> {
	pub canvas: Canvas<'a>,
	book: &'a mut Book<A>,
	state: &'a State<A>,
	clip: Bounds,
	region: Option<A>,
}
impl<A: Copy + PartialEq> Frame<'_, A> {
	/// The pointer is over it.
	pub fn hot(&self, act: A) -> bool {
		self.state.pointer.hot(act)
	}
	/// Held down with the pointer.
	pub fn down(&self, act: A) -> bool {
		self.state.pointer.pressed() == Some(act)
	}
	/// The part under the pointer, for drawing code that wants to know beforehand.
	pub fn hovered(&self) -> Option<A> {
		self.state.hover.filter(|a| self.state.pointer.hot(*a))
	}
	pub fn pressed(&self) -> Option<A> {
		self.state.pointer.pressed()
	}
	/// The part whose keyboard focus should show.
	pub fn focus(&self) -> Option<A> {
		self.state.pointer.visible_focus()
	}
	/// Has the keyboard focus and should show it.
	pub fn focused(&self, act: A) -> bool {
		self.state.pointer.visible_focus() == Some(act)
	}
	pub fn editing(&self, act: A) -> bool {
		self.state.edit.as_ref().is_some_and(|e| e.act == act)
	}
	/// The part of the screen that drawing can reach here.
	pub fn clip(&self) -> Bounds {
		self.clip
	}
	/// Position of a scrolled area, for drawing a scrollbar with [`Scroll::thumb`].
	pub fn scrolled(&self, act: A) -> Scroll {
		self.state.region(act).map_or_else(Scroll::default, |r| r.scroll)
	}
	/// Visible part of what is registered as `act` so far, the topmost if there are several.
	/// Use it to draw a focus ring over everything or to place a menu.
	pub fn place(&self, act: A) -> Option<Bounds> {
		let reach = &self.book.areas[self.book.floor..];
		reach.iter().rev().find(|(a, _)| *a == act).map(|(_, b)| *b)
	}
	/// Draw again at `time`, for an animation or a clock. The earliest request counts, and
	/// only until the next drawing. A screen that is not drawn asks for nothing, so motion
	/// rests by itself while the window is hidden.
	pub fn again_at(&mut self, time: Instant) {
		self.book.again = Some(self.book.again.map_or(time, |t| t.min(time)))
	}
	fn add(&mut self, act: A, full: Bounds, kind: Kind) {
		self.book.areas.push((act, common(full, self.clip)));
		let region = self.region;
		self.book.items.push(Item { full, kind, region, act });
	}
	/// A button, tab, row or anything else to click.
	pub fn press(&mut self, act: A, b: Bounds) {
		self.add(act, b, Kind::Press)
	}
	/// Like [`Frame::press`], but Tab passes it. For the area around a dialog or menu.
	pub fn backdrop(&mut self, act: A, b: Bounds) {
		self.add(act, b, Kind::Backdrop)
	}
	/// A horizontal track. The pointer keeps hold of it until released.
	pub fn slider(&mut self, act: A, b: Bounds) {
		self.add(act, b, Kind::Slide)
	}
	/// Put everything registered so far out of reach. Call before drawing a dialog or menu.
	pub fn modal(&mut self) {
		self.book.floor = self.book.items.len()
	}
	/// Keep what `draw` registers. When only something else moves, an application can put
	/// back its own copy of the pixels and [`Frame::replay`] this instead of drawing again.
	/// Record anew when [`Frame::fits`] says no or the application's own content changed.
	pub fn record<R>(&mut self, draw: impl FnOnce(&mut Self) -> R) -> (R, Record<A>) {
		let book = &mut *self.book;
		let (from, scrolled, floor) = (book.items.len(), book.scrolled.len(), book.floor);
		let before = (book.edit_scroll.take(), book.caret.take());
		let out = draw(self);
		let book = &mut *self.book;
		let record = Record {
			areas: book.areas[from..].to_vec(),
			items: book.items[from..].to_vec(),
			floor: (book.floor != floor).then(|| book.floor - from),
			scrolled: book.scrolled[scrolled..].to_vec(),
			edit_scroll: book.edit_scroll,
			caret: book.caret,
			drawn: (self.state.turn, self.clip, self.canvas.scale()),
		};
		book.edit_scroll = book.edit_scroll.or(before.0);
		book.caret = book.caret.or(before.1);
		(out, record)
	}
	/// Whether the record still shows the state of the stage: hovering, focus, scrolling,
	/// editing and the size are as they were. Says nothing about the application's content.
	pub fn fits(&self, record: &Record<A>) -> bool {
		record.drawn == (self.state.turn, self.clip, self.canvas.scale())
	}
	/// Register again what a [`Record`] holds, on top of what is registered so far.
	pub fn replay(&mut self, record: &Record<A>) {
		let book = &mut *self.book;
		if let Some(floor) = record.floor {
			book.floor = book.items.len() + floor;
		}
		book.areas.extend_from_slice(&record.areas);
		book.items.extend_from_slice(&record.items);
		book.scrolled.extend_from_slice(&record.scrolled);
		book.edit_scroll = record.edit_scroll.or(book.edit_scroll);
		book.caret = record.caret.or(book.caret);
	}
	pub fn reborrow(&mut self) -> Frame<'_, A> {
		Frame {
			canvas: self.canvas.reborrow(),
			book: self.book,
			state: self.state,
			clip: self.clip,
			region: self.region,
		}
	}
	/// Clip drawing and registration together to `b` and the current clip.
	pub fn inside(&mut self, b: Bounds) -> Frame<'_, A> {
		let clip = common(b, self.clip);
		Frame {
			canvas: self.canvas.inside(clip),
			book: self.book,
			state: self.state,
			clip,
			region: self.region,
		}
	}
	/// `draw` gets the y coordinate of the content's top and returns the content's height.
	/// Skipping rows outside [`Frame::clip`] is fine, but Tab cannot reach rows not registered.
	pub fn scroll(&mut self, act: A, b: Bounds, draw: impl FnOnce(&mut Frame<'_, A>, f32) -> f32) {
		let offset = self.scrolled(act).offset();
		// Whole pixels keep text from trembling.
		let z = self.canvas.scale();
		let top = ((b.y - offset) * z).round() / z;
		self.add(act, b, Kind::Scroll);
		let mut page = self.inside(b);
		page.region = Some(act);
		let height = draw(&mut page, top);
		self.book.scrolled.push((act, b, height));
	}
	/// A line of text to edit. `value` is what the application holds; while the field is
	/// edited, [`Stage`] keeps the text and reports it with [`Signal::Edited`] and
	/// [`Signal::Done`].
	pub fn field(&mut self, act: A, b: Bounds, value: &str, look: &TextLook) -> Result<(), Error> {
		let inner = area(b.x + look.pad, b.y, (b.w - 2. * look.pad).max(1.), b.h);
		let (style, state) = (look.text, self.state);
		let edit = state.edit.as_ref().filter(|e| e.act == act);
		let display = edit.map(|e| e.field.display());
		let text = display.as_ref().map_or(value, |d| &d.text);
		let run = self
			.canvas
			.with_role(style.role, |c| Surface::prepare(c, text, style.size, b.h, Mode::Natural))?;
		let mut scroll = 0.;
		if let Some(e) = edit {
			let g = e.field.geometry(run.plan(), inner.w, e.scroll)?;
			scroll = g.scroll;
			self.book.edit_scroll = Some(g.scroll);
			let high = style.line_height.min(b.h);
			let y = b.y + (b.h - high) * 0.5;
			self.book.caret = Some([inner.x + g.anchor, y, high]);
			let mut parts = Vec::new();
			g.paint(true, state.active, |p| parts.push(p));
			let line = 1. / self.canvas.scale();
			let mut f = self.inside(inner);
			for part in parts {
				match part {
					Part::Selection(r) => f.canvas.rect(area(inner.x + r.start, y, r.end - r.start, high), 2., look.mark, 0.),
					Part::Text { scroll } => f.canvas.with_role(style.role, |c| Surface::text(c, inner, &run, look.ink, scroll)),
					Part::Underline(r) => f
						.canvas
						.rect(area(inner.x + r.start, y + high - line, r.end - r.start, line), 0., look.ink, 0.),
					Part::Caret(x) => {
						let x = (inner.x + x).min(inner.right() - 1.5);
						f.canvas.rect(area(x, y, 1.5, high), 0., look.ink, 0.)
					}
				}
			}
		} else {
			let mut canvas = self.canvas.inside(common(inner, self.clip));
			canvas.with_role(style.role, |c| Surface::text(c, inner, &run, look.ink, 0.));
		}
		self.add(act, b, Kind::Field { run, inner, scroll });
		Ok(())
	}
	/// Read-only text that can be selected with the pointer and copied with Ctrl+C.
	/// Draws all of it from `at`, wrapped to `width`, and returns the height it took.
	/// Alignment and the line limit of the style, and the padding, do not apply.
	pub fn selectable(&mut self, act: A, at: [f32; 2], width: f32, text: &str, look: &TextLook) -> Result<f32, Error> {
		if text.is_empty() {
			return Ok(0.);
		}
		let (style, line) = (look.text, look.text.line_height);
		let run = self
			.canvas
			.with_role(style.role, |c| Surface::prepare(c, text, style.size, line, Mode::Wrap(width)))?;
		let height = run.plan().lines().len() as f32 * line;
		let b = area(at[0], at[1], width, height);
		if let Some(pick) = self.state.pick.as_ref().filter(|p| p.act == act && p.run.plan().display() == text) {
			let range = pick.range.range();
			for (i, l) in run.plan().lines().enumerate() {
				let bytes = l.bytes();
				let (from, to) = (range.start.max(bytes.start), range.end.min(bytes.end));
				if from < to
					&& let (Some(x0), Some(x1)) = (l.x(from), l.x(to))
				{
					let row = area(b.x + x0, b.y + i as f32 * line, x1 - x0, line);
					self.canvas.rect(row, 0., look.mark, 0.);
				}
			}
		}
		self.canvas.with_role(style.role, |c| Surface::text(c, b, &run, look.ink, 0.));
		self.add(act, b, Kind::Text { run, at: b, line });
		Ok(height)
	}
}
/// A finite intersection, empty instead of negative.
fn common(a: Bounds, b: Bounds) -> Bounds {
	let (x, y) = (a.x.max(b.x), a.y.max(b.y));
	area(
		x,
		y,
		(a.right().min(b.right()) - x).max(0.),
		(a.bottom().min(b.bottom()) - y).max(0.),
	)
}

impl<A: Copy + PartialEq> State<A> {
	/// Of the pointer and the keyboard, what a paint can take away.
	fn seen(&self) -> (Option<A>, Option<A>, Option<A>, bool) {
		let p = &self.pointer;
		let hover = self.hover.filter(|a| p.hot(*a));
		(hover, p.pressed(), p.visible_focus(), self.pick.is_some())
	}
	fn hover(&mut self, act: Option<A>) -> bool {
		self.hover = act;
		self.pointer.hover(act)
	}
	fn region(&self, act: A) -> Option<&Region<A>> {
		self.regions.iter().find(|r| r.act == act)
	}
	fn region_mut(&mut self, act: A) -> &mut Region<A> {
		let i = self.regions.iter().position(|r| r.act == act).unwrap_or_else(|| {
			self.regions.push(Region {
				act,
				scroll: Scroll::default(),
				drawn: 0.,
			});
			self.regions.len() - 1
		});
		&mut self.regions[i]
	}
}

/// Input state of one window. See the [module](self) documentation.
pub struct Stage<A> {
	state: State<A>,
	areas: Vec<(A, Bounds)>,
	items: Vec<Item<A>>,
	signals: VecDeque<Signal<A>>,
	at: Option<[f32; 2]>,
	mods: ModifiersState,
	/// Slider the pointer holds.
	held: Option<A>,
	/// The pointer extends a selection.
	dragging: bool,
	layered: bool,
	/// Focus to return to when the layer on top is gone.
	below: Option<A>,
	caret: Option<[f32; 3]>,
	ime: ImeAnchor,
	ime_enter: crate::ImeEnter,
	ime_for: Option<A>,
	icon: CursorIcon,
	again: Option<Instant>,
}
impl<A: Copy + PartialEq> Default for Stage<A> {
	fn default() -> Self {
		Self::new()
	}
}
impl<A: Copy + PartialEq> Stage<A> {
	pub fn new() -> Self {
		Self {
			state: State {
				pointer: Interaction::default(),
				regions: Vec::new(),
				edit: None,
				pick: None,
				active: true,
				hover: None,
				turn: 0,
			},
			areas: Vec::new(),
			items: Vec::new(),
			signals: VecDeque::new(),
			at: None,
			mods: ModifiersState::empty(),
			held: None,
			dragging: false,
			layered: false,
			below: None,
			caret: None,
			ime: ImeAnchor::default(),
			ime_enter: crate::ImeEnter::default(),
			ime_for: None,
			icon: CursorIcon::Default,
			again: None,
		}
	}
	/// Draw and register the whole screen. Works without a window, also for pictures and tests.
	/// Returns true if the content changed under the scroll position: then paint once more.
	pub fn paint(&mut self, canvas: &mut Canvas<'_>, draw: impl FnOnce(&mut Frame<'_, A>)) -> bool {
		let (width, height, scale) = canvas.geometry();
		let view = area(0., 0., width as f32 / scale, height as f32 / scale);
		let mut book = Book {
			areas: std::mem::take(&mut self.areas),
			items: std::mem::take(&mut self.items),
			floor: 0,
			scrolled: Vec::new(),
			edit_scroll: None,
			caret: None,
			again: None,
		};
		book.areas.clear();
		book.items.clear();
		draw(&mut Frame {
			canvas: canvas.reborrow(),
			book: &mut book,
			state: &self.state,
			clip: view,
			region: None,
		});
		self.again = book.again;
		let layered = book.floor > 0;
		book.areas.drain(..book.floor);
		book.items.drain(..book.floor);
		(self.areas, self.items, self.caret) = (book.areas, book.items, book.caret);
		let mut again = false;
		for (act, frame, height) in book.scrolled {
			let region = self.state.region_mut(act);
			let old = region.scroll.offset();
			region.drawn = old;
			if region.scroll.layout(frame, height).is_ok() {
				again |= region.scroll.offset() != old;
			}
		}
		if let (Some(edit), Some(scroll)) = (&mut self.state.edit, book.edit_scroll)
			&& !edit.field.composing()
		{
			edit.scroll = scroll;
		}
		let seen = self.state.seen();
		if layered && !self.layered {
			self.below = self.state.pointer.visible_focus();
		}
		let pointer = &mut self.state.pointer;
		pointer.reconcile(Regions(&self.areas));
		if !layered
			&& self.layered
			&& let Some(act) = self.below.take()
			&& pointer.focus().is_none()
			&& self.areas.iter().any(|(a, _)| *a == act)
		{
			pointer.keyboard_focus(Some(act));
		}
		self.layered = layered;
		if self.held.is_some_and(|a| self.state.pointer.pressed() != Some(a)) {
			self.let_go();
		}
		let has = |act: A, field: bool| {
			self.items.iter().any(|i| {
				i.act == act
					&& if field {
						matches!(i.kind, Kind::Field { .. })
					} else {
						matches!(i.kind, Kind::Text { .. })
					}
			})
		};
		if self.state.edit.as_ref().is_some_and(|e| !has(e.act, true)) {
			self.finish(Ending::Leave);
		} else if self.state.pick.as_ref().is_some_and(|p| !has(p.act, false)) {
			self.state.pick = None;
		}
		self.state.turn += u64::from(again || self.state.seen() != seen);
		again
	}
	/// When the last drawing asked to be repeated with [`Frame::again_at`].
	pub fn next_paint(&self) -> Option<Instant> {
		self.again
	}
	/// Take the next thing the user did. Empty this after every event and every paint.
	pub fn next_signal(&mut self) -> Option<Signal<A>> {
		self.signals.pop_front()
	}
	pub fn focus(&self) -> Option<A> {
		self.state.pointer.focus()
	}
	/// Move the keyboard focus and show it. Does not begin editing.
	pub fn set_focus(&mut self, act: Option<A>) {
		self.state.pointer.keyboard_focus(act);
		self.state.turn += 1;
	}
	/// The field being edited and its text so far, without unconfirmed IME input.
	pub fn editing(&self) -> Option<(A, &str)> {
		self.state.edit.as_ref().map(|e| (e.act, e.field.value()))
	}
	/// Begin editing with all of `value` selected, as when a rename starts from a menu.
	/// Fails if `value` has more than one line. The field must be drawn at the next paint.
	pub fn edit(&mut self, act: A, value: &str) -> Result<(), Error> {
		let mut editor = Editor::new(value.to_owned())?;
		editor.select(Selection {
			anchor: 0,
			caret: value.len(),
		})?;
		self.finish(Ending::Leave);
		self.state.pick = None;
		let mut field = Field::new(editor, 64);
		field.set_ime_enter(self.ime_enter);
		self.state.edit = Some(Edit { act, field, scroll: 0. });
		self.state.turn += 1;
		Ok(())
	}
	/// End editing, if any, and report the text with [`Signal::Done`]. Unconfirmed IME
	/// input is dropped. Call before saving or closing.
	pub fn finish(&mut self, by: Ending) {
		if let Some(mut e) = self.state.edit.take() {
			self.state.turn += 1;
			e.field.blur();
			let text = e.field.value().to_owned();
			self.signals.push_back(Signal::Done { act: e.act, text, by });
			self.dragging = false;
		}
	}
	/// Position of a scrolled area.
	pub fn scroll(&self, act: A) -> Scroll {
		self.state.region(act).map_or_else(Scroll::default, |r| r.scroll)
	}
	/// Move a scrolled area to `offset`, as far as its content allows at the last paint.
	pub fn scroll_to(&mut self, act: A, offset: f32) -> bool {
		let moved = self.state.region_mut(act).scroll.seek(offset);
		self.state.turn += u64::from(moved);
		moved
	}
	/// Text selected with [`Frame::selectable`].
	pub fn selected(&self) -> Option<&str> {
		let p = self.state.pick.as_ref()?;
		p.run.plan().display().get(p.range.range()).filter(|s| !s.is_empty())
	}
	/// Caret position for the IME: x, y and height in logical units.
	pub fn ime_area(&self) -> Option<[f32; 3]> {
		self.caret.filter(|_| self.state.edit.is_some())
	}
	/// The pointer to show.
	pub fn cursor(&self) -> CursorIcon {
		match self.hit().map(|i| &self.items[i].kind) {
			Some(Kind::Field { .. } | Kind::Text { .. }) => CursorIcon::Text,
			Some(Kind::Press | Kind::Slide) => CursorIcon::Pointer,
			_ => CursorIcon::Default,
		}
	}
	/// Pass the IME state and the pointer shape to the window. Call after each event and paint.
	pub fn sync(&mut self, window: &Window) {
		let now = self.state.edit.as_ref().map(|e| e.act);
		if now != self.ime_for {
			// The old field's composition ends before the next one begins.
			if self.ime_for.is_some() {
				window.set_ime_allowed(false);
			}
			if now.is_some() {
				window.set_ime_allowed(true);
			}
			self.ime.reset();
			self.ime_for = now;
		}
		if let Some([x, y, h]) = self.ime_area() {
			self.ime.place(window, x, y, h);
		}
		let icon = self.cursor();
		if icon != self.icon {
			window.set_cursor(icon);
			self.icon = icon;
		}
	}
	/// The window was created anew, so its IME and pointer start from nothing.
	pub fn window_replaced(&mut self) {
		(self.ime_for, self.icon, self.at) = (None, CursorIcon::Default, None);
		self.ime.reset();
		self.state.hover(None);
	}

	fn hit(&self) -> Option<usize> {
		let [x, y] = self.at?;
		(0..self.items.len())
			.rev()
			.find(|&i| !matches!(self.items[i].kind, Kind::Scroll) && self.areas[i].1.contains(x, y))
	}
	/// The scrolled area for keys: around the focus, under the pointer, or the topmost.
	fn page(&self) -> Option<A> {
		let focused = self
			.state
			.pointer
			.focus()
			.and_then(|a| self.items.iter().find(|i| i.act == a)?.region);
		focused.or_else(|| self.wheel_target()).or_else(|| {
			let last = self.items.iter().rfind(|i| matches!(i.kind, Kind::Scroll));
			last.map(|i| i.act)
		})
	}
	fn wheel_target(&self) -> Option<A> {
		let [x, y] = self.at?;
		(0..self.items.len())
			.rev()
			.find(|&i| matches!(self.items[i].kind, Kind::Scroll) && self.areas[i].1.contains(x, y))
			.map(|i| self.items[i].act)
	}
	fn let_go(&mut self) {
		if let Some(act) = self.held.take() {
			self.signals.push_back(Signal::SlideEnd(act));
		}
	}
	fn slide(&mut self) {
		if let (Some(act), Some([x, _])) = (self.held, self.at)
			&& let Some(i) = self.items.iter().find(|i| i.act == act && matches!(i.kind, Kind::Slide))
		{
			self.signals.push_back(Signal::Slide(act, i.full.fraction(x)));
		}
	}
	/// Put the caret of the field or text where the pointer is.
	fn point(&mut self, act: A, extend: bool) {
		let Some([x, y]) = self.at else { return };
		let kind = self
			.items
			.iter()
			.find_map(|i| (i.act == act && matches!(i.kind, Kind::Field { .. } | Kind::Text { .. })).then_some(&i.kind));
		match kind {
			Some(Kind::Field { run, inner, scroll }) => {
				if let Some(e) = self.state.edit.as_mut().filter(|e| e.act == act) {
					// While composing, or before a changed text is drawn, the caret stays.
					let _ = e.field.point(run.plan(), x - inner.x, *scroll, extend);
				}
			}
			Some(Kind::Text { run, at, line }) => {
				let lines = run.plan().lines();
				let row = (((y - at.y) / line).max(0.) as usize).min(lines.len() - 1);
				let caret = run.plan().lines().nth(row).map_or(0, |l| l.hit(x - at.x));
				let old = self.state.pick.as_ref().filter(|p| extend && p.act == act);
				let anchor = old.map_or(caret, |p| p.range.anchor);
				self.state.pick = Some(Pick {
					act,
					run: run.clone(),
					range: Selection { anchor, caret },
				});
			}
			_ => {}
		}
	}
	fn begin(&mut self, act: A) -> bool {
		let value = self.items.iter().find_map(|i| match &i.kind {
			Kind::Field { run, .. } if i.act == act => Some(run.plan().original().to_owned()),
			_ => None,
		});
		value.is_some_and(|v| self.editing().is_some_and(|(a, _)| a == act) || self.edit(act, &v).is_ok())
	}
	fn pressed(&mut self) {
		let hit = self.hit().map(|i| self.items[i].act);
		if self.state.edit.as_ref().is_some_and(|e| Some(e.act) != hit) {
			self.finish(Ending::Leave);
		}
		if self.state.pick.as_ref().is_some_and(|p| Some(p.act) != hit) {
			self.state.pick = None;
		}
		self.let_go();
		self.state.pointer.press(hit);
		let Some(i) = self.hit() else { return };
		let act = self.items[i].act;
		match self.items[i].kind {
			Kind::Slide => {
				self.held = Some(act);
				self.slide();
			}
			Kind::Field { .. } => {
				let same = self.state.edit.is_some();
				if self.begin(act) {
					self.dragging = true;
					self.point(act, same && self.mods.shift_key());
				}
			}
			Kind::Text { .. } => {
				self.dragging = true;
				self.point(act, self.mods.shift_key());
			}
			_ => {}
		}
	}
	fn released(&mut self) {
		self.dragging = false;
		self.let_go();
		let hit = self.hit();
		if let Some(act) = self.state.pointer.release(hit.map(|i| self.items[i].act))
			&& hit.is_some_and(|i| matches!(self.items[i].kind, Kind::Press | Kind::Backdrop))
		{
			self.signals.push_back(Signal::Press(act));
		}
	}
	/// Move the focus along the Tab order, scrolling it into view.
	fn step(&mut self, back: bool) {
		let order: Vec<_> = self
			.items
			.iter()
			.filter(|i| matches!(i.kind, Kind::Press | Kind::Slide | Kind::Field { .. }))
			.map(|i| (i.act, i.full))
			.collect();
		// The same part may be registered in several places.
		let mut once: Vec<(A, Bounds)> = Vec::with_capacity(order.len());
		for o in order {
			if once.iter().all(|(a, _)| *a != o.0) {
				once.push(o);
			}
		}
		let from = self.editing().map(|(a, _)| a).or(self.focus());
		self.finish(Ending::Leave);
		let next = Regions(&once).step(from, back);
		self.state.pointer.keyboard_focus(next);
		if let Some(act) = next {
			self.reveal(act);
			self.begin(act);
		}
	}
	fn reveal(&mut self, act: A) {
		let Some(item) = self.items.iter().find(|i| i.act == act) else {
			return;
		};
		let (full, Some(page)) = (item.full, item.region) else { return };
		let frame = self.items.iter().find(|i| i.act == page && matches!(i.kind, Kind::Scroll));
		let Some(frame) = frame.map(|i| i.full) else { return };
		let region = self.state.region_mut(page);
		let y = full.y + region.drawn - region.scroll.offset();
		let (above, below) = (y - frame.y, y + full.h - frame.bottom());
		// A little of what comes next stays visible.
		if above < 0. {
			region.scroll.by(above - 12.);
		} else if below > 0. {
			region.scroll.by((below + 12.).min(above));
		}
	}
	fn copy<C: Clipboard>(&mut self, clipboard: &mut C) -> bool {
		match self.selected().map(|s| clipboard.write(s).is_ok()) {
			Some(true) => true,
			Some(false) => {
				let act = self.state.pick.as_ref().map(|p| p.act);
				self.signals.extend(act.map(Signal::Rejected));
				true
			}
			None => false,
		}
	}
	/// A pressed key while no field is edited.
	fn key<C: Clipboard>(&mut self, key: &Key, repeat: bool, clipboard: &mut C) -> Reaction {
		let yes = Reaction { redraw: true, used: true };
		let command = self.mods.control_key() || self.mods.alt_key() || self.mods.super_key();
		if command {
			let Key::Character(c) = key else { return Reaction::default() };
			let copy = self.mods.control_key() && !self.mods.alt_key() && !self.mods.super_key();
			if copy && c.eq_ignore_ascii_case("c") && self.copy(clipboard) {
				return yes;
			}
			if copy
				&& c.eq_ignore_ascii_case("a")
				&& let Some(p) = &mut self.state.pick
			{
				p.range = Selection {
					anchor: 0,
					caret: p.run.plan().display().len(),
				};
				return yes;
			}
			return Reaction::default();
		}
		let Key::Named(key) = key else { return Reaction::default() };
		let focus = self.state.pointer.focus().and_then(|a| self.items.iter().find(|i| i.act == a));
		let focus = focus.map(|i| (i.act, matches!(i.kind, Kind::Slide), matches!(i.kind, Kind::Field { .. })));
		let page = self.page();
		let view = page.and_then(|p| self.items.iter().find(|i| i.act == p && matches!(i.kind, Kind::Scroll)));
		let view = view.map_or(0., |i| i.full.h);
		match key {
			NamedKey::Tab => self.step(self.mods.shift_key()),
			NamedKey::Escape => {
				if self.state.pick.take().is_none() {
					self.signals.push_back(Signal::Escape);
				}
			}
			NamedKey::Enter | NamedKey::Space => {
				let Some((act, slide, field)) = focus else {
					return Reaction::default();
				};
				if repeat || slide {
					return Reaction { redraw: false, used: true };
				}
				self.state.pointer.keyboard_focus(Some(act));
				if field {
					self.begin(act);
				} else {
					self.signals.push_back(Signal::Press(act));
				}
			}
			NamedKey::ArrowLeft | NamedKey::ArrowDown | NamedKey::ArrowRight | NamedKey::ArrowUp if let Some((act, true, _)) = focus => {
				let less = matches!(key, NamedKey::ArrowLeft | NamedKey::ArrowDown);
				self.signals.push_back(Signal::Nudge(act, if less { -1. } else { 1. }));
			}
			NamedKey::ArrowUp | NamedKey::ArrowDown | NamedKey::PageUp | NamedKey::PageDown | NamedKey::Home | NamedKey::End => {
				let Some(page) = page else { return Reaction::default() };
				let scroll = &mut self.state.region_mut(page).scroll;
				let moved = match key {
					NamedKey::ArrowUp => scroll.by(-STEP),
					NamedKey::ArrowDown => scroll.by(STEP),
					NamedKey::PageUp => scroll.by(STEP - view),
					NamedKey::PageDown => scroll.by(view - STEP),
					NamedKey::Home => scroll.seek(0.),
					_ => scroll.seek(scroll.limit()),
				};
				return Reaction {
					redraw: moved,
					used: moved,
				};
			}
			_ => return Reaction::default(),
		}
		yes
	}
	/// What a field made of a key or IME event.
	fn answered<E>(&mut self, reply: Result<Reply, Failure<E>>, escape: bool) -> Reaction {
		let Some(act) = self.state.edit.as_ref().map(|e| e.act) else {
			return Reaction::default();
		};
		match reply {
			Ok(Reply::Submit) => self.finish(Ending::Enter),
			Ok(Reply::Forward) if escape => self.finish(Ending::Escape),
			Ok(Reply::Forward) => return Reaction::default(),
			Ok(Reply::Changed) => {
				let text = self.editing().map(|(_, t)| t.to_owned()).unwrap_or_default();
				self.signals.push_back(Signal::Edited { act, text });
			}
			Ok(_) => {}
			Err(_) => self.signals.push_back(Signal::Rejected(act)),
		}
		Reaction { redraw: true, used: true }
	}
	/// Shortcut context for the canvas. Consult this after giving the field
	/// first refusal via [`Self::event`]. Never dispatch a used key twice.
	#[cfg(feature = "controls")]
	pub fn typing(&self) -> crate::controls::Typing {
		use crate::controls::Typing;
		match &self.state.edit {
			None => Typing::No,
			Some(edit) if edit.field.composing() => Typing::Composing,
			Some(_) => Typing::Field,
		}
	}
	/// Configure confirmation delivery for the current and subsequent fields.
	pub fn set_ime_enter(&mut self, delivery: crate::ImeEnter) {
		self.ime_enter = delivery;
		if let Some(edit) = &mut self.state.edit {
			edit.field.set_ime_enter(delivery);
		}
	}
	/// Use instead of [`Self::event`] for IME events when native focus can
	/// change before winit reports it. Check focus at delivery on the UI
	/// thread (e.g. GetFocus on Windows). A late commit must not edit the draft.
	pub fn ime(&mut self, ime: &winit::event::Ime, has_keyboard_focus: bool) -> Reaction {
		let reaction = self.receive_ime(ime, has_keyboard_focus);
		self.state.turn += u64::from(reaction.redraw);
		reaction
	}
	fn receive_ime(&mut self, ime: &winit::event::Ime, focused: bool) -> Reaction {
		let Some(e) = &mut self.state.edit else {
			return Reaction::default();
		};
		if !focused || !self.state.active {
			let redraw = e.field.composing();
			e.field.blur();
			self.ime.reset();
			return Reaction { redraw, used: true };
		}
		let reply = e.field.ime(ime).map_err(Failure::<()>::Input);
		self.answered(reply, false)
	}
	/// Handle one window event. `scale` is the window's scale factor.
	/// See [`Self::ime`] for hosts that can check native focus.
	/// Keys that a field does not take come back with `used: false`.
	pub fn event<C: Clipboard>(&mut self, event: &WindowEvent, scale: f64, clipboard: &mut C) -> Reaction {
		let reaction = self.react(event, scale, clipboard);
		self.state.turn += u64::from(reaction.redraw);
		reaction
	}
	fn react<C: Clipboard>(&mut self, event: &WindowEvent, scale: f64, clipboard: &mut C) -> Reaction {
		let quiet = Reaction { redraw: false, used: true };
		let yes = Reaction { redraw: true, used: true };
		match event {
			WindowEvent::ModifiersChanged(m) => {
				self.mods = m.state();
				Reaction::default()
			}
			WindowEvent::CursorMoved { position, .. } => {
				self.at = Some([(position.x / scale) as f32, (position.y / scale) as f32]);
				if self.held.is_some() {
					self.slide();
					return yes;
				}
				if self.dragging
					&& let Some(act) = self.state.pointer.pressed()
				{
					self.point(act, true);
					return yes;
				}
				let hit = self.hit().map(|i| self.items[i].act);
				Reaction {
					redraw: self.state.hover(hit),
					used: true,
				}
			}
			WindowEvent::CursorLeft { .. } => {
				// The system keeps sending moves while a button is held.
				if self.held.is_some() || self.dragging {
					return quiet;
				}
				// Keep the position: a press may follow without another move.
				Reaction {
					redraw: self.state.hover(None),
					used: true,
				}
			}
			WindowEvent::Focused(active) => {
				self.state.active = *active;
				if !active {
					self.mods = ModifiersState::empty();
					self.ime.reset();
					if let Some(edit) = &mut self.state.edit {
						edit.field.blur();
					}
					self.state.pointer.cancel();
					self.dragging = false;
					self.let_go();
				}
				yes
			}
			WindowEvent::MouseInput {
				state,
				button: MouseButton::Left,
				..
			} => {
				match state {
					ElementState::Pressed => self.pressed(),
					ElementState::Released => self.released(),
				}
				yes
			}
			WindowEvent::MouseWheel { delta, .. } => {
				let by = match delta {
					MouseScrollDelta::LineDelta(_, y) => -y * STEP,
					MouseScrollDelta::PixelDelta(p) => (-p.y / scale) as f32,
				};
				let Some(act) = self.wheel_target() else {
					return Reaction::default();
				};
				Reaction {
					redraw: self.state.region_mut(act).scroll.by(by),
					used: true,
				}
			}
			WindowEvent::Ime(ime) => self.receive_ime(ime, true),
			WindowEvent::KeyboardInput { is_synthetic: true, .. } => quiet,
			WindowEvent::KeyboardInput { .. } if !self.state.active => quiet,
			WindowEvent::KeyboardInput { event, .. } if event.repeat && event.logical_key == Key::Named(NamedKey::Escape) => quiet,
			WindowEvent::KeyboardInput { event, .. } => {
				let tab = event.logical_key == Key::Named(NamedKey::Tab);
				let composing = self.state.edit.as_ref().is_some_and(|e| e.field.composing());
				if let Some(e) = self.state.edit.as_mut().filter(|_| !tab || composing) {
					let reply = e.field.keyboard(event, self.mods, clipboard);
					if !event.state.is_pressed() {
						return quiet;
					}
					let escape = event.logical_key == Key::Named(NamedKey::Escape);
					return self.answered(reply, escape);
				}
				if !event.state.is_pressed() {
					return Reaction::default();
				}
				self.key(&event.logical_key, event.repeat, clipboard)
			}
			WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => Reaction { redraw: true, used: false },
			_ => Reaction::default(),
		}
	}
}

#[cfg(all(test, feature = "system-fonts"))]
mod tests {
	use super::*;
	use crate::software::Fonts;
	use winit::{
		dpi::PhysicalPosition,
		event::{DeviceId, Ime, MouseScrollDelta, TouchPhase},
	};

	#[derive(Clone, Copy, PartialEq, Debug)]
	enum Act {
		Page,
		Name,
		Other,
		Level,
		Note,
		Row(usize),
		Outside,
		Yes,
	}
	use Act::*;
	#[derive(Default)]
	struct Clip(String);
	impl Clipboard for Clip {
		type Failure = ();
		fn read(&mut self) -> Result<String, ()> {
			Ok(self.0.clone())
		}
		fn write(&mut self, s: &str) -> Result<(), ()> {
			self.0 = s.into();
			Ok(())
		}
	}
	const NOTE: &str = "alpha beta gamma delta";
	/// A window of 200 by 200 with a scrolled page and an optional question on top.
	struct Rig {
		stage: Stage<Act>,
		fonts: Fonts,
		clip: Clip,
		ask: bool,
		rows: usize,
		name: String,
		fields: bool,
		log: Vec<Signal<Act>>,
	}
	impl Rig {
		fn new() -> Self {
			let mut r = Self {
				stage: Stage::new(),
				fonts: fonts(),
				clip: Clip::default(),
				ask: false,
				rows: 20,
				name: "abc".into(),
				fields: true,
				log: vec![],
			};
			r.paint();
			r
		}
		fn paint(&mut self) -> bool {
			let mut px = vec![0; 400 * 400];
			let mut canvas = Canvas::new(&mut px, 400, 2., &mut self.fonts).unwrap();
			let (ask, rows, name, fields) = (self.ask, self.rows, &self.name, self.fields);
			let look = TextLook::new(TextStyle::new(12.), 0xffffff, 0x0000ff).pad(4.);
			let again = self.stage.paint(&mut canvas, |f| {
				if fields {
					f.field(Name, area(0., 0., 100., 20.), name, &look).unwrap();
					f.field(Other, area(100., 0., 100., 20.), "", &look).unwrap();
				}
				f.slider(Level, area(0., 20., 100., 20.));
				let note = TextLook::new(TextStyle::new(12.).line_height(15.), 0xffffff, 0xff);
				let h = f.selectable(Note, [0., 40.], 100., NOTE, &note);
				assert_eq!(h.unwrap(), 30.);
				f.scroll(Page, area(0., 100., 200., 100.), |f, top| {
					for i in 0..rows {
						f.press(Row(i), area(0., top + i as f32 * 20., 200., 20.));
					}
					rows as f32 * 20.
				});
				if ask {
					f.modal();
					f.backdrop(Outside, f.clip());
					f.press(Yes, area(50., 50., 50., 20.));
				}
			});
			self.drain();
			again
		}
		fn drain(&mut self) {
			while let Some(s) = self.stage.next_signal() {
				self.log.push(s)
			}
		}
		fn send(&mut self, e: WindowEvent) -> Reaction {
			let r = self.stage.event(&e, 2., &mut self.clip);
			self.drain();
			r
		}
		fn to(&mut self, x: f64, y: f64) -> Reaction {
			self.send(WindowEvent::CursorMoved {
				device_id: DeviceId::dummy(),
				position: PhysicalPosition::new(x * 2., y * 2.),
			})
		}
		fn button(&mut self, state: ElementState) {
			self.send(WindowEvent::MouseInput {
				device_id: DeviceId::dummy(),
				state,
				button: MouseButton::Left,
			});
		}
		fn click(&mut self, x: f64, y: f64) {
			self.to(x, y);
			self.button(ElementState::Pressed);
			self.button(ElementState::Released);
			self.paint();
		}
		fn wheel(&mut self, y: f32) -> bool {
			self.send(WindowEvent::MouseWheel {
				device_id: DeviceId::dummy(),
				delta: MouseScrollDelta::LineDelta(0., y),
				phase: TouchPhase::Moved,
			})
			.redraw
		}
		fn key(&mut self, k: NamedKey) -> Reaction {
			let r = self.stage.key(&Key::Named(k), false, &mut self.clip);
			self.drain();
			r
		}
		fn took(&mut self) -> Vec<Signal<Act>> {
			std::mem::take(&mut self.log)
		}
	}
	fn fonts() -> Fonts {
		Fonts::system().unwrap()
	}

	#[test]
	fn a_click_counts_only_where_it_began_and_where_it_can_be_seen() {
		let mut r = Rig::new();
		r.click(10., 110.);
		assert_eq!(r.took(), [Signal::Press(Row(0))]);
		r.to(10., 110.);
		r.button(ElementState::Pressed);
		r.to(10., 130.);
		r.button(ElementState::Released);
		assert_eq!(r.took(), []);
		assert!(r.wheel(-1.));
		r.paint();
		assert_eq!(r.stage.scroll(Page).offset(), STEP);
		r.click(10., 101.);
		assert_eq!(r.took(), [Signal::Press(Row(2))]);
		// Row 0 now lies above the page and must not cover the slider.
		r.to(50., 98.);
		assert_eq!(r.stage.cursor(), CursorIcon::Default);
	}

	#[test]
	fn a_modal_layer_blocks_everything_below_and_gives_the_focus_back() {
		let mut r = Rig::new();
		r.stage.set_focus(Some(Row(3)));
		r.ask = true;
		r.paint();
		assert_eq!(r.stage.focus(), None);
		r.click(10., 110.);
		assert_eq!(r.took(), [Signal::Press(Outside)]);
		assert!(!r.wheel(-1.));
		for _ in 0..3 {
			r.key(NamedKey::Tab);
			assert_eq!(r.stage.focus(), Some(Yes));
		}
		r.key(NamedKey::Enter);
		assert_eq!(r.took(), [Signal::Press(Yes)]);
		r.ask = false;
		r.paint();
		assert_eq!(r.stage.state.pointer.visible_focus(), Some(Row(3)));
	}

	#[test]
	fn a_slider_keeps_the_pointer_until_released_or_gone() {
		let mut r = Rig::new();
		r.to(25., 30.);
		r.button(ElementState::Pressed);
		r.to(500., 190.);
		r.send(WindowEvent::CursorLeft {
			device_id: DeviceId::dummy(),
		});
		r.to(50., 190.);
		r.button(ElementState::Released);
		let slid = [
			Signal::Slide(Level, 0.25),
			Signal::Slide(Level, 1.),
			Signal::Slide(Level, 0.5),
			Signal::SlideEnd(Level),
		];
		assert_eq!(r.took(), slid);
		r.stage.set_focus(Some(Level));
		r.key(NamedKey::ArrowRight);
		r.key(NamedKey::ArrowDown);
		assert_eq!(r.took(), [Signal::Nudge(Level, 1.), Signal::Nudge(Level, -1.)]);
		r.to(25., 30.);
		r.button(ElementState::Pressed);
		r.ask = true;
		r.paint();
		assert_eq!(r.took(), [Signal::Slide(Level, 0.25), Signal::SlideEnd(Level)]);
	}

	#[test]
	fn every_edit_ends_with_one_report() {
		let mut r = Rig::new();
		let done = |text: &str, by| Signal::Done {
			act: Name,
			text: text.into(),
			by,
		};
		r.click(90., 10.);
		assert_eq!(r.stage.editing(), Some((Name, "abc")));
		assert_eq!(r.took(), []);
		r.send(WindowEvent::Ime(Ime::Preedit("か".into(), Some((3, 3)))));
		r.paint();
		assert_eq!(r.took(), []);
		let before = r.stage.ime_area().unwrap();
		assert!(before[0] > 20. && before[1] >= 0. && before[2] <= 20.);
		r.send(WindowEvent::Ime(Ime::Commit("火".into())));
		let edited = Signal::Edited {
			act: Name,
			text: "abc火".into(),
		};
		assert_eq!(r.took(), [edited]);
		// Unconfirmed input is dropped. The confirmed part is not.
		r.send(WindowEvent::Ime(Ime::Preedit("ん".into(), None)));
		r.paint();
		r.click(150., 10.);
		assert_eq!(r.took(), [done("abc火", Ending::Leave)]);
		assert_eq!(r.stage.editing(), Some((Other, "")));
		r.key(NamedKey::Tab);
		r.took();
		r.stage.edit(Name, "whole").unwrap();
		r.paint();
		r.send(WindowEvent::Ime(Ime::Commit("x".into())));
		r.fields = false;
		r.paint();
		assert_eq!(r.took().last(), Some(&done("x", Ending::Leave)));
		assert_eq!(r.stage.ime_area(), None);
		assert!(r.stage.edit(Name, "two\nlines").is_err());
	}

	#[test]
	fn tab_scrolls_to_what_it_reaches_and_opens_fields() {
		let mut r = Rig::new();
		r.key(NamedKey::Tab);
		assert_eq!(r.stage.editing().unwrap().0, Name);
		r.key(NamedKey::Tab);
		assert_eq!(r.stage.editing().unwrap().0, Other);
		r.key(NamedKey::Tab);
		assert_eq!((r.stage.focus(), r.stage.editing()), (Some(Level), None));
		// Seven rows further without painting in between.
		for _ in 0..7 {
			r.key(NamedKey::Tab);
		}
		assert_eq!(r.stage.focus(), Some(Row(6)));
		assert_eq!(r.stage.scroll(Page).offset(), 52.);
		r.paint();
		r.key(NamedKey::End);
		assert_eq!(r.stage.scroll(Page).offset(), 300.);
		r.paint();
		r.key(NamedKey::PageUp);
		assert_eq!(r.stage.scroll(Page).offset(), 242.);
		assert!(!r.paint());
		r.rows = 6;
		assert!(r.paint(), "shorter content moves the page and asks for another paint");
		assert_eq!(r.stage.scroll(Page).offset(), 20.);
		assert!(!r.paint());
	}

	#[test]
	fn read_only_text_is_selected_and_copied() {
		let mut r = Rig::new();
		assert_eq!(r.stage.selected(), None);
		r.to(0., 45.);
		assert_eq!(r.stage.cursor(), CursorIcon::Text);
		r.button(ElementState::Pressed);
		r.to(190., 90.);
		r.button(ElementState::Released);
		r.paint();
		assert_eq!(r.stage.selected(), Some(NOTE));
		r.stage.mods = ModifiersState::CONTROL;
		let copy = r.stage.key(&Key::Character("c".into()), false, &mut r.clip);
		assert!(copy.used && r.clip.0 == NOTE);
		r.stage.mods = ModifiersState::empty();
		r.key(NamedKey::Escape);
		assert_eq!(r.stage.selected(), None);
		assert_eq!(r.took(), []);
		r.key(NamedKey::Escape);
		assert_eq!(r.took(), [Signal::Escape]);
		// Without a selection Ctrl+C belongs to the application.
		r.stage.mods = ModifiersState::CONTROL;
		assert!(!r.stage.key(&Key::Character("c".into()), false, &mut r.clip).used);
	}

	#[test]
	fn a_record_stands_in_for_drawing() {
		let (mut stage, mut fonts, mut clip) = (Stage::new(), fonts(), Clip::default());
		let mut px = vec![0; 200 * 200];
		let look = TextLook::new(TextStyle::new(12.), 0xffffff, 0xff);
		let (mut kept, mut draws) = (None, 0);
		for turn in 0..6 {
			let mut canvas = Canvas::new(&mut px, 200, 1., &mut fonts).unwrap();
			stage.paint(&mut canvas, |f| {
				match &kept {
					Some(record) if f.fits(record) => f.replay(record),
					_ => {
						draws += 1;
						let draw = |f: &mut Frame<'_, Act>| {
							f.field(Name, area(0., 0., 100., 20.), "abc", &look).unwrap();
							f.scroll(Page, area(0., 100., 200., 100.), |f, top| {
								f.press(Row(0), area(0., top, 200., 300.));
								300.
							});
						};
						kept = Some(f.record(draw).1);
					}
				}
				f.press(Yes, area(150., 150., 50., 50.));
			});
			assert_eq!(stage.items.len(), 4, "turn {turn}");
			if turn == 0 {
				stage.edit(Name, "abc").unwrap();
			} else if turn == 3 {
				assert!(stage.scroll_to(Page, 50.) && !stage.scroll_to(Page, 50.));
			}
		}
		assert_eq!(draws, 3, "first, editing, scrolling");
		assert_eq!(stage.next_signal(), None, "editing goes on");
		assert!(stage.ime_area().is_some());
		assert_eq!(stage.scroll(Page).limit(), 200.);
		stage.at = Some([160., 160.]);
		stage.pressed();
		stage.released();
		stage.next_signal();
		assert_eq!(stage.next_signal(), Some(Signal::Press(Yes)));
		assert!(!stage.key(&Key::Named(NamedKey::F5), false, &mut clip).used);
	}

	#[test]
	fn drawing_can_ask_where_and_when() {
		let (mut stage, mut fonts) = (Stage::new(), fonts());
		let mut px = vec![0; 100 * 100];
		let now = Instant::now();
		let later = now + std::time::Duration::from_secs(1);
		for asks in [true, false] {
			let mut canvas = Canvas::new(&mut px, 100, 1., &mut fonts).unwrap();
			stage.paint(&mut canvas, |f| {
				f.inside(area(0., 0., 50., 50.)).press(Yes, area(40., 40., 50., 50.));
				assert_eq!(f.place(Yes), Some(area(40., 40., 10., 10.)));
				f.modal();
				assert_eq!(f.place(Yes), None, "out of reach");
				if asks {
					f.again_at(later);
					f.again_at(now);
				}
			});
			assert_eq!(stage.next_paint(), asks.then_some(now));
		}
	}

	#[test]
	fn focus_loss_preserves_draft_and_history_even_before_the_focus_event() {
		for native_first in [true, false] {
			let mut r = Rig::new();
			r.stage.edit(Name, "old").unwrap();
			r.send(WindowEvent::Ime(Ime::Commit("配信".into())));
			r.took();
			r.send(WindowEvent::Ime(Ime::Preedit("はいしん".into(), None)));
			#[cfg(feature = "controls")]
			assert_eq!(r.stage.typing(), crate::controls::Typing::Composing);
			if !native_first {
				r.send(WindowEvent::Focused(false));
			}
			for event in [Ime::Preedit(String::new(), None), Ime::Commit("はいしん".into()), Ime::Disabled] {
				if native_first {
					assert!(r.stage.ime(&event, false).used);
				} else {
					assert!(r.send(WindowEvent::Ime(event)).used);
				}
			}
			r.send(WindowEvent::Focused(true));
			assert_eq!(r.took(), []);
			assert_eq!(r.stage.editing(), Some((Name, "配信")));
			let field = &mut r.stage.state.edit.as_mut().unwrap().field;
			assert_eq!(field.undo(), Reply::Changed);
			assert_eq!(field.value(), "old");
			assert_eq!(field.redo(), Reply::Changed);
			assert_eq!(field.value(), "配信");
		}
	}
	#[test]
	fn losing_the_window_focus_lets_go() {
		let mut r = Rig::new();
		r.to(10., 110.);
		r.button(ElementState::Pressed);
		r.send(WindowEvent::Focused(false));
		r.button(ElementState::Released);
		assert_eq!(r.took(), []);
	}
}
