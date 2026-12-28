//! Optional desktop navigation. One live form, retained inactive tabs.
//! All coordinates are logical. Commands never perform application I/O.
use crate::{
	Action, Description, Error, Form, Hit, Outcome, PanelStyle, Placed,
	routing::{Dispatch, Router},
	standard::{PaintError, Prepared, Surface},
};
use std::borrow::Cow;
use unuit::{Bounds, layout::LayoutError};
use winit::{
	event::{MouseButton, WindowEvent as E},
	keyboard::{Key, NamedKey as N},
};

/// Larger priorities stay visible longer. Pinned tools wrap rather than overflow.
pub struct Tool<K> {
	action: Action<K>,
	width: f32,
	priority: u8,
	pinned: bool,
	#[cfg(feature = "workspace")]
	pub(crate) items: Vec<Action<K>>,
}
impl<K> Tool<K> {
	pub fn new(action: Action<K>, width: f32, priority: u8) -> Result<Self, Error> {
		if !width.is_finite() || width < 44. {
			return Err(Error::InvalidMetric);
		}
		Ok(Self {
			action,
			width,
			priority,
			pinned: false,
			#[cfg(feature = "workspace")]
			items: Vec::new(),
		})
	}
	pub fn pinned(mut self) -> Self {
		self.pinned = true;
		self
	}
}

/// Visual tab bar style for [`Workspace`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TabStyle {
	#[default]
	Flat,
	Folder,
}

struct Page<K> {
	id: K,
	label: Cow<'static, str>,
	saved: Option<Form<K>>,
	dirty: bool,
	disabled_reason: Option<Box<str>>,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Slot {
	Tab(usize),
	Tool(usize),
	More,
	Divider,
	Item(usize),
}
#[derive(Clone, Copy)]
struct Cell {
	slot: Slot,
	b: Bounds,
}
/// Inspect immediately after an Activate event to distinguish a tool or menu
/// from a form button. Revalidate product permissions before executing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Command<K> {
	pub action: K,
	pub target: Option<Hit<K>>,
}
struct Popup<K> {
	#[cfg(feature = "workspace")]
	heading: Option<usize>,
	target: Option<Hit<K>>,
	origin: (f32, f32),
	items: Vec<usize>,
	current: usize,
	first: usize,
}
#[derive(Default)]
struct Bar {
	cells: Vec<Cell>,
	hidden: Vec<usize>,
	height: f32,
}
const STEP: f32 = 42.;
const MORE: f32 = 48.;
impl Bar {
	fn layout<K>(&mut self, b: Bounds, tabs: usize, tools: &[Tool<K>]) {
		self.cells.clear();
		self.hidden.clear();
		let mut y = 0.;
		if tabs != 0 {
			let count = tabs.min(((b.w / 88.).floor() as usize).max(1));
			let w = (b.w / count as f32).min(184.);
			for i in 0..tabs {
				self.cells.push(Cell {
					slot: Slot::Tab(i),
					b: b.local((i % count) as f32 * w, (i / count) as f32 * STEP, w, 36.),
				});
			}
			y = tabs.div_ceil(count) as f32 * STEP + 4.;
		}
		if !tools.is_empty() {
			let mut total = tools.iter().map(|a| a.width + 6.).sum::<f32>() - 6.;
			while total + if self.hidden.is_empty() { 0. } else { MORE + 6. } > b.w {
				let Some((i, t)) = tools
					.iter()
					.enumerate()
					.rev()
					.filter(|(i, t)| !t.pinned && !self.hidden.contains(i))
					.min_by_key(|(_, t)| t.priority)
				else {
					break;
				};
				self.hidden.push(i);
				total -= t.width + 6.;
			}
			self.hidden.sort_unstable();
			let mut x = 0.;
			let mut add = |slot, w: f32| {
				let w = w.min(b.w);
				if x > 0. && x + w > b.w {
					x = 0.;
					y += STEP
				}
				self.cells.push(Cell {
					slot,
					b: b.local(x, y, w, 36.),
				});
				x += w + 6.;
			};
			for (i, t) in tools.iter().enumerate() {
				if !self.hidden.contains(&i) {
					add(Slot::Tool(i), t.width)
				}
			}
			if !self.hidden.is_empty() {
				add(Slot::More, MORE)
			}
			y += STEP + 6.;
		}
		self.height = y;
	}
}

