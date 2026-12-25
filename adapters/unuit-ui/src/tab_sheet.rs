//! Connected folder-tab sheet geometry (`forms`) and optional CPU 3-pass painter (`expressive`).
//!
//! Keeps layout and hit order strictly decoupled from colors and rendering backends:
//! - [`TabSheetLayout`] computes tab ear bounds, outer-corner auto-flattening for active
//!   first/last tabs, the connected content sheet, seam bridge, and optional accent bar.
//! - Use [`TabSheetLayout::compute_snapped`] at non-integer DPI scales so adjacent tab ears
//!   and the ear/sheet junction share exact physical pixel edges.
//! - Under `expressive`, [`paint_frame`] (or the per-pass helpers) renders strictly with
//!   caller-supplied [`TabSheetColors`] — zero built-in product or theme colors.
use unuit::{Bounds, area};

/// Logical metrics controlling a connected folder-tab sheet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TabSheetSpec {
	pub tab_height: f32,
	pub ear_recess: f32,
	pub ear_inset: f32,
	pub ear_radius: f32,
	pub active_ear_radius: f32,
	pub sheet_top_radius: f32,
	pub sheet_bottom_radius: f32,
	pub border_width: f32,
	pub accent_height: f32,
	pub accent_inset: f32,
	pub min_tab_width: f32,
}

impl Default for TabSheetSpec {
	fn default() -> Self {
		Self {
			tab_height: 38.,
			ear_recess: 4.,
			ear_inset: 2.,
			ear_radius: 8.,
			active_ear_radius: 9.,
			sheet_top_radius: 8.,
			sheet_bottom_radius: 10.,
			border_width: 1.,
			accent_height: 2.5,
			accent_inset: 12.,
			min_tab_width: 48.,
		}
	}
}

impl TabSheetSpec {
	/// Return `true` when all metrics are finite, non-negative, and `tab_height > 0`.
	pub fn is_valid(self) -> bool {
		self.valid()
	}
	fn valid(self) -> bool {
		let values = [
			self.tab_height,
			self.ear_recess,
			self.ear_inset,
			self.ear_radius,
			self.active_ear_radius,
			self.sheet_top_radius,
			self.sheet_bottom_radius,
			self.border_width,
			self.accent_height,
			self.accent_inset,
			self.min_tab_width,
		];
		values.iter().all(|v| v.is_finite() && *v >= 0.) && self.tab_height > 0.
	}
}

/// Computed hit box, visual ear bounds, label bounds, and corner radii for one tab ear.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TabEar {
	pub index: usize,
	pub active: bool,
	pub hit: Bounds,
	pub visual: Bounds,
	pub label: Bounds,
	/// Corner radii `[tl, tr, br, bl]` in logical units.
	pub radii: [f32; 4],
}

/// Pure geometry output for a connected folder-tab sheet.
#[derive(Clone, Debug, PartialEq)]
pub struct TabSheetLayout {
	sheet: Bounds,
	sheet_radii: [f32; 4],
	ears: Vec<TabEar>,
	active: Option<usize>,
	seam_bridge: Option<Bounds>,
	accent_bar: Option<Bounds>,
	overflow: bool,
	spec: TabSheetSpec,
}

impl TabSheetLayout {
	/// Compute logical geometry without physical-pixel edge snapping.
	pub fn compute(bounds: Bounds, count: usize, active: Option<usize>, spec: TabSheetSpec) -> Option<Self> {
		Self::build(bounds, count, active, spec, None)
	}

	/// Compute geometry with shared horizontal/vertical edges snapped to `scale`.
	/// Returns `None` if `scale` is non-finite or non-positive.
	pub fn compute_snapped(bounds: Bounds, count: usize, active: Option<usize>, spec: TabSheetSpec, scale: f32) -> Option<Self> {
		if !scale.is_finite() || scale <= 0. {
			return None;
		}
		Self::build(bounds, count, active, spec, Some(scale))
	}

