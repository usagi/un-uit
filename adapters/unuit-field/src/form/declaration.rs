use super::{Control, Form, Kind};
use crate::{Editor, Error, Failure, Field};
use unuit::{
	Bounds,
	layout::{Feedback, FieldRow, LayoutError, Track},
};

type Rule = Box<dyn Fn(&str) -> Result<(), &'static str> + Send + Sync>;
#[derive(Default)]
pub(super) struct Spec {
	pub(super) owned_label: Option<Box<str>>,
	pub(super) caption: Caption<'static>,
	#[cfg(feature = "numeric")]
	pub(super) number: Option<Box<super::Number>>,
	#[cfg(feature = "standard")]
	pub(super) measured: [f32; 2],
	rule: Option<Rule>,
	required: Option<&'static str>,
	single_line: Option<&'static str>,
	transfer: Option<&'static str>,
}

/// Text remains available to accessibility and help providers even in compact mode.
/// The shortcut is a hint. The host owns shortcut dispatch.
#[derive(Default, Debug, Copy, Clone)]
pub struct Caption<'a> {
	pub label: &'a str,
	pub description: &'static str,
	pub placeholder: &'static str,
	pub shortcut: &'static str,
}

/// Declare once, retain the resulting Form across changes of theme, scale or width.
/// Rules run only on explicit [Form::check]. Single-line input is always enforced.
///
/// ```
/// use unuit_field::{Form,Input,Rows};
/// let mut form = Form::declare([
///     Input::new("name","Name").required("Enter a name").history(16),
///     Input::new("tag","Tag").description("Optional").rule(|s| {
///         if s.contains(' ') { Err("Use one word") } else { Ok(()) }
///     }),
/// ]).unwrap();
/// assert!(!form.check());
/// assert_eq!(form.focus(),Some("name"));
/// form.field_mut("name").unwrap().insert("Orion").unwrap();
/// assert!(form.check());
/// form.rows(unuit::area(0.,0.,360.,200.),Rows::default(),|row|{
///     assert!(row.label.is_some());
///     assert!(row.bounds.text.w > 0.);
/// }).unwrap();
/// ```
pub struct Input<K> {
	id: K,
	spec: Spec,
	editor: Editor,
	history: usize,
}
impl<K> Input<K> {
	pub fn new(id: K, label: &'static str) -> Self {
		Self {
			id,
			spec: Spec {
				caption: Caption {
					label,
					..Default::default()
				},
				..Default::default()
			},
			editor: Editor::default(),
			history: 0,
		}
	}
	pub fn owned_label(mut self, label: impl Into<Box<str>>) -> Self {
		self.spec.owned_label = Some(label.into());
		self
	}
	pub fn description(mut self, s: &'static str) -> Self {
		self.spec.caption.description = s;
		self
	}
	pub fn placeholder(mut self, s: &'static str) -> Self {
		self.spec.caption.placeholder = s;
		self
	}
	pub fn shortcut(mut self, s: &'static str) -> Self {
		self.spec.caption.shortcut = s;
		self
	}
	pub fn initial(mut self, editor: Editor) -> Self {
		self.editor = editor;
		self
	}
	pub fn history(mut self, count: usize) -> Self {
		self.history = count;
		self
	}
	/// Reject empty or whitespace-only values before running the custom rule.
	pub fn required(mut self, message: &'static str) -> Self {
		self.spec.required = Some(message);
		self
	}
	pub fn rule(mut self, check: impl Fn(&str) -> Result<(), &'static str> + Send + Sync + 'static) -> Self {
		self.spec.rule = Some(Box::new(check));
		self
	}
	/// Messages for rejected control characters and failed clipboard access.
	pub fn errors(mut self, single_line: &'static str, transfer: &'static str) -> Self {
		self.spec.single_line = Some(single_line);
		self.spec.transfer = Some(transfer);
		self
	}
	/// Mix declarations with buttons, toggles or custom fields via Form::new.
	pub fn build(self) -> Control<K> {
		let mut c = Control::text(self.id, Field::new(self.editor, self.history));
		c.spec = Some(Box::new(self.spec));
		c
	}
}

/// Logical units. Stacked rows reserve a label above and feedback below.
/// Compact rows omit the visual label and reserve feedback on the left.
#[derive(Clone, Copy, Debug)]
pub struct Rows {
	pub label_height: f32,
	pub input_height: f32,
	pub feedback: Feedback,
	pub gap: f32,
	pub row_gap: f32,
	pub leading: f32,
	pub trailing: f32,
	pub min_text: f32,
}
impl Default for Rows {
	fn default() -> Self {
		Self {
			label_height: 22.,
			input_height: 36.,
			feedback: Feedback::Below(20.),
			gap: 4.,
			row_gap: 10.,
			leading: 0.,
			trailing: 0.,
			min_text: 32.,
		}
	}
}
impl Rows {
	pub fn compact(feedback_width: f32) -> Self {
		Self {
			label_height: 0.,
			feedback: Feedback::Before(feedback_width),
			..Default::default()
		}
	}
	pub(super) fn body_height(self) -> f32 {
		self.input_height
			+ match self.feedback {
				Feedback::Below(h) => h + self.gap,
				Feedback::Before(_) => 0.,
			}
	}
	pub(super) fn label_gap(self) -> f32 {
		if self.label_height > 0. { self.gap } else { 0. }
	}
	/// Use the same layout for drawing, pointer targets and IME placement.
	pub fn place(self, area: Bounds) -> Result<(Option<Bounds>, FieldRow), LayoutError> {
		if self.input_height <= 0. || !self.input_height.is_finite() {
			return Err(LayoutError::InvalidBounds);
		}
		let [label, body] = area.column(
			self.label_gap(),
			[Track::fixed(self.label_height), Track::fixed(self.body_height())],
		)?;
		let row = body.field_row(self.feedback, self.gap, self.leading, self.min_text, self.trailing)?;
		Ok(((self.label_height > 0.).then_some(label), row))
	}
}

