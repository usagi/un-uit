//! In-memory library. Press F2 to expand/collapse the candidate's details.
use unuit_shell::{self as native, Event, Options, Response};
use unuit_ui::{software::Fonts, *};
use winit::{
	dpi::LogicalSize,
	keyboard::{Key as W, NamedKey},
};

const LIBRARY: u32 = 1;
fn label(id: u32, expanded: bool) -> String {
	let collection = match id % 3 {
		0 => "配信",
		1 => "収録",
		_ => "編集",
	};
	let note = if expanded {
		"\nこの配置には未保存の変更があります。更新を開始する前に、編集中のプロファイルを保存してください。"
	} else {
		""
	};
	format!("Studio   /   {collection}  {id:04}\nD:\\Library\\制作環境\\Projects\\{collection}\\Profiles\\Studio-{id:04}\\bin{note}")
}
fn main() -> native::Result<()> {
	let mut fonts = Fonts::system()?;
	fonts.tabular_digits(true);
	let mut expanded = [false; 1000];
	expanded[3] = true;
	let mut form = Form::new([
		Input::new(0, "配置の検索")
			.placeholder("名前、番号、パス")
			.description("↑ ↓ で移動、Enter で選択、F2 で詳細を切り替えます。")
			.build(),
		Control::variable_list(
			LIBRARY,
			(0..1000).map(|i| Choice::new(i, label(i, expanded[i as usize]))),
			Some(2),
			ListSize::new(358., 48., 154.).unwrap(),
		)
		.unwrap()
		.middle_ellipsis(),
		Action::new(2, "選択した配置を確認").primary().build(),
	])
	.unwrap();
	form.auto_text(3);
	form.focus_on(LIBRARY);
	let mut options = Options::new("UNUIT - Library", 300);
	options.attributes = options.attributes.with_inner_size(LogicalSize::new(680., 556.));
	native::run_dialogs(options, &mut form, &mut fonts, |form, host, event| {
		if host.top().is_some() {
			if matches!(event, Event::CloseRequested | Event::Input(Outcome::Activate(3)))
				|| matches!(event,Event::Shortcut(k,_) if k.logical_key==W::Named(NamedKey::Escape))
			{
				host.close(form);
			}
			return Response::Keep;
		}
		match event {
			Event::CloseRequested => return Response::Exit(()),
			Event::Input(Outcome::Changed(0)) => {
				let query = form.field(0).unwrap().value().to_lowercase();
				let items = (0..1000)
					.map(|i| Choice::new(i, label(i, expanded[i as usize])))
					.filter(|o| o.label.to_lowercase().contains(&query));
				form.replace_choices(LIBRARY, items).unwrap();
				form.set_enabled(2, form.selected(LIBRARY).is_some());
			}
			Event::Shortcut(key, _) if key.logical_key == W::Named(NamedKey::F2) => {
				if let Some(id) = form.candidate(LIBRARY) {
					let open = &mut expanded[id as usize];
					*open = !*open;
					form.set_choice_label(LIBRARY, id, label(id, *open)).unwrap();
					form.reveal_candidate(LIBRARY);
					return Response::Redraw;
				}
			}
			Event::Input(Outcome::Changed(LIBRARY)) => {
				form.set_enabled(2, true);
				println!("selected={:?}", form.selected(LIBRARY));
			}
			Event::Input(Outcome::Activate(2)) => {
				if let Some(id) = form.selected(LIBRARY) {
					let mut detail = Form::new([
						Control::variable_list(
							1,
							[Choice::new(id, label(id, expanded[id as usize])).disabled()],
							None,
							ListSize::new(210., 48., 206.).unwrap(),
						)
						.unwrap(),
						Action::new(3, "戻る").build(),
					])
					.unwrap();
					detail.focus_on(3);
					let mut dialog = dialog::Dialog::new(4, "配置の詳細", detail);
					dialog.width = 570.;
					host.open(form, dialog);
				}
			}
			_ => {}
		}
		Response::Keep
	})?;
	Ok(())
}
