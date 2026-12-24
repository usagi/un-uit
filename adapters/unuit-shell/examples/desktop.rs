//! Local library and cockpit scenarios. No files, packages or devices are changed.
use unuit::{Bounds, area, layout::Track};
use unuit_shell::{self as native, Options, shell::*};
use unuit_ui::{software::Canvas, standard::Surface, *};
use winit::dpi::LogicalSize;
type Id = u32;
const HOME: Id = 100;
const DETAIL: Id = 101;
const CHILD: Id = 200;
const QUERY: Id = 1;
const ROWS: Id = 2;
const MORE: Id = 3;
const OPEN: Id = 4;
const PIN: Id = 5;
const BACK: Id = 6;
const RUN: Id = 7;
const GAIN: Id = 8;
const HOLD: Id = 9;
const CLOSE: Id = 10;
struct Model {
	tracking: bool,
	selected: Option<Id>,
	pinned: Vec<Id>,
	gain: i64,
	hold: i64,
	latest: Option<(Id, i64)>,
	request: u64,
	busy: bool,
	drafts: std::collections::BTreeMap<Id, (String, bool)>,
}
impl Model {
	fn new(tracking: bool) -> Self {
		Self {
			tracking,
			selected: Some(1),
			pinned: vec![1, 3],
			gain: 100,
			hold: 72,
			latest: None,
			request: 0,
			busy: false,
			drafts: Default::default(),
		}
	}
	fn title(&self, id: Id) -> String {
		if self.tracking {
			format!("走行プロファイル   /   {id:02}")
		} else {
			format!("Tracker   /   {}   ·   {id:02}", ["Lab", "Studio", "Work"][id as usize % 3])
		}
	}
}
fn rows(m: &Model, f: &Form<Id>) -> Vec<Choice<Id>> {
	let query = f.field(QUERY).unwrap().value().trim().to_lowercase();
	let mut ids: Vec<_> = (1..=96).filter(|&i| m.title(i).to_lowercase().contains(&query)).collect();
	ids.sort_by_key(|i| !m.pinned.contains(i));
	ids.into_iter()
		.map(|i| {
			Choice::new(
				i,
				format!("{}{}", m.title(i), if m.pinned.contains(&i) { "     • 固定" } else { "" }),
			)
		})
		.collect()
}
fn label(c: &mut Canvas<'_>, b: Bounds, s: &str, size: f32, color: u32) -> native::Result<()> {
	let run = c.prepare(s, size, b.h, Mode::End(b.w)).map_err(|e| format!("{e:?}"))?;
	c.text(b, &run, color, 0.);
	Ok(())
}
fn target(b: Bounds) -> Bounds {
	area(b.x + 24., b.y + b.h - 64., b.w - 48., 40.)
}
fn hit(_: &Model, _: &Form<Id>, b: Bounds, x: f32, y: f32) -> Option<Id> {
	target(b).contains(x, y).then_some(OPEN)
}
fn panel(m: &Model, f: &Form<Id>, b: Bounds, c: &mut Canvas<'_>) -> native::Result<()> {
	let pad = |y, h| area(b.x + 24., b.y + y, b.w - 48., h);
	let mint = if m.tracking { 0x69e0c5 } else { 0xc3b6ff };
	let white = 0xf2f7ff;
	let muted = 0xaab9d2;
	c.rect(b, 16., if m.tracking { 0x112337 } else { 0x201f3c }, 0.);
	label(
		c,
		pad(19., 23.),
		if m.tracking {
			"DRIVE   /   SIMULATION"
		} else {
			"LIBRARY   /   LOCAL"
		},
		14.,
		mint,
	)?;
	let name = m.selected.map(|i| m.title(i)).unwrap_or_else(|| "選択してください".into());
	label(c, pad(52., 36.), &name, 22., white)?;
	c.rect(pad(102., 1.), 0., 0x495571, 0.);
	if m.tracking {
		let a = pad(128., 160.);
		c.rect(a, 8., 0x0b192a, 0.);
		let x = a.x + a.w * 0.5;
		for i in 0..80 {
			let d = i as f32;
			let half = 8. + d * 1.55;
			c.rect(area(x - half, a.y + 76. + d, half * 2., 1.2), 0., 0x29455c, 0.);
			if i % 21 < 11 {
				c.rect(area(x - 1., a.y + 76. + d, 2., 1.1), 0., white, 0.)
			}
		}
		for i in -8..=8 {
			c.rect(
				area(x + i as f32 * 17., a.y + 12., 1., if i % 4 == 0 { 12. } else { 5. }),
				0.,
				muted,
				0.,
			)
		}
		let aim = x + (m.gain - 100) as f32 * 0.85;
		c.rect(area(aim - 12., a.y + 68., 24., 2.), 1., mint, 0.);
		c.rect(area(aim - 1., a.y + 57., 2., 24.), 1., mint, 0.);
		for (i, (title, n, max)) in [("左右の感度", m.gain, 200.), ("視点の保持", m.hold, 100.)].iter().enumerate() {
			let y = 306. + i as f32 * 59.;
			label(c, pad(y, 25.), &format!("{title}      {n} %"), 15., white)?;
			c.rect(pad(y + 32., 4.), 2., 0x334c63, 0.);
			let mut bar = pad(y + 32., 4.);
			bar.w *= *n as f32 / max;
			c.rect(bar, 2., mint, 0.)
		}
	} else if let Some(i) = m.selected {
		for (j, (key, value)) in [
			("配置ディレクトリ", format!("Local / Sites / {i:02} / Tracker")),
			("インストール済み", format!("2.1.{}   ·   x64", i % 5)),
			("更新候補", "2.2.0   ·   Stable".into()),
			("ライブラリー", if m.pinned.contains(&i) { "固定済み" } else { "通常" }.into()),
		]
		.iter()
		.enumerate()
		{
			let y = 125. + j as f32 * 75.;
			label(c, pad(y, 21.), key, 13., muted)?;
			label(c, pad(y + 23., 28.), value, 17., white)?;
		}
	}
	let status = if m.busy {
		"処理中…".into()
	} else if let Some((id, v)) = m.latest {
		format!("対象 {id:02}   /   試算結果  {v}")
	} else {
		"ローカル試験    •    実機操作なし".into()
	};
	label(c, pad(435., 24.), &status, 14., muted)?;
	if !f.enabled(OPEN) {
		return label(c, pad(488., 28.), "別窓    /    入力と描画は独立", 15., mint);
	}
	let a = target(b);
	c.rect(a, 10., mint, 0.);
	label(
		c,
		area(a.x + 16., a.y + 6., a.w - 32., 28.),
		if m.tracking {
			"計測ウィンドウを開く   ↗"
		} else {
			"更新確認を別窓で開く   ↗"
		},
		15.,
		0x121c30,
	)
}
fn form(m: &Model, page: Id) -> Form<Id> {
	let button = |k, s| Action::new(k, s).build();
	let draft = m.selected.and_then(|i| m.drafts.get(&i)).cloned().unwrap_or_default();
	let mut controls = match page {
		HOME => vec![
			Input::new(
				QUERY,
				if m.tracking {
					"プロファイル検索"
				} else {
					"ライブラリー検索"
				},
			)
			.placeholder("名前・番号で絞り込み")
			.history(24)
			.build()
			.full_row(),
			Control::variable_list(
				ROWS,
				[Choice::new(1, m.title(1))],
				Some(1),
				ListSize::new(if m.tracking { 152. } else { 324. }, 38., 60.).unwrap(),
			)
			.unwrap()
			.full_row(),
		],
		DETAIL => vec![
			Input::new(20, "作業メモ")
				.initial(Editor::new(draft.0).unwrap())
				.history(20)
				.build()
				.full_row(),
			Control::checkbox(
				21,
				if m.tracking {
					"右の感度を個別に調整"
				} else {
					"先行版を候補に含める"
				},
				draft.1,
			)
			.full_row(),
			button(BACK, "一覧へ戻る"),
			button(OPEN, "別窓で確認"),
		],
		_ => vec![
			Input::new(22, "試験ラベル")
				.initial(Editor::new("Session 01".into()).unwrap())
				.build()
				.full_row(),
			Action::new(RUN, if m.tracking { "正面補正を試算" } else { "候補を照合" })
				.primary()
				.build(),
			button(CLOSE, "閉じる"),
		],
	};
	if page == HOME {
		if m.tracking {
			for (k, name, max, v) in [(GAIN, "左右の感度", 200, m.gain), (HOLD, "視点の保持", 100, m.hold)] {
				controls
					.push(Control::number(k, name, Number::new(0, max, 1, v, Unit::new("%", 1, 0).unwrap()).unwrap().slider()).full_row())
			}
		}
		controls.extend([
			Action::new(MORE, if m.tracking { "詳細設定" } else { "配置の詳細" })
				.primary()
				.build(),
			button(PIN, "固定 / 解除"),
			button(OPEN, "別窓で確認").full_row(),
		]);
	}
	let mut f = Form::new(controls).unwrap();
	f.columns(10., [Track::fill(1); 2]).unwrap();
	f.tab(false);
	f
}
fn options(child: bool) -> Options<Id> {
	let mut o = Options::new(
		if child { "UNUIT - Inspector" } else { "UNUIT - Desktop" },
		if child { 286 } else { 380 },
	);
	o.attributes = o
		.attributes
		.with_inner_size(LogicalSize::new(if child { 760. } else { 910. }, 605.));
	o
}

