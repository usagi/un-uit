//! Reusable UI widget, form, routing, and workspace building blocks for Rust
//! applications — from a lightweight single-line text field up to declarative
//! forms, responsive Master-Detail splits, equal-height tables, event routing,
//! and state-retaining workspace tabs.
//!
//! `default = []` depends only on `unuit-line`. Opt-in features such as
//! `forms`, `data`, `routing`, `workspace`, `canvas`, `expressive`,
//! `color-emoji`, and `shaping` keep minimal builds free of unused dependencies
//! and resident overhead.
//!
//! For standalone CPU rendering without widgets, use `unuit-canvas`.
//! For native desktop windows and multi-pane shells, use `unuit-shell`.
//!
//! Upgrading from `3.x`? See the [4.0 migration guide](https://github.com/usagi/un-uit/blob/main/MIGRATION-4.0.md).
//!
//! ## Choose features by task
//!
//! | Task / Pattern | Feature | Entry points |
//! |---|---|---|
//! | Single-line text field & IME | `(default)` / `clipboard` | `Field`, `Geometry`, `Part`, `SystemClipboard` |
//! | Declarative forms & standard rendering | `forms` | `Form`, `Input`, `Action`, `MountedForm`, `commands`, `jobs` |
//! | Master-Detail 2-pane split (responsive stack) | `forms` | `Form::split`, `SplitRule` |
//! | Equal-height table / grid + row context menu | `data` | `Grid`, `GridEvent::Menu` |
//! | Connected folder-tab sheet geometry / painter | `forms` / `expressive` | `tab_sheet::TabSheetLayout`, `tab_sheet::paint_frame` |
//! | 3-state secret input (`Keep` / `Replace` / `Delete`) | `secret` | `SecretEdit`, `Field::is_secret` |
//! | Standard keys and 3D gestures from winit events, shortcut defaults | `controls` | `controls::STANDARD`, `controls::key`, `controls::chord` |
//! | Event routing, dialogs, shortcuts, palette, settings | `routing` | `routing::Router`, `dialog::DialogHost`, `settings`, `commands::Catalog` |
//! | State-retaining workspace tabs, menu bar & bindings | `workspace` | `workspace::Workspace`, `binding` |
//! | CPU 2D renderer adapter & OS font discovery | `canvas`, `system-fonts` | `software::Canvas`, `software::Fonts`, `software::Measure` |
//! | Tier 2/3 gradients, glow & polygons (zero extra deps) | `expressive` | `software::Canvas::rect_radii_gradient`, `radial_gradient`, `PolyPoint` |
//! | Cross-platform color emoji & flag/ZWJ ligatures | `color-emoji` | `software::Fonts::add_color_fallback`, `color_emoji_status` |
//! | Screens that draw themselves: focus, sliders, scrolling, fields, copyable text | `stage` | `stage::Stage`, `stage::Frame` |
//! | Localization catalogs (TOML optional) | `i18n`, `i18n-toml` | `i18n` |
//!
//! ## Single-line `Field` contract
//!
//! Route only focused events. On blur call `Field::blur` and disable OS IME.
//! Refilter on `Reply::Changed` only. Submit belongs to the field, never to
//! the active result. Only `Reply::Forward` goes to application shortcuts.
#![forbid(unsafe_code)]
use std::{collections::VecDeque, ops::Range};
pub use unuit_line::{Display, Editor, Error, Key, Mode, Motion, Plan, Reply, Selection};
mod clipboard;
#[cfg(feature = "i18n")]
pub mod i18n;
mod layout_capture;
pub use layout_capture::LayoutCapture;
#[cfg(feature = "secret")]
mod secret;
#[cfg(feature = "secret")]
pub use secret::SecretEdit;
#[cfg(feature = "forms")]
pub mod commands;
#[cfg(feature = "controls")]
pub mod controls;

#[path = "shell_bridge.rs"]
#[doc(hidden)]
pub mod __shell;
#[cfg(feature = "workspace")]
pub mod binding;
#[cfg(feature = "routing")]
pub mod dialog;
#[cfg(feature = "forms")]
pub mod flow_tree;
mod form;
#[cfg(feature = "forms")]
pub mod jobs;
#[cfg(feature = "routing")]
pub mod routing;
#[cfg(feature = "forms")]
pub mod scroll;
#[cfg(feature = "routing")]
pub mod settings;
#[cfg(feature = "canvas")]
pub mod software;
#[cfg(feature = "stage")]
pub mod stage;
#[cfg(feature = "forms")]
pub mod standard;
#[cfg(feature = "forms")]
pub mod tab_sheet;
#[cfg(feature = "workspace")]
pub mod workspace;
pub use clipboard::*;
pub use form::*;
/// Narrow-width behavior of an otherwise horizontal split, in logical units.
#[cfg(feature = "forms")]
pub use unuit::layout::SplitRule;
#[cfg(feature = "forms")]
pub use unuit::layout::Track as ColumnTrack;
#[cfg(feature = "routing")]
mod host;
#[cfg(feature = "routing")]
pub use host::*;

