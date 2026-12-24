//! Pass a primary font path and optional fallback font paths.
use unuit_shell::{self as native, Event, Options, Response};
use unuit_ui::{
	software::{FontArc, Fonts},
	*,
};
fn main() -> native::Result<()> {
	let load = |path| -> native::Result<FontArc> { Ok(FontArc::try_from_vec(std::fs::read(path)?)?) };
	let mut paths = std::env::args_os().skip(1).peekable();
	let probe = paths.peek().is_some_and(|arg| arg == "--probe");
	if probe {
		paths.next();
	}
	let mut fonts = Fonts::new(load(paths.next().ok_or("Pass a font path")?)?);
	for path in paths {
		fonts.add_fallback(load(path)?);
	}
	let [run, edit] = Control::compound(
		Action::new("apply", "Apply").primary(),
		Action::new("edit", "Edit name").height(28.),
	);
	let mut form = Form::new([
		Input::new("name", "Profile name")
			.description("A local display name")
			.required("Enter a name")
			.errors("Use a single line", "Clipboard unavailable")
			.history(16)
			.build(),
		Control::list(
			"mode",
			[
				Choice::new("a", "Standard"),
				Choice::new("b", "Compact"),
				Choice::new("c", "Detailed"),
			],
			Some("a"),
			2,
		)
		.unwrap(),
		Control::checkbox("restart", "Restart afterwards", true),
		run,
		edit,
	])
	.unwrap();
	form.focus_on("name");
	let mut options = Options::new("UNUIT - Profiles", 360);
	if probe {
		options.attributes = options.attributes.with_active(false);
		options.presented = Some(|n| println!("present={n}"));
	}
	let result = native::run(options, &mut form, &mut fonts, |form, event| {
		match event {
			Event::Ready(wake) if probe => {
				std::thread::spawn(move || {
					std::thread::sleep(std::time::Duration::from_secs(2));
					wake.wake();
				});
			}
			Event::Refresh if probe => return Response::Exit("probe"),
			Event::Input(out) => {
				println!("{out:?}");
				match out {
					Outcome::Activate("apply") if form.check() => return Response::Exit("applied"),
					Outcome::Activate("edit") => {
						form.focus_on("name");
					}
					Outcome::Submit("name") => {
						form.tab(false);
					}
					_ => {}
				}
			}
			Event::CloseRequested => return Response::Exit("cancelled"),
			Event::Rejected(error) => eprintln!("Input rejected: {error:?}"),
			_ => {}
		}
		Response::Keep
	})?;
	println!("result={:?} frames={}", result.value, result.frames);
	Ok(())
}