type Completion = (u64, Id, i64);
fn handle(
	m: &mut Model,
	window: Id,
	_: Id,
	f: &mut Form<Id>,
	signal: Signal<Id, Completion>,
	send: impl Fn(Completion) + Send + 'static,
) -> Effect<Id> {
	use Effect::*;
	match signal {
		Signal::CloseRequested | Signal::Input(Outcome::Activate(CLOSE)) => {
			if window == CHILD {
				m.busy = false;
				f.clear_notice()
			}
			Close
		}
		Signal::Escape => {
			if window == CHILD {
				m.busy = false;
				f.clear_notice();
				Close
			} else {
				Back
			}
		}
		Signal::Input(Outcome::Changed(20) | Outcome::Toggled(21, _)) => {
			if let Some(id) = m.selected {
				m.drafts.insert(id, (f.field(20).unwrap().value().into(), f.checked(21).unwrap()));
			}
			Keep
		}
		Signal::Input(Outcome::Changed(QUERY)) => {
			if !rows(m, f).iter().any(|c| Some(c.id) == m.selected) {
				m.latest = None;
				f.set_enabled(MORE, false);
				f.set_enabled(PIN, false);
				m.selected = None
			}
			Refresh
		}
		Signal::Input(Outcome::Changed(ROWS)) => {
			m.latest = None;
			m.selected = f.selected(ROWS);
			f.set_enabled(MORE, m.selected.is_some());
			f.set_enabled(PIN, m.selected.is_some());
			Redraw
		}
		Signal::Input(Outcome::Activate(PIN)) => {
			if let Some(i) = m.selected {
				if m.pinned.contains(&i) {
					m.pinned.retain(|k| *k != i)
				} else {
					m.pinned.push(i)
				}
			}
			Refresh
		}
		Signal::Input(Outcome::Submit(k) | Outcome::Changed(k)) if k == GAIN || k == HOLD => {
			if let Ok(v) = f.number(k).unwrap().parse(f.field(k).unwrap().value()) {
				m.latest = None;
				if k == GAIN { m.gain = v } else { m.hold = v }
			}
			Redraw
		}
		Signal::Input(Outcome::Activate(RUN)) if !m.busy => {
			let Some(id) = m.selected else {
				f.notice(Severity::Warning, "対象を選択してください");
				return Redraw;
			};
			m.request += 1;
			let n = m.request;
			let value = if m.tracking { m.gain * m.hold / 100 } else { 220 };
			match std::thread::Builder::new().spawn(move || {
				std::thread::sleep(std::time::Duration::from_millis(750));
				send((n, id, value))
			}) {
				Ok(_) => {
					m.busy = true;
					f.notice(Severity::Info, format!("対象 {id:02} を確認中"))
				}
				Err(e) => f.notice(Severity::Error, e.to_string()),
			}
			Redraw
		}
		Signal::Message((n, id, v)) if n == m.request => {
			m.busy = false;
			if Some(id) == m.selected && (!m.tracking || v == m.gain * m.hold / 100) {
				m.latest = Some((id, v));
				f.notice(Severity::Success, format!("対象 {id:02} で完了"))
			} else {
				f.notice(Severity::Warning, "変更前の結果を破棄しました")
			}
			Redraw
		}
		_ => Keep,
	}
}
fn main() -> native::Result<()> {
	let m = Model::new(std::env::args().any(|a| a == "--tracking"));
	let home = Page::new(HOME, form(&m, HOME))
		.rows(ROWS, rows)
		.view(380., 540., panel, Some(hit))
		.on(MORE, Effect::Push(DETAIL))
		.on(OPEN, Effect::Open(CHILD));
	let detail = Page::new(DETAIL, form(&m, DETAIL))
		.scoped(|s: &Model| s.selected, |s| form(s, DETAIL))
		.view(380., 540., panel, Some(hit))
		.on(BACK, Effect::Back)
		.on(OPEN, Effect::Open(CHILD));
	let main = WindowSpec::new(HOME, options(false), home).page(detail);
	let child = WindowSpec::new(
		CHILD,
		options(true),
		Page::new(CHILD, form(&m, CHILD)).view(380., 540., panel, None),
	);
	Desktop::new(m, main).window(child).run(|s, w, p, f, e, reply| {
		handle(s, w, p, f, e, move |v| {
			reply.post(v);
		})
	})?;
	Ok(())
}
