//! Workbench schema. Explicit identities stay stable across toolbar reordering.
use super::*;
pub(super) const TYPES: [(&str, &str, &[&str]); 10] = [
	(
		"定義",
		"part|Card|1|$title|1|8|0|",
		&[
			"部品名",
			"ローカル ID",
			"見出し",
			"列数  1–3",
			"列間  0 / 4 / 8 / 12 / 16",
			"最小幅  0 または 56 以上",
			"構成  split-y / tabs / …",
		],
	),
	(
		"操作・入力",
		"slot|Card|2|text|名前|",
		&[
			"親部品",
			"ローカル ID",
			"種類  text / check / action / primary",
			"ラベル",
			"接続キー",
		],
	),
	(
		"入れ子",
		"nest|Parent|Card|100|title=項目",
		&["親部品", "子部品", "ID 加算値", "引数  名前=値 | 名前=値"],
	),
	(
		"新規配置",
		"place|home|0|Card|100|title=項目",
		&["画面", "親 ID", "部品名", "ID 加算値", "引数  名前=値 | 名前=値"],
	),
	(
		"既存に適用",
		"bind|home|0|Card|0|title=項目",
		&["画面", "親 ID", "部品名", "ID 加算値", "引数  名前=値 | 名前=値"],
	),
	(
		"反復",
		"each|home|1|rows|2:open:*:toggle,3:memo:open:write",
		&["画面", "グループ ID", "反復名", "ID:状態名:表示条件:イベント（カンマ区切り）"],
	),
	("縦積み", "stack|1|0|8", &["ID", "親 ID（根は 0）", "間隔"]),
	("横並び", "row|2|1|8", &["ID", "親 ID", "間隔"]),
	("段落", "text|3|1|16|24", &["ID", "親 ID", "文字サイズ", "行送り"]),
	("固有ビュー", "view|4|1", &["ID", "親 ID"]),
];

pub(super) fn inspector_fields(out: &mut Vec<Control<Id>>, row: &str, labels: &[&'static str]) -> native::Result<()> {
	let mut values = row.splitn(labels.len() + 1, '|').skip(1);
	for (i, &label) in labels.iter().enumerate() {
		let field = Input::new(10 + i as Id, label)
			.initial(Editor::new(values.next().unwrap_or_default().into()).map_err(|_| "invalid value")?)
			.history(24)
			.build();
		out.push(if i + 1 == labels.len() && labels.len() % 2 == 1 {
			field.full_row()
		} else {
			field
		});
	}
	Ok(())
}

macro_rules! toolbar {
 ($name:ident {$($cmd:ident=$id:literal=>$title:literal),+$(,)?})=>{
 $(pub const $cmd:Id=$id;)+
 pub fn $name(out:&mut Vec<Control<Id>>){
 $(out.push(Action::new($cmd,$title).build());)+
 }
 };
}
pub(super) mod flow_tools {
	use super::*;
	toolbar!(pages{NEXT=49=>"次の画面",DIFF=50=>"変更差分",UNDO=51=>"編集を戻す",REDO=52=>"やり直す"});
	toolbar!(layout{PARENT=38=>"親を選択",AXIS=39=>"縦横を切替",UP=40=>"上へ",DOWN=41=>"下へ",PREV_RANGE=43=>"前の範囲",NEXT_RANGE=44=>"次の範囲"});
	toolbar!(live{APPLY=42=>"配置を反映",INSPECT=45=>"実行側で強調",BACK=46=>"反映を戻す",FORWARD=47=>"やり直す",RELOAD=48=>"実行側の配置を読込"});
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ModeId {
	Run,
	Edit,
	Sample,
}
#[derive(Clone, Copy)]
pub(super) enum Command {
	Mode(ModeId, &'static str),
	Next,
	Undo,
	Redo,
	Diff,
}
pub(super) struct PageDef {
	pub source: &'static str,
	pub next: usize,
	pub title: &'static str,
}
pub(super) const PAGES: &[PageDef] = &[
	PageDef {
		source: include_str!("overview.unflow"),
		next: 1,
		title: "OVERVIEW",
	},
	PageDef {
		source: include_str!("meters.unflow"),
		next: 2,
		title: "METERS",
	},
	PageDef {
		source: include_str!("channels.unflow"),
		next: 0,
		title: "CHANNELS",
	},
];
pub(super) const TOOLS: &[(&str, &str, Command)] = &[
	("run", "実行", Command::Mode(ModeId::Run, "グラフをクリックして値を変更")),
	("edit", "配置編集", Command::Mode(ModeId::Edit, "ドラッグで移動   /   Esc で取消")),
	(
		"preview",
		"合成プレビュー",
		Command::Mode(ModeId::Sample, "同じ描画関数に合成値を入力"),
	),
	("next", "次の画面", Command::Next),
	("undo", "戻す", Command::Undo),
	("redo", "やり直す", Command::Redo),
	("diff", "変更差分", Command::Diff),
];
const _: () = {
	let mut i = 0;
	while i < PAGES.len() {
		assert!(PAGES[i].next < PAGES.len());
		i += 1
	}
};
pub(super) fn mode_title(mode: ModeId) -> &'static str {
	TOOLS
		.iter()
		.find(|t| matches!(t.2,Command::Mode(m,_) if m==mode))
		.expect("mode declaration")
		.1
}