/// An immutable committed edit, including selection direction. No preedit data.
struct Snapshot {
	scroll: f32,
	value: String,
	selection: Selection,
}
/// For short fields. Each changed insert, delete, paste, cut or IME commit
/// is one undo unit. Capacity bounds snapshots (not bytes); zero disables history.
#[derive(Default)]
pub struct Field {
	#[cfg(feature = "routing")]
	ime_enter: ImeEnter,
	#[cfg(feature = "secret")]
	secret: Option<Box<secret::Draft>>,
	issue: Option<Box<str>>,
	rejected: Option<Box<str>>,
	scroll: f32,
	editor: Editor,
	capacity: usize,
	undo: VecDeque<Snapshot>,
	redo: Vec<Snapshot>,
}
impl Field {
	pub fn new(editor: Editor, capacity: usize) -> Self {
		Self {
			editor,
			capacity,
			..Self::default()
		}
	}
	pub fn value(&self) -> &str {
		self.editor.value()
	}
	pub fn selection(&self) -> Selection {
		self.editor.selection()
	}
	pub fn selected(&self) -> &str {
		self.editor.selected()
	}
	pub fn select(&mut self, selection: Selection) -> Result<(), Error> {
		self.editor.select(selection)
	}
	pub fn composing(&self) -> bool {
		self.editor.composing()
	}
	pub fn display(&self) -> Display<'_> {
		self.editor.display()
	}
	pub fn blur(&mut self) {
		self.editor.cancel()
	}
	pub fn enter_released(&mut self) {
		self.editor.enter_released()
	}
	/// A local diagnostic, independent of application notices and undo.
	pub fn issue(&self) -> Option<&str> {
		self.rejected.as_deref().or(self.issue.as_deref())
	}
	pub fn reject(&mut self, message: impl Into<Box<str>>) {
		self.rejected = Some(message.into());
	}
	pub fn clear_issue(&mut self) {
		self.issue = None;
		self.rejected = None;
	}
	/// Validate committed content. Preedit never submits or replaces an error.
	pub fn validate<M: Into<Box<str>>>(&mut self, check: impl FnOnce(&str) -> Result<(), M>) -> bool {
		if self.composing() {
			return false;
		}
		self.rejected = None;
		self.issue = check(self.value()).err().map(Into::into);
		self.issue.is_none()
	}
	pub fn clear_history(&mut self) {
		self.undo.clear();
		self.redo.clear()
	}
	pub fn can_undo(&self) -> bool {
		!self.undo.is_empty() && !self.composing()
	}
	pub fn can_redo(&self) -> bool {
		!self.redo.is_empty() && !self.composing()
	}
	fn snapshot(&self) -> Snapshot {
		Snapshot {
			scroll: self.scroll,
			value: self.value().to_owned(),
			selection: self.selection(),
		}
	}
	fn restore(&mut self, old: Snapshot) {
		self.clear_issue();
		self.scroll = old.scroll;
		self.editor = Editor::new(old.value).expect("committed single line");
		self.editor.select(old.selection).expect("saved selection");
	}
	pub fn undo(&mut self) -> Reply {
		if !self.can_undo() {
			return Reply::Consumed;
		}
		self.redo.push(self.snapshot());
		let s = self.undo.pop_back().unwrap();
		self.restore(s);
		Reply::Changed
	}
	pub fn redo(&mut self) -> Reply {
		if !self.can_redo() {
			return Reply::Consumed;
		}
		self.undo.push_back(self.snapshot());
		let s = self.redo.pop().unwrap();
		self.restore(s);
		Reply::Changed
	}
	fn edit(&mut self, apply: impl FnOnce(&mut Editor) -> Result<Reply, Error>) -> Result<Reply, Error> {
		let before = (self.capacity > 0).then(|| self.snapshot());
		let reply = apply(&mut self.editor)?;
		if reply == Reply::Changed {
			self.clear_issue();
		}
		if reply == Reply::Changed
			&& let Some(old) = before
		{
			self.redo.clear();
			if self.undo.len() == self.capacity {
				self.undo.pop_front();
			}
			self.undo.push_back(old);
		}
		Ok(reply)
	}
	pub fn key(&mut self, k: Key, shift: bool) -> Reply {
		#[cfg(feature = "secret")]
		if self.is_secret() {
			return self.secret_key(k, shift);
		}
		if !self.composing() && matches!(k, Key::Delete | Key::Backspace | Key::Space) {
			self.edit(|e| Ok(e.key(k, shift))).unwrap()
		} else {
			self.editor.key(k, shift)
		}
	}
	pub fn insert(&mut self, s: &str) -> Result<Reply, Error> {
		#[cfg(feature = "secret")]
		if self.is_secret() {
			return self.secret_insert(s);
		}
		let reply = self.edit(|e| e.insert(s))?;
		if !s.is_empty() {
			self.rejected = None;
		}
		Ok(reply)
	}
	pub fn clear(&mut self) -> Reply {
		#[cfg(feature = "secret")]
		if self.is_secret() {
			return self.discard_secret();
		}
		if self.composing() {
			return Reply::Consumed;
		}
		self.edit(|e| {
			e.key(Key::SelectAll, false);
			Ok(e.key(Key::Delete, false))
		})
		.unwrap()
	}
	pub fn preedit(&mut self, s: &str, cursor: Option<Selection>) -> Result<(), Error> {
		#[cfg(feature = "secret")]
		if self.is_secret() {
			return Ok(());
		}
		self.editor.preedit(s, cursor)
	}
	pub fn commit(&mut self, s: &str) -> Result<Reply, Error> {
		#[cfg(feature = "secret")]
		if self.is_secret() {
			return Ok(Reply::Consumed);
		}
		let reply = self.edit(|e| e.commit(s))?;
		if !s.is_empty() {
			self.rejected = None;
		}
		Ok(reply)
	}
	/// Stateful layout for fields with undoable horizontal scrolling. Preedit
	/// can reveal the candidate temporarily without moving the committed view.
	pub fn layout(&mut self, plan: &Plan, width: f32) -> Result<Geometry, Error> {
		let g = self.geometry(plan, width, self.scroll)?;
		if !self.composing() {
			self.scroll = g.scroll;
		}
		Ok(g)
	}
	/// Use a natural, single-line plan of the displayed value. Coordinates
	/// are relative to the viewport. Reserve the caret stroke inside width.
	pub fn geometry(&self, plan: &Plan, width: f32, previous: f32) -> Result<Geometry, Error> {
		Self::geometry_for(self.display(), plan, width, previous)
	}
	fn geometry_for(display: Display<'_>, plan: &Plan, width: f32, previous: f32) -> Result<Geometry, Error> {
		if plan.elided() || plan.lines().len() != 1 || plan.display() != display.text {
			return Err(Error::InvalidBoundary);
		}
		let line = plan.lines().next().unwrap();
		let pos = display
			.selection
			.map(|s| s.caret)
			.or_else(|| display.composing.as_ref().map(|r| r.end))
			.unwrap_or(0);
		let scroll = line.reveal(pos, previous, width)?;
		let x = |i| (line.x(i).unwrap() - scroll).clamp(0., width);
		let span = |r: Range<usize>| {
			let a = x(r.start);
			let b = x(r.end);
			(a < b).then_some(a..b)
		};
		Ok(Geometry {
			scroll,
			anchor: x(pos),
			caret: display.selection.map(|s| x(s.caret)),
			selection: display.selection.and_then(|s| span(s.range())),
			underline: display.composing.and_then(span),
		})
	}
	/// Click, Shift-click or drag. An IME owns the preedit caret.
	pub fn point(&mut self, plan: &Plan, x: f32, scroll: f32, extend: bool) -> Result<(), Error> {
		if self.composing() {
			return Err(Error::Composing);
		}
		if plan.elided() || plan.lines().len() != 1 || plan.display() != self.value() {
			return Err(Error::InvalidBoundary);
		}
		if !(x + scroll).is_finite() {
			return Err(Error::InvalidMetric);
		}
		let caret = plan.lines().next().unwrap().hit(x + scroll);
		let anchor = if extend { self.selection().anchor } else { caret };
		self.select(Selection { anchor, caret })
	}
}
#[derive(Debug, Clone, PartialEq)]
pub struct Geometry {
	pub scroll: f32,
	/// Candidate position even when the IME requests an invisible caret.
	pub anchor: f32,
	pub caret: Option<f32>,
	pub selection: Option<Range<f32>>,
	pub underline: Option<Range<f32>>,
}

/// Paint order for a host-clipped field. Text starts at -scroll. Decorations
/// are viewport-relative and already clipped in the horizontal direction.
#[derive(Clone, Debug, PartialEq)]
pub enum Part {
	Selection(Range<f32>),
	Text { scroll: f32 },
	Underline(Range<f32>),
	Caret(f32),
}
impl Geometry {
	/// No timer or continuous redraw. Supply caret visibility from the host.
	pub fn paint(&self, focused: bool, show_caret: bool, mut emit: impl FnMut(Part)) {
		if focused && let Some(r) = &self.selection {
			emit(Part::Selection(r.clone()))
		}
		emit(Part::Text { scroll: self.scroll });
		if focused {
			if let Some(r) = &self.underline {
				emit(Part::Underline(r.clone()))
			}
			if show_caret && let Some(x) = self.caret {
				emit(Part::Caret(x))
			}
		}
	}
}
