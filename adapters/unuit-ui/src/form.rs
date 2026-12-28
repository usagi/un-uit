use crate::{Field, Key, Reply};

/// Result of validating committed input, independent of window activation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Validation<K> {
	Valid,
	/// First invalid enabled field in tab order.
	Invalid(K),
	/// No rules were run. Wait for the host to finish IME composition.
	Composing(K),
}

/// A programming error in the form declaration, unrelated to user input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuildError<K> {
	DuplicateControl(K),
	#[cfg(feature = "forms")]
	Choices(ChoiceError<K>),
}
impl<K: std::fmt::Debug> std::fmt::Display for BuildError<K> {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		match self {
			Self::DuplicateControl(id) => write!(f, "duplicate control ID {id:?}"),
			#[cfg(feature = "forms")]
			Self::Choices(e) => std::fmt::Display::fmt(e, f),
		}
	}
}
impl<K: std::fmt::Debug> std::error::Error for BuildError<K> {}
#[cfg(feature = "forms")]
impl<K> From<ChoiceError<K>> for BuildError<K> {
	fn from(e: ChoiceError<K>) -> Self {
		Self::Choices(e)
	}
}

#[cfg(feature = "forms")]
mod controls;
#[cfg(feature = "routing")]
mod guidance;
#[cfg(feature = "workspace")]
pub mod studio;
#[cfg(feature = "routing")]
pub use guidance::*;
#[cfg(feature = "routing")]
mod shortcuts;
#[cfg(feature = "routing")]
pub use shortcuts::*;
#[cfg(feature = "forms")]
mod numeric;
#[cfg(feature = "forms")]
pub use numeric::*;
#[cfg(feature = "data")]
mod data;
#[cfg(feature = "data")]
pub use data::*;
#[cfg(feature = "forms")]
mod render;
#[cfg(feature = "repeat")]
mod repeat;
#[cfg(feature = "repeat")]
pub use repeat::{Instance, Item};
#[cfg(feature = "forms")]
mod split;
#[cfg(feature = "forms")]
pub use split::*;
#[cfg(feature = "forms")]
mod variable;
#[cfg(feature = "forms")]
pub use controls::*;
#[cfg(feature = "forms")]
pub use render::*;
#[cfg(feature = "forms")]
pub use variable::ListSize;
#[cfg(feature = "forms")]
mod declaration;
#[cfg(feature = "forms")]
pub use declaration::*;

#[cfg(feature = "routing")]
#[path = "palette.rs"]
pub mod palette;
#[cfg(feature = "routing")]
impl<K: Copy> Control<K> {
	pub(crate) fn setting_id(&self) -> K {
		self.id
	}
}
enum Kind {
	Text(Box<Field>),
	Button,
	Toggle(bool),
}
/// Stable IDs are independent of row indices and product selection.
pub struct Control<K> {
	id: K,
	kind: Kind,
	enabled: bool,
	#[cfg(feature = "forms")]
	span: usize,
	#[cfg(feature = "repeat")]
	row_start: bool,
	#[cfg(feature = "forms")]
	spec: Option<Box<declaration::Spec>>,
	#[cfg(feature = "forms")]
	visual: Option<Box<controls::Visual<K>>>,
}
impl<K> Control<K> {
	#[cfg(feature = "secret")]
	pub fn secret(id: K, label: &'static str, hint: &'static str) -> Self {
		let mut c = Input::new(id, label).description(hint).build();
		if let Kind::Text(f) = &mut c.kind {
			f.secret = Some(Box::default())
		}
		c
	}
	pub fn text(id: K, field: Field) -> Self {
		Self {
			id,
			kind: Kind::Text(Box::new(field)),
			enabled: true,
			#[cfg(feature = "forms")]
			span: 1,
			#[cfg(feature = "repeat")]
			row_start: false,
			#[cfg(feature = "forms")]
			spec: None,
			#[cfg(feature = "forms")]
			visual: None,
		}
	}
	pub fn button(id: K) -> Self {
		Self {
			id,
			kind: Kind::Button,
			enabled: true,
			#[cfg(feature = "forms")]
			span: 1,
			#[cfg(feature = "repeat")]
			row_start: false,
			#[cfg(feature = "forms")]
			spec: None,
			#[cfg(feature = "forms")]
			visual: None,
		}
	}
	pub fn toggle(id: K, on: bool) -> Self {
		Self {
			id,
			kind: Kind::Toggle(on),
			enabled: true,
			#[cfg(feature = "forms")]
			span: 1,
			#[cfg(feature = "repeat")]
			row_start: false,
			#[cfg(feature = "forms")]
			spec: None,
			#[cfg(feature = "forms")]
			visual: None,
		}
	}
	pub fn disabled(mut self) -> Self {
		self.enabled = false;
		self
	}
}