pub struct Row<'a, K> {
	pub id: K,
	pub caption: Caption<'a>,
	pub label: Option<Bounds>,
	pub bounds: FieldRow,
	pub enabled: bool,
	pub focused: bool,
	pub field: &'a mut Field,
}
impl<K> Row<'_, K> {
	/// Errors take priority over descriptive text without moving adjacent rows.
	pub fn message(&self) -> Option<&str> {
		self.field
			.issue()
			.or_else(|| (self.label.is_some() && !self.caption.description.is_empty()).then_some(self.caption.description))
	}
	pub fn placeholder(&self) -> Option<&'static str> {
		(!self.focused && self.field.value().is_empty() && !self.caption.placeholder.is_empty()).then_some(self.caption.placeholder)
	}
}
impl<K: Copy + Eq> Form<K> {
	pub fn declare(inputs: impl IntoIterator<Item = Input<K>>) -> Result<Self, K> {
		Self::new(inputs.into_iter().map(Input::build))
	}
	/// Validate declared controls in tab order. Custom controls keep their issues.
	pub fn check(&mut self) -> bool {
		self.active && self.submit_values(Self::check_values)
	}
	/// Validate declared fields in any pane without moving focus. To navigate
	/// after showing the pane, call [Self::focus_invalid] on explicit request.
	pub fn check_values(&mut self) -> super::Validation<K> {
		if let Some(id) = self.composing_field() {
			return super::Validation::Composing(id);
		}
		for c in &mut self.controls {
			if c.enabled
				&& let (Some(s), Kind::Text(f)) = (&c.spec, &mut c.kind)
			{
				f.validate(|value| {
					#[cfg(feature = "numeric")]
					if let Some(n) = &s.number {
						n.parse(value).map_err(|_| n.message)?;
					}
					if let Some(msg) = s.required
						&& value.trim().is_empty()
					{
						return Err(msg);
					}
					s.rule.as_ref().map_or(Ok(()), |rule| rule(value))
				});
			}
		}
		self.validation()
	}
	/// Map an editor/clipboard failure at the input boundary. Unmapped errors
	/// (including invalid geometry and IME offsets) remain the host's responsibility.
	pub fn report<E>(&mut self, id: K, error: &Failure<E>) -> bool {
		let Some(i) = self.index(id) else { return false };
		let c = &mut self.controls[i];
		let (Some(s), Kind::Text(f)) = (&c.spec, &mut c.kind) else {
			return false;
		};
		let message = match error {
			Failure::Input(Error::NotSingleLine) => s.single_line,
			Failure::Clipboard(_) => s.transfer,
			_ => None,
		};
		if let Some(m) = message {
			f.reject(m);
			true
		} else {
			false
		}
	}
	/// Emit only declared text rows. Other controls retain their own layout.
	/// Validate the complete stack before the first callback. No per-frame
	/// allocation or rule execution. The result is the required height.
	pub fn rows(&mut self, area: Bounds, style: Rows, mut draw: impl FnMut(Row<'_, K>)) -> Result<f32, LayoutError> {
		let count = self.controls.iter().filter(|c| c.spec.is_some()).count();
		if count == 0 {
			return Ok(0.);
		}
		if !style.row_gap.is_finite() || style.row_gap < 0. {
			return Err(LayoutError::InvalidGap);
		}
		let (label, bounds) = style.place(area)?;
		let height = f64::from(style.label_height) + f64::from(style.label_gap()) + f64::from(style.body_height());
		let step = height + f64::from(style.row_gap);
		let required = height + (count - 1) as f64 * step;
		if required > area.h as f64 {
			return Err(LayoutError::TooSmall { required });
		}
		let focus = self.active_focus();
		let mut index = 0;
		for c in &mut self.controls {
			if let (Some(s), Kind::Text(f)) = (&c.spec, &mut c.kind) {
				let dy = index as f64 * step;
				let shift = |b: Bounds| Bounds {
					y: (b.y as f64 + dy) as f32,
					..b
				};
				draw(Row {
					id: c.id,
					caption: Caption {
						label: s.owned_label.as_deref().unwrap_or(s.caption.label),
						..s.caption
					},
					label: label.map(shift),
					bounds: FieldRow {
						frame: shift(bounds.frame),
						text: shift(bounds.text),
						action: shift(bounds.action),
						feedback: shift(bounds.feedback),
						leading: shift(bounds.leading),
					},
					enabled: c.enabled,
					focused: focus == Some(c.id),
					field: f,
				});
				index += 1;
			}
		}
		Ok(required as f32)
	}
}
