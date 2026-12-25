//! Connected folder-tab `Workspace` example with custom `TabSheetSpec`,
//! dirty indicators, disabled tabs with reasons, fractional DPI snapping,
//! and `2.3.0` observation/fallible window hooks.
//!
//! Run with:
//! `cargo run --locked --manifest-path adapters/unuit-shell/Cargo.toml --example folder_tabs --features desktop`
use unuit_shell::{self as native, Event, Options, Response};
use unuit_ui::{
	Form, Input, Outcome,
	software::Fonts,
	tab_sheet::TabSheetSpec,
	workspace::{TabStyle, Workspace},
};

const TAB_GENERAL: u32 = 100;
const TAB_AUDIO: u32 = 101;
const TAB_LOCKED: u32 = 102;

fn main() -> native::Result<()> {
	let mut fonts = Fonts::system()?;
	let mut root = Form::declare([
		Input::new(1u32, "Device").description("Primary output device"),
		Input::new(2, "Profile").placeholder("Default"),
	])
	.unwrap();
	let audio = Form::declare([Input::new(3, "Sample rate").placeholder("48000")]).unwrap();
	let locked = Form::declare([Input::new(4, "Admin key")]).unwrap();

	let spec = TabSheetSpec {
		tab_height: 40.5,
		ear_recess: 4.0,
		ear_inset: 2.0,
		ear_radius: 8.0,
		active_ear_radius: 9.0,
		sheet_top_radius: 8.0,
		sheet_bottom_radius: 10.0,
		border_width: 1.0,
		accent_height: 2.5,
		accent_inset: 12.0,
		min_tab_width: 48.0,
	};

	let mut ws = Workspace::new(TAB_GENERAL, "General")
		.with_tab_style(TabStyle::Folder)
		.with_tab_sheet_spec(spec);
	ws.add_tab(TAB_AUDIO, "Audio", audio).unwrap();
	ws.add_tab(TAB_LOCKED, "Locked", locked).unwrap();
	ws.set_tab_dirty(TAB_GENERAL, true);
	ws.set_tab_disabled(TAB_LOCKED, Some("Requires unlock"));

	let options = Options::new("UNUIT - Folder Tabs", 420)
		.try_on_window_created(|window| {
			let _ = window.inner_size();
			Ok(())
		})
		.on_visibility_changed(|visible| {
			println!("visible={visible}");
		});

	let mut installed = false;
	native::run_dialogs(options, &mut root, &mut fonts, |form, host, event| {
		if !installed {
			host.install(std::mem::take(&mut ws));
			installed = true;
		}
		match event {
			Event::CloseRequested => return Response::Exit(()),
			Event::Input(Outcome::Changed(_)) => {
				if let Some(w) = host.workspace_mut()
					&& let Some(tab) = w.active_tab()
				{
					w.set_tab_dirty(tab, true);
					let _ = form.check();
				}
			}
			_ => {}
		}
		Response::Keep
	})?;
	Ok(())
}