/// Only Forward is eligible for application shortcuts. Submit is a field
/// event, never an implicit activation of a button or selected list item.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
#[non_exhaustive]
pub enum Outcome<K> {
	Consumed,
	Forward,
	Focus(Option<K>),
	Changed(K),
	Submit(K),
	Activate(K),
	Toggled(K, bool),
	/// The chosen row of a list was double-clicked, or Enter was pressed on it.
	/// Choosing another row by a click or Enter is `Changed(list)` first.
	Decided {
		list: K,
		row: K,
	},
}
impl<K> Outcome<K> {
	fn edit(id: K, r: Reply) -> Self {
		match r {
			Reply::Changed => Self::Changed(id),
			Reply::Consumed => Self::Consumed,
			Reply::Forward => Self::Forward,
			Reply::Submit => Self::Submit(id),
		}
	}
}
/// Capture at event ingress. Drop queued IME work after a focus change.
/// This cannot identify native events already stale when delivered by the OS.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target<K> {
	id: K,
	epoch: u64,
}

impl<K: Copy> Target<K> {
	pub fn id(self) -> K {
		self.id
	}
}

/// Small, ordered form. Use one per focus scope. Suspend the background
/// scope when showing a modal. The host owns painting, hit testing and OS focus.
///
/// ```
/// use unuit_ui::{Control, Field, Form, Key, Outcome};
/// let mut form = Form::new([
///     Control::text("search", Field::default()),
///     Control::toggle("installed", false),
///     Control::button("open").disabled(),
/// ]).unwrap();
/// form.focus_on("search"); // e.g. Ctrl+F
/// assert_eq!(form.key(Key::Enter, false, false), Outcome::Submit("search"));
/// form.tab(false);
/// assert_eq!(form.key(Key::Space, false, false), Outcome::Toggled("installed", true));
/// form.set_enabled("open", true);
/// form.tab(false);
/// assert_eq!(form.key(Key::Enter, false, false), Outcome::Activate("open"));
/// ```
pub struct Form<K> {
	#[cfg(feature = "repeat")]
	repeated: Option<Box<repeat::State>>,
	#[cfg(feature = "routing")]
	guide: Option<Box<guidance::Guide<K>>>,
	#[cfg(feature = "routing")]
	bindings: Option<Box<shortcuts::Bindings<K>>>,
	controls: Vec<Control<K>>,
	#[cfg(feature = "forms")]
	columns: Option<render::Columns>,
	#[cfg(feature = "forms")]
	split: Option<Split<K>>,
	#[cfg(feature = "forms")]
	auto_lines: usize,
	#[cfg(feature = "forms")]
	panel: Option<Box<render::Panel<K>>>,
	#[cfg(feature = "data")]
	reveal_row: Option<(K, K)>,
	/// The last clicked row, to notice a double click.
	#[cfg(feature = "forms")]
	clicked: Option<(K, K, std::time::Instant)>,
	focus: Option<K>,
	active: bool,
	epoch: u64,
}
impl<K: Copy + Eq> Form<K> {
	/// Duplicate IDs are rejected. No field receives initial focus implicitly.
	pub fn build(controls: impl IntoIterator<Item = Control<K>>) -> Result<Self, BuildError<K>> {
		Self::new(controls).map_err(BuildError::DuplicateControl)
	}
	/// Return the raw duplicate ID. See [Self::build] for a typed error.
	pub fn new(controls: impl IntoIterator<Item = Control<K>>) -> Result<Self, K> {
		let mut form = Self {
			controls: Vec::new(),
			#[cfg(feature = "repeat")]
			repeated: None,
			#[cfg(feature = "routing")]
			guide: None,
			#[cfg(feature = "routing")]
			bindings: None,
			#[cfg(feature = "forms")]
			columns: None,
			#[cfg(feature = "forms")]
			split: None,
			#[cfg(feature = "forms")]
			auto_lines: 0,
			#[cfg(feature = "forms")]
			panel: None,
			#[cfg(feature = "data")]
			reveal_row: None,
			#[cfg(feature = "forms")]
			clicked: None,
			focus: None,
			active: true,
			epoch: 0,
		};
		for c in controls {
			form.push(c)?;
		}
		Ok(form)
	}
	#[cfg(feature = "forms")]
	pub(crate) fn screen_ids(&self) -> impl Iterator<Item = K> + '_ {
		self.controls.iter().map(|c| c.id)
	}
	pub(crate) fn index(&self, id: K) -> Option<usize> {
		self.controls.iter().position(|c| c.id == id)
	}
	pub fn push(&mut self, c: Control<K>) -> Result<(), K> {
		#[cfg(feature = "routing")]
		if self.standalone(c.id).is_some() {
			return Err(c.id);
		}
		if self.index(c.id).is_some() {
			return Err(c.id);
		}
		self.controls.push(c);
		Ok(())
	}
	pub fn remove(&mut self, id: K) -> Option<Control<K>> {
		let i = self.index(id)?;
		if self.focus == Some(id) {
			self.clear_focus();
		}
		#[cfg(feature = "forms")]
		if self
			.split
			.is_some_and(|s| s.before == id || (i == 0 && self.index(s.before) == Some(1)))
		{
			self.split = None
		}
		#[cfg(feature = "routing")]
		self.remove_binding(id);
		#[cfg(feature = "routing")]
		self.remove_help(id);
		Some(self.controls.remove(i))
	}
	fn control_enabled(control: &Control<K>) -> bool {
		#[cfg(feature = "forms")]
		if matches!(control.visual.as_deref(), Some(controls::Visual::Choices(g)) if g.cursor.is_none()) {
			return false;
		}
		control.enabled
	}
	pub fn enabled(&self, id: K) -> bool {
		self.index(id).is_some_and(|i| Self::control_enabled(&self.controls[i]))
	}
	pub fn set_enabled(&mut self, id: K, enabled: bool) -> bool {
		let Some(i) = self.index(id) else { return false };
		#[cfg(feature = "routing")]
		if !enabled && self.recording() == Some(id) {
			self.cancel_recording()
		}
		if !enabled && self.focus == Some(id) {
			self.clear_focus();
		}
		self.controls[i].enabled = enabled;
		true
	}
	#[cfg(feature = "forms")]
	pub(crate) fn load_flag(&mut self, id: K, on: bool) -> bool {
		let Some(i) = self.index(id) else { return false };
		let Kind::Toggle(v) = &mut self.controls[i].kind else {
			return false;
		};
		*v = on;
		true
	}
	#[cfg(feature = "forms")]
	pub(crate) fn load_row(&mut self, id: K, row: Option<K>) -> bool {
		let Some(g) = self.group_mut(id) else { return false };
		if let Some(key) = row {
			let Some(i) = g.options.iter().position(|o| o.id == key && o.enabled) else {
				return false;
			};
			g.cursor = Some(i);
			g.reveal();
		}
		g.selected = row;
		#[cfg(all(feature = "data", feature = "forms"))]
		self.sync_virtual_selection(id, row);
		true
	}
	pub fn checked(&self, id: K) -> Option<bool> {
		match self.controls[self.index(id)?].kind {
			Kind::Toggle(v) => Some(v),
			_ => None,
		}
	}
	pub fn field(&self, id: K) -> Option<&Field> {
		#[cfg(feature = "data")]
		if let Some(field) = self.cell_field(id) {
			return Some(field);
		}
		match &self.controls[self.index(id)?].kind {
			Kind::Text(f) => Some(f),
			_ => None,
		}
	}
	pub fn field_mut(&mut self, id: K) -> Option<&mut Field> {
		#[cfg(feature = "data")]
		if self.editing(id).is_some() {
			return self.cell_field_mut(id);
		}
		let i = self.index(id)?;
		match &mut self.controls[i].kind {
			Kind::Text(f) => Some(f),
			_ => None,
		}
	}
	/// Logical editing focus survives window deactivation.
	pub fn focus(&self) -> Option<K> {
		self.focus
	}
	pub fn active_focus(&self) -> Option<K> {
		self.focus.filter(|_| self.active)
	}
	pub fn target(&self) -> Option<Target<K>> {
		let id = self.active_focus()?;
		self.field(id)?;
		Some(Target { id, epoch: self.epoch })
	}
	fn leave(&mut self) {
		#[cfg(feature = "data")]
		if self.focus.is_some_and(|id| self.editing(id).is_some() || self.marked(id).is_some()) {
			self.suspend();
			return;
		}
		#[cfg(feature = "forms")]
		if let Some(g) = self.focus.and_then(|k| self.group_mut(k)) {
			g.reset();
			// Leaving an inspected list cancels preview, not the reading position.
			#[cfg(feature = "forms")]
			if let Some(flow) = &mut g.flow {
				flow.reveal = false;
			}
		}
		self.suspend();
	}
	fn suspend(&mut self) {
		#[cfg(feature = "forms")]
		{
			self.clicked = None;
		}
		#[cfg(feature = "routing")]
		self.hover_help(None);
		#[cfg(feature = "routing")]
		if self.recording().is_some() {
			self.cancel_recording()
		}
		#[cfg(feature = "forms")]
		if let Some(id) = self.sliding() {
			let _ = self.cancel_number(id);
		}
		if let Some(id) = self.focus
			&& let Some(f) = self.field_mut(id)
		{
			f.blur();
		}
		self.epoch = self.epoch.wrapping_add(1);
	}
	pub fn is_active(&self) -> bool {
		self.active
	}
	pub fn set_active(&mut self, active: bool) {
		if self.active != active {
			self.suspend();
			self.active = active;
		}
	}
	#[cfg(feature = "routing")]
	pub(crate) fn restore_focus(&mut self, id: K) {
		debug_assert!(self.focus.is_none() && self.enabled(id));
		self.focus = Some(id);
	}
	pub fn clear_focus(&mut self) {
		if self.focus.is_some() {
			self.leave();
			self.focus = None;
		}
	}
	/// Explicit host request, including pointer focus. Cancels previous preedit.
	pub fn focus_on(&mut self, id: K) -> bool {
		if !self.active || !self.enabled(id) {
			return false;
		}
		if self.focus != Some(id) {
			self.leave();
			self.focus = Some(id);
			#[cfg(feature = "forms")]
			if let Some(g) = self.group_mut(id) {
				g.reveal();
			}
		}
		true
	}
	/// Validate all enabled text fields in tab order and focus the first
	/// failure. A suspended form or live composition cannot be submitted.
	pub fn validate<M: Into<Box<str>>>(&mut self, check: impl FnMut(K, &str) -> Result<(), M>) -> bool {
		self.active && self.submit_values(|form| form.validate_values(check))
	}
	fn submit_values(&mut self, run: impl FnOnce(&mut Self) -> Validation<K>) -> bool {
		match run(self) {
			Validation::Valid => true,
			Validation::Invalid(id) => {
				self.focus_on(id);
				false
			}
			Validation::Composing(_) => false,
		}
	}
	/// Update issues even in an inactive pane, preserving focus and preedit.
	pub fn validate_values<M: Into<Box<str>>>(&mut self, mut check: impl FnMut(K, &str) -> Result<(), M>) -> Validation<K> {
		if let Some(id) = self.composing_field() {
			return Validation::Composing(id);
		}
		for c in &mut self.controls {
			if c.enabled
				&& let Kind::Text(f) = &mut c.kind
			{
				f.validate(|s| check(c.id, s));
			}
		}
		self.validation()
	}
	fn composing_field(&self) -> Option<K> {
		self.controls
			.iter()
			.find(|c| matches!(&c.kind,Kind::Text(f) if f.composing()))
			.map(|c| c.id)
	}
	fn validation(&self) -> Validation<K> {
		self.first_invalid().map_or(Validation::Valid, Validation::Invalid)
	}
	/// Read current issues without changing focus or running rules.
	pub fn first_invalid(&self) -> Option<K> {
		self.controls
			.iter()
			.find(|c| c.enabled && matches!(&c.kind,Kind::Text(f) if f.issue().is_some()))
			.map(|c| c.id)
	}
	/// Run after validating the fields. Returns the first enabled invalid
	/// control in tab order. Never change focus during composition or on an
	/// inactive window.
	pub fn focus_invalid(&mut self) -> Option<K> {
		let id = self.first_invalid()?;
		if !self.composing() {
			self.focus_on(id);
		}
		Some(id)
	}
	pub fn composing(&self) -> bool {
		self.active_focus().and_then(|id| self.field(id)).is_some_and(Field::composing)
	}
	#[cfg(feature = "forms")]
	pub(crate) fn tab_edge(&self, reverse: bool) -> Option<K> {
		let mut enabled = self.controls.iter().filter(|c| self.enabled(c.id));
		if reverse { enabled.next_back() } else { enabled.next() }.map(|c| c.id)
	}
	/// Tab order wraps within this scope. Candidates retain navigation keys.
	pub fn tab(&mut self, reverse: bool) -> Outcome<K> {
		if !self.active || self.composing() {
			return Outcome::Consumed;
		}
		let n = self.controls.len();
		let mut i = self.focus.and_then(|k| self.index(k));
		for _ in 0..n {
			let next = match (i, reverse) {
				(None, true) | (Some(0), true) => n - 1,
				(Some(j), true) => j - 1,
				(None, false) => 0,
				(Some(j), false) => (j + 1) % n,
			};
			let id = self.controls[next].id;
			if self.focus_on(id) {
				return Outcome::Focus(Some(id));
			}
			i = Some(next);
		}
		Outcome::Consumed
	}
	/// Call on a confirmed click (matching press/release) or explicit action.
	pub fn activate(&mut self, id: K) -> Outcome<K> {
		#[cfg(feature = "routing")]
		if self.is_active() && self.explain_command(id) {
			return Outcome::Consumed;
		}
		if !self.focus_on(id) {
			return Outcome::Consumed;
		}
		#[cfg(feature = "data")]
		if self.marked(id).is_some() {
			return self.key(Key::Enter, false, false);
		}
		let i = self.index(id).unwrap();
		#[cfg(feature = "forms")]
		if let Some(g) = self.group_mut(id) {
			return g.confirm(id);
		}
		match &mut self.controls[i].kind {
			Kind::Text(_) => Outcome::Focus(Some(id)),
			Kind::Button => Outcome::Activate(id),
			Kind::Toggle(v) => {
				*v = !*v;
				Outcome::Toggled(id, *v)
			}
		}
	}
	fn edit_result(&mut self, id: K, r: Reply) -> Outcome<K> {
		#[cfg(feature = "data")]
		if self.editing(id).is_some() && r == Reply::Submit {
			return self.grid_submit(id, None);
		}
		#[cfg(feature = "forms")]
		{
			self.numeric_reply(id, r)
		}
		#[cfg(not(feature = "forms"))]
		{
			Outcome::edit(id, r)
		}
	}
	/// Unmodified commands. Route printable text via Field or the winit adapter.
	pub fn key(&mut self, key: Key, shift: bool, repeat: bool) -> Outcome<K> {
		if !self.active || self.composing() {
			return Outcome::Consumed;
		}
		let Some(id) = self.focus else { return Outcome::Forward };
		#[cfg(feature = "data")]
		if let Some(out) = self.grid_key(id, key, shift, repeat) {
			return out;
		}
		if repeat && key == Key::Enter {
			return Outcome::Consumed;
		}
		#[cfg(feature = "forms")]
		if let Some(out) = self.numeric_key(id, key, shift) {
			return out;
		}
		if let Some(f) = self.field_mut(id) {
			let r = f.key(key, shift);
			return self.edit_result(id, r);
		}
		#[cfg(feature = "forms")]
		if let Some(g) = self.group_mut(id) {
			return g.key(id, key, repeat);
		}
		if matches!(key, Key::Enter | Key::Space) {
			if repeat {
				return Outcome::Consumed;
			}
			self.activate(id)
		} else {
			Outcome::Forward
		}
	}
}

