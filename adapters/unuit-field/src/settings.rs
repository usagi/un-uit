//! Build a draft from product-owned values. No persistence, live device
//! mutation or access to secrets is implicit. Drop the dialog to discard.
use crate::{Action, Control, Form, Outcome, Severity, dialog::Dialog};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Apply {
	Live,
	Save,
	Restart,
}
pub struct Setting<K> {
	pub(crate) control: Control<K>,
	phase: Apply,
	pub(crate) condition: Option<(K, bool)>,
	pub(crate) help: Option<(String, String)>,
}
impl<K> Setting<K> {
	pub fn new(control: Control<K>, phase: Apply) -> Self {
		Self {
			control,
			phase,
			condition: None,
			help: None,
		}
	}
	/// Require an earlier enabled checkbox. Declaration order prevents cycles.
	pub fn when(mut self, id: K, value: bool) -> Self {
		self.condition = Some((id, value));
		self
	}
	pub fn help(mut self, summary: impl Into<String>, detail: impl Into<String>) -> Self {
		self.help = Some((summary.into(), detail.into()));
		self
	}
}
struct Rule<K> {
	id: K,
	phase: Apply,
	condition: Option<(K, bool)>,
	available: bool,
}
pub struct Settings<K> {
	rules: Vec<Rule<K>>,
	save: K,
	cancel: K,
}
#[derive(Debug, PartialEq, Eq)]
pub enum BuildError<K> {
	Duplicate(K),
	InvalidDependency(K),
}
#[derive(Debug, PartialEq, Eq)]
pub enum Change<K> {
	Pending,
	Edited(K, Apply),
	Invalid,
	Save,
	Cancel,
}
impl<K: Copy + Eq> Settings<K> {
	pub fn dialog(
		id: K,
		title: &str,
		items: impl IntoIterator<Item = Setting<K>>,
		save: Action<K>,
		cancel: Action<K>,
	) -> Result<(Self, Dialog<K>), BuildError<K>> {
		let mut f = Form::new([]).map_err(BuildError::Duplicate)?;
		let mut panel = Self {
			rules: vec![],
			save: save.id,
			cancel: cancel.id,
		};
		for item in items {
			let k = item.control.setting_id();
			if let Some((parent, _)) = item.condition
				&& f.checked(parent).is_none()
			{
				return Err(BuildError::InvalidDependency(parent));
			}
			f.push(item.control).map_err(BuildError::Duplicate)?;
			if let Some((summary, detail)) = item.help {
				f.help(k, summary, detail);
			}
			panel.rules.push(Rule {
				id: k,
				phase: item.phase,
				condition: item.condition,
				available: f.enabled(k),
			});
		}
		f.push(save.primary().build()).map_err(BuildError::Duplicate)?;
		f.push(cancel.build()).map_err(BuildError::Duplicate)?;
		f.auto_text(3);
		panel.refresh(&mut f);
		f.tab(false);
		let mut dialog = Dialog::new(id, title, f);
		dialog.width = 520.;
		Ok((panel, dialog))
	}
	pub fn phase(&self, id: K) -> Option<Apply> {
		self.rules.iter().find(|r| r.id == id).map(|r| r.phase)
	}
	pub fn refresh(&self, f: &mut Form<K>) {
		for r in &self.rules {
			if let Some((parent, value)) = r.condition {
				f.set_enabled(r.id, r.available && f.enabled(parent) && f.checked(parent) == Some(value));
			}
		}
	}
	/// Save is a validated request. Close only after the host succeeds.
	/// Live edits are drafts too: the host must undo any preview on Cancel.
	pub fn input(&self, f: &mut Form<K>, out: Outcome<K>) -> Change<K> {
		if !f.is_active() || f.composing() {
			return Change::Pending;
		}
		match out {
			Outcome::Activate(k) if k == self.cancel && f.enabled(k) => Change::Cancel,
			Outcome::Activate(k) if k == self.save && f.enabled(k) => {
				self.refresh(f);
				#[cfg(feature = "numeric")]
				let valid = f.commit_numbers();
				#[cfg(not(feature = "numeric"))]
				let valid = f.check();
				if valid { Change::Save } else { Change::Invalid }
			}
			Outcome::Toggled(k, _) | Outcome::Changed(k) if f.enabled(k) => {
				self.refresh(f);
				if let Some(phase) = self.phase(k) {
					Change::Edited(k, phase)
				} else {
					Change::Pending
				}
			}
			_ => Change::Pending,
		}
	}
	/// Keep the entire draft on host failure. Field and global errors have
	/// distinct slots so validation never replaces the host's error notice.
	pub fn failed(&self, f: &mut Form<K>, id: Option<K>, message: &str) {
		f.notice(Severity::Error, message);
		if let Some(k) = id
			&& self.phase(k).is_some()
			&& f.focus_on(k)
			&& let Some(field) = f.field_mut(k)
		{
			field.reject(message);
		}
	}
}
