//! In-memory camera cue browser and global motion limits.
use unuit::layout::Track;
use unuit_shell::{self as native, Event, Options, Response};
use unuit_ui::{software::Fonts, *};
use winit::dpi::LogicalSize;

fn cues(group: u32) -> impl Iterator<Item = Record<u32>> {
	(0..1000)
		.filter(move |i| group == 0 || group == 1 + i % 6 || group == 7 && i % 6 < 3 || group == 8 && i % 6 >= 3)
		.map(|i| {
			let name = ["正面", "左から", "右から", "俯瞰", "全景", "寄り"][i as usize % 6];
			Record::new(
				i,
				[
					format!("{:04}", i + 1),
					format!("{name}  /  カメラ {}", i % 7 + 1),
					format!("{}°", i as i32 % 181 - 90),
					format!("{} ms", 100 + (i * 137) % 900),
				],
			)
		})
}
fn main() -> native::Result<()> {
	let mut fonts = Fonts::system()?;
	fonts.tabular_digits(true);
	let mut f = Form::new([
		Control::tree(
			1,
			[
				Node::new(0, 0, "すべてのカット").expanded(),
				Node::new(7, 1, "人物").expanded(),
				Node::new(1, 2, "正面"),
				Node::new(2, 2, "左から"),
				Node::new(3, 2, "右から"),
				Node::new(8, 1, "ステージ").expanded(),
				Node::new(4, 2, "俯瞰"),
				Node::new(5, 2, "全景"),
				Node::new(6, 2, "寄り"),
			],
			Some(0),
			9,
		)
		.unwrap(),
		Control::table(
			2,
			[
				Column::new("番号", 100.),
				Column::new("カット", 238.),
				Column::new("旋回", 125.).right().compare(|a, b| {
					a.trim_end_matches('°')
						.parse::<i32>()
						.unwrap()
						.cmp(&b.trim_end_matches('°').parse().unwrap())
				}),
				Column::new("遷移", 150.).right(),
			],
			cues(0),
			Some(0),
			8,
		)
		.unwrap(),
		Control::number(
			3,
			"待ち時間  /  0 – 5 秒",
			Number::new(0, 5000, 10, 250, Unit::new("秒", 1000, 2).unwrap())
				.unwrap()
				.message("0～5 秒、小数は 2 桁まで"),
		),
		Control::number(
			4,
			"旋回の上限  /  0 – 90°",
			Number::new(0, 900, 1, 240, Unit::new("°", 10, 1).unwrap())
				.unwrap()
				.slider()
				.message("0～90°、小数は 1 桁まで"),
		),
		Action::new(6, "数値を初期値に戻す").build(),
		Control::number(
			5,
			"最大速度  /  1 – 360°/s",
			Number::new(1, 360, 1, 180, Unit::new("°/s", 1, 0).unwrap())
				.unwrap()
				.slider()
				.message("1 から 360 までの整数"),
		),
	])
	.unwrap();
	f.columns(
		18.,
		[
			Track::fixed(252.),
			Track {
				min: 328.,
				preferred: 328.,
				..Track::fill(1)
			},
		],
	)
	.unwrap();
	f.focus_on(2);
	let mut o = Options::new("UNUIT - Controls", 300);
	o.attributes = o.attributes.with_inner_size(LogicalSize::new(960., 580.));
	native::run(o, &mut f, &mut fonts, |f, event| {
		match event {
			Event::CloseRequested => return Response::Exit(()),
			Event::Input(Outcome::Changed(1)) => {
				let group = f.selected(1).unwrap();
				f.replace_records(2, cues(group)).unwrap();
				println!("group={group}");
			}
			Event::Input(Outcome::Changed(2)) => println!("row={:?} sort={:?}", f.selected(2), f.table_order(2)),
			Event::Input(Outcome::Changed(k) | Outcome::Submit(k)) => println!("{k} {:?}", f.number(k).unwrap().change()),
			Event::Input(Outcome::Activate(6)) => {
				for k in 3..=5 {
					f.reset_number(k).unwrap();
				}
				println!("reset");
			}
			_ => {}
		}
		Response::Keep
	})?;
	Ok(())
}