#[cfg(feature = "routing")]
impl<K: Copy + Eq> Form<K> {
	/// Check live keyboard focus before accepting native events. In particular,
	/// Windows can deliver a final Commit during focus loss, before the host
	/// observes deactivation. Confirm focus on the UI thread (GetFocus on
	/// Win32). Resume with set_active(true) when focus actually returns.
	pub fn ime(&mut self, target: Target<K>, event: &winit::event::Ime, has_keyboard_focus: bool) -> Result<Outcome<K>, crate::Error> {
		if self.target() != Some(target) {
			return Ok(Outcome::Consumed);
		}
		if !has_keyboard_focus {
			self.set_active(false);
			return Ok(Outcome::Consumed);
		}
		self.field_mut(target.id)
			.unwrap()
			.ime(event)
			.map(|r| self.edit_result(target.id, r))
	}
	/// Pass both key edges. Handle Ctrl+F and other product shortcuts on Forward.
	pub fn keyboard<C: crate::Clipboard>(
		&mut self,
		event: &winit::event::KeyEvent,
		mods: winit::keyboard::ModifiersState,
		clip: &mut C,
	) -> Result<Outcome<K>, crate::Failure<C::Failure>> {
		use winit::keyboard::{Key as W, NamedKey as N};
		if !self.active {
			return Ok(Outcome::Consumed);
		}
		if event.logical_key == W::Named(N::Escape) {
			if event.repeat || !event.state.is_pressed() {
				return Ok(Outcome::Consumed);
			}
			if mods.is_empty() {
				return Ok(self.intent(Intent::Escape));
			}
		}
		#[cfg(feature = "data")]
		if event.state.is_pressed()
			&& let Some(id) = self.focus()
			&& let Some(out) = self.grid_shortcut(id, &event.logical_key, mods, event.repeat)
		{
			return Ok(out);
		}
		let plain = !mods.control_key() && !mods.alt_key() && !mods.super_key();
		if event.logical_key == W::Named(N::Tab) && plain {
			return Ok(if event.state.is_pressed() {
				self.tab(mods.shift_key())
			} else {
				Outcome::Consumed
			});
		}
		if let Some(t) = self.target() {
			#[cfg(feature = "forms")]
			if plain && event.state.is_pressed() && !self.composing() {
				let key = match event.logical_key {
					W::Named(N::ArrowUp) => Some(Key::Up),
					W::Named(N::ArrowDown) => Some(Key::Down),
					W::Named(N::Escape) => Some(Key::Escape),
					_ => None,
				};
				if let Some(k) = key
					&& let Some(out) = self.numeric_key(t.id, k, mods.shift_key())
				{
					return Ok(out);
				}
			}
			#[cfg(feature = "secret")]
			if self.secret_focus() {
				let reply = self.field_mut(t.id).unwrap().keyboard(event, mods, clip)?;
				if reply == Reply::Forward && event.logical_key != W::Named(N::Escape) {
					return Ok(Outcome::Consumed);
				}
				return Ok(self.edit_result(t.id, reply));
			}
			return self
				.field_mut(t.id)
				.unwrap()
				.keyboard(event, mods, clip)
				.map(|r| self.edit_result(t.id, r));
		}
		#[cfg(feature = "data")]
		if mods == winit::keyboard::ModifiersState::CONTROL
			&& matches!(&event.logical_key,W::Character(s) if s.eq_ignore_ascii_case("c"))
			&& let Some(id) = self.focus()
			&& let Some(row) = self.selected(id)
			&& let Some(text) = self.grid_copy(id).or_else(|| self.row_text(id, row))
		{
			if event.state.is_pressed() && !event.repeat {
				clip.write(&text).map_err(crate::Failure::Clipboard)?;
			}
			return Ok(Outcome::Consumed);
		}
		if !plain {
			return Ok(Outcome::Forward);
		}
		#[cfg(feature = "forms")]
		if self.focus.is_some_and(|id| self.group(id).is_some()) {
			#[cfg(feature = "forms")]
			if matches!(event.logical_key, W::Named(N::PageUp | N::PageDown)) {
				if event.state.is_pressed() {
					self.page_list(self.focus.unwrap(), event.logical_key == W::Named(N::PageDown));
				}
				return Ok(Outcome::Consumed);
			}
			use crate::Motion;
			let key = match event.logical_key {
				W::Named(N::ArrowUp) => Some(Key::Up),
				W::Named(N::ArrowDown) => Some(Key::Down),
				W::Named(N::ArrowLeft) => Some(Key::Move(Motion::Left)),
				W::Named(N::ArrowRight) => Some(Key::Move(Motion::Right)),
				W::Named(N::Home) => Some(Key::Move(Motion::Home)),
				W::Named(N::End) => Some(Key::Move(Motion::End)),
				W::Named(N::Escape) => Some(Key::Escape),
				_ => None,
			};
			if let Some(k) = key {
				return Ok(if event.state.is_pressed() {
					self.key(k, mods.shift_key(), event.repeat)
				} else {
					Outcome::Consumed
				});
			}
		}
		let k = match event.logical_key {
			W::Named(N::Enter) => Key::Enter,
			W::Named(N::Space) => Key::Space,
			_ => return Ok(Outcome::Forward),
		};
		Ok(if event.state.is_pressed() {
			self.key(k, mods.shift_key(), event.repeat)
		} else {
			Outcome::Consumed
		})
	}
}

