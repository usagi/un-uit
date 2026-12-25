//! Exact signed ticks. Only the position on a physical track uses floating point.
use super::{Control, Form, Input, Kind, Outcome};
use crate::{
	Editor, Error, Field, Key, Reply,
	standard::{Style, Surface, caption},
};
use unuit::{Bounds, layout::FieldRow};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NumberError {
	InvalidScale,
	InvalidRange,
	Syntax,
	Precision,
	Overflow,
	OutOfRange,
	OffStep,
	Busy,
	Missing,
}
use NumberError::*;

/// One display unit equals `factor` stored ticks (e.g. 1000 ms per second).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unit {
	pub label: &'static str,
	factor: i64,
	places: u8,
}
impl Unit {
	pub fn new(label: &'static str, factor: i64, places: u8) -> Result<Self, NumberError> {
		if factor <= 0 || places > 18 || label.contains(['\n', '\r']) {
			return Err(InvalidScale);
		}
		Ok(Self { label, factor, places })
	}
	fn scale(self) -> i128 {
		10i128.pow(self.places as u32)
	}
	pub fn format(self, ticks: i64) -> Result<String, NumberError> {
		let n = i128::from(ticks) * self.scale();
		if n % i128::from(self.factor) != 0 {
			return Err(Precision);
		}
		let x = n / i128::from(self.factor);
		if self.places == 0 {
			return Ok(x.to_string());
		}
		let sign = if x < 0 { "-" } else { "" };
		Ok(format!(
			"{sign}{}.{:0width$}",
			x.abs() / self.scale(),
			x.abs() % self.scale(),
			width = self.places as usize
		))
	}
	/// Strict decimal input without a suffix. Never truncate or round.
	pub fn parse(self, text: &str) -> Result<i64, NumberError> {
		let text = text.trim();
		let neg = text.starts_with('-');
		let raw = text.strip_prefix(['-', '+']).unwrap_or(text);
		let (whole, frac) = match raw.split_once('.') {
			Some((_, "")) => return Err(Syntax),
			Some(p) => p,
			None => (raw, ""),
		};
		if whole.is_empty() || !whole.bytes().chain(frac.bytes()).all(|c| c.is_ascii_digit()) {
			return Err(Syntax);
		}
		if frac.len() > self.places as usize {
			return Err(Precision);
		}
		let factor = i128::from(self.factor);
		let int = whole.parse::<i128>().map_err(|_| Overflow)?.checked_mul(factor).ok_or(Overflow)?;
		let part = if frac.is_empty() {
			0
		} else {
			frac.parse::<i128>().map_err(|_| Overflow)? * factor
		};
		let scale = 10i128.pow(frac.len() as u32);
		if part % scale != 0 {
			return Err(Precision);
		}
		let v = int.checked_add(part / scale).ok_or(Overflow)?;
		i64::try_from(if neg { -v } else { v }).map_err(|_| Overflow)
	}
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NumberChange {
	Draft,
	Sliding(i64),
	Committed(i64),
	Cancelled(i64),
}
pub struct Number {
	min: i64,
	max: i64,
	step: i64,
	initial: i64,
	value: i64,
	unit: Unit,
	slider: bool,
	pub(super) track: Option<Bounds>,
	preview: Option<(i64, Field)>,
	change: NumberChange,
	pub(super) message: &'static str,
}
impl Number {
	pub fn new(min: i64, max: i64, step: i64, initial: i64, unit: Unit) -> Result<Self, NumberError> {
		if min >= max || step <= 0 || (i128::from(max) - i128::from(min)) % i128::from(step) != 0 {
			return Err(InvalidRange);
		}
		unit.format(min)?;
		unit.format(step)?;
		let n = Self {
			min,
			max,
			step,
			initial,
			value: initial,
			unit,
			slider: false,
			track: None,
			preview: None,
			change: NumberChange::Committed(initial),
			message: "Invalid value or step",
		};
		n.validate(initial)?;
		Ok(n)
	}
	/// Logical slider track of the last layout, separate from the number editor.
	pub fn track_bounds(&self) -> Option<unuit::Bounds> {
		self.track
	}
	pub fn slider(mut self) -> Self {
		self.slider = true;
		self
	}
	pub fn message(mut self, text: &'static str) -> Self {
		self.message = text;
		self
	}
	pub fn value(&self) -> i64 {
		self.value
	}
	pub fn unit(&self) -> Unit {
		self.unit
	}
	pub fn change(&self) -> NumberChange {
		self.change
	}
	pub fn track(&self) -> Option<Bounds> {
		self.track
	}
	fn validate(&self, v: i64) -> Result<i64, NumberError> {
		if !(self.min..=self.max).contains(&v) {
			return Err(OutOfRange);
		}
		if (i128::from(v) - i128::from(self.min)) % i128::from(self.step) != 0 {
			return Err(OffStep);
		}
		Ok(v)
	}
	pub fn parse(&self, text: &str) -> Result<i64, NumberError> {
		self.validate(self.unit.parse(text)?)
	}
	fn editor(&self, v: i64) -> Editor {
		Editor::new(self.unit.format(v).unwrap()).unwrap()
	}
	pub(super) fn apply(&mut self, f: &mut Field, v: i64) {
		self.value = v;
		self.preview = None;
		self.change = NumberChange::Committed(v);
		let text = self.unit.format(v).unwrap();
		if f.value() != text {
			f.key(Key::SelectAll, false);
			f.insert(&text).unwrap();
		}
		f.clear_issue();
	}
	fn cancel(&mut self, f: &mut Field) {
		if self.preview.take().is_none() {
			self.apply(f, self.value)
		}
		self.change = NumberChange::Cancelled(self.value)
	}
	pub(crate) fn fraction(&self, v: i64) -> f32 {
		((i128::from(v) - i128::from(self.min)) as f64 / (i128::from(self.max) - i128::from(self.min)) as f64) as f32
	}
	pub(crate) fn tick(&self, p: f32) -> i64 {
		let count = (i128::from(self.max) - i128::from(self.min)) / i128::from(self.step);
		let i = ((f64::from(p) * count as f64).round() as i128).clamp(0, count);
		(i128::from(self.min) + i * i128::from(self.step)) as i64
	}
	pub(super) fn arrange(&mut self, b: &mut FieldRow) -> Option<Bounds> {
		let frame = b.frame;
		self.track = None;
		if self.slider && frame.w >= 208. {
			let width = (frame.w * 0.4).clamp(124., 170.);
			self.track = Some(frame.local(0., 0., frame.w - width - 10., frame.h));
			b.frame = frame.local(frame.w - width, 0., width, frame.h);
			b.text = b.frame;
			b.action = b.frame.local(width, 0., 0., frame.h);
		}
		if self.unit.label.is_empty() {
			return None;
		}
		let w = 54f32.min((b.text.w - 38.).max(0.));
		b.text.w -= w;
		Some(b.text.local(b.text.w, 0., w, b.text.h))
	}
	/// Numerical value for live display only. Never commits a draft.
	pub fn display_value(&self, draft: &str) -> i64 {
		self.preview
			.as_ref()
			.map_or_else(|| self.parse(draft).unwrap_or(self.value), |p| p.0)
	}
	pub(super) fn draw(&self, s: &mut impl Surface, style: Style, unit: Option<Bounds>, enabled: bool, display: i64) -> Result<(), Error> {
		let c = style.colors;
		if let Some(b) = unit {
			caption(s, b, self.unit.label, 14., c.muted, false)?;
		}
		if let Some(b) = self.track {
			let x = 9. + (b.w - 18.) * self.fraction(display);
			let y = b.h * 0.5;
			let ink = if enabled { c.focus } else { c.border };
			s.rect(b.local(8., y - 2., b.w - 16., 4.), 2., c.border, 0.);
			s.rect(b.local(8., y - 2., x - 8., 4.), 2., ink, 0.);
			s.rect(b.local(x - 9., y - 9., 18., 18.), 9., ink, 0.);
			s.rect(b.local(x - 4., y - 4., 8., 8.), 4., c.fill, 0.);
		}
		Ok(())
	}
	pub(super) fn display<'a>(&'a mut self, f: &'a mut Field) -> &'a mut Field {
		self.preview.as_mut().map_or(f, |(_, p)| p)
	}
}
impl<K> Control<K> {
	pub fn number(id: K, label: &'static str, n: Number) -> Self {
		let mut a = Input::new(id, label).initial(n.editor(n.value)).history(32).build();
		a.spec.as_mut().unwrap().number = Some(Box::new(n));
		a
	}
}
impl<K: Copy + Eq> Form<K> {
	pub fn number(&self, id: K) -> Option<&Number> {
		self.controls[self.index(id)?].spec.as_ref()?.number.as_deref()
	}
	fn parts(&mut self, id: K) -> Result<(&mut Number, &mut Field), NumberError> {
		let i = self.index(id).ok_or(Missing)?;
		let a = &mut self.controls[i];
		let n = a.spec.as_mut().and_then(|s| s.number.as_deref_mut()).ok_or(Missing)?;
		let Kind::Text(f) = &mut a.kind else { return Err(Missing) };
		if f.composing() {
			return Err(Busy);
		}
		Ok((n, f))
	}
	pub fn set_unit(&mut self, id: K, unit: Unit) -> Result<(), NumberError> {
		let (n, f) = self.parts(id)?;
		if n.preview.is_some() || f.value() != n.unit.format(n.value)? {
			return Err(Busy);
		}
		unit.format(n.min)?;
		unit.format(n.step)?;
		n.unit = unit;
		n.apply(f, n.value);
		f.clear_history();
		Ok(())
	}
	/// Validate the full form before committing any enabled numeric drafts.
	/// A live drag or IME composition blocks submission.
	pub fn commit_numbers(&mut self) -> bool {
		if self.sliding().is_some() || !self.check() {
			return false;
		}
		for a in &mut self.controls {
			if a.enabled
				&& let Some(n) = a.spec.as_mut().and_then(|s| s.number.as_mut())
				&& let Kind::Text(f) = &mut a.kind
			{
				let value = n.parse(f.value()).expect("checked numeric field");
				n.apply(f, value);
			}
		}
		true
	}
	pub fn commit_number(&mut self, id: K) -> Result<i64, NumberError> {
		let (n, f) = self.parts(id)?;
		let v = if let Some((v, _)) = n.preview {
			v
		} else {
			n.parse(f.value()).inspect_err(|_| {
				n.change = NumberChange::Draft;
				f.reject(n.message);
			})?
		};
		n.apply(f, v);
		Ok(v)
	}
	#[cfg(feature = "forms")]
	#[doc(hidden)]
	#[deprecated(since = "2.2.0", note = "internal unuit-shell bridge; removed in 3.0")]
	pub fn load_number(&mut self, id: K, value: i64) -> Result<(), NumberError> {
		let (n, f) = self.parts(id)?;
		n.validate(value)?;
		n.apply(f, value);
		Ok(())
	}
	pub fn reset_number(&mut self, id: K) -> Result<(), NumberError> {
		let (n, f) = self.parts(id)?;
		n.apply(f, n.initial);
		Ok(())
	}
	pub fn cancel_number(&mut self, id: K) -> Result<(), NumberError> {
		let (n, f) = self.parts(id)?;
		n.cancel(f);
		Ok(())
	}
	pub fn preview_number(&mut self, id: K, fraction: f32) -> Result<i64, NumberError> {
		if self.composing() || !fraction.is_finite() || !self.is_active() || !self.enabled(id) {
			return Err(Busy);
		}
		let (n, f) = self.parts(id)?;
		if !n.slider || n.unit.format(n.value)? != f.value() {
			return Err(Busy);
		}
		self.focus_on(id);
		let (n, _) = self.parts(id)?;
		let value = n.tick(fraction);
		if n.preview.as_ref().is_none_or(|p| p.0 != value) {
			n.preview = Some((value, Field::new(n.editor(value), 0)));
			n.change = NumberChange::Sliding(value);
		}
		Ok(value)
	}
	pub(super) fn numeric_reply(&mut self, id: K, r: Reply) -> Outcome<K> {
		if self.number(id).is_some() {
			if r == Reply::Submit {
				return if self.commit_number(id).is_ok() {
					Outcome::Submit(id)
				} else {
					Outcome::Changed(id)
				};
			}
			if r == Reply::Changed
				&& let Ok((n, f)) = self.parts(id)
			{
				n.change = NumberChange::Draft;
				f.clear_issue()
			}
		}
		Outcome::edit(id, r)
	}
	pub(super) fn numeric_key(&mut self, id: K, k: Key, shift: bool) -> Option<Outcome<K>> {
		let (n, f) = self.parts(id).ok()?;
		match k {
			Key::Escape => {
				if n.preview.is_none() && n.change != NumberChange::Draft && f.value() == n.unit.format(n.value).unwrap() {
					return None;
				}
				n.cancel(f);
				Some(Outcome::Changed(id))
			}
			Key::Up | Key::Down => {
				let Ok(v) = n.parse(f.value()) else {
					f.reject(n.message);
					return Some(Outcome::Consumed);
				};
				let d = i128::from(n.step) * if shift { 10 } else { 1 } * if k == Key::Up { 1 } else { -1 };
				let x = (i128::from(v) + d).clamp(n.min as i128, n.max as i128) as i64;
				n.apply(f, x);
				Some(Outcome::Submit(id))
			}
			_ => None,
		}
	}
	#[doc(hidden)]
	#[deprecated(since = "2.2.0", note = "internal unuit-shell bridge; removed in 3.0")]
	pub fn sliding(&self) -> Option<K> {
		let id = self.focus()?;
		self.number(id)?.preview.as_ref().map(|_| id)
	}
	#[cfg(feature = "routing")]
	pub(crate) fn slider_at(&self, x: f32, y: f32) -> Option<K> {
		if let Some(panel) = &self.panel
			&& !panel.frame?.contains(x, y)
		{
			return None;
		}
		self.controls
			.iter()
			.find(|a| {
				a.enabled
					&& a.spec
						.as_ref()
						.and_then(|s| s.number.as_ref())
						.and_then(|n| n.track)
						.is_some_and(|b| b.contains(x, y))
			})
			.map(|a| a.id)
	}
}

#[test]
fn draft_preview_does_not_commit() {
	let n = Number::new(0, 200, 1, 100, Unit::new("%", 1, 0).unwrap()).unwrap().slider();
	assert_eq!(n.display_value("150"), 150);
	assert_eq!(n.display_value("999"), 100);
	assert_eq!(n.display_value("-"), 100);
	assert_eq!(n.value(), 100);
}