/// Install on a DialogHost. The caller's root is always the current page.
/// Tab IDs must be distinct. Each menu and toolbar has its own command IDs.
pub struct Workspace<K> {
	pages: Vec<Page<K>>,
	active: usize,
	tools: Vec<Tool<K>>,
	menus: Vec<(K, Vec<Action<K>>)>,
	bar: Bar,
	measured: Option<(f32, f32)>,
	body: Option<Bounds>,
	cursor: Option<(f32, f32)>,
	pressed: Option<Slot>,
	hot: Option<Slot>,
	nav: Option<Slot>,
	grab: Option<f32>,
	popup: Option<Popup<K>>,
	menu_cells: Vec<Cell>,
	command: Option<Command<K>>,
	eat_click: bool,
	key_up: Option<N>,
	changed: bool,
	tab_style: TabStyle,
	tab_sheet_spec: crate::tab_sheet::TabSheetSpec,
	scale: f32,
}
impl<K> Default for Workspace<K> {
	fn default() -> Self {
		Self {
			pages: vec![],
			active: 0,
			tools: vec![],
			menus: vec![],
			bar: Bar::default(),
			measured: None,
			body: None,
			cursor: None,
			pressed: None,
			hot: None,
			nav: None,
			grab: None,
			popup: None,
			menu_cells: vec![],
			command: None,
			eat_click: false,
			key_up: None,
			changed: false,
			tab_style: TabStyle::Flat,
			tab_sheet_spec: crate::tab_sheet::TabSheetSpec::default(),
			scale: 1.,
		}
	}
}
impl<K: Copy + Eq> Workspace<K> {
	/// Declare the root's tab. Use default() for a workspace without tabs.
	pub fn new(id: K, label: impl Into<Cow<'static, str>>) -> Self {
		Self {
			pages: vec![Page {
				id,
				label: label.into(),
				saved: None,
				dirty: false,
				disabled_reason: None,
			}],
			..Self::default()
		}
	}
	pub fn with_tab_style(mut self, style: TabStyle) -> Self {
		self.set_tab_style(style);
		self
	}
	pub fn set_tab_style(&mut self, style: TabStyle) {
		if self.tab_style != style {
			self.tab_style = style;
			self.measured = None;
		}
	}
	pub fn tab_style(&self) -> TabStyle {
		self.tab_style
	}
	/// Configure custom connected folder-tab geometry when valid.
	pub fn with_tab_sheet_spec(mut self, spec: crate::tab_sheet::TabSheetSpec) -> Self {
		let _ = self.set_tab_sheet_spec(spec);
		self
	}
	/// Replace folder-tab geometry metrics, returning `false` if `spec` is invalid.
	pub fn set_tab_sheet_spec(&mut self, spec: crate::tab_sheet::TabSheetSpec) -> bool {
		if !spec.is_valid() {
			return false;
		}
		if self.tab_sheet_spec != spec {
			self.tab_sheet_spec = spec;
			self.measured = None;
		}
		true
	}
	/// Current folder-tab geometry specification.
	pub fn tab_sheet_spec(&self) -> crate::tab_sheet::TabSheetSpec {
		self.tab_sheet_spec
	}
	/// Set the DPI scale used by `resting_height()` for `TabStyle::Folder` snapping.
	/// `paint()` updates this automatically from `Surface::scale_factor()`.
	pub fn set_scale_factor(&mut self, scale: f32) -> bool {
		if !scale.is_finite() || scale <= 0. {
			return false;
		}
		if self.scale != scale {
			self.scale = scale;
			self.measured = None;
		}
		true
	}
	pub fn set_tab_dirty(&mut self, id: K, dirty: bool) -> bool {
		let Some(p) = self.pages.iter_mut().find(|p| p.id == id) else {
			return false;
		};
		p.dirty = dirty;
		true
	}
	pub fn is_tab_dirty(&self, id: K) -> bool {
		self.pages.iter().find(|p| p.id == id).is_some_and(|p| p.dirty)
	}
	pub fn set_tab_disabled(&mut self, id: K, reason: Option<impl Into<Box<str>>>) -> bool {
		let Some(p) = self.pages.iter_mut().find(|p| p.id == id) else {
			return false;
		};
		p.disabled_reason = reason.map(Into::into);
		true
	}
	/// Re-enable a disabled tab without requiring a type annotation for `None`.
	pub fn enable_tab(&mut self, id: K) -> bool {
		let Some(p) = self.pages.iter_mut().find(|p| p.id == id) else {
			return false;
		};
		p.disabled_reason = None;
		true
	}
	pub fn tab_disabled_reason(&self, id: K) -> Option<&str> {
		self.pages.iter().find(|p| p.id == id)?.disabled_reason.as_deref()
	}
	pub fn add_tab(&mut self, id: K, label: impl Into<Cow<'static, str>>, mut form: Form<K>) -> Result<(), K> {
		if self.pages.is_empty() || self.pages.iter().any(|p| p.id == id) {
			return Err(id);
		}
		form.set_active(false);
		self.measured = None;
		self.pages.push(Page {
			id,
			label: label.into(),
			saved: Some(form),
			dirty: false,
			disabled_reason: None,
		});
		Ok(())
	}
	#[cfg(feature = "workspace")]
	pub(crate) fn page<'a>(&'a self, root: &'a Form<K>, id: K) -> Option<&'a Form<K>> {
		if self.active_tab() == Some(id) {
			Some(root)
		} else {
			self.pages.iter().find(|p| p.id == id)?.saved.as_ref()
		}
	}
	#[cfg(feature = "workspace")]
	pub fn page_mut<'a>(&'a mut self, root: &'a mut Form<K>, id: K) -> Option<&'a mut Form<K>> {
		if self.active_tab() == Some(id) {
			Some(root)
		} else {
			self.inactive_mut(id)
		}
	}
	pub fn active_tab(&self) -> Option<K> {
		self.pages.get(self.active).map(|p| p.id)
	}
	/// Inactive pages keep their editors, history and scroll positions.
	/// Mutate them here for background updates. Only the root is painted.
	pub fn inactive_mut(&mut self, id: K) -> Option<&mut Form<K>> {
		self.pages.iter_mut().find(|p| p.id == id)?.saved.as_mut()
	}
	/// Widths are explicit so changing status text cannot move nearby targets.
	pub fn toolbar(&mut self, tools: impl IntoIterator<Item = Tool<K>>) -> Result<(), K> {
		let tools: Vec<_> = tools.into_iter().collect();
		for (i, t) in tools.iter().enumerate() {
			if tools[..i].iter().any(|v| v.action.id == t.action.id) {
				return Err(t.action.id);
			}
		}
		self.cancel();
		self.nav = None;
		self.bar.cells.clear();
		self.measured = None;
		self.tools = tools;
		Ok(())
	}
	/// Update state or a live caption without changing button positions.
	pub fn set_tool_enabled(&mut self, id: K, enabled: bool) -> bool {
		let Some(t) = self.tools.iter_mut().find(|t| t.action.id == id) else {
			return false;
		};
		t.action.enabled = enabled;
		true
	}
	pub fn set_tool_label(&mut self, id: K, label: impl Into<Cow<'static, str>>) -> bool {
		let Some(t) = self.tools.iter_mut().find(|t| t.action.id == id) else {
			return false;
		};
		t.action.label = label.into();
		true
	}
	/// Bind to a control ID. A list supplies its own stable item ID as well.
	pub fn context(&mut self, id: K, actions: impl IntoIterator<Item = Action<K>>) -> Result<(), K> {
		let actions: Vec<_> = actions.into_iter().collect();
		for (i, t) in actions.iter().enumerate() {
			if actions[..i].iter().any(|v| v.id == t.id) {
				return Err(t.id);
			}
		}
		self.cancel();
		self.menus.retain(|(k, _)| *k != id);
		if !actions.is_empty() {
			self.menus.push((id, actions))
		}
		Ok(())
	}
	/// Read during the same Activate callback, before dispatching another event.
	pub fn take_command(&mut self) -> Option<Command<K>> {
		self.command.take()
	}
	pub(crate) fn owns_keys(&self) -> bool {
		self.menu_open() || self.nav.is_some()
	}
	/// Shortcuts potentially intercepted by this workspace before form dispatch.
	pub fn shortcut_routes(&self) -> crate::keymap::Routes {
		crate::keymap::Routes {
			workspace: true,
			headings: self.tools.iter().any(|t| !t.items.is_empty()),
			context_menu: !self.menus.is_empty(),
			multiple_tabs: self.pages.len() > 1,
			..Default::default()
		}
	}
	pub fn menu_open(&self) -> bool {
		self.popup.is_some()
	}
	pub fn menu_target(&self) -> Option<Hit<K>> {
		self.popup.as_ref()?.target
	}
	pub fn tool_bounds(&self, id: K) -> Option<Bounds> {
		self.bar
			.cells
			.iter()
			.find(|c| matches!(c.slot,Slot::Tool(i) if self.tools[i].action.id==id))
			.map(|c| c.b)
	}
	pub fn tab_bounds(&self, id: K) -> Option<Bounds> {
		self.bar
			.cells
			.iter()
			.find(|c| matches!(c.slot,Slot::Tab(i) if self.pages[i].id==id))
			.map(|c| c.b)
	}
	pub fn overflow_bounds(&self) -> Option<Bounds> {
		self.bounds(Slot::More)
	}
	pub fn menu_item_bounds(&self, id: K) -> Option<Bounds> {
		self.menu_cells
			.iter()
			.find(|c| self.action(c.slot).is_some_and(|a| a.id == id))
			.map(|c| c.b)
	}
	pub fn separator(&self) -> Option<Bounds> {
		self.bounds(Slot::Divider)
	}
	fn bounds(&self, slot: Slot) -> Option<Bounds> {
		self.bar.cells.iter().find(|c| c.slot == slot).map(|c| c.b)
	}
	pub(crate) fn cancel(&mut self) {
		self.pressed = None;
		self.hot = None;
		self.grab = None;
		self.popup = None;
		self.menu_cells.clear();
	}
	pub(crate) fn hovered(&self) -> Option<Slot> {
		self.hot
	}
	pub(crate) fn height(&mut self, width: f32) -> f32 {
		if let Some((w, h)) = self.measured
			&& width == w
		{
			return h;
		}
		let h = self.resting_height(width);
		self.measured = Some((width, h));
		h
	}
	pub(crate) fn resting_height(&self, width: f32) -> f32 {
		let mut bar = Bar::default();
		if self.tab_style == TabStyle::Folder && !self.pages.is_empty() {
			let raw_h = self.tab_sheet_spec.tab_height;
			// compute_snapped rounds (bounds.y + tab_height) to physical pixels, which can
			// extend strip_bottom - bounds.y by up to 0.5 / scale for arbitrary bounds.y.
			let tab_h = raw_h + 0.5 / self.scale;
			if self.tools.is_empty() {
				tab_h
			} else {
				bar.layout(unuit::area(0., 0., width, 0.), 0, &self.tools);
				tab_h + 4. + bar.height
			}
		} else {
			bar.layout(unuit::area(0., 0., width, 0.), self.pages.len(), &self.tools);
			bar.height
		}
	}
	pub(crate) fn switch(&mut self, root: &mut Form<K>, id: K) -> bool {
		let Some(i) = self.pages.iter().position(|p| p.id == id) else {
			return false;
		};
		if i == self.active || self.pages[i].disabled_reason.is_some() || root.composing() || self.menu_open() {
			return false;
		}
		let active = root.is_active();
		let next = self.pages[i].saved.take().unwrap();
		root.set_active(false);
		self.pages[self.active].saved = Some(std::mem::replace(root, next));
		root.set_active(active);
		self.active = i;
		self.changed = true;
		self.cancel();
		self.nav = None;
		true
	}
	pub(crate) fn changed(&mut self) -> bool {
		std::mem::take(&mut self.changed)
	}
	fn action(&self, slot: Slot) -> Option<&Action<K>> {
		match slot {
			Slot::Tool(i) => Some(&self.tools[i].action),
			Slot::Item(j) => {
				let p = self.popup.as_ref()?;
				let i = p.items[j];
				#[cfg(feature = "workspace")]
				if let Some(h) = p.heading {
					return self.tools[h].items.get(i);
				}
				if let Some(h) = p.target {
					self.menus.iter().find(|(k, _)| *k == h.id)?.1.get(i)
				} else {
					Some(&self.tools[i].action)
				}
			}
			_ => None,
		}
	}
	fn enabled(&self, s: Slot) -> bool {
		match s {
			Slot::Tab(i) => self.pages.get(i).is_some_and(|p| p.disabled_reason.is_none()),
			_ => self.action(s).is_none_or(|a| a.enabled),
		}
	}
	fn valid(root: &Form<K>, h: Hit<K>) -> bool {
		root.enabled(h.id)
			&& h.item.is_none_or(
				|id| matches!(root.describe(h.id),Some(Description::Group{options,..}) if options.iter().any(|o|o.id==id&&o.enabled)),
			)
	}
	fn menu(&mut self, target: Option<Hit<K>>, origin: (f32, f32)) -> bool {
		let items = if let Some(h) = target {
			let Some((_, actions)) = self.menus.iter().find(|(k, _)| *k == h.id) else {
				return false;
			};
			(0..actions.len()).collect()
		} else {
			self.bar.hidden.clone()
		};
		if items.is_empty() {
			return false;
		}
		self.cancel();
		let count = items.len();
		self.popup = Some(Popup {
			#[cfg(feature = "workspace")]
			heading: None,
			target,
			origin,
			items,
			current: 0,
			first: 0,
		});
		let current = (0..count).find(|&i| self.enabled(Slot::Item(i))).unwrap_or(0);
		self.popup.as_mut().unwrap().current = current;
		true
	}
	fn draw_cell(&self, s: &mut impl Surface, c: Cell, style: PanelStyle<K>) -> Result<(), Error> {
		let b = if matches!(c.slot, Slot::Tab(_)) { c.b.inset(2., 0.) } else { c.b };
		let colors = style.field.colors;
		let focus = self.nav == Some(c.slot) || matches!(c.slot,Slot::Item(j) if self.popup.as_ref().is_some_and(|p|p.current==j));
		let hot = self.hot == Some(c.slot);
		let enabled = self.enabled(c.slot);
		let selected = matches!(c.slot,Slot::Tab(i) if self.active==i);
		#[cfg(feature = "workspace")]
		let selected = selected || matches!(c.slot,Slot::Tool(i) if self.popup.as_ref().is_some_and(|p|p.heading==Some(i)));
		let primary = enabled && self.action(c.slot).is_some_and(|a| a.primary);
		let label = match c.slot {
			Slot::Divider => {
				let x = b.w * 0.5;
				s.rect(b.local(x - 0.5, 0., 1., b.h), 0., colors.border, 0.);
				s.rect(
					b.local(x - 2., (b.h - 36.) * 0.5, 4., 36.),
					2.,
					if hot || focus || self.grab.is_some() {
						colors.focus
					} else {
						colors.border
					},
					0.,
				);
				return Ok(());
			}
			Slot::Tab(i) => &*self.pages[i].label,
			Slot::More => "•••",
			_ => &*self.action(c.slot).unwrap().label,
		};
		let fill = if primary {
			style.primary
		} else if selected || enabled && (hot || focus) {
			colors.selection
		} else {
			colors.fill
		};
		let ink = if !enabled {
			colors.muted
		} else if primary {
			style.on_primary
		} else {
			colors.text
		};
		let r = style.field.radius;
		s.rect(b, r, fill, 0.);
		if selected {
			s.rect(b.local(9., b.h - 3., b.w - 18., 3.), 1., colors.focus, 0.);
		}
		if self.pressed == Some(c.slot) || focus {
			s.rect(b.inset(2., 2.), r, if primary { ink } else { colors.focus }, 1.5);
		}
		let is_dirty = matches!(c.slot, Slot::Tab(i) if self.pages[i].dirty);
		let text = b.inset(10., 2.);
		let label_w = if is_dirty { (text.w - 14.).max(0.) } else { text.w };
		let h = (style.field.size * 1.28).min(text.h);
		let run = s.prepare(label, style.field.size, h, crate::Mode::End(label_w))?;
		let w = run.plan().lines().next().map_or(0., |l| l.width());
		let dx = if matches!(c.slot, Slot::Item(_)) {
			0.
		} else {
			((label_w - w) * 0.5).max(0.)
		};
		s.text(text.local(dx, (text.h - h) * 0.5, label_w - dx, h), &run, ink, 0.);
		if is_dirty {
			let d = 6.;
			let x = (text.right() - 2. - d).max(text.x);
			let y = text.y + (text.h - d) * 0.5;
			s.rect(unuit::area(x, y, d, d), d * 0.5, colors.focus, 0.);
		}
		Ok(())
	}
	fn paint_ear_label<S: Surface>(
		s: &mut S,
		ear: &crate::tab_sheet::TabEar,
		label: &str,
		is_dirty: bool,
		ink: u32,
		style: PanelStyle<K>,
	) -> Result<(), PaintError> {
		let colors = style.field.colors;
		let show_dot = is_dirty && ear.visual.w >= 12.;
		let lt = ear.label.inset(6., 0.);
		let lw = if show_dot { (lt.w - 12.).max(0.) } else { lt.w };
		let lh = (style.field.size * 1.28).min(lt.h);
		if lw > 0. && lh > 0. {
			match s.prepare(label, style.field.size, lh, crate::Mode::End(lw)) {
				Ok(run) => {
					let w = run.plan().lines().next().map_or(0., |ln| ln.width());
					let dx = ((lw - w) * 0.5).max(0.);
					s.text(lt.local(dx, (lt.h - lh) * 0.5, lw - dx, lh), &run, ink, 0.);
				}
				Err(crate::Error::TooNarrow | crate::Error::InvalidMetric) => {}
				Err(e) => return Err(e.into()),
			}
		}
		if show_dot {
			let dot = crate::tab_sheet::dirty_dot_bounds(ear, 6.);
			s.rect(dot, dot.w * 0.5, colors.focus, 0.);
		}
		Ok(())
	}
	pub(crate) fn paint<T: Prepared>(
		&mut self,
		root: &mut Form<K>,
		router: &mut Router<K, T>,
		b: Bounds,
		s: &mut impl Surface<Text = T>,
		back: Option<PanelStyle<K>>,
	) -> Result<f32, PaintError> {
		if b.w < 56. || !b.w.is_finite() || !b.h.is_finite() {
			return Err(PaintError::Layout(LayoutError::InvalidBounds));
		}
		let raw_scale = s.scale_factor();
		let scale = if raw_scale.is_finite() && raw_scale > 0. { raw_scale } else { 1. };
		if self.scale != scale {
			self.scale = scale;
			self.measured = None;
		}
		let folder_layout = if self.tab_style == TabStyle::Folder && !self.pages.is_empty() {
			let spec = self.tab_sheet_spec;
			let layout = crate::tab_sheet::TabSheetLayout::compute_snapped(b, self.pages.len(), Some(self.active), spec, scale);
			let tab_h = layout
				.as_ref()
				.and_then(|l| l.ears().first())
				.map_or(spec.tab_height, |e| e.hit.bottom() - b.y);
			if self.tools.is_empty() {
				self.bar.cells.clear();
				self.bar.hidden.clear();
				self.bar.height = tab_h;
			} else {
				self.bar
					.layout(b.local(0., tab_h + 4., b.w, (b.h - tab_h - 4.).max(0.)), 0, &self.tools);
				self.bar.height += tab_h + 4.;
			}
			if let Some(ref l) = layout {
				let ears = l.ears().iter().map(|ear| Cell {
					slot: Slot::Tab(ear.index),
					b: ear.hit,
				});
				// Insert ears before toolbar cells so F6 lands on Tab 0 first, matching Flat.
				self.bar.cells.splice(0..0, ears);
			}
			self.measured = Some((b.w, self.bar.height));
			layout
		} else {
			self.bar.layout(b, self.pages.len(), &self.tools);
			None
		};
		let body = b.local(0., self.bar.height, b.w, b.h - self.bar.height);
		if body.h < 0. {
			return Err(PaintError::Layout(LayoutError::TooSmall {
				required: self.bar.height as f64,
			}));
		}
		self.body = Some(body);
		let style = back.unwrap_or(router.style);
		if let Some(ref l) = folder_layout {
			let colors = style.field.colors;
			let border = l.spec().border_width;
			// Pass 1: recessed inactive ears behind the sheet top border.
			for ear in l.ears() {
				if ear.active {
					continue;
				}
				let slot = Slot::Tab(ear.index);
				let hot = self.hot == Some(slot);
				let enabled = self.enabled(slot);
				let focus = self.nav == Some(slot);
				let fill = if hot && enabled { colors.selection } else { colors.fill };
				let r = ear.radii[0];
				let tall = ear.visual.local(0., 0., ear.visual.w, ear.visual.h + r);
				s.clipped(ear.visual, |s| {
					s.rect(tall, r, fill, 0.);
					if border > 0. {
						s.rect(tall, r, colors.border, border);
					}
				})?;
				if focus {
					s.rect(ear.visual.inset(2., 2.), (ear.radii[0] - 2.).max(0.), colors.focus, 1.5);
				}
				let ink = if enabled { colors.text } else { colors.muted };
				Self::paint_ear_label(s, ear, &self.pages[ear.index].label, self.pages[ear.index].dirty, ink, style)?;
			}
			// Pass 2: connected sheet body (per-corner radii when flattened/asymmetric).
			let sheet = l.sheet();
			let radii = l.sheet_radii();
			if radii[0] == radii[1] && radii[1] == radii[2] && radii[2] == radii[3] {
				s.rect(sheet, radii[0], colors.fill, 0.);
				if border > 0. {
					s.rect(sheet, radii[0], colors.border, border);
				}
			} else {
				let snap = |v: f32| (v * scale).round() / scale;
				let mx = snap(sheet.x + sheet.w * 0.5).clamp(sheet.x, sheet.right());
				let my = snap(sheet.y + sheet.h * 0.5).clamp(sheet.y, sheet.bottom());
				let max_r = (sheet.w * 0.5).min(sheet.h * 0.5);
				let quads = [
					(unuit::area(sheet.x, sheet.y, mx - sheet.x, my - sheet.y), radii[0].min(max_r)),
					(unuit::area(mx, sheet.y, sheet.right() - mx, my - sheet.y), radii[1].min(max_r)),
					(unuit::area(mx, my, sheet.right() - mx, sheet.bottom() - my), radii[2].min(max_r)),
					(unuit::area(sheet.x, my, mx - sheet.x, sheet.bottom() - my), radii[3].min(max_r)),
				];
				for (clip, r) in quads {
					if clip.w > 0. && clip.h > 0. {
						s.clipped(clip, |s| {
							s.rect(sheet, r, colors.fill, 0.);
							if border > 0. {
								s.rect(sheet, r, colors.border, border);
							}
						})?;
					}
				}
			}
			// Pass 3: active ear + horizontal seam bridge + accent bar.
			if let Some(ear) = l.active_ear() {
				let slot = Slot::Tab(ear.index);
				let focus = self.nav == Some(slot);
				let enabled = self.enabled(slot);
				let r = ear.radii[0];
				let tall = ear.visual.local(0., 0., ear.visual.w, ear.visual.h + r);
				s.clipped(ear.visual, |s| {
					s.rect(tall, r, colors.fill, 0.);
					if border > 0. {
						s.rect(tall, r, colors.border, border);
					}
				})?;
				if let Some(bridge) = l.seam_bridge() {
					s.rect(bridge, 0., colors.fill, 0.);
				}
				if let Some(bar) = l.accent_bar() {
					s.rect(bar, bar.h * 0.5, colors.focus, 0.);
				}
				if focus {
					s.rect(ear.visual.inset(2., 2.), (ear.radii[0] - 2.).max(0.), colors.focus, 1.5);
				}
				let ink = if enabled { colors.text } else { colors.muted };
				Self::paint_ear_label(s, ear, &self.pages[ear.index].label, self.pages[ear.index].dirty, ink, style)?;
			}
		}
		let h = if let Some(back) = back {
			root.paint_all(body, back, s, |_| {})?
		} else {
			let caret = router.style.field.show_caret;
			if self.owns_keys() {
				router.style.field.show_caret = false;
			}
			let result = router.paint(root, body, s);
			router.style.field.show_caret = caret;
			result?
		};
		if let Some([_, mut sep, right]) = root.pane_bounds(body) {
			self.body = Some(body.local(0., 0., right.right() - body.x, body.h));
			// Stop above help and notices, which span both panes.
			sep.h = (h - root.reserved_height()).max(0.);
			self.bar.cells.push(Cell {
				slot: Slot::Divider,
				b: sep,
			});
		}
		if self.nav.is_some_and(|slot| self.bounds(slot).is_none()) {
			self.nav = None
		}
		for &cell in &self.bar.cells {
			if folder_layout.is_some() && matches!(cell.slot, Slot::Tab(_)) {
				continue;
			}
			self.draw_cell(s, cell, style)?
		}
		self.menu_cells.clear();
		if self.menu_target().is_some_and(|t| !Self::valid(root, t)) {
			self.cancel()
		}
		if let Some(p) = &mut self.popup {
			let w = 226f32.min(b.w);
			#[cfg(feature = "workspace")]
			let w = if p.heading.is_some() { 360f32.min(b.w) } else { w };
			let count = p.items.len().min(((b.h - 8.) / 34.).floor().max(1.) as usize);
			let height = count as f32 * 34. + 8.;
			if height > b.h {
				return Err(PaintError::Layout(LayoutError::TooSmall { required: height as f64 }));
			}
			let (x, y) = p.origin;
			let flip = |pos: f32, low: f32, high: f32, size: f32| {
				if pos + size <= high {
					pos.max(low)
				} else {
					(pos - size).clamp(low, (high - size).max(low))
				}
			};
			let outer = unuit::area(flip(x, b.x, b.right(), w), flip(y, b.y, b.bottom(), height), w, height);
			s.rect(outer, 8., style.field.colors.fill, 0.);
			s.rect(outer.inset(1., 1.), 7., style.field.colors.selection, 1.);
			s.rect(outer, 8., style.field.colors.border, 1.);
			p.first = p
				.first
				.min(p.current)
				.max((p.current + 1).saturating_sub(count))
				.min(p.items.len() - count);
			for i in 0..count {
				self.menu_cells.push(Cell {
					slot: Slot::Item(p.first + i),
					b: outer.local(4., 4. + 34. * i as f32, w - 8., 34.),
				});
			}
			for &cell in &self.menu_cells {
				self.draw_cell(s, cell, style)?
			}
		}
		Ok(h + self.bar.height)
	}
	fn at(&self) -> Option<Slot> {
		let (x, y) = self.cursor?;
		let cells = if self.menu_open() { &self.menu_cells } else { &self.bar.cells };
		let hit = cells.iter().find(|c| c.b.contains(x, y)).map(|c| c.slot);
		#[cfg(feature = "workspace")]
		if hit.is_none() && self.popup.as_ref().is_some_and(|p| p.heading.is_some()) {
			return self
				.bar
				.cells
				.iter()
				.find(|c| matches!(c.slot,Slot::Tool(i) if !self.tools[i].items.is_empty()) && c.b.contains(x, y))
				.map(|c| c.slot);
		}
		hit
	}
	#[cfg(feature = "workspace")]
	fn heading(&mut self, i: usize) -> bool {
		let slot = Slot::Tool(i);
		let n = self.tools[i].items.len();
		if n == 0 || !self.enabled(slot) {
			return false;
		}
		let Some(b) = self.bounds(slot) else { return false };
		self.cancel();
		self.nav = None;
		self.popup = Some(Popup {
			heading: Some(i),
			origin: (b.x, b.bottom()),
			target: None,
			items: (0..n).collect(),
			current: self.tools[i].items.iter().position(|a| a.enabled).unwrap_or(0),
			first: 0,
		});
		true
	}
	#[cfg(feature = "workspace")]
	fn next_heading(&mut self, reverse: bool) -> bool {
		let n = self.tools.len();
		let start = self.popup.as_ref().and_then(|p| p.heading).unwrap_or(n.saturating_sub(1));
		(1..=n).any(|j| self.heading(if reverse { (start + n - j) % n } else { (start + j) % n }))
	}
	/// Refresh an open menu without changing the pointer target or item order.
	#[cfg(feature = "workspace")]
	pub fn sync_menu<A>(&mut self, form: &Form<K>, catalog: &crate::commands::Catalog<K, A>) {
		for t in &mut self.tools {
			for a in &mut t.items {
				if let Some(e) = catalog.get(a.id) {
					*a = e.action(form)
				} else {
					a.enabled = false
				}
			}
		}
		self.pressed = None;
	}
	fn activate(&mut self, root: &mut Form<K>, slot: Slot) -> Outcome<K> {
		if !self.enabled(slot) {
			return Outcome::Consumed;
		}
		match slot {
			Slot::Tab(i) => {
				let id = self.pages[i].id;
				if self.switch(root, id) {
					return Outcome::Changed(id);
				}
			}
			Slot::More => {
				if let Some(b) = self.bounds(slot) {
					self.menu(None, (b.x, b.bottom()));
				}
			}
			Slot::Divider => {
				if let Some(d) = root.divider() {
					d.reset()
				}
			}
			#[cfg(feature = "workspace")]
			Slot::Tool(i) if self.heading(i) => {}
			Slot::Tool(_) | Slot::Item(_) => {
				let action = self.action(slot).unwrap().id;
				let target = self.menu_target();
				self.cancel();
				if target.is_none_or(|t| Self::valid(root, t)) {
					self.command = Some(Command { action, target });
					return Outcome::Activate(action);
				}
			}
		}
		Outcome::Consumed
	}
	fn step(&self, reverse: bool) -> Option<Slot> {
		let cells = if self.menu_open() { &self.menu_cells } else { &self.bar.cells };
		let n = self.popup.as_ref().map_or(cells.len(), |p| p.items.len());
		let current = if let Some(p) = &self.popup {
			Some(p.current)
		} else {
			cells.iter().position(|c| Some(c.slot) == self.nav)
		};
		let start = current.unwrap_or(if reverse { 0 } else { n.saturating_sub(1) });
		(1..=n)
			.map(|j| {
				let i = if reverse { (start + n - j) % n } else { (start + j) % n };
				if self.menu_open() { Slot::Item(i) } else { cells[i].slot }
			})
			.find(|&slot| self.enabled(slot))
	}
	fn key<T: Prepared>(&mut self, root: &mut Form<K>, router: &Router<K, T>, key: N, repeat: bool) -> Option<Outcome<K>> {
		let mods = router.modifiers();
		#[cfg(feature = "secret")]
		if root.secret_focus() && !self.menu_open() && self.nav.is_none() {
			return None;
		}
		if self.menu_open() {
			match key {
				#[cfg(feature = "workspace")]
				N::ArrowLeft | N::ArrowRight if self.popup.as_ref().is_some_and(|p| p.heading.is_some()) => {
					self.next_heading(key == N::ArrowLeft);
				}
				N::Escape | N::Tab => self.cancel(),
				N::ArrowUp | N::ArrowDown => {
					if let Some(Slot::Item(i)) = self.step(key == N::ArrowUp) {
						self.hot = None;
						self.popup.as_mut().unwrap().current = i;
					}
				}
				N::Enter | N::Space if !repeat => return Some(self.activate(root, Slot::Item(self.popup.as_ref().unwrap().current))),
				_ => {}
			}
		} else if root.composing() {
			return None;
		} else if key == N::F10 && mods.is_empty() {
			#[cfg(feature = "workspace")]
			if !repeat && self.next_heading(false) {
				return Some(Outcome::Consumed);
			}
			return None;
		} else if key == N::ContextMenu || key == N::F10 && mods.shift_key() {
			let id = root.focus()?;
			let item = root.candidate(id);
			let hit = Hit { id, item };
			let b = router
				.placements()
				.iter()
				.find_map(|p| match p {
					Placed::Widget { target, bounds, .. } if *target == hit => Some(*bounds),
					Placed::Field(f) if f.id == id => Some(f.bounds.frame),
					_ => None,
				})
				.or(self.body)?;
			if !self.menu(Some(hit), (b.x + 12., b.bottom())) {
				return None;
			}
		} else if key == N::Tab && mods.control_key() && self.pages.len() > 1 {
			let nav = if mods.shift_key() {
				crate::tab_sheet::TabNav::Prev
			} else {
				crate::tab_sheet::TabNav::Next
			};
			let next = crate::tab_sheet::navigate(self.pages.len(), Some(self.active), nav, |i| {
				self.pages[i].disabled_reason.is_none()
			})?;
			return Some(self.activate(root, Slot::Tab(next)));
		} else if key == N::F6 {
			if self.nav.is_some() {
				self.nav = None
			} else {
				self.nav = self.step(false)
			}
		} else {
			let slot = self.nav?;
			match key {
				N::Escape => self.nav = None,
				N::ArrowLeft | N::ArrowRight if slot == Slot::Divider => {
					if let (Some(b), Some(sep), Some(d)) = (self.body, self.separator(), root.divider()) {
						d.move_to(b, sep.center().0 + if key == N::ArrowLeft { -12. } else { 12. });
					}
				}
				N::Home | N::End | N::ArrowLeft | N::ArrowRight if matches!(slot, Slot::Tab(_)) => {
					let Slot::Tab(i) = slot else { unreachable!() };
					let nav = match key {
						N::Home => crate::tab_sheet::TabNav::First,
						N::End => crate::tab_sheet::TabNav::Last,
						N::ArrowLeft => crate::tab_sheet::TabNav::Prev,
						N::ArrowRight => crate::tab_sheet::TabNav::Next,
						_ => unreachable!(),
					};
					if let Some(next) =
						crate::tab_sheet::navigate(self.pages.len(), Some(i), nav, |idx| self.pages[idx].disabled_reason.is_none())
					{
						self.nav = Some(Slot::Tab(next));
					}
				}
				N::Tab | N::ArrowLeft | N::ArrowRight => self.nav = self.step(key == N::ArrowLeft || key == N::Tab && mods.shift_key()),
				N::Enter | N::Space if !repeat => return Some(self.activate(root, slot)),
				_ => {}
			}
		}
		Some(Outcome::Consumed)
	}
	pub(crate) fn event<T: Prepared>(
		&mut self,
		root: &mut Form<K>,
		router: &mut Router<K, T>,
		event: &E,
		scale: f64,
	) -> Option<Dispatch<K>> {
		self.command = None;
		let mut result = Dispatch {
			outcome: Outcome::Consumed,
			redraw: true,
		};
		if !root.is_active()
			&& !matches!(
				event,
				E::Focused(_) | E::Resized(_) | E::ScaleFactorChanged { .. } | E::CursorMoved { .. }
			) {
			return None;
		}
		match event {
			E::Focused(_) | E::Resized(_) | E::ScaleFactorChanged { .. } => {
				self.cancel();
				self.cursor = None;
				self.eat_click = false;
				self.key_up = None;
				self.nav = None;
				return None;
			}
			E::ModifiersChanged(_) => return None,
			E::CursorLeft { .. } => {
				self.cursor = None;
				self.grab = None;
				self.pressed = None;
				self.hot = None;
				return None;
			}
			E::CursorMoved { position, .. } => {
				if !scale.is_finite() || scale <= 0. {
					return None;
				}
				let pos = position.to_logical::<f32>(scale);
				self.cursor = Some((pos.x, pos.y));
				router.cursor = self.cursor;
				if let Some(grab) = self.grab {
					if let (Some(body), Some(split)) = (self.body, root.divider()) {
						result.redraw = split.move_to(body, pos.x - grab)
					}
				} else {
					let slot = self.at();
					result.redraw = self.hot != slot;
					self.hot = slot;
					if self.menu_open() {
						if let Some(Slot::Item(i)) = slot
							&& self.enabled(Slot::Item(i))
						{
							self.popup.as_mut().unwrap().current = i
						}
					} else {
						return None;
					}
				}
			}
			E::MouseInput { button, state, .. } => {
				if !state.is_pressed() && self.eat_click {
					self.eat_click = false;
					return Some(result);
				}
				if self.grab.is_some() {
					if !state.is_pressed() {
						self.grab = None
					}
					return Some(result);
				}
				let slot = self.at();
				if self.menu_open() && (slot.is_none() || *button != MouseButton::Left) {
					self.cancel();
					self.eat_click = state.is_pressed();
					return Some(result);
				}
				if *button == MouseButton::Right && state.is_pressed() {
					let (x, y) = self.cursor?;
					let target = router.placements().iter().find_map(|p| p.hit(x, y))?;
					if root.composing() {
						return Some(result);
					}
					if !self.menu(Some(target), (x, y)) {
						return None;
					}
					router.cancel();
					self.eat_click = true;
				} else if *button == MouseButton::Left {
					if state.is_pressed() {
						if !self.menu_open() {
							self.nav = None
						}
						let slot = slot?;
						router.cancel();
						if root.composing() {
							self.eat_click = true;
							return Some(result);
						}
						if slot == Slot::Divider {
							self.grab = Some(self.cursor?.0 - self.separator()?.center().0);
						} else {
							self.pressed = Some(slot)
						}
					} else if let Some(old) = self.pressed.take() {
						#[cfg(feature = "workspace")]
						if slot == Some(old) && matches!(old,Slot::Tool(i) if self.popup.as_ref().is_some_and(|p|p.heading==Some(i))) {
							self.cancel();
							return Some(result);
						}
						if slot == Some(old) {
							result.outcome = self.activate(root, old)
						}
					} else if !self.menu_open() {
						return None;
					}
				} else {
					return None;
				}
			}
			E::KeyboardInput {
				event,
				is_synthetic: false,
				..
			} => {
				if let Key::Named(k) = event.logical_key {
					if self.key_up == Some(k)
						&& (!event.state.is_pressed()
							|| event.repeat && !matches!(k, N::ArrowUp | N::ArrowDown | N::ArrowRight | N::ArrowLeft))
					{
						if !event.state.is_pressed() {
							self.key_up = None
						}
						result.redraw = false;
					} else if event.state.is_pressed() {
						result.outcome = self.key(root, router, k, event.repeat)?;
						self.pressed = None;
						self.grab = None;
						self.key_up = Some(k);
						router.cancel()
					} else if !self.menu_open() && self.nav.is_none() {
						return None;
					}
				} else if !self.menu_open() && self.nav.is_none() {
					return None;
				}
			}
			E::MouseWheel { delta, .. } if self.menu_open() => {
				let down = match delta {
					winit::event::MouseScrollDelta::LineDelta(_, y) => *y < 0.,
					winit::event::MouseScrollDelta::PixelDelta(p) => p.y < 0.,
				};
				if let Some(Slot::Item(i)) = self.step(!down) {
					self.popup.as_mut().unwrap().current = i
				}
			}
			E::Ime(_) if self.nav.is_some() => {}
			_ if self.menu_open() => result.redraw = false,
			_ => return None,
		}
		Some(result)
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::{Action, Mode, standard::Surface};

	struct NarrowTestSurface;
	impl Surface for NarrowTestSurface {
		type Text = crate::Plan;
		fn clipped<R>(&mut self, _: Bounds, draw: impl FnOnce(&mut Self) -> R) -> Result<R, crate::Error> {
			Ok(draw(self))
		}
		fn prepare(&mut self, text: &str, size: f32, _height: f32, mode: Mode) -> Result<Self::Text, crate::Error> {
			// Match real Plan::new contract: zero width is InvalidMetric, cramped ellipsis is TooNarrow.
			if matches!(mode, Mode::End(w) if w <= 0.) {
				return Err(crate::Error::InvalidMetric);
			}
			crate::Plan::new(text, mode, |s| s.chars().count() as f32 * size * 0.55)
		}
		fn text(&mut self, _: Bounds, _: &Self::Text, _: u32, _: f32) {}
		fn rect(&mut self, _: Bounds, _: f32, _: u32, _: f32) {}
	}

	fn make_form(id: u32) -> Form<u32> {
		Form::new([crate::Control::button(id)]).unwrap()
	}

	#[test]
	fn folder_narrow_dirty_tabs_paint_without_error() {
		let mut root = make_form(100);
		let mut ws = Workspace::new(1u32, "One").with_tab_style(TabStyle::Folder);
		for (id, name) in [(2u32, "Two"), (3, "Three"), (4, "Four")] {
			ws.add_tab(id, name, make_form(100 + id)).unwrap();
			ws.set_tab_dirty(id, true);
		}
		ws.set_tab_dirty(1, true);
		let mut router = Router::default();
		// 112 DIP / 4 tabs = 28 DIP per tab, leaving 0 DIP after inset + padding + dirty dot.
		let res = ws.paint(
			&mut root,
			&mut router,
			unuit::area(0., 0., 112., 200.),
			&mut NarrowTestSurface,
			None,
		);
		assert!(res.is_ok(), "narrow folder tabs must not error: {res:?}");
		// Even narrower (56 DIP / 4 tabs = 14 DIP per tab) stays safe.
		let res2 = ws.paint(&mut root, &mut router, unuit::area(0., 0., 56., 200.), &mut NarrowTestSurface, None);
		assert!(res2.is_ok(), "cramped folder tabs must not error: {res2:?}");
	}

	#[test]
	fn folder_resting_height_matches_paint_and_invalidates_on_style_switch() {
		let mut root = make_form(100);
		let mut ws = Workspace::new(1u32, "Tab1");
		for id in 2u32..=10 {
			ws.add_tab(id, "Tab", make_form(100 + id)).unwrap();
		}
		let flat_h = ws.height(400.);
		assert!(flat_h > 100., "flat 10 tabs at 400 DIP should wrap to multiple rows");

		ws.set_tab_style(TabStyle::Folder);
		let folder_h = ws.height(400.);
		assert_eq!(folder_h, crate::tab_sheet::TabSheetSpec::default().tab_height + 0.5);
		let mut router = Router::default();
		ws.paint(
			&mut root,
			&mut router,
			unuit::area(0., 0., 400., 300.),
			&mut NarrowTestSurface,
			None,
		)
		.unwrap();
		assert!(ws.bar.height <= folder_h);
		assert_eq!(ws.height(400.), ws.bar.height);

		// With toolbar, resting height is a safe upper bound (tab_h + 0.5 + 4 + tools_height).
		ws.toolbar([Tool::new(Action::new(50, "Run"), 72., 1).unwrap()]).unwrap();
		let folder_tools_h = ws.height(400.);
		assert_eq!(
			folder_tools_h,
			crate::tab_sheet::TabSheetSpec::default().tab_height + 0.5 + 4. + STEP + 6.
		);
		ws.paint(
			&mut root,
			&mut router,
			unuit::area(0., 0., 400., 300.),
			&mut NarrowTestSurface,
			None,
		)
		.unwrap();
		assert!(ws.bar.height <= folder_tools_h);
		assert_eq!(ws.height(400.), ws.bar.height);
		// F6 lands on Tab 0 first even when toolbar is present.
		assert_eq!(ws.step(false), Some(Slot::Tab(0)));
	}

	#[test]
	fn enable_tab_clears_disabled_reason() {
		let mut ws = Workspace::new(1u32, "One");
		ws.add_tab(2, "Two", make_form(102)).unwrap();
		assert!(ws.set_tab_disabled(2, Some("busy")));
		assert_eq!(ws.tab_disabled_reason(2), Some("busy"));
		assert!(ws.enable_tab(2));
		assert_eq!(ws.tab_disabled_reason(2), None);
		assert!(!ws.enable_tab(999));
	}

	struct ScaledTestSurface(f32);
	impl Surface for ScaledTestSurface {
		type Text = crate::Plan;
		fn scale_factor(&self) -> f32 {
			self.0
		}
		fn clipped<R>(&mut self, _: Bounds, draw: impl FnOnce(&mut Self) -> R) -> Result<R, crate::Error> {
			Ok(draw(self))
		}
		fn prepare(&mut self, text: &str, size: f32, _: f32, mode: crate::Mode) -> Result<Self::Text, crate::Error> {
			crate::Plan::new(text, mode, |s| s.chars().count() as f32 * size * 0.5)
		}
		fn text(&mut self, _: Bounds, _: &Self::Text, _: u32, _: f32) {}
		fn rect(&mut self, _: Bounds, _: f32, _: u32, _: f32) {}
	}

	#[test]
	fn folder_custom_spec_and_fractional_dpi_snapping() {
		let custom = crate::tab_sheet::TabSheetSpec {
			tab_height: 42.3,
			..Default::default()
		};
		let mut ws = Workspace::new(1u32, "Alpha")
			.with_tab_style(TabStyle::Folder)
			.with_tab_sheet_spec(custom);
		ws.add_tab(2, "Beta", make_form(102)).unwrap();
		ws.add_tab(3, "Gamma", make_form(103)).unwrap();
		assert_eq!(ws.tab_sheet_spec(), custom);

		// Invalid specs are rejected without mutating existing spec.
		let mut invalid = custom;
		invalid.tab_height = 0.;
		assert!(!ws.set_tab_sheet_spec(invalid));
		invalid.tab_height = f32::NAN;
		assert!(!ws.set_tab_sheet_spec(invalid));
		assert_eq!(ws.tab_sheet_spec(), custom);
		assert!(!ws.set_scale_factor(0.));
		assert!(!ws.set_scale_factor(f32::INFINITY));

		let mut root = make_form(100);
		let mut router = Router::default();
		let b = unuit::area(5.3, 7.1, 311.7, 200.);
		for scale in [1.25_f32, 1.5, 1.75] {
			ws.paint(&mut root, &mut router, b, &mut ScaledTestSurface(scale), None).unwrap();
			let t1 = ws.tab_bounds(1).unwrap();
			let t2 = ws.tab_bounds(2).unwrap();
			let t3 = ws.tab_bounds(3).unwrap();
			// Adjacent tab ears share exact snapped physical edges.
			assert_eq!(t1.right(), t2.x, "scale {scale}: tab1/tab2 edge mismatch");
			assert_eq!(t2.right(), t3.x, "scale {scale}: tab2/tab3 edge mismatch");
			for edge in [t1.x, t1.right(), t2.right(), t3.right(), t1.y, t1.bottom()] {
				let px = edge * scale;
				assert!((px - px.round()).abs() < 1e-3, "scale {scale}: edge {edge} not snapped ({px})");
			}
			assert_eq!(ws.height(b.w), ws.bar.height);
		}
	}

	#[test]
	fn folder_measured_height_never_causes_too_small_on_fractional_dpi_or_origin() {
		for tab_height in [38.0_f32, 40.5, 42.3] {
			let spec = crate::tab_sheet::TabSheetSpec {
				tab_height,
				..Default::default()
			};
			for scale in [1.0_f32, 1.25, 1.5, 1.75, 2.0] {
				for origin_y in [0.0_f32, 7.1, 15.0, 20.0, 20.3] {
					for preset_scale in [false, true] {
						let mut ws = Workspace::new(1u32, "One")
							.with_tab_style(TabStyle::Folder)
							.with_tab_sheet_spec(spec);
						ws.add_tab(2, "Two", make_form(102)).unwrap();
						if preset_scale {
							assert!(ws.set_scale_factor(scale));
						}
						let mut root = make_form(100);
						let mut router = Router::default();
						let mut surf = ScaledTestSurface(scale);
						let form_h = root.measure_panel(320., router.style.field, &mut surf).unwrap();
						let total_h = form_h + ws.height(320.);
						let b = unuit::area(0., origin_y, 320., total_h);
						let res = ws.paint(&mut root, &mut router, b, &mut surf, None);
						assert!(
							res.is_ok(),
							"tab_height={tab_height} scale={scale} origin_y={origin_y} preset={preset_scale}: {res:?}"
						);
					}
				}
			}
		}
	}

	#[derive(Default)]
	struct RecordingSurface {
		rects: Vec<(Bounds, f32, u32, f32)>,
	}
	impl Surface for RecordingSurface {
		type Text = crate::Plan;
		fn scale_factor(&self) -> f32 {
			1.0
		}
		fn clipped<R>(&mut self, _: Bounds, draw: impl FnOnce(&mut Self) -> R) -> Result<R, crate::Error> {
			Ok(draw(self))
		}
		fn prepare(&mut self, text: &str, size: f32, _: f32, mode: crate::Mode) -> Result<Self::Text, crate::Error> {
			crate::Plan::new(text, mode, |s| s.chars().count() as f32 * size * 0.5)
		}
		fn text(&mut self, _: Bounds, _: &Self::Text, _: u32, _: f32) {}
		fn rect(&mut self, b: Bounds, radius: f32, color: u32, stroke: f32) {
			self.rects.push((b, radius, color, stroke));
		}
	}

	#[test]
	fn folder_custom_spec_border_width_and_sheet_radii() {
		let mut root = make_form(100);
		let mut router = Router::default();
		let b = unuit::area(0., 0., 300., 200.);

		// border_width = 0.0 must emit no strokes for folder tabs or sheet.
		let zero_spec = crate::tab_sheet::TabSheetSpec {
			border_width: 0.0,
			..Default::default()
		};
		let mut ws = Workspace::new(1u32, "A")
			.with_tab_style(TabStyle::Folder)
			.with_tab_sheet_spec(zero_spec);
		ws.add_tab(2, "B", make_form(102)).unwrap();
		let mut rec = RecordingSurface::default();
		ws.paint(&mut root, &mut router, b, &mut rec, None).unwrap();
		assert!(rec.rects.iter().all(|(_, _, _, stroke)| *stroke == 0.0));

		// border_width = 2.0 and asymmetric sheet radii with tab 0 active.
		let custom = crate::tab_sheet::TabSheetSpec {
			border_width: 2.0,
			sheet_top_radius: 10.0,
			sheet_bottom_radius: 4.0,
			..Default::default()
		};
		ws.set_tab_sheet_spec(custom);
		let mut rec2 = RecordingSurface::default();
		ws.paint(&mut root, &mut router, b, &mut rec2, None).unwrap();
		let strokes: Vec<f32> = rec2.rects.iter().filter(|(_, _, _, s)| *s > 0.0).map(|(_, _, _, s)| *s).collect();
		assert!(!strokes.is_empty());
		assert!(strokes.iter().all(|&s| s == 2.0), "unexpected strokes: {strokes:?}");
		let sheet_radii: Vec<f32> = rec2
			.rects
			.iter()
			.filter(|(rb, _, _, s)| *s == 0.0 && rb.w == b.w)
			.map(|(_, r, _, _)| *r)
			.collect();
		assert_eq!(sheet_radii, vec![0.0, 10.0, 4.0, 4.0]);
	}

	#[test]
	fn with_tab_style_and_spec_invalidate_measured_cache() {
		let mut ws = Workspace::new(1u32, "One");
		for id in 2u32..=10 {
			ws.add_tab(id, "Tab", make_form(100 + id)).unwrap();
		}
		let flat_h = ws.height(400.);
		let ws = ws.with_tab_style(TabStyle::Folder);
		assert!(ws.measured.is_none());
		let mut ws = ws;
		let folder_h = ws.height(400.);
		assert!(folder_h < flat_h);
		let custom = crate::tab_sheet::TabSheetSpec {
			tab_height: 50.0,
			..Default::default()
		};
		let mut ws = ws.with_tab_sheet_spec(custom);
		assert!(ws.measured.is_none());
		assert_eq!(ws.height(400.), 50.5);
	}
}