#[cfg(feature = "live")]
impl<K: Copy + Eq> Form<K> {
	pub(crate) fn movable(&self) -> bool {
		#[cfg(feature = "repeat")]
		if self.repeated.is_some() {
			return false;
		}
		#[cfg(feature = "routing")]
		if self.bindings.is_some() {
			return false;
		}
		#[cfg(feature = "routing")]
		if self.guide.is_some() {
			return false;
		}
		self.split.is_none()
	}
	pub(crate) fn transfer_control(&mut self, id: K, to: &mut Self) {
		let i = self.index(id).expect("verified transfer");
		if self.focus == Some(id) {
			self.focus = None;
		}
		to.controls.push(self.controls.remove(i));
		self.epoch = self.epoch.wrapping_add(1);
		to.epoch = to.epoch.max(self.epoch).wrapping_add(1);
		#[cfg(feature = "data")]
		if self.reveal_row.is_some_and(|v| v.0 == id) {
			to.reveal_row = self.reveal_row.take()
		}
	}
	pub(crate) fn validate_order(&self, order: &[K]) -> Result<(), String> {
		if self.split.is_some() || order.len() != self.controls.len() || self.controls.iter().any(|c| !order.contains(&c.id)) {
			return Err("live reorder requires the same controls and no custom split".into());
		}
		Ok(())
	}
	pub(crate) fn reorder_controls(&mut self, order: &[K]) {
		// Move the controls themselves, retaining drafts, history and focus by ID.
		for (i, &id) in order.iter().enumerate() {
			let j = self.index(id).unwrap();
			self.controls.swap(i, j)
		}
	}
	pub(crate) fn adopt_columns(&mut self, layout: Self) {
		self.split = None;
		self.columns = layout.columns
	}
	pub(crate) fn has_spec(&self, id: K) -> bool {
		self.index(id).is_some_and(|i| self.controls[i].spec.is_some())
	}
	pub(crate) fn live_caption(&mut self, id: K, label: String) {
		if let Some(i) = self.index(id)
			&& let Some(controls::Visual::Check(c)) = self.controls[i].visual.as_deref_mut()
		{
			*c = label.into()
		} else {
			self.set_action_label(id, label);
		}
	}
	pub(crate) fn live_label(&mut self, id: K, label: String) {
		let i = self.index(id).unwrap();
		self.controls[i].spec.as_mut().unwrap().owned_label = Some(label.into());
	}
	pub(crate) fn live_span(&mut self, id: K, span: u8) {
		let i = self.index(id).unwrap();
		self.controls[i].span = if span == 0 { usize::MAX } else { usize::from(span) }
	}
}

