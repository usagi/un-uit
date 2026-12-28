use super::{Control, Form, Outcome};
use crate::{Key, Motion};
use std::borrow::Cow;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChoiceKind {
	Radio,
	List,
}
/// Option IDs are scoped to the group. Labels can borrow literals or own dynamic text.
pub struct Choice<K> {
	pub id: K,
	pub label: Cow<'static, str>,
	pub enabled: bool,
}
impl<K> Choice<K> {
	pub fn new(id: K, label: impl Into<Cow<'static, str>>) -> Self {
		Self {
			id,
			label: label.into(),
			enabled: true,
		}
	}
	pub fn disabled(mut self) -> Self {
		self.enabled = false;
		self
	}
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChoiceError<K> {
	Duplicate(K),
	Missing(K),
	ZeroRows,
	NotGroup(K),
}

impl<K: std::fmt::Debug> std::fmt::Display for ChoiceError<K> {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		write!(f, "invalid choice group: {self:?}")
	}
}
impl<K: std::fmt::Debug> std::error::Error for ChoiceError<K> {}

pub(super) struct Group<K> {
	pub kind: ChoiceKind,
	#[cfg(feature = "data")]
	pub(super) data: Option<Box<super::data::Data<K>>>,
	#[cfg(feature = "forms")]
	pub middle: bool,
	#[cfg(feature = "forms")]
	pub flow: Option<Box<super::variable::Flow>>,
	#[cfg(feature = "routing")]
	pub palette: bool,
	pub options: Vec<Choice<K>>,
	pub selected: Option<K>,
	pub cursor: Option<usize>,
	pub first: usize,
	pub limit: usize,
}
impl<K: Copy + Eq> Group<K> {
	fn new(
		kind: ChoiceKind,
		items: impl IntoIterator<Item = Choice<K>>,
		selected: Option<K>,
		limit: usize,
	) -> Result<Self, ChoiceError<K>> {
		if limit == 0 {
			return Err(ChoiceError::ZeroRows);
		}
		let mut options = Vec::<Choice<K>>::new();
		for item in items {
			if options.iter().any(|o| o.id == item.id) {
				return Err(ChoiceError::Duplicate(item.id));
			}
			options.push(item);
		}
		if let Some(id) = selected
			&& !options.iter().any(|o| o.id == id)
		{
			return Err(ChoiceError::Missing(id));
		}
		let mut g = Self {
			#[cfg(feature = "data")]
			data: None,
			#[cfg(feature = "forms")]
			middle: false,
			#[cfg(feature = "forms")]
			flow: None,
			kind,
			#[cfg(feature = "routing")]
			palette: false,
			options,
			selected,
			cursor: None,
			first: 0,
			limit,
		};
		g.reset();
		Ok(g)
	}
	pub(super) fn last_start(&self) -> usize {
		#[cfg(feature = "data")]
		if self.variable_rows() {
			return self.backward(self.options.len());
		}
		self.options.len().saturating_sub(self.limit)
	}
	#[cfg(feature = "data")]
	fn backward(&self, end: usize) -> usize {
		let mut sum = 0.;
		let mut j = end;
		while j > 0 {
			sum += self.row_factor(j - 1);
			if sum > self.limit as f32 {
				break;
			}
			j -= 1
		}
		j
	}
	pub(super) fn reveal(&mut self) {
		#[cfg(feature = "data")]
		if let Some(i) = self.cursor
			&& self.variable_rows()
		{
			self.first = self.first.min(i).max(self.backward(i + 1));
			return;
		}
		#[cfg(feature = "forms")]
		if let Some(f) = &mut self.flow {
			f.reveal = true;
			return;
		}
		if let Some(i) = self.cursor {
			self.first = self.first.min(i).max((i + 1).saturating_sub(self.limit));
		}
	}
	pub(super) fn range(&self) -> std::ops::Range<usize> {
		#[cfg(feature = "forms")]
		if let Some(f) = &self.flow {
			return f.visible.clone();
		}
		#[cfg(feature = "data")]
		if self.variable_rows() {
			let mut sum = 0.;
			let mut j = self.first;
			while j < self.options.len() {
				sum += self.row_factor(j);
				if sum > self.limit as f32 {
					break;
				}
				j += 1
			}
			return self.first..j;
		}
		self.first..self.first + self.limit.min(self.options.len())
	}
	pub(super) fn reset_cursor(&self) -> Option<usize> {
		self.options
			.iter()
			.position(|o| o.enabled && Some(o.id) == self.selected)
			.or_else(|| self.options.iter().position(|o| o.enabled))
	}
	pub(super) fn reset(&mut self) {
		self.cursor = self.reset_cursor();
		self.reveal()
	}
	pub(super) fn confirm(&mut self, id: K) -> Outcome<K> {
		let Some(i) = self.cursor else { return Outcome::Consumed };
		let visible = self.range();
		if !visible.contains(&i) {
			self.reveal();
			return Outcome::Consumed;
		}
		let key = self.options[i].id;
		if self.selected == Some(key) {
			return Outcome::Consumed;
		}
		self.selected = Some(key);
		Outcome::Changed(id)
	}
	pub(super) fn key(&mut self, id: K, k: Key, repeat: bool) -> Outcome<K> {
		let Some(i) = self.cursor else { return Outcome::Consumed };
		#[cfg(feature = "routing")]
		if self.palette && k == Key::Escape {
			return Outcome::Forward;
		}
		#[cfg(feature = "data")]
		if self.branch_key(k) {
			return Outcome::Consumed;
		}
		let next = match k {
			Key::Enter | Key::Space if repeat => return Outcome::Consumed,
			Key::Enter if self.kind == ChoiceKind::List && self.range().contains(&i) && self.selected == Some(self.options[i].id) => {
				return Outcome::Decided {
					list: id,
					row: self.options[i].id,
				};
			}
			Key::Enter | Key::Space => return self.confirm(id),
			Key::Escape => {
				self.reset();
				return Outcome::Consumed;
			}
			Key::Move(Motion::Home) => self.options.iter().position(|o| o.enabled),
			Key::Move(Motion::End) => self.options.iter().rposition(|o| o.enabled),
			Key::Up | Key::Move(Motion::Left) => (0..i).rev().find(|&j| self.options[j].enabled),
			Key::Down | Key::Move(Motion::Right) => (i + 1..self.options.len()).find(|&j| self.options[j].enabled),
			_ => return Outcome::Forward,
		};
		if let Some(n) = next {
			self.cursor = Some(n);
			#[cfg(feature = "routing")]
			if self.palette {
				self.reveal();
				return self.confirm(id);
			}
		}
		self.reveal();
		Outcome::Consumed
	}
}

