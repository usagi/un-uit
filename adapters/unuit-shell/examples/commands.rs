//! In-memory console. No device, disk or network operations.
use unuit_shell::{self as native, Event, Options, Response};
use unuit_ui::{
	commands::{Catalog, Entry, State},
	palette::Palette,
	settings::{Apply, Change, Setting, Settings},
	software::Fonts,
	workspace::Workspace,
	*,
};
use winit::{
	dpi::LogicalSize,
	keyboard::{Key as W, KeyCode, ModifiersState as M, NamedKey as N},
};
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Op {
	Open(u32),
	Mute,
	Configure(u32),
	Check,
}
struct Draft {
	alert: bool,
	name: String,
	delay: i64,
}
impl Draft {
	fn dialog(&self) -> (Settings<u32>, dialog::Dialog<u32>) {
		let (s, mut d) = Settings::dialog(
			40,
			"通知の設定",
			[
				Setting::new(Control::checkbox(41, "通知を受け取る", self.alert).full_row(), Apply::Save)
					.help("通知のオン・オフは保存後に反映します", "オフでも通知名と待機時間は保持します。"),
				Setting::new(
					Input::new(42, "通知名")
						.description("通知の見出しに使います")
						.initial(Editor::new(self.name.clone()).unwrap())
						.history(16)
						.required("通知名を入力してください")
						.build()
						.full_row(),
					Apply::Save,
				)
				.when(41, true)
				.help("保存後の通知に表示します", "空白だけの名前は保存できません。"),
				Setting::new(
					Control::number(
						43,
						"待機時間   /   次回起動時",
						Number::new(1, 60, 1, self.delay, Unit::new("秒", 1, 0).unwrap()).unwrap(),
					)
					.full_row(),
					Apply::Restart,
				)
				.when(41, true)
				.help("待機時間は次回起動時に反映します", "1 秒から 60 秒まで、整数で入力してください。"),
			],
			Action::new(44, "保存"),
			Action::new(45, "キャンセル"),
		)
		.unwrap();
		d.form.columns(12., [unuit::layout::Track::fill(1); 2]).unwrap();
		(s, d)
	}
}
fn main() -> native::Result<()> {
	let mut fonts = Fonts::system()?;
	let mut draft = Draft {
		alert: true,
		name: "配信準備".into(),
		delay: 15,
	};
	let mut catalog = Catalog::new([
		Entry::new(1, "作業用を開く    /    v2.4", Op::Open(101))
			.aliases("open 作業 studio")
			.shortcut(Chord::physical(KeyCode::F5, M::empty()))
			.help("配置番号 101 のみが対象です。"),
		Entry::new(2, "配信用を開く    /    v2.3", Op::Open(102))
			.aliases("open 配信 live")
			.help("配置番号 102 のみが対象です。"),
		Entry::new(3, "一時消音", Op::Mute)
			.aliases("mute 音 消す")
			.help("もう一度実行すると消音を解除します。")
			.shortcut(Chord::physical(KeyCode::F7, M::empty())),
		Entry::new(4, "通知の設定…", Op::Configure(41))
			.aliases("settings 通知名")
			.help("通知名と待機時間を編集します。Esc で取り消せます。")
			.shortcut(Chord::physical(KeyCode::F8, M::empty())),
		Entry::new(5, "更新を確認", Op::Check).aliases("update"),
		Entry::new(6, "待機時間を変更…", Op::Configure(43)).aliases("時間 秒 delay"),
	])
	.unwrap();
	catalog.set(5, State::Running("確認中".into()), None);
	catalog.set(3, State::Ready, Some(false));
	let mut root = Form::new([Input::new(10, "作業メモ")
		.description("パレットや設定を閉じても、編集中のメモは残ります")
		.history(32)
		.build()
		.full_row()])
	.unwrap();
	for e in catalog.entries() {
		if e.id >= 5 {
			e.bind(&mut root).unwrap()
		} else {
			e.install(&mut root).unwrap()
		}
	}
	root.columns(12., [unuit::layout::Track::fill(1); 2]).unwrap();
	root.help(10, "メモはこのウィンドウでのみ保持します", "Ctrl+Z で入力を取り消せます。");
	root.focus_on(10);
	root.notice(Severity::Info, "F10   メニュー      /      Ctrl + Shift + P   コマンド検索");
	let search = Entry::new(22, "コマンド検索", ()).shortcut(Chord::physical(KeyCode::KeyP, M::CONTROL | M::SHIFT));
	search.bind(&mut root).unwrap();
	let mut w = Workspace::default();
	w.toolbar([
		catalog.menu(&root, Action::new(20, "配置"), 92., &[1, 2, 5]).unwrap(),
		catalog.menu(&root, Action::new(21, "通知"), 92., &[3, 4, 6]).unwrap(),
		workspace::Tool::new(search.action(&root), 245., 1).unwrap().pinned(),
	])
	.unwrap();
	let mut workspace = Some(w);
	let mut opts = Options::new("UNUIT - Commands", 480)
		.modal_shortcuts(|id, key, mods| id == 30 && mods.is_empty() && matches!(key, W::Named(N::ArrowUp | N::ArrowDown)));
	opts.attributes = opts.attributes.with_inner_size(LogicalSize::new(690., 570.));
	let mut palette = None::<Palette<u32, Op>>;
	let mut settings = None::<Settings<u32>>;
	native::run_dialogs(opts, &mut root, &mut fonts, |root, host, event| {
		let id = match event {
			Event::Ready(_) => {
				host.install(workspace.take().unwrap());
				return Response::Redraw;
			}
			Event::CloseRequested => return Response::Exit(()),
			Event::Shortcut(key, _) if key.logical_key == W::Named(N::Escape) && host.depth() > 0 => {
				host.close(root);
				palette = None;
				settings = None;
				return Response::Redraw;
			}
			Event::Shortcut(key, mods) if mods.is_empty() && palette.is_some() => {
				if let W::Named(n) = key.logical_key
					&& palette.as_ref().unwrap().navigate(host.top_form_mut().unwrap(), n)
				{
					return Response::Redraw;
				}
				return Response::Keep;
			}

			Event::Input(out) if host.depth() > 0 => {
				let f = host.top_form_mut().unwrap();
				if let Some(p) = &mut palette {
					match p.input(&catalog, root, f, out) {
						Ok(None) => return Response::Keep,
						Err(_) => {
							f.notice(Severity::Warning, "操作できません。候補を確認してください");
							return Response::Redraw;
						}
						Ok(Some(id)) => {
							palette = None;
							host.close(root);
							id
						}
					}
				} else {
					match settings.as_ref().unwrap().input(f, out) {
						Change::Save => {
							draft.alert = f.checked(41).unwrap();
							if draft.alert {
								draft.name = f.field(42).unwrap().value().to_owned();
								draft.delay = f.number(43).unwrap().value();
							}
							root.notice(
								Severity::Success,
								if draft.alert {
									format!("保存しました   /   {}    {} 秒", draft.name, draft.delay)
								} else {
									String::from("保存しました   /   通知オフ")
								},
							);
						}
						Change::Cancel => {}
						_ => return Response::Keep,
					}
					host.close(root);
					settings = None;
					return Response::Redraw;
				}
			}
			Event::Input(Outcome::Activate(k)) => k,
			_ => return Response::Keep,
		};
		if id == 22 {
			let (p, d) = Palette::open(
				&catalog,
				root,
				"コマンド検索",
				Input::new(30, "操作名またはキーワード")
					.description("↑ ↓ で選択    /    Enter で実行    /    Esc で入力解除・戻る")
					.history(16),
				31,
				Action::new(32, "実行").primary(),
			)
			.unwrap();
			host.open(root, d);
			palette = Some(p);
			return Response::Redraw;
		}
		let Ok(&op) = catalog.resolve(id, |op| !matches!(op,Op::Open(k) if ![101,102].contains(k))) else {
			return Response::Keep;
		};
		println!("action {op:?}");
		match op {
			Op::Open(k) => root.notice(Severity::Success, format!("配置 {k} を選択しました")),
			Op::Mute => {
				let on = catalog.get(id).unwrap().checked != Some(true);
				catalog.set(id, State::Ready, Some(on));
				catalog.sync(root);
				host.workspace_mut().unwrap().sync_menu(root, &catalog);
				root.notice(Severity::Info, if on { "消音中" } else { "消音を解除しました" });
			}
			Op::Configure(target) => {
				let (s, mut d) = draft.dialog();
				if !d.form.focus_on(target) {
					d.form.notice(Severity::Info, "通知を有効にすると変更できます");
				}
				settings = Some(s);
				host.open(root, d);
			}
			Op::Check => {}
		}
		Response::Redraw
	})?;
	Ok(())
}
