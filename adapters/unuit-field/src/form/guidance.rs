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
	button: Option<Bounds>,
}
impl<K: Copy + Eq> Form<K> {
	fn guide_mut(&mut self) -> &mut Guide<K> {
		self.guide.get_or_insert_with(|| {
			Box::new(Guide {
				items: vec![],
				pinned: None,
				hover: None,
				notice: None,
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
	pub fn notice(&mut self, severity: Severity, text: impl Into<String>) {
		self.guide_mut().notice = Some((severity, text.into()))
	}
	pub fn clear_notice(&mut self) {
		if let Some(g) = &mut self.guide {
			g.notice = None
		}
	}
	pub fn current_notice(&self) -> Option<(Severity, &str)> {
		self.guide.as_ref()?.notice.as_ref().map(|(s, t)| (*s, t.as_str()))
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
			Some(g) if g.items.is_empty() => 38.,
			_ => 110.,
		}
	}
	pub(super) fn draw_guide(&mut self, b: Bounds, style: PanelStyle<K>, s: &mut impl Surface) -> Result<(), Error> {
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
		let line = b.local(0., b.h - 34., b.w, 34.);
		if let Some((level, msg)) = self.current_notice() {
			let (symbol, ink, fill) = match level {
				Severity::Info => ("i", c.muted, c.fill),
				Severity::Success => ("✓", c.focus, c.fill),
				Severity::Warning => ("△", c.text, c.alert),
				Severity::Error => ("!", c.error, c.alert),
			};
			s.rect(line, 6., fill, 0.);
			caption(s, line.local(10., 0., 20., 34.), symbol, 16., ink, false)?;
			caption(s, line.local(34., 0., line.w - 40., 34.), msg, 14., ink, false)?;
		}
		Ok(())
	}
}
