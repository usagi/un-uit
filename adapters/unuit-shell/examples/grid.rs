//! Camera cues and a manually ordered list of takes. In-memory only.
use unuit::layout::Track;
use unuit_shell::{self as native, Event, Options, Response};
use unuit_ui::{software::Fonts, *};
use winit::dpi::LogicalSize;
const CUES: u32 = 1;
const TAKES: u32 = 2;
fn main() -> native::Result<()> {
	let mut fonts = Fonts::system()?;
	fonts.tabular_digits(true);
	let rows = [
		"オープニング",
		"正面",
		"手元",
		"ステージ全景",
		"インタビュー",
		"俯瞰",
		"エンディング",
		"予備",
	]
	.into_iter()
	.enumerate()
	.map(|(i, name)| {
		Record::new(
			i as u32,
			[format!("{:02}", i + 1), name.into(), format!("{}", 250 + i * 50), "追加".into()],
		)
	});
	let mut f = Form::new([
		Control::grid(
			CUES,
			[
				Column::new("番号", 76.),
				Column::new("カット名", 235.).editable(|s| {
					if s.trim().is_empty() {
						Err("名前が必要です")
					} else {
						Ok(())
					}
				}),
				Column::new("遷移 (ms)", 156.).right().editable(|s| {
					if s.parse::<u16>().is_ok_and(|n| n <= 5000) {
						Ok(())
					} else {
						Err("0–5000")
					}
				}),
				Column::new("再生順へ", 112.).button(),
			],
			rows,
			Some(0),
			8,
			GridOptions {
				multiple: true,
				files: true,
				..Default::default()
			},
		)
		.unwrap(),
		Control::reorder_list(
			TAKES,
			[
				(0, "オープニング".into()),
				(1, "正面".into()),
				(3, "ステージ全景".into()),
				(6, "エンディング".into()),
			],
			Some(0),
			9,
		)
		.unwrap(),
		Action::new(3, "選択したカットを再生順に追加").primary().build(),
		Action::new(4, "再生順から選択分を外す").build(),
	])
	.unwrap();
	f.columns(
		20.,
		[
			Track {
				min: 440.,
				preferred: 440.,
				..Track::fill(1)
			},
			Track::fixed(278.),
		],
	)
	.unwrap();
	f.focus_on(CUES);
	let sync = |f: &mut Form<u32>, order: Vec<u32>| {
		let rows: Vec<_> = order
			.iter()
			.map(|&id| Record::new(id, [f.cell_value(CUES, Cell { row: id, column: 1 }).unwrap()]))
			.collect();
		f.replace_records(TAKES, rows).unwrap();
		for row in 0..8 {
			f.disable_cell(CUES, Cell { row, column: 3 }, order.contains(&row).then(|| "追加済み".into()))
				.unwrap();
		}
	};
	sync(&mut f, vec![0, 1, 3, 6]);
	let mut opts = Options::new("UNUIT - Grid", 320);
	opts.attributes = opts.attributes.with_inner_size(LogicalSize::new(950., 420.));
	native::run(opts, &mut f, &mut fonts, |f, e| {
		let k = match e {
			Event::CloseRequested => return Response::Exit(()),
			Event::Input(Outcome::Changed(k) | Outcome::Activate(k)) => k,
			_ => return Response::Keep,
		};
		let event = f.take_grid_event(k);
		if matches!(event, Some(GridEvent::File(_))) {
			println!("Path candidate received. No files opened.");
			return Response::Keep;
		}
		println!("id={k} event={event:?} marked={:?}", f.marked(k));
		let mut order: Vec<_> = f.records(TAKES).unwrap().iter().map(|r| r.id).collect();
		match (k, event) {
			(CUES, Some(GridEvent::Action(c))) => {
				if !order.contains(&c.row) {
					order.push(c.row)
				}
			}
			(CUES, Some(GridEvent::Edited(_))) => {}
			(3, _) => {
				for r in f.records(CUES).unwrap() {
					if f.marked(CUES).unwrap().contains(&r.id) && !order.contains(&r.id) {
						order.push(r.id)
					}
				}
			}
			(4, _) => order.retain(|r| !f.marked(TAKES).unwrap().contains(r)),
			_ => return Response::Keep,
		}
		sync(f, order);
		Response::Redraw
	})?;
	Ok(())
}