	fn build(bounds: Bounds, count: usize, active: Option<usize>, spec: TabSheetSpec, scale: Option<f32>) -> Option<Self> {
		if count == 0 || !spec.valid() {
			return None;
		}
		if ![bounds.x, bounds.y, bounds.w, bounds.h].iter().all(|v| v.is_finite()) || bounds.w <= 0. || bounds.h <= spec.tab_height {
			return None;
		}
		if active.is_some_and(|i| i >= count) {
			return None;
		}
		let snap = |v: f32| match scale {
			Some(s) => (v * s).round() / s,
			None => v,
		};
		let border = spec.border_width;
		let left_edge = snap(bounds.x);
		let right_edge = snap(bounds.right());
		let top_edge = snap(bounds.y);
		let bottom_edge = snap(bounds.bottom());
		let strip_bottom = snap(bounds.y + spec.tab_height);
		let sheet_y = snap(strip_bottom - border);
		let sheet_h = bottom_edge - sheet_y;
		if right_edge <= left_edge || sheet_h <= 0. {
			return None;
		}
		let sheet = area(left_edge, sheet_y, right_edge - left_edge, sheet_h);
		let tl = if active == Some(0) { 0. } else { spec.sheet_top_radius };
		let tr = if active == Some(count - 1) { 0. } else { spec.sheet_top_radius };
		let sheet_radii = [tl, tr, spec.sheet_bottom_radius, spec.sheet_bottom_radius];

		let ear_bottom = sheet_y + border;
		let mut ears = Vec::with_capacity(count);
		for i in 0..count {
			let x0 = if i == 0 {
				left_edge
			} else {
				snap(bounds.x + bounds.w * (i as f32 / count as f32))
			};
			let x1 = if i + 1 == count {
				right_edge
			} else {
				snap(bounds.x + bounds.w * ((i + 1) as f32 / count as f32))
			};
			let hit_w = (x1 - x0).max(0.);
			let hit = area(x0, top_edge, hit_w, (strip_bottom - top_edge).max(0.));
			let is_active = active == Some(i);
			let (visual, label, radii) = if is_active {
				let v = area(x0, top_edge, hit_w, (ear_bottom - top_edge).max(0.));
				let l = v.local(0., 2., v.w, (v.h - 4.).max(0.));
				(v, l, [spec.active_ear_radius, spec.active_ear_radius, 0., 0.])
			} else {
				let inset = spec.ear_inset.min(hit_w * 0.25);
				let recess = spec.ear_recess.min(spec.tab_height * 0.5);
				let vy = top_edge + recess;
				let v = area(x0 + inset, vy, (hit_w - 2. * inset).max(0.), (ear_bottom - vy).max(0.));
				let l = v.local(0., 0., v.w, (v.h - 2.).max(0.));
				(v, l, [spec.ear_radius, spec.ear_radius, 0., 0.])
			};
			ears.push(TabEar {
				index: i,
				active: is_active,
				hit,
				visual,
				label,
				radii,
			});
		}

		let (seam_bridge, accent_bar) = if let Some(idx) = active {
			let ear = &ears[idx];
			let bridge = if border > 0. && ear.visual.w > 2. * border {
				let bx = ear.visual.x + border;
				let bw = ear.visual.w - 2. * border;
				// Cover the sheet's top border band cleanly without protruding outside the ear strokes.
				let by = (sheet_y - border).max(top_edge + border);
				let bh = (border * 4.).min(sheet.bottom() - by);
				(bw > 0. && bh > 0.).then_some(area(bx, by, bw, bh))
			} else {
				None
			};
			let accent = if spec.accent_height > 0. && ear.visual.w > 0. {
				let inset = spec.accent_inset.min((ear.visual.w - 12.).max(0.) * 0.5);
				let aw = (ear.visual.w - 2. * inset).max(0.);
				(aw > 0.).then_some(ear.visual.local(inset, border, aw, spec.accent_height))
			} else {
				None
			};
			(bridge, accent)
		} else {
			(None, None)
		};

		let overflow = (bounds.w / count as f32) < spec.min_tab_width;
		Some(Self {
			sheet,
			sheet_radii,
			ears,
			active,
			seam_bridge,
			accent_bar,
			overflow,
			spec,
		})
	}

	pub fn sheet(&self) -> Bounds {
		self.sheet
	}

	pub fn sheet_radii(&self) -> [f32; 4] {
		self.sheet_radii
	}

	pub fn ears(&self) -> &[TabEar] {
		&self.ears
	}

	pub fn active_ear(&self) -> Option<&TabEar> {
		self.active.map(|i| &self.ears[i])
	}

	pub fn seam_bridge(&self) -> Option<Bounds> {
		self.seam_bridge
	}

	pub fn accent_bar(&self) -> Option<Bounds> {
		self.accent_bar
	}

	/// `true` when average tab width falls below [`TabSheetSpec::min_tab_width`].
	pub fn overflow(&self) -> bool {
		self.overflow
	}

	pub fn spec(&self) -> TabSheetSpec {
		self.spec
	}
}

/// Keyboard navigation step for a tab strip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabNav {
	Prev,
	Next,
	First,
	Last,
}

