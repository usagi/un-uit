//! Responsive profile editor. All changes are in memory only.
use unuit::layout::Track;
use unuit_shell::{self as native, Event, Options, Response};
use unuit_ui::{dialog::Dialog, software::Fonts, *};
use winit::{
	dpi::LogicalSize,
	keyboard::{Key as W, NamedKey},
};

fn confirm() -> Dialog<&'static str> {
	let mut form = Form::new([
		Action::new("back", "編集に戻る").build(),
		Action::new("accept", "適用する").primary().build(),
	])
	.unwrap();
	form.columns(12., [Track::fixed(150.), Track::fill(1)]).unwrap();
	form.focus_on("back");
	Dialog::new("confirm", "この設定を適用しますか？", form)
}

fn main() -> native::Result<()> {
	let mut fonts = Fonts::system()?;
	fonts.tabular_digits(true);
	if let Some(c) = fonts.missing("配置先名前接続設定編集戻適用確認詳細版表示更新後再起動円¥\\0123456789") {
		return Err(format!("Missing glyph: {c}").into());
	}
	let mut form = Form::build([
		Input::new("name", "プロファイル名")
			.initial(Editor::new("Studio".into()).unwrap())
			.required("名前を入力してください")
			.history(32)
			.description("一覧に表示する名前")
			.build(),
		Input::new("port", "接続ポート")
			.initial(Editor::new("39539".into()).unwrap())
			.history(8)
			.description("1 ～ 65535")
			.rule(|v| {
				if v.parse::<u16>().is_ok_and(|n| n > 0) {
					Ok(())
				} else {
					Err("ポート番号を確認してください")
				}
			})
			.build(),
		Control::list(
			"location",
			[
				Choice::new("a", r"Studio   C:\Library\配信\Profiles\Work\Studio"),
				Choice::new("b", r"Studio   D:\Archive\録画\Profiles\Live\Studio"),
			],
			Some("b"),
			2,
		)?
		.middle_ellipsis()
		.full_row(),
		Control::checkbox("restart", "更新後に再起動", true),
		Action::new("review", "設定を確認").primary().build(),
	])?;
	form.columns(
		16.,
		[
			Track {
				min: 200.,
				preferred: 320.,
				max: f32::INFINITY,
				grow: 2,
			},
			Track {
				min: 156.,
				preferred: 180.,
				max: 240.,
				grow: 1,
			},
		],
	)
	.unwrap();
	form.focus_on("name");
	let mut options = Options::new("UNUIT - Profiles and dialogs", 300);
	options.attributes = options.attributes.with_inner_size(LogicalSize::new(640., 310.));
	let result = native::run_dialogs(options, &mut form, &mut fonts, |root, host, event| {
		let cancel =
			matches!(&event, Event::CloseRequested) || matches!(&event,Event::Shortcut(k,_) if k.logical_key==W::Named(NamedKey::Escape));
		if host.top().is_some() {
			if cancel || matches!(event, Event::Input(Outcome::Activate("back"))) {
				host.close(root);
				println!("restored={:?}", root.focus());
			} else if matches!(event, Event::Input(Outcome::Activate("accept"))) {
				return Response::Exit("applied");
			}
		} else if cancel {
			return Response::Exit("cancelled");
		} else if let Event::Input(out) = event {
			println!("{out:?}");
			match out {
				Outcome::Activate("review") if root.check() => host.open(root, confirm()),
				Outcome::Submit(_) => {
					root.tab(false);
				}
				_ => {}
			}
		}
		Response::Keep
	})?;
	println!(
		"result={:?} location={:?} frames={}",
		result.value,
		form.selected("location"),
		result.frames
	);
	Ok(())
}