#[cfg(all(feature = "i18n", feature = "forms"))]
impl<K: Copy + Eq> Form<K> {
	/// Validate every target before changing any text. Retry after IME commit
	/// or cancellation. Keeps draft values, focus, history and choice IDs.
	/// Repaint and remeasure before input (use MountedForm::edit if mounted).
	pub fn relabel(&mut self, changes: &[crate::i18n::Label<'_, K>]) -> Result<(), crate::i18n::RelabelError<K>> {
		use crate::i18n::{Label, RelabelError};
		use controls::Visual;
		if let Some(k) = self.composing_field() {
			return Err(RelabelError::Composing(k));
		}
		let mut edits = Vec::with_capacity(changes.len());
		for &change in changes {
			let (id, choice, text) = match change {
				Label::Control(id, text) => (id, None, text),
				Label::Choice(id, item, text) => (id, Some(item), text),
			};
			let i = self.index(id).ok_or(RelabelError::Unknown(id))?;
			let c = &self.controls[i];
			let option = match (choice, c.visual.as_deref()) {
				(Some(item), Some(Visual::Choices(g))) => {
					Some(g.options.iter().position(|o| o.id == item).ok_or(RelabelError::Unknown(item))?)
				}
				(None, Some(Visual::Action { .. } | Visual::Check(_))) => None,
				(None, None) if c.spec.is_some() => None,
				_ => return Err(RelabelError::Unknown(id)),
			};
			edits.push((i, option, text));
		}
		for (i, option, text) in edits {
			let c = &mut self.controls[i];
			match c.visual.as_deref_mut() {
				Some(Visual::Check(label) | Visual::Action { label, .. }) => *label = text.to_owned().into(),
				Some(Visual::Choices(g)) => {
					g.options[option.unwrap()].label = text.to_owned().into();
					#[cfg(feature = "forms")]
					self.invalidate_list_metrics(self.controls[i].id);
				}
				None => c.spec.as_mut().unwrap().owned_label = Some(text.into()),
			}
		}
		Ok(())
	}
}

/// Opt-in collection for a test host. No labels, field values or reason text
/// leave the form. Call after routing an event or applying a model update.
/// Commands and controls share stable IDs. A disabled control can veto a
/// ready command. Reserve u32::MAX for the composition flag.
#[cfg(feature = "live")]
impl Form<u32> {
	pub fn observation(&self, window: u32, page: u32, scope: u32) -> std::io::Result<unuit_workbench::observe::Snapshot> {
		self.observe_commands(window, page, scope, &crate::commands::Catalog::<u32, ()>::new([]).unwrap(), |_| 0)
	}
	pub fn observe_commands<A>(
		&self,
		window: u32,
		page: u32,
		scope: u32,
		commands: &crate::commands::Catalog<u32, A>,
		reason: impl Fn(&crate::commands::Entry<u32, A>) -> u32,
	) -> std::io::Result<unuit_workbench::observe::Snapshot> {
		use crate::commands::State;
		use unuit_workbench::{
			observe::{Gate, Snapshot},
			timeline::IME,
		};
		let mut map = std::collections::BTreeMap::new();
		for control in &self.controls {
			let enabled = Self::control_enabled(control);
			map.insert(control.id, if enabled { Gate::Ready } else { Gate::Disabled(0) });
		}
		for entry in commands.entries() {
			let gate = match &entry.state {
				State::Ready => {
					map.entry(entry.id).or_insert(Gate::Ready);
					continue;
				}
				State::Disabled(_) => Gate::Disabled(reason(entry)),
				State::Running(_) => Gate::Running(reason(entry)),
			};
			map.insert(entry.id, gate);
		}
		if map
			.insert(IME, if self.composing() { Gate::Running(0) } else { Gate::Ready })
			.is_some()
		{
			return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "reserved IME ID"));
		}
		Ok(Snapshot {
			window,
			page,
			focus: self.active_focus().map(|id| (scope, id)),
			gates: map.into_iter().collect(),
		})
	}
}
#[cfg(all(test, feature = "live"))]
#[test]
fn observes_form_without_input_or_reasons() {
	use crate::commands::{Catalog, Entry, State};
	use unuit_workbench::{observe::Gate, timeline::IME};
	let mut f = Form::new([crate::Input::new(1, "Private").build(), Control::button(2).disabled()]).unwrap();
	f.focus_on(1);
	f.field_mut(1).unwrap().preedit("未確定", None).unwrap();
	let mut c = Catalog::new([Entry::new(2, "Hidden", ()), Entry::new(3, "Load", ())]).unwrap();
	c.set(3, State::Running("Private".into()), None);
	let s = f.observe_commands(1, 2, 4, &c, |_| 7).unwrap();
	assert_eq!(s.focus, Some((4, 1)));
	assert_eq!(
		s.gates,
		[
			(1, Gate::Ready),
			(2, Gate::Disabled(0)),
			(3, Gate::Running(7)),
			(IME, Gate::Running(0))
		]
	);
	f.field_mut(1).unwrap().commit("確定").unwrap();
	assert!(f.observation(1, 2, 4).unwrap().gates.contains(&(IME, Gate::Ready)));
	f.set_active(false);
	assert_eq!(f.observation(1, 2, 4).unwrap().focus, None);
	assert!(Form::new([Control::button(IME)]).unwrap().observation(1, 2, 4).is_err());
}

