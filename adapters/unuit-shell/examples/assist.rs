//! Local notification preferences. No network, system registration or disk access.
use unuit::layout::Track;
use unuit_shell::{self as native, Event, Options, Response};
use unuit_ui::{dialog::Dialog, software::Fonts, *};
use winit::{
	dpi::LogicalSize,
	keyboard::{KeyCode, ModifiersState as M},
};
const SAVE: u32 = 3;
fn apply(f: &mut Form<u32>, key: Option<Chord>) {
	let result = f.assign(SAVE, key, |_, next| {
		if next.is_some_and(|chord| chord.code() == Some(KeyCode::F1)) {
			Err("F1 はヘルプ用です。別のキーを選んでください。")
		} else {
			Ok(())
		}
	});
	if let Err(err) = result {
		f.cancel_recording();
		f.notice(
			Severity::Warning,
			match err {
				AssignError::Host(reason) => reason,
				AssignError::Local(ShortcutError::Duplicate(_)) => {
					"Ctrl+F は本人 ID 欄への移動に使用中です。F8 など別のキーを選んでください。"
				}
				_ => "このキーは入力操作に使用中です。別のキーを選んでください。",
			},
		);
		return;
	}
	let label = f.binding(SAVE).map(|c| format!("設定を確認   {c}")).unwrap_or("設定を確認".into());
	f.set_action_label(SAVE, label);
	f.notice(Severity::Success, "この画面のキー割り当てを変更しました。");
}
fn main() -> native::Result<()> {
	let mut fonts = Fonts::system()?;
	fonts.tabular_digits(true);
	let level = Number::new(0, 100, 1, 50, Unit::new("%", 1, 0).unwrap()).unwrap().message("0–100");
	let mut f = Form::new([
		Input::new(1, "自分のユーザー ID")
			.description("自分のプロフィールからコピーした数字")
			.placeholder("例  123456")
			.required("ID を入力してください")
			.rule(|s| {
				if s.bytes().all(|c| c.is_ascii_digit()) {
					Ok(())
				} else {
					Err("半角数字だけで入力してください")
				}
			})
			.history(16)
			.build()
			.span(2),
		Input::new(2, "通知の見出し")
			.description("通知を見分けるための名前")
			.initial(Editor::new("ボイスチャンネル".into()).unwrap())
			.build()
			.span(2),
		Control::table(
			10,
			[
				Column::new("通知", 78.).checkbox(),
				Column::new("チャンネル", 196.),
				Column::new("通知音量", 300.).slider(level),
				Column::new("操作", 170.).split_button(),
			],
			[
				Record::new(101, ["true", "ラウンジ", "65", "詳細"]),
				Record::new(102, ["false", "作業部屋", "30", "詳細"]),
				Record::new(103, ["true", "リハーサル", "80", "詳細"]),
				Record::new(104, ["false", "控え室", "0", "詳細"]),
			],
			Some(101),
			4,
		)
		.unwrap()
		.full_row(),
		Action::new(SAVE, "設定を確認   F5").primary().build(),
		Action::new(4, "キーを記録").build(),
		Action::new(5, "割り当てを解除").build(),
		Action::new(6, "既定値に戻す").build(),
	])
	.unwrap();
	f.columns(14., [Track::fill(1); 4]).unwrap();
	f.disable_cell(10, Cell { row: 104, column: 0 }, Some("不可".into())).unwrap();
	f.disable_cell(10, Cell { row: 104, column: 3 }, Some("閲覧権限が必要".into()))
		.unwrap();
	f.disable_cell(10, Cell { row: 104, column: 2 }, Some("設定できません".into()))
		.unwrap();
	f.help(
		1,
		"本人の ID を入力します。サーバーやチャンネルの ID とは別です。",
		"自分のプロフィールからユーザー ID をコピーし、数字だけを貼り付けます。Ctrl+F でこの欄に戻れます。",
	);
	f.help(
		2,
		"通知の先頭に表示する見出しです。",
		"通知が届いたときに見分けやすい短い名前にします。",
	);
	f.help(
		10,
		"左端で通知の有無を切り替えます。音量はつまみか F2 で調整できます。",
		"左右で列、上下で行を移動。Space で通知を切替。詳細の右端または Alt+↓ で操作を表示します。",
	);
	f.help(
		3,
		"入力内容を確認します。",
		"この例はメモリー内で動作し、外部との通信や設定の保存は行いません。",
	);
	for k in 4..=6 {
		f.help(
			k,
			"「設定を確認」のキー割り当てを変更できます。",
			"修飾キーと通常キーを組み合わせられます。Esc で記録を中止。Ctrl+F は本人 ID 欄への移動に使用中です。",
		);
	}
	f.notice(Severity::Info, "動作見本   /   通信・保存は行いません。");
	f.shortcut(1, None, Command::Focus, Some(Chord::physical(KeyCode::KeyF, M::CONTROL)))
		.unwrap();
	f.shortcut(SAVE, None, Command::Activate, Some(Chord::physical(KeyCode::F5, M::empty())))
		.unwrap();
	f.focus_on(1);
	let mut opts = Options::new("UNUIT - Assist", 680);
	opts.attributes = opts.attributes.with_inner_size(LogicalSize::new(900., 500.));
	native::run_dialogs(opts, &mut f, &mut fonts, |f, host, event| {
		match event {
			Event::CloseRequested => return Response::Exit(()),
			Event::Input(Outcome::Changed(SAVE)) if f.key_candidate().is_none() => {
				println!("cancel");
				f.notice(Severity::Info, "記録を取り消しました。")
			}
			Event::Input(Outcome::Activate(k) | Outcome::Changed(k)) => {
				if k == 10 {
					match f.take_grid_event(10) {
						Some(GridEvent::Edited(c)) => {
							let value = f.cell_value(10, c).unwrap().to_owned();
							println!("edited {c:?} {value}");
							f.notice(Severity::Success, "通知の設定を変更しました。")
						}
						Some(GridEvent::Action(c)) => {
							let name = f.cell_value(10, Cell { row: c.row, column: 1 }).unwrap();
							f.notice(Severity::Info, format!("{name}   /   チャンネル ID  {}", c.row));
							println!("detail {}", c.row)
						}
						Some(GridEvent::Menu(c)) => {
							println!("menu {}", c.row);
							let mut d =
								Form::new([Action::new(20, "音量を 50% に戻す").build(), Action::new(21, "閉じる").build()]).unwrap();
							d.focus_on(21);
							host.open(f, Dialog::new(c.row, "チャンネル操作", d))
						}
						_ => {}
					}
				} else {
					match k {
						SAVE if f.key_candidate().is_some() => {
							let key = f.key_candidate().unwrap().1.clone();
							println!("candidate {key}");
							apply(f, Some(key))
						}
						SAVE if f.recording().is_none() => {
							if f.editing(10).is_some() {
								f.notice(Severity::Warning, "音量の編集を確定または取り消してください。")
							} else if f.check() {
								println!("ok");
								f.notice(Severity::Success, "入力内容を確認しました。")
							} else {
								println!("invalid");
								f.notice(Severity::Error, "ユーザー ID を修正してください。ほかの入力は保持しています。")
							}
						}
						4 => {
							if f.record_key(SAVE, RecordMode::Physical).is_ok() {
								f.notice(Severity::Info, "記録中   /   新しいキーを押してください。Esc で取消。")
							}
						}
						5 => apply(f, None),
						6 => apply(f, f.default_binding(SAVE).cloned()),
						20 | 21 => {
							if let Some(d) = host.close(f)
								&& k == 20
							{
								f.set_cell(10, d.id, 2, "50").unwrap()
							}
						}
						_ => {}
					}
				}
			}
			_ => {}
		}
		Response::Keep
	})?;
	Ok(())
}