/// Read-only control description for host renderers and accessibility bridges.
pub enum Description<'a, K> {
	Action {
		label: &'a str,
		primary: bool,
		height: f32,
		partner: Option<K>,
	},
	Checkbox(&'a str),
	Group {
		kind: ChoiceKind,
		options: &'a [Choice<K>],
		visible: std::ops::Range<usize>,
	},
}
pub(super) enum Visual<K> {
	Action {
		label: Cow<'static, str>,
		primary: bool,
		height: f32,
		join: Option<(K, bool)>,
	},
	Check(Cow<'static, str>),
	Choices(Group<K>),
}
/// A standalone button or one segment of a compound action.
///
/// ```
/// use unuit_ui::{Action, Choice, Control, Form, Key, Outcome};
/// let mut form = Form::new([
///     Control::list("version", [Choice::new("a", "1.0"), Choice::new("b", "1.1")], Some("a"), 3).unwrap(),
///     Control::checkbox("restart", "Restart afterwards", true),
///     Action::new("apply", "Update").primary().build(),
/// ]).unwrap();
/// form.tab(false);
/// form.key(Key::Down, false, false);
/// assert_eq!(form.selected("version"), Some("a"));
/// assert_eq!(form.key(Key::Enter, false, false), Outcome::Changed("version"));
/// assert_eq!(form.selected("version"), Some("b"));
/// ```
#[derive(Clone)]
pub struct Action<K> {
	pub id: K,
	pub label: Cow<'static, str>,
	pub primary: bool,
	pub height: f32,
	pub enabled: bool,
}
impl<K> Action<K> {
	pub fn new(id: K, label: impl Into<Cow<'static, str>>) -> Self {
		Self {
			id,
			label: label.into(),
			primary: false,
			height: 36.,
			enabled: true,
		}
	}
	pub fn primary(mut self) -> Self {
		self.primary = true;
		self
	}
	pub fn height(mut self, h: f32) -> Self {
		self.height = h;
		self
	}
	pub fn disabled(mut self) -> Self {
		self.enabled = false;
		self
	}
	fn control(self, join: Option<(K, bool)>) -> Control<K> {
		let mut c = Control::button(self.id);
		c.enabled = self.enabled;
		c.visual = Some(Box::new(Visual::Action {
			label: self.label,
			primary: self.primary,
			height: self.height,
			join,
		}));
		c
	}
	pub fn build(self) -> Control<K> {
		self.control(None)
	}
}
impl<K: Copy + Eq> Control<K> {
	/// Both controls have independent tab stops. Removing either leaves a standalone button.
	pub fn compound(top: Action<K>, bottom: Action<K>) -> [Self; 2] {
		let (a, b) = (top.id, bottom.id);
		[top.control(Some((b, true))), bottom.control(Some((a, false)))]
	}
	pub fn checkbox(id: K, label: impl Into<Cow<'static, str>>, checked: bool) -> Self {
		let mut c = Self::toggle(id, checked);
		c.visual = Some(Box::new(Visual::Check(label.into())));
		c
	}
	pub fn radio(id: K, items: impl IntoIterator<Item = Choice<K>>, selected: Option<K>) -> Result<Self, ChoiceError<K>> {
		Self::choices(id, ChoiceKind::Radio, items, selected, usize::MAX)
	}
	/// Keep both ends of long option labels visible. Full labels remain
	/// available via Form::describe, including after a refresh.
	#[cfg(feature = "forms")]
	pub fn middle_ellipsis(mut self) -> Self {
		if let Some(Visual::Choices(group)) = self.visual.as_deref_mut() {
			group.middle = true;
		}
		self
	}
	/// A single-select list with a bounded viewport. Arrow keys preview, Enter or Space commits.
	pub fn list(id: K, items: impl IntoIterator<Item = Choice<K>>, selected: Option<K>, visible: usize) -> Result<Self, ChoiceError<K>> {
		Self::choices(id, ChoiceKind::List, items, selected, visible)
	}
	fn choices(
		id: K,
		kind: ChoiceKind,
		items: impl IntoIterator<Item = Choice<K>>,
		selected: Option<K>,
		limit: usize,
	) -> Result<Self, ChoiceError<K>> {
		let mut c = Self::button(id);
		c.visual = Some(Box::new(Visual::Choices(Group::new(kind, items, selected, limit)?)));
		Ok(c)
	}
}
/// Pointer identity, including an optional stable item within a group.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Hit<K> {
	pub id: K,
	pub item: Option<K>,
}
impl<K: Copy + Eq> Form<K> {
	pub(super) fn group(&self, id: K) -> Option<&Group<K>> {
		match self.controls[self.index(id)?].visual.as_deref()? {
			Visual::Choices(g) => Some(g),
			_ => None,
		}
	}
	pub(super) fn group_mut(&mut self, id: K) -> Option<&mut Group<K>> {
		let i = self.index(id)?;
		match self.controls[i].visual.as_deref_mut()? {
			Visual::Choices(g) => Some(g),
			_ => None,
		}
	}
	pub fn set_action_label(&mut self, id: K, text: impl Into<Cow<'static, str>>) -> bool {
		let Some(i) = self.index(id) else { return false };
		if let Some(Visual::Action { label, .. }) = self.controls[i].visual.as_deref_mut() {
			*label = text.into();
			true
		} else {
			false
		}
	}
	pub fn describe(&self, id: K) -> Option<Description<'_, K>> {
		let i = self.index(id)?;
		Some(match self.controls[i].visual.as_deref()? {
			Visual::Action {
				label,
				primary,
				height,
				join,
			} => Description::Action {
				label,
				primary: *primary,
				height: *height,
				partner: join.map(|(k, _)| k),
			},
			Visual::Check(label) => Description::Checkbox(label),
			Visual::Choices(g) => Description::Group {
				kind: g.kind,
				options: &g.options,
				visible: g.range(),
			},
		})
	}
	/// Scroll without changing the committed selection or moving keyboard focus.
	pub fn scroll_list(&mut self, id: K, lines: isize) -> bool {
		#[cfg(feature = "data")]
		if self.editing(id).is_some() {
			return false;
		}
		if !self.is_active() || !self.enabled(id) {
			return false;
		}
		let Some(g) = self.group_mut(id) else { return false };
		#[cfg(feature = "forms")]
		if let Some(f) = &mut g.flow {
			return f.scroll.by(lines as f32 * f.size.min);
		}
		let first = g.first.saturating_add_signed(lines).min(g.last_start());
		let changed = g.first != first;
		g.first = first;
		changed
	}
	pub fn selected(&self, id: K) -> Option<K> {
		self.group(id)?.selected
	}
	pub fn candidate(&self, id: K) -> Option<K> {
		let g = self.group(id)?;
		Some(g.options[g.cursor?].id)
	}
	/// Refresh atomically. Never retarget a removed selection to the same index.
	pub fn replace_choices(&mut self, id: K, items: impl IntoIterator<Item = Choice<K>>) -> Result<(), ChoiceError<K>> {
		let g = self.group_mut(id).ok_or(ChoiceError::NotGroup(id))?;
		#[cfg(feature = "data")]
		if g.data.is_some() {
			return Err(ChoiceError::NotGroup(id));
		}
		let mut next = Group::new(g.kind, items, None, g.limit)?;
		#[cfg(feature = "forms")]
		{
			next.middle = g.middle;
		}
		#[cfg(feature = "routing")]
		{
			next.palette = g.palette;
		}
		next.selected = g.selected.filter(|k| next.options.iter().any(|o| o.id == *k));
		next.reset();
		if let Some(i) = g.cursor
			&& let Some(j) = next.options.iter().position(|o| o.enabled && o.id == g.options[i].id)
		{
			next.cursor = Some(j);
			next.reveal()
		}
		#[cfg(feature = "forms")]
		if let Some(old) = &g.flow {
			let mut flow = super::variable::Flow::new(old.size, next.options.len());
			let (i, inset) = old.position();
			if let Some(o) = g.options.get(i)
				&& let Some(j) = next.options.iter().position(|new| new.id == o.id)
			{
				flow.anchor = Some((j, inset));
				flow.reveal = false;
			}
			next.flow = Some(Box::new(flow));
		}
		*g = next;
		if g.cursor.is_none() && self.focus() == Some(id) {
			self.clear_focus()
		}
		Ok(())
	}
	/// Pass a matching press/release from the same focus scope. Cancel capture
	/// when the window loses focus or an overlay takes over.
	/// A second click on the same list row within half a second is
	/// [`Outcome::Decided`]. Keep the form between the two clicks.
	pub fn click(&mut self, hit: Hit<K>) -> Outcome<K> {
		let id = hit.id;
		let Some(item) = hit.item else {
			return if self.group(id).is_some() {
				Outcome::Consumed
			} else {
				self.activate(id)
			};
		};
		#[cfg(feature = "data")]
		if self.marked(id).is_some() {
			let out = self.select_row(id, item, false, false);
			return self.decide(id, item, out);
		}
		let Some(i) = self
			.group(id)
			.and_then(|g| g.options.iter().position(|o| o.id == item && o.enabled))
		else {
			return Outcome::Consumed;
		};
		#[cfg(feature = "forms")]
		if self.group(id).is_some_and(|g| g.flow.is_some() && !g.range().contains(&i)) {
			return Outcome::Consumed;
		}
		// Focus can reveal the old keyboard cursor. A pointer hit must
		// preserve the viewport the user actually clicked.
		let first = self.group(id).unwrap().first;
		if !self.focus_on(id) {
			return Outcome::Consumed;
		}
		let g = self.group_mut(id).unwrap();
		g.first = first;
		g.cursor = Some(i);
		g.reveal();
		let list = g.kind == ChoiceKind::List;
		let out = g.confirm(id);
		if list { self.decide(id, item, out) } else { out }
	}
	/// Turn the second of two quick clicks on a chosen row into a decision.
	pub(super) fn decide(&mut self, list: K, row: K, out: Outcome<K>) -> Outcome<K> {
		const DOUBLE_CLICK: std::time::Duration = std::time::Duration::from_millis(500);
		if self.focus() != Some(list) || self.group(list).is_none_or(|g| g.selected != Some(row)) {
			self.clicked = None;
			return out;
		}
		let last = self.clicked.take();
		if last.is_some_and(|(l, r, at)| (l, r) == (list, row) && at.elapsed() <= DOUBLE_CLICK) {
			return Outcome::Decided { list, row };
		}
		self.clicked = Some((list, row, std::time::Instant::now()));
		out
	}
}
