//! Local preferences. Demonstration only. No credential is read or persisted.
use unuit_shell::{self as native, Event, Options, Response};
use unuit_ui::{
	commands::{Catalog, Entry},
	dialog::Dialog,
	keymap::Keymap,
	palette::Palette,
	settings::{Apply, Setting},
	software::Fonts,
	studio::{Item, Page, Reset, Screen, Source, Studio, Value},
	workspace::Tool,
	*,
};
use winit::{
	dpi::LogicalSize,
	keyboard::{Key as W, KeyCode, ModifiersState as M, NamedKey as N},
};
type Id = u32;
fn item(c: Control<Id>, name: &str) -> Item<Id> {
	Item::new(Setting::new(c.full_row(), Apply::Save), name)
}
fn action(id: Id, name: &str) -> Item<Id> {
	Item::new(Setting::new(Action::new(id, name.to_owned()).build(), Apply::Save), name)
}
fn draw_keys(root: &mut Form<Id>, host: &mut native::Host<Id>, keys: &Keymap<Id>) {
	host.workspace_mut()
		.unwrap()
		.page_mut(root, 103)
		.unwrap()
		.replace_choices(31, keys.choices())
		.unwrap()
}
fn clear_status(root: &mut Form<Id>, host: &mut native::Host<Id>) {
	let w = host.workspace_mut().unwrap();
	for id in [101, 102, 103] {
		w.page_mut(root, id).unwrap().clear_notice();
	}
}
fn main() -> native::Result<()> {
	let mut fonts = Fonts::system()?;
	let commands = Catalog::new([
		Entry::new(51, "15 分消音", ()).shortcut(Chord::physical(KeyCode::F7, M::empty())),
		Entry::new(52, "確認済みにする", ()).shortcut(Chord::physical(KeyCode::F8, M::empty())),
		Entry::new(53, "履歴を開く", ()).shortcut(Chord::physical(KeyCode::F9, M::empty())),
	])
	.unwrap();
	let mut live = Form::new([]).unwrap();
	for e in commands.entries() {
		e.bind(&mut live).unwrap()
	}
	let mut keys = Keymap::new(&live, &commands, |_| unreachable!());
	let pages = [
		Page::new(
			101,
			"通知",
			"音量",
			[
				item(
					Input::new(11, "表示名")
						.initial(Editor::new("作業部屋".into()).unwrap())
						.required("表示名を入力してください")
						.history(16)
						.description("通知の見出しに使います")
						.build(),
					"表示名",
				),
				item(
					Control::number(
						12,
						"通知音量",
						Number::new(0, 100, 1, 50, Unit::new("%", 1, 0).unwrap()).unwrap().slider(),
					),
					"通知音量",
				)
				.aliases("音 サウンド volume")
				.layers(Value::Ticks(50), Some(Value::Ticks(75)), true),
				action(13, "製品既定値に戻す"),
				action(14, "共通設定を継承"),
			],
		),
		Page::new(
			102,
			"収集元",
			"接続",
			[
				item(Control::checkbox(21, "収集元を有効にする", true), "有効化"),
				Item::new(
					Setting::new(
						Input::new(22, "監視対象")
							.description("対象のチャンネル名")
							.history(16)
							.build()
							.full_row(),
						Apply::Restart,
					)
					.when(21, true),
					"監視対象",
				)
				.aliases("VC voice"),
				item(
					Control::secret(23, "接続トークン", "試作用です。実際の秘密情報は入力しないでください。").full_row(),
					"接続トークン",
				)
				.aliases("token 認証"),
				action(24, "差替えを取り消す"),
				action(25, "削除を予約"),
			],
		),
		Page::new(
			103,
			"操作",
			"キー割当",
			[
				item(Control::list(31, keys.choices(), Some(51), 3).unwrap(), "キー割当")
					.aliases("消音 ホットキー ショートカット")
					.transient(),
				item(Action::new(32, "キーを記録").build(), "キーを記録"),
				action(33, "割当を解除"),
				action(34, "既定のキーに戻す"),
			],
		),
	];
	let Screen {
		mut studio,
		mut root,
		mut workspace,
	} = Studio::build(pages, Action::new(91, "変更を保存"), Action::new(92, "すべて取り消す")).unwrap();
	for page in [101, 102, 103] {
		let f = workspace.page_mut(&mut root, page).unwrap();
		f.columns(12., [unuit::layout::Track::fill(1); 2]).unwrap();
		f.notice(
			Severity::Info,
			match page {
				101 => "共通設定から 75 % を継承しています",
				102 => "空欄のままなら保存済みのトークンを維持します",
				_ => "行を選択してからキーを記録できます",
			},
		);
	}
	workspace
		.inactive_mut(103)
		.unwrap()
		.shortcut(32, None, Command::Activate, None)
		.unwrap();
	workspace
		.toolbar([
			Tool::new(Action::new(80, "設定を検索"), 160., 1).unwrap().pinned(),
			Tool::new(Action::new(81, "変更を確認"), 160., 1).unwrap().pinned(),
		])
		.unwrap();
	let mut w = Some(workspace);
	let mut search = None::<Palette<Id, Id>>;
	let mut last_query = String::new();
	let mut pending = None::<(Id, Chord, Id)>;
	let mut options = Options::new("UNUIT - Studio", 550)
		.modal_shortcuts(|id, key, mods| id == 60 && mods.is_empty() && matches!(key, W::Named(N::ArrowUp | N::ArrowDown)));
	options.attributes = options.attributes.with_inner_size(LogicalSize::new(690., 520.));
	native::run_dialogs(options, &mut root, &mut fonts, |root, host, event| {
		let out = match event {
			Event::Ready(_) => {
				host.install(w.take().unwrap());
				return Response::Redraw;
			}
			Event::CloseRequested => return Response::Exit(()),
			Event::Shortcut(k, _) if k.logical_key == W::Named(N::Escape) && host.depth() > 0 => {
				host.close(root);
				search = None;
				if pending.take().is_some() {
					root.notice(Severity::Info, "元の割当を維持しました");
				}
				return Response::Redraw;
			}
			Event::Shortcut(k, m) if m.is_empty() && search.is_some() => {
				if let W::Named(n) = k.logical_key {
					search.as_ref().unwrap().navigate(host.top_form_mut().unwrap(), n);
				}
				return Response::Redraw;
			}
			Event::Input(out) => out,
			_ => return Response::Keep,
		};
		if let Some(f) = host.top_form_mut() {
			if let Some(p) = &mut search {
				last_query = f.field(60).unwrap().value().into();
				if let Ok(Some(k)) = p.input(studio.catalog(), root, f, out) {
					host.close(root);
					search = None;
					if let Ok(Some(_)) = studio.jump(root, host, k) {
						root.notice(Severity::Warning, "先に収集元を有効にしてください")
					}
				}
			} else if let Outcome::Activate(id) = out {
				host.close(root);
				if id == 72 {
					root.notice(Severity::Info, "元の割当を維持しました");
				}
				if let Some((k, key, old)) = pending.take()
					&& id == 71
				{
					keys.stage(k, Some(key), &[old]).unwrap();
					draw_keys(root, host, &keys);
					root.notice(Severity::Info, "置換を予約しました。保存で確定します");
				}
			}
			return Response::Redraw;
		}
		studio.edited(root, out);
		match out {
			Outcome::Activate(80) => {
				let (p, d) = Palette::open(
					studio.catalog(),
					root,
					"すべての設定",
					Input::new(60, "設定を検索")
						.initial(Editor::new(last_query.clone()).unwrap())
						.history(16)
						.description("項目名・説明・別名から検索できます"),
					61,
					Action::new(62, "移動").primary(),
				)
				.unwrap();
				search = Some(p);
				host.open(root, d);
			}
			Outcome::Activate(81) => {
				let mut list = vec![];
				for d in studio.changes(root, host.workspace().unwrap()).unwrap() {
					let name = &studio.catalog().get(d.id).unwrap().label;
					let detail = match d.effective {
						Value::Secret(SecretEdit::Delete) => "削除".to_string(),
						Value::Secret(_) => "差替え".to_string(),
						Value::Ticks(t) => {
							let old = match d.saved.as_ref().or(d.parent.as_ref()).unwrap_or(&d.default) {
								Value::Ticks(v) => v.to_string(),
								_ => String::from("—"),
							};
							format!(
								"{} {} %  →  {} {} %",
								if d.saved.is_some() { "指定" } else { "継承" },
								old,
								if d.source == Source::Explicit { "指定" } else { "継承" },
								t
							)
						}
						Value::Toggle(on) => if on { "オフ  →  オン" } else { "オン  →  オフ" }.into(),
						_ => "変更あり".into(),
					};
					list.push(Choice::new(d.id, format!("{name}   /   {detail}")));
				}
				for row in keys.rows().iter().filter(|r| r.saved != r.draft) {
					list.push(Choice::new(
						row.id,
						format!(
							"{}   /   {}  →  {}",
							row.label,
							row.saved.as_ref().map_or_else(|| "なし".into(), ToString::to_string),
							row.draft.as_ref().map_or_else(|| "解除".into(), ToString::to_string)
						),
					))
				}
				if list.is_empty() {
					root.notice(Severity::Info, "未保存の変更はありません")
				} else {
					let mut f = Form::new([Control::list(75, list, None, 6).unwrap(), Action::new(76, "戻る").build()]).unwrap();
					f.focus_on(76);
					let mut d = Dialog::new(74, "未保存の変更", f);
					d.width = 575.;
					host.open(root, d)
				}
			}
			Outcome::Activate(k @ (13 | 14)) => {
				studio
					.reset(
						root,
						host.workspace_mut().unwrap(),
						12,
						if k == 13 { Reset::Default } else { Reset::Inherit },
					)
					.unwrap();
				root.notice(
					Severity::Info,
					if k == 13 {
						"製品既定値を明示指定します"
					} else {
						"共通設定を継承します"
					},
				)
			}
			Outcome::Changed(12) => root.notice(Severity::Info, "この収集元の音量を指定します"),
			Outcome::Activate(24) => {
				root.field_mut(23).unwrap().discard_secret();
				root.notice(Severity::Info, "トークンは変更しません")
			}
			Outcome::Activate(25) => {
				root.field_mut(23).unwrap().delete_secret();
				root.notice(Severity::Warning, "保存時にトークンを削除します")
			}
			Outcome::Changed(23) => root.notice(
				Severity::Info,
				if root.field(23).unwrap().secret_edit() == Some(SecretEdit::Replace) {
					"差替えを予約しました"
				} else {
					"トークンは変更しません"
				},
			),

			Outcome::Activate(32) => {
				root.record_key(32, RecordMode::Physical).unwrap();
				root.notice(Severity::Info, "割り当てるキーを押してください   /   Esc で取消")
			}
			Outcome::Changed(32) | Outcome::Activate(33 | 34) => {
				let id = root.selected(31).unwrap();
				let next = match out {
					Outcome::Activate(33) => None,
					Outcome::Activate(34) => live.default_binding(id).cloned(),
					_ => {
						let Some((_, k)) = root.key_candidate() else {
							root.notice(Severity::Info, "記録を取り消しました");
							return Response::Redraw;
						};
						Some(k.clone())
					}
				};
				root.cancel_recording();
				let mut warning = None;
				if let Some(key) = &next {
					use keymap::Conflict;
					let mut routes = host.workspace().unwrap().shortcut_routes();
					routes.text_input = true;
					for conflict in keys.diagnose(id, key, routes, keymap::named_key).unwrap() {
						match conflict {
							Conflict::WorkspaceNavigation | Conflict::FocusTraversal | Conflict::TabSwitch | Conflict::MenuBar => {
								root.notice(
									Severity::Warning,
									format!("{key} は画面内の移動やメニューに使用中です。別のキーを選んでください"),
								);
								return Response::Redraw;
							}
							Conflict::Layout(other) => {
								root.notice(
									Severity::Warning,
									format!("{key} は現在の配列で「{}」と重なります", commands.get(other).unwrap().label),
								);
								return Response::Redraw;
							}
							Conflict::WhileEditing => warning = Some("入力欄の編集中は文字編集が優先されます"),
							Conflict::SameKey(_) => {
								warning.get_or_insert("同じキーを異なる修飾キーで使用しています");
							}
							_ => continue,
						};
					}
				}
				match keys.stage(id, next.clone(), &[]) {
					Err(ShortcutError::Duplicate(old)) => {
						let key = next.unwrap();
						let text = format!("「{}」から {} を移す", commands.get(old).unwrap().label, key);
						pending = Some((id, key, old));
						let mut f = Form::new([Action::new(72, "元の割当を維持").build(), Action::new(71, text).build()]).unwrap();
						f.focus_on(72);
						root.notice(Severity::Info, "記録を終了しました");
						host.open(
							root,
							Dialog::new(70, format!("キー割当の競合   /   {}", commands.get(id).unwrap().label), f),
						);
					}
					Err(_) => root.notice(Severity::Warning, "予約キーは割り当てられません"),
					Ok(()) => {
						draw_keys(root, host, &keys);
						if let Some(why) = warning {
							root.notice(Severity::Warning, why)
						} else {
							root.notice(Severity::Info, "保存すると割当が変わります")
						}
					}
				}
			}
			Outcome::Activate(92) => {
				studio.cancel(root, host.workspace_mut().unwrap()).unwrap();
				keys.cancel();
				clear_status(root, host);
				draw_keys(root, host, &keys);
				root.notice(Severity::Info, "全ページの変更を取り消しました")
			}
			Outcome::Activate(91) => {
				if studio.validate(root, host).is_err() {
					return Response::Redraw;
				}
				let diff = studio.changes(root, host.workspace().unwrap()).unwrap();
				if keys.apply(&mut live, |_| Ok::<_, ()>(())).is_err() {
					root.notice(Severity::Error, "割当を確認してください");
					return Response::Redraw;
				}
				// No credential store in this example. A product would use
				// Field::with_replacement before acknowledging the submitted snapshot.
				studio.accept(root, host.workspace_mut().unwrap(), &diff).unwrap();
				clear_status(root, host);
				draw_keys(root, host, &keys);
				root.notice(Severity::Success, "メモリー内で確定しました。秘密入力は破棄しました")
			}
			_ => {}
		}
		Response::Redraw
	})?;
	Ok(())
}