/// Resolve the next enabled tab index for `nav`, wrapping for `Prev`/`Next`.
/// Returns `None` if `count == 0` or no tab is enabled.
pub fn navigate(count: usize, current: Option<usize>, nav: TabNav, mut enabled: impl FnMut(usize) -> bool) -> Option<usize> {
	if count == 0 {
		return None;
	}
	match nav {
		TabNav::First => (0..count).find(|&i| enabled(i)),
		TabNav::Last => (0..count).rev().find(|&i| enabled(i)),
		TabNav::Next => {
			let start = match current {
				Some(i) if i < count => (i + 1) % count,
				_ => 0,
			};
			(0..count).map(|step| (start + step) % count).find(|&i| enabled(i))
		}
		TabNav::Prev => {
			let start = match current {
				Some(i) if i < count => (i + count - 1) % count,
				_ => count - 1,
			};
			(0..count).map(|step| (start + count - step) % count).find(|&i| enabled(i))
		}
	}
}

/// Optional status flags for a tab ear (unsaved changes and disabled state).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct TabBadge {
	pub dirty: bool,
	pub disabled: bool,
}

/// Centered indicator dot bounds placed near the right edge of `ear.label`.
pub fn dirty_dot_bounds(ear: &TabEar, diameter: f32) -> Bounds {
	let d = if diameter.is_finite() && diameter > 0. {
		diameter.min(ear.label.w.max(0.)).min(ear.label.h.max(0.))
	} else {
		0.
	};
	let pad = 8.0_f32.min(((ear.label.w - d) * 0.5).max(0.));
	let x = (ear.label.right() - pad - d).max(ear.label.x);
	let y = ear.label.y + (ear.label.h - d) * 0.5;
	area(x, y, d, d)
}

/// Paint a 6×6 unsaved-changes indicator dot inside `ear.label` using caller-supplied `color`.
#[cfg(feature = "expressive")]
pub fn paint_dirty_dot(canvas: &mut crate::software::Canvas<'_>, ear: &TabEar, color: u32) {
	let dot = dirty_dot_bounds(ear, 6.);
	if dot.w > 0. && dot.h > 0. {
		let r = dot.w * 0.5;
		canvas.rect_radii_alpha(dot, [r; 4], color, 1., 0.);
	}
}

/// Visual state for an inactive tab ear.
#[cfg(feature = "expressive")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TabState {
	#[default]
	Ready,
	Hover,
	Pressed,
}

/// Caller-supplied RGB colors (`0x00RRGGBB`) for [`paint_frame`] and per-pass helpers.
#[cfg(feature = "expressive")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabSheetColors {
	pub sheet_bg: u32,
	pub sheet_edge: u32,
	pub inactive_bg: u32,
	pub inactive_hover_bg: u32,
	pub inactive_pressed_bg: u32,
	pub inactive_edge: u32,
	pub inactive_hover_edge: u32,
	pub accent: Option<u32>,
}

/// Pass 1: paint one inactive tab ear recessed behind the sheet's top border.
#[cfg(feature = "expressive")]
pub fn paint_inactive_ear(
	canvas: &mut crate::software::Canvas<'_>,
	layout: &TabSheetLayout,
	ear: &TabEar,
	state: TabState,
	colors: &TabSheetColors,
) {
	if ear.active {
		return;
	}
	let (bg, edge) = match state {
		TabState::Ready => (colors.inactive_bg, colors.inactive_edge),
		TabState::Hover => (colors.inactive_hover_bg, colors.inactive_hover_edge),
		TabState::Pressed => (colors.inactive_pressed_bg, colors.inactive_hover_edge),
	};
	canvas.rect_radii_alpha(ear.visual, ear.radii, bg, 1., 0.);
	if layout.spec().border_width > 0. {
		canvas.rect_radii_alpha(ear.visual, ear.radii, edge, 1., layout.spec().border_width);
	}
}

/// Pass 2: paint the connected content sheet body.
#[cfg(feature = "expressive")]
pub fn paint_sheet(canvas: &mut crate::software::Canvas<'_>, layout: &TabSheetLayout, colors: &TabSheetColors) {
	canvas.rect_radii_alpha(layout.sheet(), layout.sheet_radii(), colors.sheet_bg, 1., 0.);
	if layout.spec().border_width > 0. {
		canvas.rect_radii_alpha(
			layout.sheet(),
			layout.sheet_radii(),
			colors.sheet_edge,
			1.,
			layout.spec().border_width,
		);
	}
}

