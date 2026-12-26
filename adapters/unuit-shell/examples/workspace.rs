//! In-memory scene notebook. No devices, files or network are accessed.
use unuit_shell::{self as native, Event, Options, Response};
use unuit_ui::{
	software::Fonts,
	workspace::{Tool, Workspace},
	*,
};
use winit::dpi::LogicalSize;
const LIST: u32 = 1;
const NAME: u32 = 2;
const NOTE: u32 = 3;
const STAR: u32 = 10;
const REVERSE: u32 = 11;
const RESET: u32 = 12;
const EDIT: u32 = 13;
const SCENES: [&str; 6] = [
	"オープニング",
	"トーク",
	"デモンストレーション",
	"休憩",
	"質問と回答",
	"エンディング",
];

struct Book {
	titles: Vec<String>,
	notes: Vec<String>,
	stars: [bool; 6],
	reverse: bool,
}
impl Book {
	fn new(prefix: &str) -> Self {
		Self {
			titles: SCENES.iter().map(|s| format!("{prefix}  /  {s}")).collect(),
			notes: vec![String::new(); 6],
			stars: [false; 6],
			reverse: false,
		}
	}
	fn label(&self, i: usize) -> String {
		format!(
			"{:02}   {}{}\n{}",
			i + 1,
			if self.stars[i] { "★  " } else { "" },
			self.titles[i],
			if self.notes[i].is_empty() { "メモなし" } else { &self.notes[i] }
		)
	}
	fn items(&self) -> impl Iterator<Item = Choice<u32>> + '_ {
		(0..6).map(|j| {
			let i = if self.reverse { 5 - j } else { j };
			Choice::new(i as u32, self.label(i))
		})
	}
	fn page(&self) -> Form<u32> {
		let mut f = Form::new([
			Control::variable_list(LIST, self.items(), Some(0), ListSize::new(330., 54., 110.).unwrap()).unwrap(),
			Input::new(NAME, "シーン名")
				.initial(Editor::new(self.titles[0].clone()).unwrap())
				.history(32)
				.description("このタブの一覧に反映します")
				.build(),
			Input::new(NOTE, "進行メモ")
				.placeholder("次の合図や注意点")
				.history(32)
				.description("入力内容は終了時に破棄されます")
				.build(),
			Control::checkbox(4, "開始前に確認する", true),
			Action::new(STAR, "お気に入りを切り替え").primary().build(),
		])
		.unwrap();
		f.split(Split::new(NAME, [248., 240.], Width::Ratio(0.53)).unwrap()).unwrap();
		f.auto_text(3);
		f.notice_band(true);
		f.focus_on(LIST);
		f
	}
}
fn main() -> native::Result<()> {
	let mut fonts = Fonts::system()?;
	fonts.tabular_digits(true);
	let mut books = ["配信", "収録", "リハーサル"].map(Book::new);
	let mut root = books[0].page();
	let mut w = Workspace::new(100, "配信");
	w.add_tab(101, "収録", books[1].page()).unwrap();
	w.add_tab(102, "リハーサル", books[2].page()).unwrap();
	w.toolbar([
		Tool::new(Action::new(EDIT, "名前を編集").primary(), 132., 10).unwrap().pinned(),
		Tool::new(Action::new(REVERSE, "並び順を反転"), 150., 5).unwrap(),
		Tool::new(Action::new(RESET, "分割位置を戻す"), 160., 1).unwrap(),
	])
	.unwrap();
	w.context(
		LIST,
		[Action::new(STAR, "お気に入りを切り替え"), Action::new(REVERSE, "並び順を反転")],
	)
	.unwrap();
	let mut pending = Some(w);
	let mut opts = Options::new("UNUIT - Workspace", 300);
	opts.attributes = opts.attributes.with_inner_size(LogicalSize::new(842., 474.));
	native::run_dialogs(opts, &mut root, &mut fonts, |root, host, event| {
		if let Event::Ready(_) = event {
			host.install(pending.take().unwrap());
			return Response::Keep;
		}
		let w = host.workspace_mut().unwrap();
		let tab = w.active_tab().unwrap();
		let book = &mut books[(tab - 100) as usize];
		let index = root.selected(LIST).unwrap() as usize;
		match event {
			Event::CloseRequested => return Response::Exit(()),
			Event::Input(Outcome::Changed(LIST)) => {
				for (k, v) in [(NAME, &book.titles[index]), (NOTE, &book.notes[index])] {
					*root.field_mut(k).unwrap() = Field::new(Editor::new(v.clone()).unwrap(), 32);
				}
			}
			Event::Input(Outcome::Changed(k @ (NAME | NOTE))) => {
				let value = root.field(k).unwrap().value().to_owned();
				if k == NAME {
					book.titles[index] = value
				} else {
					book.notes[index] = value
				}
				root.set_choice_label(LIST, index as u32, book.label(index)).unwrap();
			}
			Event::Input(Outcome::Activate(k)) => {
				let item = w
					.take_command()
					.and_then(|c| c.target)
					.and_then(|h| h.item)
					.map_or(index, |i| i as usize);
				println!("tab={tab} action={k} target={item} selected={index}");
				match k {
					STAR => {
						book.stars[item] = !book.stars[item];
						root.set_choice_label(LIST, item as u32, book.label(item)).unwrap();
						let done = if book.stars[item] {
							"に加えました"
						} else {
							"から外しました"
						};
						root.notice(Severity::Success, format!("「{}」をお気に入り{done}", book.titles[item]));
					}
					EDIT => {
						root.focus_on(NAME);
					}
					RESET => root.divider().unwrap().reset(),
					REVERSE => {
						book.reverse = !book.reverse;
						root.replace_choices(LIST, book.items()).unwrap();
					}
					_ => {}
				}
			}
			_ => {}
		}
		Response::Keep
	})?;
	Ok(())
}
