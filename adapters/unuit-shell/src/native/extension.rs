//! Widen an open window to the left or right, for example for a detail pane.
use std::sync::{Arc, Mutex, MutexGuard};
use winit::{
	dpi::{PhysicalPosition, PhysicalSize},
	window::Window,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WindowSide {
	Left,
	Right,
}

/// Extra width at one side of a window. Keep a clone in your model, register it with
/// [`Options::extension`](crate::Options::extension), and read [`Self::side`] when you
/// arrange or draw.
///
/// The opposite edge stays where it is. At a monitor edge the other side is used
/// instead. If neither side has room, the window moves just far enough. A maximized or
/// full-screen window widens once it is restored. Wayland does not let a window place
/// itself, so there it always reports the right side.
///
/// Changes take effect after the current event. From another thread or a timer, also call
/// [`Wake::wake`](crate::Wake::wake).
#[derive(Clone, Debug, Default)]
pub struct WindowExtension(Arc<Mutex<State>>);
#[derive(Debug, Default)]
struct State {
	want: Option<(WindowSide, f32)>,
	applied: Option<Applied>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
struct Applied {
	want: (WindowSide, f32),
	side: WindowSide,
	/// How far the window moved, in physical pixels at `scale`.
	moved: i32,
	scale: f64,
}
impl Applied {
	/// The move and the extra width in physical pixels at another scale.
	fn at(&self, scale: f64) -> (i32, u32) {
		(
			(self.moved as f64 * scale / self.scale).round() as i32,
			physical(self.want.1, scale),
		)
	}
}
fn physical(width: f32, scale: f64) -> u32 {
	(width as f64 * scale).round() as u32
}
impl WindowExtension {
	pub fn new() -> Self {
		Self::default()
	}
	fn state(&self) -> MutexGuard<'_, State> {
		self.0.lock().unwrap_or_else(|e| e.into_inner())
	}
	/// Widen by `width` logical pixels, preferably at `side`. Replaces an earlier extension.
	pub fn open(&self, side: WindowSide, width: f32) {
		self.state().want = (width.is_finite() && width > 0.).then_some((side, width));
	}
	/// Return to the size and position from before, keeping moves and resizes by the user.
	pub fn close(&self) {
		self.state().want = None;
	}
	/// Whether the extension was asked for. It may not be on screen yet.
	pub fn is_open(&self) -> bool {
		self.state().want.is_some()
	}
	/// The side that is widened now.
	pub fn side(&self) -> Option<WindowSide> {
		self.state().applied.map(|a| a.side)
	}
	/// The extra width on screen now, in logical pixels.
	pub fn width(&self) -> f32 {
		self.state().applied.map_or(0., |a| a.want.1)
	}
	/// The window was made anew at its original size.
	pub(crate) fn reset(&self) {
		self.state().applied = None;
	}
	/// Position and size of the window without the extension.
	pub(crate) fn without(&self, position: Option<(i32, i32)>, size: (u32, u32), scale: f64) -> (Option<(i32, i32)>, (u32, u32)) {
		let Some((moved, grown)) = self.state().applied.map(|a| a.at(scale)) else {
			return (position, size);
		};
		(position.map(|(x, y)| (x - moved, y)), (size.0.saturating_sub(grown).max(1), size.1))
	}
	/// Bring the window to the wanted state. True means that the layout changes.
	pub(crate) fn sync(&self, window: &Window) -> bool {
		let mut state = self.state();
		if state.applied.map(|a| a.want) == state.want
			|| window.is_maximized()
			|| window.is_minimized() == Some(true)
			|| window.fullscreen().is_some()
		{
			return false;
		}
		let (scale, inner) = (window.scale_factor(), window.inner_size());
		let (moved, grown) = state.applied.map_or((0, 0), |a| a.at(scale));
		let base = inner.width.saturating_sub(grown).max(1);
		let position = window.outer_position().ok();
		let (mut x, mut width) = (position.map(|p| p.x - moved), base);
		state.applied = state.want.map(|want| {
			let extra = physical(want.1, scale);
			width = base + extra;
			let (side, moved) = match (x, window.current_monitor()) {
				(Some(x), Some(m)) => {
					let frame = window.outer_size().width.saturating_sub(inner.width);
					widen((x, base + frame), extra, want.0, (m.position().x, m.size().width))
				}
				(Some(_), None) if want.0 == WindowSide::Left => (want.0, -(extra as i32)),
				_ => (WindowSide::Right, 0),
			};
			x = x.map(|x| x + moved);
			Applied { want, side, moved, scale }
		});
		if let (Some(p), Some(x)) = (position, x)
			&& p.x != x
		{
			window.set_outer_position(PhysicalPosition::new(x, p.y));
		}
		if width != inner.width {
			let _ = window.request_inner_size(PhysicalSize::new(width, inner.height));
		}
		true
	}
}
/// The side to use and how far to move, for spans of `(left, width)` on one axis.
fn widen(window: (i32, u32), extra: u32, side: WindowSide, monitor: (i32, u32)) -> (WindowSide, i32) {
	use WindowSide::*;
	let [x, w, extra, left, width] = [window.0 as i64, window.1 as i64, extra as i64, monitor.0 as i64, monitor.1 as i64];
	let room = |side| match side {
		Left => x - left,
		Right => left + width - (x + w),
	};
	let other = if side == Left { Right } else { Left };
	let side = if room(side) >= extra || room(side) >= room(other) {
		side
	} else {
		other
	};
	let to = if side == Left { x - extra } else { x };
	let to = if room(side) >= extra {
		to
	} else {
		to.min(left + width - w - extra).max(left)
	};
	(side, (to - x) as i32)
}

#[cfg(test)]
mod tests {
	use super::{WindowSide::*, *};

	#[test]
	fn keeps_the_opposite_edge_and_turns_at_the_monitor_edge() {
		let monitor = (1920, 1000);
		assert_eq!(widen((2400, 300), 200, Left, monitor), (Left, -200));
		assert_eq!(widen((2400, 300), 200, Right, monitor), (Right, 0));
		// 80 pixels at the left, 620 at the right.
		assert_eq!(widen((2000, 300), 200, Left, monitor), (Right, 0));
		// 20 pixels at the right.
		assert_eq!(widen((2600, 300), 200, Right, monitor), (Left, -200));
		// Exactly enough.
		assert_eq!(widen((2120, 300), 200, Left, monitor), (Left, -200));
	}
	#[test]
	fn moves_only_as_far_as_needed_when_no_side_has_room() {
		// 100 at the left, 150 at the right, 200 wanted.
		assert_eq!(widen((100, 750), 200, Left, (0, 1000)), (Right, -50));
		assert_eq!(widen((150, 750), 200, Left, (0, 1000)), (Left, -150));
		// Wider than the monitor: show the left end.
		assert_eq!(widen((40, 900), 200, Right, (0, 1000)), (Right, -40));
	}
	#[test]
	fn the_size_without_the_extension_follows_the_scale() {
		let e = WindowExtension::new();
		e.open(Left, 100.);
		assert!(e.is_open() && e.side().is_none());
		e.state().applied = Some(Applied {
			want: (Left, 100.),
			side: Left,
			moved: -100,
			scale: 1.,
		});
		assert_eq!(e.without(Some((50, 7)), (400, 300), 1.), (Some((150, 7)), (300, 300)));
		assert_eq!(e.without(Some((50, 7)), (800, 600), 2.), (Some((250, 7)), (600, 600)));
		assert_eq!((e.side(), e.width()), (Some(Left), 100.));
		e.open(Right, f32::NAN);
		assert!(!e.is_open());
	}
}