#[cfg(all(test, feature = "live", feature = "routing"))]
#[test]
fn ime_observation_waits_for_model_and_confirmation_key() {
	use std::time::Duration;
	use unuit_workbench::{
		observe::Gate,
		timeline::{Completion, Condition, IME, Signal, Step},
	};
	use winit::event::Ime;
	let mut f = Form::new([crate::Input::new(1, "Search").build()]).unwrap();
	f.focus_on(1);
	let target = f.target().unwrap();
	let snapshot = |f: &Form<u32>| f.observation(1, 2, 3).unwrap();
	let commit = Signal::Committed {
		scope: 3,
		field: 1,
		epoch: target.epoch,
	};
	let enter = Signal::EnterConsumed {
		scope: 3,
		field: 1,
		epoch: target.epoch,
	};
	let mut wait = Completion::all(
		1,
		Duration::from_secs(2),
		[
			Condition::Gate(IME, Gate::Ready),
			Condition::Signal(commit),
			Condition::Signal(enter),
		],
	);
	let now = Duration::ZERO;
	f.ime(target, &Ime::Preedit("かな".into(), None), true).unwrap();
	assert!(snapshot(&f).gates.contains(&(IME, Gate::Running(0))));
	f.ime(target, &Ime::Preedit(String::new(), None), true).unwrap();
	assert!(!wait.poll(now, &snapshot(&f), Some(enter)).unwrap());
	f.ime(target, &Ime::Preedit("かな".into(), None), true).unwrap();
	assert_eq!(f.ime(target, &Ime::Commit("仮名".into()), true).unwrap(), Outcome::Changed(1));
	assert_eq!(f.field(1).unwrap().value(), "仮名");
	assert!(!wait.poll(now, &snapshot(&f), Some(commit)).unwrap());
	assert_eq!(f.key(Key::Enter, false, false), Outcome::Consumed);
	assert!(wait.poll(now, &snapshot(&f), Some(enter)).unwrap());
	let mut response = vec![];
	Step {
		action: Some(4),
		state: snapshot(&f),
	}
	.respond(2, &mut response)
	.unwrap();
	assert_eq!(response, b"2 1 2 3.1 4 1=R 4294967295=R\n");
}
