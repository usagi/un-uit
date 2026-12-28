//! In-window modal layers. One focus scope receives input. The application
//! retains the root model, keeps receiving refreshes and decides when to close.
use crate::{
	Clipboard, Failure, Form, FormIme, Outcome,
	routing::{Anchor, Dispatch, Router},
	standard::{PaintError, Prepared, Style, Surface, caption},
};
use unuit::{Bounds, area, layout::LayoutError};
use winit::{event::WindowEvent, window::Window};

pub struct Dialog<K> {
	pub id: K,
	pub title: String,
	pub form: Form<K>,
	/// Preferred outer width in logical units.
	pub width: f32,
	/// Used only when the opener disappeared or became disabled.
	pub fallback: Option<K>,
}
impl<K> Dialog<K> {
	pub fn new(id: K, title: impl Into<String>, form: Form<K>) -> Self {
		Self {
			id,
			title: title.into(),
			form,
			width: 420.,
			fallback: None,
		}
	}
}
pub struct DialogHost<K, T> {
	pub router: Router<K, T>,
	stack: Vec<Dialog<K>>,
	#[cfg(feature = "workspace")]
	workspace: Option<Box<crate::workspace::Workspace<K>>>,
	revision: u64,
	reset_ime: bool,
}
/// A modal action never falls through to a background command. A dismissal
/// request leaves the draft intact until the host explicitly closes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum Routed<K> {
	Root(Outcome<K>),
	Modal { dialog: K, outcome: Outcome<K> },
	Dismiss(K),
}
impl<K, T> Default for DialogHost<K, T> {
	fn default() -> Self {
		Self {
			router: Router::default(),
			stack: Vec::new(),
			#[cfg(feature = "workspace")]
			workspace: None,
			revision: 0,
			reset_ime: false,
		}
	}
}

