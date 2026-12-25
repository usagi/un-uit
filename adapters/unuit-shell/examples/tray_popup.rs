//! Minimal resident tray-popup window example.
//!
//! Demonstrates starting hidden (`with_visible(false)`), auto-hiding on blur
//! (`hide_on_blur(true)`), receiving `&winit::window::Window` safely via
//! `on_window_created`, and toggling visibility from a background trigger using
//! `Wake::{show, show_at, hide, is_visible}`.
//!
//! On Windows you can also set `WindowAttributesExtWindows::with_skip_taskbar(true)`
//! on `options.attributes` (or apply `WS_EX_TOOLWINDOW` inside `on_window_created`).
//!
//! Wayland contract: `xdg_toplevel` has no `set_visible(false)`, so `unuit-shell`
//! hides by destroying the native surface and recreates it on `show()` /
//! `show_at()` while keeping the event loop resident. Therefore:
//! - `on_window_created` fires again on every Wayland recreate.
//! - Top-level placement in `show_at()` is compositor-managed on Wayland.
//!
//! Pass a primary font path and optional fallback font paths.
use unuit_shell::{self as native, Event, Options, Response};
use unuit_ui::{
	software::{FontArc, Fonts},
	*,
};

fn main() -> native::Result<()> {
	let load = |path| -> native::Result<FontArc> { Ok(FontArc::try_from_vec(std::fs::read(path)?)?) };
	let mut paths = std::env::args_os().skip(1);
	let mut fonts = Fonts::new(load(paths.next().ok_or("Pass a font path")?)?);
	for path in paths {
		fonts.add_fallback(load(path)?);
	}
	let [hide_btn, quit_btn] = Control::compound(Action::new("hide", "Hide popup"), Action::new("quit", "Quit").primary());
	let mut form = Form::new([
		Control::checkbox("auto_hide", "Hide automatically when focus leaves", true),
		hide_btn,
		quit_btn,
	])
	.unwrap();

	let mut options = Options::new("UNUIT - Tray Popup", 300)
		.hide_on_blur(true)
		.on_window_created(|window| {
			// Apply OS-specific window styling safely here (e.g. via HasWindowHandle).
			// On Wayland this hook runs again each time the surface is recreated.
			let _ = window.inner_size();
		});
	options.attributes = options.attributes.with_visible(false);

	let mut wake_handle = None;
	let result = native::run(options, &mut form, &mut fonts, |_, event| {
		match event {
			Event::Ready(wake) => {
				wake_handle = Some(wake.clone());
				// In a real tray app, call wake.show() / wake.show_at((x, y)) from the tray handler.
				let _ = wake.is_visible();
				let _ = wake.show_at((160, 120));
			}
			Event::Input(Outcome::Activate("hide")) => {
				if let Some(wake) = &wake_handle {
					wake.hide();
				}
			}
			Event::Input(Outcome::Activate("quit")) | Event::CloseRequested => {
				return Response::Exit("quit");
			}
			_ => {}
		}
		Response::Keep
	})?;
	println!("result={:?} frames={}", result.value, result.frames);
	Ok(())
}