/// Pass 3: paint the active tab ear, seamless horizontal-border bridge, and optional accent bar.
#[cfg(feature = "expressive")]
pub fn paint_active_ear(canvas: &mut crate::software::Canvas<'_>, layout: &TabSheetLayout, colors: &TabSheetColors) {
	let Some(ear) = layout.active_ear() else {
		return;
	};
	canvas.rect_radii_alpha(ear.visual, ear.radii, colors.sheet_bg, 1., 0.);
	if layout.spec().border_width > 0. {
		canvas.rect_radii_alpha(ear.visual, ear.radii, colors.sheet_edge, 1., layout.spec().border_width);
	}
	if let Some(bridge) = layout.seam_bridge() {
		canvas.rect_radii_alpha(bridge, [0.; 4], colors.sheet_bg, 1., 0.);
	}
	if let (Some(accent_color), Some(bar)) = (colors.accent, layout.accent_bar()) {
		let r = bar.h * 0.5;
		canvas.rect_radii_alpha(bar, [r; 4], accent_color, 1., 0.);
	}
}

/// Paint all three layers (inactive ears -> sheet -> active ear + seam bridge + accent bar).
/// Draw tab labels and focus rings using [`TabEar::label`] and [`TabEar::visual`] afterwards.
#[cfg(feature = "expressive")]
pub fn paint_frame(canvas: &mut crate::software::Canvas<'_>, layout: &TabSheetLayout, states: &[TabState], colors: &TabSheetColors) {
	for ear in layout.ears() {
		if !ear.active {
			let state = states.get(ear.index).copied().unwrap_or_default();
			paint_inactive_ear(canvas, layout, ear, state, colors);
		}
	}
	paint_sheet(canvas, layout, colors);
	paint_active_ear(canvas, layout, colors);
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn corner_flattening_and_invalid_inputs() {
		let b = area(10., 20., 400., 300.);
		let spec = TabSheetSpec::default();
		assert!(TabSheetLayout::compute(b, 0, None, spec).is_none());
		assert!(TabSheetLayout::compute(b, 3, Some(3), spec).is_none());
		assert!(TabSheetLayout::compute(area(0., 0., 200., spec.tab_height), 2, Some(0), spec).is_none());
		assert!(TabSheetLayout::compute_snapped(b, 3, Some(0), spec, 0.).is_none());
		assert!(TabSheetLayout::compute_snapped(b, 3, Some(0), spec, f32::NAN).is_none());

		let first = TabSheetLayout::compute(b, 4, Some(0), spec).unwrap();
		assert_eq!(first.sheet_radii(), [0., 8., 10., 10.]);
		assert!(first.seam_bridge().is_some());
		assert!(first.accent_bar().is_some());

		let mid = TabSheetLayout::compute(b, 4, Some(1), spec).unwrap();
		assert_eq!(mid.sheet_radii(), [8., 8., 10., 10.]);

		let last = TabSheetLayout::compute(b, 4, Some(3), spec).unwrap();
		assert_eq!(last.sheet_radii(), [8., 0., 10., 10.]);

		let none = TabSheetLayout::compute(b, 4, None, spec).unwrap();
		assert_eq!(none.sheet_radii(), [8., 8., 10., 10.]);
		assert!(none.seam_bridge().is_none());
		assert!(none.accent_bar().is_none());

		let narrow = TabSheetLayout::compute(area(0., 0., 120., 200.), 4, Some(0), spec).unwrap();
		assert!(narrow.overflow());
		assert!(!first.overflow());
	}

	#[test]
	fn snapped_shared_edges_align_across_fractional_scales() {
		let b = area(12.3, 10.7, 390., 240.);
		let spec = TabSheetSpec::default();
		for scale in [1., 1.25, 1.5, 1.75, 2.] {
			let layout = TabSheetLayout::compute_snapped(b, 3, Some(1), spec, scale).unwrap();
			let ears = layout.ears();
			for w in ears.windows(2) {
				assert_eq!(w[0].hit.right(), w[1].hit.x, "shared hit edge drift at scale {scale}");
			}
			assert_eq!(ears[0].hit.x, layout.sheet().x);
			assert_eq!(ears[2].hit.right(), layout.sheet().right());
			let active = layout.active_ear().unwrap();
			assert_eq!(active.visual.bottom(), layout.sheet().y + spec.border_width);
		}
	}

	#[cfg(feature = "expressive")]
	#[test]
	fn paint_frame_erases_active_seam_and_matches_partial_repaint() {
		use crate::{
			software::{Canvas, Fonts},
			standard::Surface,
		};
		let bg = 0x10141c;
		let colors = TabSheetColors {
			sheet_bg: 0x222a38,
			sheet_edge: 0x5c7c98,
			inactive_bg: 0x181f2b,
			inactive_hover_bg: 0x263042,
			inactive_pressed_bg: 0x303c52,
			inactive_edge: 0x424c5c,
			inactive_hover_edge: 0x587088,
			accent: Some(0x6fe4cc),
		};
		let b = area(8., 8., 240., 120.);
		let spec = TabSheetSpec::default();
		let mut fonts = Fonts::empty();

		// Tab 0 active: outer top-left sheet corner stays sharp (filled with sheet_edge/sheet_bg),
		// and active ear -> sheet junction is seamlessly sheet_bg (no horizontal border line).
		let layout0 = TabSheetLayout::compute_snapped(b, 3, Some(0), spec, 1.).unwrap();
		let mut pixels = vec![bg; 256 * 140];
		{
			let mut c = Canvas::new(&mut pixels, 256, 1., &mut fonts).unwrap();
			paint_frame(&mut c, &layout0, &[TabState::Ready; 3], &colors);
		}
		let seam_y = layout0.sheet().y as usize;
		let active_mid_x = (layout0.active_ear().unwrap().visual.x + 40.) as usize;
		assert_eq!(
			pixels[seam_y * 256 + active_mid_x],
			colors.sheet_bg,
			"active ear seam must be erased to sheet_bg"
		);
		let inactive_mid_x = (layout0.ears()[1].visual.x + 40.) as usize;
		assert_eq!(
			pixels[seam_y * 256 + inactive_mid_x],
			colors.sheet_edge,
			"inactive ear must stay separated by sheet_edge"
		);

		// Partial scissor repaint matches full render byte-for-byte across fractional DPI scales.
		for scale in [1.0_f32, 1.25, 1.5, 2.] {
			let w = (256. * scale).ceil() as usize;
			let h = (140. * scale).ceil() as usize;
			let layout = TabSheetLayout::compute_snapped(b, 3, Some(1), spec, scale).unwrap();
			let mut full = vec![bg; w * h];
			let mut partial = full.clone();
			{
				let mut c = Canvas::new(&mut full, w, scale, &mut fonts).unwrap();
				paint_frame(&mut c, &layout, &[TabState::Hover, TabState::Ready, TabState::Pressed], &colors);
			}
			let clip = area(80., 30., 100., 40.);
			{
				let mut c = Canvas::new(&mut partial, w, scale, &mut fonts).unwrap();
				c.clipped(clip, |c| {
					paint_frame(c, &layout, &[TabState::Hover, TabState::Ready, TabState::Pressed], &colors);
				})
				.unwrap();
			}
			let l = (clip.x * scale).round() as usize;
			let t = (clip.y * scale).round() as usize;
			let r = (clip.right() * scale).round() as usize;
			let bt = (clip.bottom() * scale).round() as usize;
			for y in t..bt.min(h) {
				for x in l..r.min(w) {
					assert_eq!(partial[y * w + x], full[y * w + x], "scale {scale} mismatch at ({x},{y})");
				}
			}
			assert_eq!(partial[0], bg);
		}
	}

	#[test]
	fn navigate_skips_disabled_and_wraps() {
		let en = |i: usize| matches!(i, 1 | 3);
		assert_eq!(navigate(0, None, TabNav::First, en), None);
		assert_eq!(navigate(4, None, TabNav::First, |_| false), None);
		assert_eq!(navigate(4, None, TabNav::First, en), Some(1));
		assert_eq!(navigate(4, None, TabNav::Last, en), Some(3));
		assert_eq!(navigate(4, None, TabNav::Next, en), Some(1));
		assert_eq!(navigate(4, None, TabNav::Prev, en), Some(3));
		assert_eq!(navigate(4, Some(1), TabNav::Next, en), Some(3));
		assert_eq!(navigate(4, Some(3), TabNav::Next, en), Some(1));
		assert_eq!(navigate(4, Some(1), TabNav::Prev, en), Some(3));
		assert_eq!(navigate(4, Some(3), TabNav::Prev, en), Some(1));
		assert_eq!(navigate(4, Some(2), TabNav::Next, en), Some(3));

		let layout = TabSheetLayout::compute(area(0., 0., 300., 160.), 3, Some(0), TabSheetSpec::default()).unwrap();
		let dot = dirty_dot_bounds(&layout.ears()[0], 6.);
		assert_eq!(dot.w, 6.);
		assert_eq!(dot.h, 6.);
		assert!(dot.right() <= layout.ears()[0].label.right());
		assert!(dot.x >= layout.ears()[0].label.x);
	}
}