const PAD: f32 = 16.;
const HEADER: f32 = 48.;
fn dialog_bounds<K: Copy + Eq>(d: &Dialog<K>, b: Bounds, style: Style) -> Result<Bounds, PaintError> {
	if !d.width.is_finite() || d.width < 56. + 2. * PAD || b.w < 56. + 2. * PAD {
		return Err(PaintError::Layout(LayoutError::InvalidBounds));
	}
	let w = d.width.min(b.w);
	let body = d.form.panel_height(area(0., 0., w - 2. * PAD, 1e7), style)?;
	let h = HEADER + body + PAD;
	Ok(b.local((b.w - w) * 0.5, ((b.h - h) * 0.5).max(0.), w, h))
}
impl<K: Copy + Eq, T: Prepared> DialogHost<K, T> {
	/// Route a semantic operation only to the front scope. IDs refer to that
	/// scope. For delayed commands also check [`Self::revision`] before routing.
	pub fn intent(&mut self, root: &mut Form<K>, intent: crate::Intent<K>) -> Routed<K> {
		if let Some(top) = self.stack.last_mut() {
			let mut outcome = top.form.intent(intent);
			if outcome == Outcome::Forward {
				if intent == crate::Intent::Escape {
					return Routed::Dismiss(top.id);
				}
				outcome = Outcome::Consumed;
			}
			return Routed::Modal { dialog: top.id, outcome };
		}
		#[cfg(feature = "workspace")]
		if let Some(w) = &mut self.workspace
			&& w.owns_keys()
		{
			if intent == crate::Intent::Escape {
				w.cancel();
			}
			return Routed::Root(Outcome::Consumed);
		}
		Routed::Root(root.intent(intent))
	}
	#[cfg(feature = "workspace")]
	pub fn install(&mut self, w: crate::workspace::Workspace<K>) {
		self.workspace = Some(Box::new(w));
		self.switched()
	}
	#[cfg(feature = "workspace")]
	pub fn workspace(&self) -> Option<&crate::workspace::Workspace<K>> {
		self.workspace.as_deref()
	}
	#[cfg(feature = "workspace")]
	pub fn workspace_mut(&mut self) -> Option<&mut crate::workspace::Workspace<K>> {
		self.workspace.as_deref_mut()
	}
	#[cfg(feature = "workspace")]
	pub fn select_tab(&mut self, root: &mut Form<K>, id: K) -> bool {
		if self.stack.is_empty()
			&& let Some(w) = &mut self.workspace
			&& w.switch(root, id)
		{
			w.changed();
			self.switched();
			true
		} else {
			false
		}
	}
	/// Handle the native close request at the topmost transient layer first.
	pub fn dismiss_popup(&mut self) -> bool {
		#[cfg(feature = "workspace")]
		if let Some(w) = &mut self.workspace
			&& w.menu_open()
		{
			w.cancel();
			return true;
		}
		false
	}
	pub fn top(&self) -> Option<&Dialog<K>> {
		self.stack.last()
	}
	/// Mutate only the top modal while inspecting the suspended parent.
	pub fn top_form_mut(&mut self) -> Option<&mut Form<K>> {
		self.stack.last_mut().map(|d| &mut d.form)
	}
	pub fn depth(&self) -> usize {
		self.stack.len()
	}
	pub fn active<'a>(&'a self, root: &'a Form<K>) -> &'a Form<K> {
		self.top().map_or(root, |d| &d.form)
	}
	pub fn active_mut<'a>(&'a mut self, root: &'a mut Form<K>) -> &'a mut Form<K> {
		self.stack.last_mut().map_or(root, |d| &mut d.form)
	}
	#[cfg(all(feature = "data", feature = "routing"))]
	pub(crate) fn scroll_drag(&mut self, root: &mut Form<K>) -> bool {
		self.router
			.scroll_drag(self.stack.last_mut().map_or(root, |d| &mut d.form), std::time::Instant::now())
	}
	pub fn revision(&self) -> u64 {
		self.revision
	}
	fn switched(&mut self) {
		self.router.invalidate();
		self.reset_ime = true;
		self.revision = self.revision.wrapping_add(1);
	}
	/// Opening cancels any preedit, never committing it. Focus is explicit
	/// (set it on the child before opening); no destructive default action.
	pub fn open(&mut self, root: &mut Form<K>, mut child: Dialog<K>) {
		#[cfg(feature = "workspace")]
		if let Some(w) = &mut self.workspace {
			w.cancel()
		}
		let parent = self.active_mut(root);
		child.form.set_active(parent.is_active());
		parent.set_active(false);
		self.stack.push(child);
		self.switched()
	}
	/// Return the child's draft. The caller decides whether to apply it.
	pub fn close(&mut self, root: &mut Form<K>) -> Option<Dialog<K>> {
		let mut child = self.stack.pop()?;
		let active = child.form.is_active();
		child.form.set_active(false);
		let parent = self.active_mut(root);
		parent.set_active(active);
		if parent.focus().is_none()
			&& let Some(k) = child.fallback
			&& parent.enabled(k)
		{
			parent.restore_focus(k);
		}
		self.switched();
		Some(child)
	}
	pub fn anchor(&self, root: &Form<K>) -> Option<Anchor> {
		#[cfg(feature = "workspace")]
		if self.stack.is_empty() && self.workspace.as_ref().is_some_and(|w| w.owns_keys()) {
			return None;
		}
		self.router.anchor(self.active(root))
	}
	pub fn sync_ime(&mut self, root: &Form<K>, window: &Window) {
		#[cfg(feature = "workspace")]
		if self.stack.is_empty() && self.workspace.as_ref().is_some_and(|w| w.owns_keys()) {
			if !self.reset_ime {
				window.set_ime_allowed(false);
				self.reset_ime = true;
			}
			return;
		}
		if self.reset_ime {
			window.set_ime_allowed(false);
			self.router.ime = FormIme::default();
			self.reset_ime = false;
		}
		self.router.sync_ime(self.stack.last().map_or(root, |d| &d.form), window)
	}
	/// Recompute automatic text dimensions for every layer, including inactive parents.
	pub fn measure_height(&mut self, root: &mut Form<K>, width: f32, s: &mut impl Surface<Text = T>) -> Result<f32, PaintError> {
		let style = self.router.style.field;
		let mut h = root.measure_panel(width, style, s)?;
		#[cfg(feature = "workspace")]
		if let Some(w) = &mut self.workspace {
			let scale = s.scale_factor();
			if scale != 1.0 {
				let _ = w.set_scale_factor(scale);
			}
			h += w.height(width)
		}
		for d in &mut self.stack {
			if !d.width.is_finite() {
				return Err(PaintError::Layout(LayoutError::InvalidBounds));
			}
			h = h.max(HEADER + PAD + d.form.measure_panel(d.width.min(width) - 2. * PAD, style, s)?);
		}
		Ok(h)
	}
	pub fn required_height(&self, root: &Form<K>, width: f32) -> Result<f32, PaintError> {
		let b = area(0., 0., width, 1e7);
		let style = self.router.style.field;
		let mut height = root.panel_height(b, style)?;
		#[cfg(feature = "workspace")]
		if let Some(w) = &self.workspace {
			height += w.resting_height(width)
		}
		for d in &self.stack {
			height = height.max(dialog_bounds(d, b, style)?.h);
		}
		Ok(height)
	}
	/// Only top-layer placements are exposed. Render the current background
	/// on every requested frame so live status changes remain visible.
	pub fn paint(&mut self, root: &mut Form<K>, b: Bounds, s: &mut impl Surface<Text = T>) -> Result<f32, PaintError> {
		self.paint_with(root, b, s, |_| {})
	}
	/// Optional host compositing step before painting the topmost dialog.
	pub fn paint_with<S: Surface<Text = T>>(
		&mut self,
		root: &mut Form<K>,
		b: Bounds,
		s: &mut S,
		shade: impl FnOnce(&mut S),
	) -> Result<f32, PaintError> {
		if self.stack.is_empty() {
			#[cfg(feature = "workspace")]
			if let Some(w) = &mut self.workspace {
				return w.paint(root, &mut self.router, b, s, None);
			}
			return self.router.paint(root, b, s);
		}
		self.router.placements.clear();
		let h = self.measure_height(root, b.w, s)?;
		if h > b.h {
			return Err(PaintError::Layout(LayoutError::TooSmall { required: h as f64 }));
		}
		let mut back = self.router.style;
		back.cancel();
		let c = back.field.colors;
		back.primary = c.border;
		back.field.colors.text = c.muted;
		back.field.colors.focus = c.muted;
		#[cfg(feature = "workspace")]
		if let Some(w) = &mut self.workspace {
			w.paint(root, &mut self.router, b, s, Some(back))?;
		} else {
			root.paint_all(b, back, s, |_| {})?;
		}
		#[cfg(not(feature = "workspace"))]
		root.paint_all(b, back, s, |_| {})?;
		let (top, parents) = self.stack.split_last_mut().unwrap();
		for d in parents {
			let body = panel(d, b, back.field, s)?;
			d.form.paint_all(body, back, s, |_| {})?;
		}
		shade(s);
		let body = panel(top, b, self.router.style.field, s)?;
		self.router.paint(&mut top.form, body, s)?;
		Ok(h)
	}
	/// Unhandled events are blocked while modal. The host may explicitly
	/// whitelist specific shortcuts via event_with. Never forward IME events.
	pub fn event<C: Clipboard>(
		&mut self,
		root: &mut Form<K>,
		event: &WindowEvent,
		scale: f64,
		focused: bool,
		clip: &mut C,
	) -> Result<Dispatch<K>, Failure<C::Failure>> {
		self.event_with(root, event, scale, focused, clip, |_| false)
	}
	pub fn event_with<C: Clipboard>(
		&mut self,
		root: &mut Form<K>,
		event: &WindowEvent,
		scale: f64,
		focused: bool,
		clip: &mut C,
		allow: impl FnOnce(&winit::event::KeyEvent) -> bool,
	) -> Result<Dispatch<K>, Failure<C::Failure>> {
		let Some(top) = self.stack.last_mut() else {
			#[cfg(feature = "workspace")]
			if let Some(w) = &mut self.workspace {
				#[cfg(feature = "routing")]
				if root.recording().is_some()
					&& matches!(
						event,
						WindowEvent::KeyboardInput { .. } | WindowEvent::Ime(_) | WindowEvent::MouseInput { .. }
					) {
					return self.router.event(root, event, scale, focused, clip);
				}
				let hot = w.hovered();
				if let Some(out) = w.event(root, &mut self.router, event, scale) {
					if w.changed() {
						self.switched()
					}
					return Ok(out);
				}
				let mut out = self.router.event(root, event, scale, focused, clip)?;
				out.redraw |= hot != w.hovered();
				return Ok(out);
			}
			return self.router.event(root, event, scale, focused, clip);
		};
		let mut result = self.router.event(&mut top.form, event, scale, focused, clip)?;
		if result.outcome == Outcome::Forward
			&& !matches!(event,WindowEvent::KeyboardInput{event:key,is_synthetic:false,..} if key.state.is_pressed() && !key.repeat && allow(key))
		{
			result.outcome = Outcome::Consumed;
		}
		Ok(result)
	}
}
fn panel<K: Copy + Eq>(d: &Dialog<K>, b: Bounds, style: Style, s: &mut impl Surface) -> Result<Bounds, PaintError> {
	let panel = dialog_bounds(d, b, style)?;
	let body = panel.local(PAD, HEADER, panel.w - 2. * PAD, panel.h - HEADER - PAD);
	let c = style.colors;
	s.rect(panel, 10., c.fill, 0.);
	s.rect(panel, 10., c.border, 1.);
	caption(s, panel.local(PAD, 10., body.w, 28.), &d.title, 17., c.text, false)?;
	Ok(body)
}
