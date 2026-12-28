//! A reserved help area, independent of validation and keyboard focus.
use super::{Form, PanelStyle};
use crate::{
	Error,
	standard::{Surface, caption},
};
use unuit::Bounds;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
	Info,
	Success,
	Warning,
	Error,
}
#[derive(Clone, Debug)]
pub struct Help {
	pub summary: String,
	pub detail: String,
}
pub(super) struct Guide<K> {
	items: Vec<(K, Help)>,
	pinned: Option<K>,
	pub(super) hover: Option<K>,
	notice: Option<(Severity, String)>,
	explaining: Option<K>,
	reasons: Vec<(K, std::borrow::Cow<'static, str>)>,
	/// The notice has its own line at the bottom edge.
	band: bool,
	button: Option<Bounds>,
}
/// Height of the notice, and the space above it in a band.
const LINE: f32 = 34.;
const GAP: f32 = 8.;
impl<K: Copy + Eq> Form<K> {
	fn guide_mut(&mut self) -> &mut Guide<K> {
		self.guide.get_or_insert_with(|| {
			Box::new(Guide {
				items: vec![],
				pinned: None,
				hover: None,
				notice: None,
				explaining: None,
				reasons: Vec::new(),
				band: false,
				button: None,
			})
		})
	}
	pub fn help(&mut self, id: K, summary: impl Into<String>, detail: impl Into<String>) -> bool {
		if self.index(id).is_none() {
			return false;
		}
		let g = self.guide_mut();
		let entry = (
			id,
			Help {
				summary: summary.into(),
				detail: detail.into(),
			},
		);
		if let Some(v) = g.items.iter_mut().find(|(k, _)| *k == id) {
			*v = entry
		} else {
			g.items.push(entry)
		}
		true
	}
	pub fn help_for(&self, id: K) -> Option<&Help> {
		self.guide.as_ref()?.items.iter().find(|(k, _)| *k == id).map(|(_, h)| h)
	}
	/// Show notices in a band along the bottom edge of the whole area, below both panes of
	/// a split and outside scrolling. Without this, a notice follows the content.
	///
	/// The band keeps its place while there is no notice, so nothing moves when one comes
	/// or goes. The form then takes the full height of the area it is painted in.
	///
	/// ```
	/// use unuit_ui::{Action, Form, Severity};
	/// let mut form = Form::new([Action::new(1, "Send").build()]).unwrap();
	/// form.notice_band(true);
	/// form.notice(Severity::Success, "Connected");
	/// ```
	pub fn notice_band(&mut self, on: bool) {
		if on || self.guide.is_some() {
			self.guide_mut().band = on
		}
	}
	/// Height that help and notices take from the area. Subtract it before calling
	/// [`Form::scrollable`] with the rest.
	pub fn reserved_height(&self) -> f32 {
		self.guide_height()
	}
	pub(crate) fn has_band(&self) -> bool {
		self.guide.as_ref().is_some_and(|g| g.band)
	}
	pub fn notice(&mut self, severity: Severity, text: impl Into<String>) {
		let g = self.guide_mut();
		g.explaining = None;
		g.notice = Some((severity, text.into()))
	}
	pub fn clear_notice(&mut self) {
		if let Some(g) = &mut self.guide {
			g.explaining = None;
			g.notice = None
		}
	}
	pub fn current_notice(&self) -> Option<(Severity, &str)> {
		let g = self.guide.as_ref()?;
		let normal = g.notice.as_ref().map(|(s, t)| (*s, t.as_str()));
		if matches!(normal, Some((Severity::Error | Severity::Warning, _))) {
			return normal;
		}
		g.explaining
			.and_then(|id| self.command_reason(id))
			.map(|why| (Severity::Info, why))
			.or(normal)
	}
	/// Show the current catalog reason without stealing focus or replacing warnings.
	/// Clearing the gate restores the product's previous notice.
	pub fn explain_command(&mut self, id: K) -> bool {
		if self.command_reason(id).is_none() {
			return false;
		}
		self.guide_mut().explaining = Some(id);
		true
	}
	/// Latest synchronized reason, also for a command without a visible button.
	pub fn command_reason(&self, id: K) -> Option<&str> {
		self.guide.as_ref()?.reasons.iter().find(|r| r.0 == id).map(|r| r.1.as_ref())
	}
	pub(super) fn clear_reason(&mut self, id: K) {
		if let Some(g) = &mut self.guide {
			if g.explaining == Some(id) {
				g.explaining = None
			}
			g.reasons.retain(|r| r.0 != id);
		}
	}
	pub(crate) fn sync_reason(&mut self, id: K, state: &crate::commands::State) {
		use crate::commands::State;
		match state {
			State::Ready => self.clear_reason(id),
			State::Running(t) | State::Disabled(t) => {
				let g = self.guide_mut();
				if let Some(r) = g.reasons.iter_mut().find(|r| r.0 == id) {
					r.1.clone_from(t)
				} else {
					g.reasons.push((id, t.clone()));
				}
			}
		}
	}
	pub fn help_target(&self) -> Option<K> {
		let g = self.guide.as_ref()?;
		g.pinned
			.or(g.hover)
			.or_else(|| self.focus.filter(|k| self.help_for(*k).is_some()))
			.or_else(|| g.items.first().map(|i| i.0))
	}
	pub fn help_open(&self) -> bool {
		self.guide.as_ref().is_some_and(|g| g.pinned.is_some())
	}
	pub fn show_help(&mut self, id: K) -> bool {
		if self.help_for(id).is_none() {
			return false;
		}
		self.guide_mut().pinned = Some(id);
		true
	}
	pub fn close_help(&mut self) {
		if let Some(g) = &mut self.guide {
			g.pinned = None
		}
	}
	pub fn help_button(&self) -> Option<Bounds> {
		self.guide.as_ref()?.button
	}
	pub(crate) fn hover_help(&mut self, id: Option<K>) -> bool {
		let id = id.filter(|k| self.help_for(*k).is_some());
		let Some(g) = &mut self.guide else { return false };
		let changed = g.hover != id;
		g.hover = id;
		changed
	}
	pub(super) fn remove_help(&mut self, id: K) {
		if let Some(g) = &mut self.guide {
			g.items.retain(|(k, _)| *k != id);
			if g.hover == Some(id) {
				g.hover = None
			}
			if g.pinned == Some(id) {
				g.pinned = None
			}
		}
	}
	pub(super) fn guide_height(&self) -> f32 {
		match self.guide.as_ref() {
			None => 0.,
			Some(g) if g.items.is_empty() => {
				if g.band {
					LINE + GAP
				} else {
					38.
				}
			}
			_ => 110.,
		}
	}
	/// `b` follows the content, `line` takes the notice.
	pub(super) fn draw_guide(&mut self, b: Bounds, line: Bounds, style: PanelStyle<K>, s: &mut impl Surface) -> Result<(), Error> {
		let c = style.field.colors;
		let target = self.help_target();
		let button = target.map(|_| b.local(b.w - 64., 10., 64., 28.));
		self.guide_mut().button = button;
		if let Some(k) = target
			&& let Some(help) = self.help_for(k)
		{
			let open = self.help_open();
			let btn = button.unwrap();
			s.rect(btn, 6., if open { c.focus } else { c.selection }, 0.);
			caption(
				s,
				btn.inset(10., 0.),
				if open { "×  Esc" } else { "?   F1" },
				13.,
				if open { c.fill } else { c.text },
				false,
			)?;
			let msg = if open { &help.detail } else { &help.summary };
			caption(s, b.local(0., 7., b.w - 76., 62.), msg, 14., c.text, true)?;
		}
		if let Some((level, msg)) = self.current_notice() {
			let (symbol, ink, fill) = match level {
				Severity::Info => ("i", c.muted, c.fill),
				Severity::Success => ("✓", c.focus, c.fill),
				Severity::Warning => ("△", c.text, c.alert),
				Severity::Error => ("!", c.error, c.alert),
			};
			s.rect(line, 6., fill, 0.);
			caption(s, line.local(10., 0., 20., LINE), symbol, 16., ink, false)?;
			caption(s, line.local(34., 0., line.w - 40., LINE), msg, 14., ink, false)?;
		}
		Ok(())
	}
}
