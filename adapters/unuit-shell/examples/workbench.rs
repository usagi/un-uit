//! cargo run --example workbench --features desktop
//! In-memory playground. F6 cycles tabs, F7 picks up, F8 places,
//! F9 detaches. Hold Shift when picking to move the whole tab group.
#[path = "workbench/designer.rs"]
mod designer;
#[path = "workbench/timeline.rs"]
mod timeline;
use unuit::{
	Bounds,
	layout::{
		Edge, Track,
		docking::Floating,
		tree::{DropAt, Tree},
	},
};
use unuit_shell::{
	self as native, Options,
	shell::{
		dock_ui::{self, DockEvent, DockKey, Region, Workbench, preview as paint_drop_target},
		layers::*,
		spaces::{Scene, Spaces, SurfaceLayout},
		*,
	},
};
use unuit_ui::{
	software::Canvas,
	standard::{Colors, Surface},
	*,
};
use unuit_workbench::flow_codegen;
type Id = u32;
const BG: u32 = 0x0d1421;
const CARD: u32 = 0x162337;
const TEXT: u32 = 0xf4f7ff;
const DIM: u32 = 0xa6bbd6;
const SEA: u32 = 0x6fe4cc;
const GOLD: u32 = 0xffc475;
const LABELS: [&str; 5] = ["調整", "テキスト", "ライブ表示", "操作ガイド", "Rust  /  宣言"];
const SIZE: [u32; 2] = [510, 560];
struct Model {
	work: Workbench<16>,
	tick: u64,
	gain: i64,
	grid: bool,
	bold: bool,
	cycles: i64,
	timer: Option<std::sync::mpsc::Sender<bool>>,
	title: String,
	paused: bool,
	revision: u64,
	status: String,
}
fn model() -> native::Result<Model> {
	let mut t = Tree::new(1)?;
	t.dock(2, 1, DropAt::Tab)?;
	t.select(1)?;
	t.dock(3, 1, DropAt::Side(Edge::Right, 370))?;
	t.dock(4, 3, DropAt::Side(Edge::Bottom, 640))?;
	t.dock(5, 4, DropAt::Tab)?;
	t.select(4)?;
	let scene = Scene::new([(0, SurfaceLayout { tree: t, floating: None })])?;
	let spaces = Spaces::new("Studio", scene)?.satellites(&[1, 2])?;
	Ok(Model {
		work: Workbench::new(spaces, 32),
		tick: 0,
		gain: 100,
		grid: true,
		bold: false,
		cycles: 2,
		timer: None,
		title: "Pulse".into(),
		paused: false,
		revision: 1,
		status: "タブをドラッグして配置    /    Shift でタブ群を移動".into(),
	})
}
fn style() -> PanelStyle<Id> {
	let mut s = PanelStyle::default();
	s.field.colors = Colors {
		fill: BG,
		border: 0x4c6684,
		text: TEXT,
		muted: DIM,
		selection: 0x24425a,
		focus: SEA,
		error: 0xff857b,
		alert: CARD,
	};
	s.field.rows.label_height = 21.;
	s.field.rows.gap = 3.;
	s.field.rows.row_gap = 10.;
	s.primary = SEA;
	s.on_primary = BG;
	s
}
fn region(m: &Model, id: Id, b: Bounds) -> Region {
	let selected = m.work.cursor().unwrap_or(1);
	let t = &m.work.display().surface(id).unwrap().tree;
	let first = t.ids().next().unwrap();
	Region {
		id,
		bounds: b.local(18., 78., b.w - 36., b.h - 174.),
		minimum: [310., 130.],
		bar: 40.,
		compact: t.selected(selected).unwrap_or_else(|_| t.selected(first).unwrap()),
	}
}
fn layout(m: &Model, id: Id, b: Bounds) -> Layout<Id> {
	let mut v = vec![Layer::new(50, b.local(18., 8., b.w - 36., 60.), m.revision)];
	let root = b.local(18., b.h - 63., b.w - 36., 62.);
	v.push(Layer::new(51, b.local(18., b.h - 95., b.w - 36., 28.), m.revision));
	if let Some(surface) = m.work.display().surface(id) {
		let r = region(m, id, b);
		let t = &surface.tree;
		let folded = r
			.arrange(t, |p| {
				let tab = p.tab_bounds();
				let flags = u64::from(p.body.is_some())
					+ 2 * u64::from(m.work.cursor() == Some(p.id))
					+ 4 * u64::from(m.work.picked().is_some_and(|(k, _)| k == p.id));
				v.push(Layer::new(10 + p.id, tab.local(2., 5., tab.w - 4., 32.), flags));
				if let Some(body) = p.body {
					let panel = body.inset(3., 3.);
					v.push(Layer::new(20 + p.id, panel, 0));
					let rev = match p.id {
						3 => m.tick.wrapping_add(m.revision << 32),
						4 | 5 => m.revision,
						_ => 0,
					};
					v.push(Layer::new(p.id, panel.inset(16., 10.), rev))
				}
			})
			.unwrap();
		if !folded {
			let mut i = 30;
			t.dividers(r.bounds, |d| {
				i += 1;
				v.push(Layer::new(i, d.strip(7.), 0).pass_through())
			})
		}
		if let Some(p) = m.work.preview().filter(|p| p.surface == id) {
			v.push(Layer::new(60, p.bounds, p.allowed as u64).pass_through())
		}
	}
	Layout::new(root, 0, v)
}
fn text(c: &mut Canvas<'_>, b: Bounds, t: &str, n: f32, col: u32) {
	let r = c.prepare(t, n, b.h, Mode::End(b.w)).unwrap();
	c.text(b, &r, col, 0.)
}
fn draw(m: &Model, v: Layer<Id>, c: &mut Canvas<'_>) -> native::Result<()> {
	let b = v.bounds;
	let a = |x, y, w, h| b.local(x, y, w, h);
	let colors = style().field.colors;
	match v.id {
		50 => {
			for (x, y, w, h, col) in [(2., 12., 12., 34., SEA), (18., 12., 20., 14., GOLD), (18., 30., 20., 16., 0x779bf8)] {
				c.rect(a(x, y, w, h), 3., col, 0.)
			}
			text(c, a(52., 6., 224., 41.), "UI Workbench", 25., TEXT);
			if b.w > 620. {
				text(c, a(266., 11., 250., 34.), "UNUIT    /    部品見本帳", 15., DIM);
			}
			let state = if m.paused { "PAUSED" } else { "LIVE" };
			text(c, a(b.w - 96., 11., 92., 34.), state, 15., if m.paused { GOLD } else { SEA });
			c.rect(a(0., 56., b.w, 1.), 0., 0x344760, 0.);
		}
		51 => text(
			c,
			b,
			if m.work.detaching().is_some() {
				"離すと別窓に分離   /   Esc で取消"
			} else {
				&m.status
			},
			14.,
			if m.work.detaching().is_some() { GOLD } else { DIM },
		),
		11..=15 => {
			dock_ui::tab(c, colors, b, LABELS[(v.id - 11) as usize], v.revision & 1 != 0).unwrap();
			if v.revision & 6 != 0 {
				c.rect(b, 5., if v.revision & 4 != 0 { GOLD } else { SEA }, 2.)
			}
		}
		21..=25 => c.rect(b, 10., CARD, 0.),
		31..=34 => dock_ui::divider(c, colors, b),
		60 => paint_drop_target(c, colors, b, v.revision == 1).unwrap(),
		3 => {
			text(c, a(4., 0., b.w - 145., 33.), &m.title, 20., TEXT);
			text(c, a(b.w - 130., 0., 130., 33.), &format!("GAIN  {} %", m.gain), 15., SEA);
			let plot = a(0., 39., b.w, b.h - 64.);
			c.rect(plot, 6., BG, 0.);
			if m.grid {
				for i in 1..12 {
					c.rect(plot.local(plot.w * i as f32 / 12., 0., 1., plot.h), 0., 0x1c2b40, 0.)
				}
				for i in 1..6 {
					c.rect(plot.local(0., plot.h * i as f32 / 6., plot.w, 1.), 0., 0x263851, 0.)
				}
			}
			for (freq, col, amp) in [(1.65, GOLD, 0.48), (1., SEA, 1.)] {
				let mut last = 0.;
				for i in 0..(plot.w as usize - 2) {
					let t = i as f32 / plot.w * std::f32::consts::TAU * m.cycles as f32 - (m.tick % 6000) as f32 * 0.087;
					let y = plot.h * (0.5 + amp * m.gain as f32 * 0.0022 * (t * freq).sin() * (0.77 + 0.21 * (t * 0.54).cos()));
					if i == 0 {
						last = y
					}
					c.rect(
						plot.local(
							i as f32,
							last.min(y),
							if m.bold { 4. } else { 2. },
							(last - y).abs() + if m.bold { 4. } else { 2. },
						),
						1.,
						col,
						0.,
					);
					last = y;
				}
			}
			text(
				c,
				a(0., b.h - 23., b.w, 22.),
				&format!("SAMPLE  {:06}      /      20 Hz    ·    合成信号", m.tick),
				13.,
				DIM,
			);
		}
		5 => {
			let lines = [
				String::from("let unit = Unit::new(\"%\", 1, 0)?;"),
				format!("let gain = Number::new(0, 200, 1, {}, unit)?;", m.gain),
				"Control::number(101, \"ゲイン\", gain.slider());".to_string(),
				format!("Control::checkbox(102, \"グリッドを表示\", {});", m.grid),
			];
			for (i, line) in lines.iter().enumerate() {
				text(c, a(2., i as f32 * 25., b.w - 4., 24.), line, 14., if i < 2 { SEA } else { TEXT })
			}
		}
		4 => {
			text(c, a(0., 0., b.w, 28.), "操作ガイド   /   Keyboard", 16., TEXT);
			for (i, line) in [
				"F6  タブを選ぶ      F7  移動元を指定      F8  配置",
				"F9  別窓に分離      Shift + F7 / F9  タブ群",
				"F3  配置を戻す      F4  やり直す      Esc  取消",
			]
			.iter()
			.enumerate()
			{
				text(c, a(0., 30. + i as f32 * 24., b.w, 24.), line, 14., DIM)
			}
		}
		_ => {}
	}
	Ok(())
}
fn handle(m: &mut Model, win: Id, b: Bounds, ev: DockEvent) -> bool {
	let used = match ev {
		DockEvent::Pointer { pointer, group, desktop } => {
			if m.work.scene().surface(win).is_none() {
				m.work.cancel();
				return false;
			}
			let r = region(m, win, b);
			m.work.pointer(Some(r), pointer, group, desktop, SIZE, |_, _| true)
		}
		DockEvent::Key(key, group) => {
			if key == DockKey::Cancel && m.work.cursor().is_none() && m.work.picked().is_none() {
				return false;
			}
			let g = Floating {
				origin: [1040, 80],
				size: SIZE,
			};
			let result = m.work.key(key, group, g, |_, _| true);
			m.status = if result.is_err() {
				"配置を変更できません。移動先や残りのタブを確認してください。".into()
			} else if m.work.picked().is_some() {
				"移動先を F6 で選択    /    F8 で配置    /    Esc で取消".into()
			} else {
				"F6 選択    F7 移動元    F8 配置    F9 分離    F3 / F4 履歴".into()
			};
			true
		}
	};
	if used {
		m.revision += 1
	}
	used
}
fn window<const W: u32>() -> WindowSpec<Model, Id> {
	let mut o = Options::new(
		if W == 0 {
			"UNUIT Workbench"
		} else if W == 1 {
			"Workbench A"
		} else {
			"Workbench B"
		},
		if W == 0 { 900 } else { 410 },
	);
	o.margin = 0;
	o.style = style();
	o.background = BG;
	o.attributes = o.attributes.with_inner_size(winit::dpi::LogicalSize::new(1000., 730.));
	let button = |k, s| Action::new(k, s).build();
	let mut f = Form::new([
		button(80, "再生 / 停止"),
		button(81, "戻す"),
		button(82, "やり直す"),
		Action::new(83, if W == 0 { "分離" } else { "結合" }).primary().build(),
	])
	.unwrap();
	f.columns(8., [Track::fill(1); 4]).unwrap();
	let mut p = Page::new(0, f).compose(if W == 0 { 650. } else { 430. }, |m, b| layout(m, W, b), draw);
	if W == 0 {
		let controls = Form::new([
			Control::number(
				101,
				"ゲイン",
				Number::new(0, 200, 1, 100, Unit::new("%", 1, 0).unwrap()).unwrap().slider(),
			)
			.full_row(),
			Control::checkbox(102, "グリッドを表示", true).full_row(),
			Control::radio(103, [Choice::new(1, "標準線"), Choice::new(2, "太線")], Some(1))
				.unwrap()
				.full_row(),
			Control::number(
				104,
				"表示周期",
				Number::new(1, 8, 1, 2, Unit::new("周期", 1, 0).unwrap()).unwrap().slider(),
			)
			.full_row(),
		])
		.unwrap();
		let editor = Form::new([Input::new(201, "表示名")
			.initial(Editor::new("Pulse".into()).unwrap())
			.history(32)
			.build()
			.full_row()])
		.unwrap();
		p = p.pane(1, controls).pane(2, editor)
	}
	let w = WindowSpec::new(W, o, p);
	if W == 0 {
		w
	} else {
		w.satellite(
			[],
			|m| m.work.geometry(W),
			|m, g| {
				let home = m.work.scene().surface(0).unwrap().tree.ids().next().unwrap();
				if let Err(e) = m.work.window(W, g, home) {
					m.status = e.to_string()
				}
				m.revision += 1
			},
		)
	}
}
#[path = "workbench/stage.rs"]
mod stage;
#[path = "workbench/studio_spec.rs"]
mod studio_spec;
fn main() -> native::Result<()> {
	let mut args = std::env::args_os().skip(1);
	let mode = args.next();
	if mode.as_deref() == Some(std::ffi::OsStr::new("--batch")) {
		let dir = args.next().ok_or("expected a directory of routes")?;
		let out = args.next().ok_or("expected a new results directory")?;
		let capture = match args.next() {
			None => false,
			Some(v) if v == "--frames" => true,
			_ => return Err("expected --frames".into()),
		};
		if args.next().is_some() {
			return Err("unexpected batch argument".into());
		}
		unuit_workbench::suite::batch(dir.as_ref(), out.as_ref(), capture)?;
		return Ok(());
	}
	if let Some(flag @ ("--watch" | "--timeline" | "--slice-observation" | "--generate-regression")) =
		mode.as_deref().and_then(|v| v.to_str())
	{
		let path = args.next().ok_or("expected a route")?;
		if matches!(flag, "--timeline" | "--watch") {
			if args.next().is_some() {
				return Err("unexpected timeline argument".into());
			}
			if flag == "--watch" {
				return timeline::watch(path.as_ref());
			}
			return timeline::run(path.as_ref());
		}
		let t = unuit_workbench::timeline::Timeline::load(path.as_ref())?;
		let dest = args.next().ok_or("expected an output file")?;
		let slice = if let Some(start) = args.next() {
			t.slice(
				start.to_str().ok_or("invalid step")?.parse()?,
				args.next().and_then(|s| s.to_str()?.parse().ok()).ok_or("expected end step")?,
			)?
		} else if flag == "--slice-observation" {
			return Err("expected first and last action steps".into());
		} else {
			t
		};
		if args.next().is_some() {
			return Err("unexpected route argument".into());
		}
		if flag == "--generate-regression" {
			slice.regression(dest.as_ref())?;
		} else {
			slice.save(dest.as_ref())?;
		}
		return Ok(());
	}
	if matches!(
		mode.as_deref().and_then(|v| v.to_str()),
		Some("--observe" | "--check-observation" | "--observation-actions")
	) {
		let file = args.next().ok_or("expected a scenario path")?;
		if args.next().is_some() {
			return Err("unexpected observation argument".into());
		}
		if mode.as_deref() == Some(std::ffi::OsStr::new("--observation-actions")) {
			for (step, id) in unuit_workbench::observe::actions(file.as_ref())? {
				println!("{step} {id}");
			}
			return Ok(());
		}
		unuit_workbench::observe::monitor(
			std::io::stdin().lock(),
			std::io::stderr().lock(),
			file.as_ref(),
			mode.unwrap() == "--check-observation",
		)?;
		return Ok(());
	}
	if std::env::args_os().nth(1).is_some_and(|s| s == "--stage") {
		return stage::run();
	}
	if std::env::args_os().nth(1).is_some_and(|s| {
		s == "--live-flow"
			|| s == "--flow"
			|| s == "--live-parts"
			|| s == "--parts"
			|| s == "--model"
			|| s == "--contract"
			|| s == "--diff"
			|| s == "--component"
			|| s == "--new-project"
			|| s == "--infer-layout"
			|| s == "--import-layout"
			|| s == "--layout"
			|| s == "--export-layout"
			|| s == "--export-actions"
			|| s == "--export-form"
			|| s == "--new-app"
			|| s == "--scaffold"
			|| s == "--live-project"
			|| s == "--project"
			|| s == "--preview"
			|| s == "--design"
			|| s == "--audit-routes"
			|| s == "--audit"
			|| s == "--replay"
			|| s == "--generate"
	}) {
		return designer::run();
	}
	Desktop::new(model()?, window::<0>())
		.window(window::<1>())
		.window(window::<2>())
		.movable_panes([1, 2], |m, k| m.work.scene().owner(k).unwrap())
		.dock_events(handle)
		.run(|m, w, _, f, signal, reply| {
			match signal {
				Signal::Opened if w == 0 => {
					let (tx, rx) = std::sync::mpsc::channel();
					m.timer = Some(tx);
					std::thread::spawn(move || {
						let mut paused = false;
						loop {
							use std::sync::mpsc::RecvTimeoutError::*;
							let control = if paused {
								rx.recv().map_err(|_| Disconnected)
							} else {
								rx.recv_timeout(std::time::Duration::from_millis(50))
							};
							match control {
								Ok(value) => {
									paused = value;
									continue;
								}
								Err(Disconnected) => break,
								Err(Timeout) => {}
							}

							if !reply.post(()) {
								break;
							}
						}
					});
					return Effect::Keep;
				}
				Signal::Opened => {
					m.work.opened(w);
					return Effect::Keep;
				}
				Signal::Message(()) => {
					if m.paused {
						return Effect::Keep;
					}
					m.tick += 1;
					return Effect::Changed;
				}
				Signal::Input(Outcome::Activate(80)) => {
					m.paused = !m.paused;
					if let Some(timer) = &m.timer {
						let _ = timer.send(m.paused);
					}
				}
				Signal::Input(Outcome::Activate(83)) if w != 0 => return Effect::Close,
				Signal::Input(Outcome::Activate(k @ 81..=83)) => {
					let key = match k {
						81 => DockKey::Undo,
						82 => DockKey::Redo,
						_ => DockKey::Detach,
					};
					let _ = handle(m, w, Bounds::default(), DockEvent::Key(key, false));
				}
				Signal::Input(Outcome::Changed(101) | Outcome::Submit(101)) => {
					m.gain = f.number(101).unwrap().display_value(f.field(101).unwrap().value());
				}
				Signal::Input(Outcome::Changed(103)) => m.bold = f.selected(103) == Some(2),
				Signal::Input(Outcome::Changed(104) | Outcome::Submit(104)) => {
					m.cycles = f.number(104).unwrap().display_value(f.field(104).unwrap().value());
				}
				Signal::Input(Outcome::Changed(201)) => m.title = f.field(201).unwrap().value().into(),
				Signal::Input(Outcome::Toggled(102, on)) => m.grid = on,
				Signal::CloseRequested if w != 0 => return Effect::Close,
				Signal::CloseRequested => return Effect::Quit,
				_ => return Effect::Keep,
			}
			m.revision += 1;
			Effect::Changed
		})?;
	Ok(())
}
