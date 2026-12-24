//! A native host. The graph painter is shared with a synthetic preview.
//! Only layout documents pass through the journal.
use super::*;
use crate::studio_spec::{Command, ModeId, PAGES, mode_title};
use flow_codegen::{DirectEdit, Document, Draw, Frame, Journal, Picture, SampleInk, Samples, Scene as Graph};
use std::cell::RefCell;
use unuit_workbench::PictureCanvas;
fn chart(level: u32) -> Picture {
	use SampleInk::*;
	let mut ops = vec![
		Draw::Clip {
			points: vec![[0, 0], [945, 0], [1000, 120], [1000, 1000], [0, 1000]],
		},
		Draw::Gradient {
			rect: [0, 0, 1000, 1000],
			from: Muted,
			to: Accent,
			vertical: false,
			opacity: 38,
		},
		Draw::Fill {
			points: vec![[875, 0], [945, 0], [1000, 120], [1000, 165]],
			ink: Accent,
		},
		Draw::CurveText {
			points: [[35, 233], [300, 45], [715, 207], [948, 155]],
			slot: 0,
			size: 112,
			ink: Primary,
		},
		Draw::Path {
			points: vec![[35, 680], [968, 680]],
			width: 6,
			ink: Muted,
		},
	];
	for i in 0..24u16 {
		let t = i as f32 / 24.;
		let h = ((0.5 + 0.32 * (t * 8. + level as f32 * 0.6).sin() + 0.1 * (t * 22.).cos()) * 570.) as u16;
		ops.push(Draw::Box {
			rect: [35 + i * 39, 910 - h, 28, h],
			radius: 16,
			ink: if i as u32 == level {
				Primary
			} else if (i as u32) < level {
				Accent
			} else {
				Muted
			},
		});
	}
	ops.push(Draw::Cubic {
		points: [[35, 618], [245, level as u16 * 30 + 210], [740, 170], [965, 460]],
		width: 12,
		ink: Primary,
	});
	ops.push(Draw::EndClip);
	Picture::new(ops).expect("bounded graph")
}
pub(crate) fn color(i: SampleInk) -> u32 {
	match i {
		SampleInk::Primary => GOLD,
		SampleInk::Accent => SEA,
		SampleInk::Muted => 0x4d6688,
	}
}
use crate::designer::stage_design::Design;
struct Host {
	design: Design,
	undo: Vec<Design>,
	pages: Vec<Document>,
	page: usize,
	journal: Journal,
	revision: u64,
	edit: DirectEdit,
	mode: ModeId,
	graphs: [Picture; 4],
	selected: Option<Id>,
	pressed: Option<Id>,
	levels: [u32; 4],
	samples: Samples,
	screen: RefCell<Option<(Frame, Graph<()>)>>,
	status: String,
}
fn layout(m: &Host, b: Bounds) -> Layout<Id> {
	let (tw, iw, gap) = (182., 266., 14.);
	let tx = if m.design.tools_right { b.w - tw } else { 0. };
	let ix = if m.design.inspector_right {
		b.w - iw - if m.design.tools_right { tw + gap } else { 0. }
	} else if m.design.tools_right {
		0.
	} else {
		tw + gap
	};
	let start = if m.design.tools_right { 0. } else { tw + gap } + if m.design.inspector_right { 0. } else { iw + gap };
	Layout::new(
		b.local(tx, 0., tw, b.h),
		m.revision,
		[
			Layer::new(1, b.local(start, 0., b.w - tw - iw - 2. * gap, b.h), m.revision),
			Layer::new(2, b.local(ix, 0., iw, b.h), m.revision),
		],
	)
}
fn draw(m: &Host, l: Layer<Id>, c: &mut Canvas<'_>) -> native::Result<()> {
	let b = l.bounds;
	let v = b.local(12., 80., b.w - 24., b.h - 94.);
	let frame = Frame {
		page: m.page as u32,
		revision: m.revision,
		viewport: v,
		scroll: 0.,
	};
	let mut cache = m.screen.borrow_mut();
	if cache.as_ref().is_none_or(|(f, _)| *f != frame) {
		*cache = Some((
			frame,
			Graph::new(m.pages[m.page].clone(), v.w, |_, _, _| Ok(((), 156.))).map_err(|_| "stage width")?,
		));
	}
	let scene = &cache.as_ref().unwrap().1;
	text(
		c,
		b.local(12., 4., b.w - 24., 32.),
		&format!("SIGNAL   /   {}        {}", PAGES[m.page].title, mode_title(m.mode)),
		20.,
		SEA,
	);
	text(
		c,
		b.local(12., 38., b.w - 24., 26.),
		&format!("→ {}   /   {}", PAGES[m.design.next(m.page)].title, m.status),
		14.,
		DIM,
	);
	let mut size = None;
	let mut error = None;
	c.clipped(v, |c| {
		let mut boxes = Vec::new();
		scene.visit(v, 0., |id, _, r, leaf| {
			if leaf.is_none() {
				return;
			}
			boxes.push((id, r));
			c.rect(r, 10., CARD, 0.);
			let preview = m.mode == ModeId::Sample;
			let i = id as usize - 1;
			let graph = if preview { m.samples.picture(id).unwrap() } else { &m.graphs[i] };
			let label = if preview {
				format!("CH   0{id}    /    SAMPLE")
			} else {
				format!("CH   0{id}    /    {:02}", m.levels[i])
			};
			if let Err(e) = c.picture(r.local(4., 4., r.w - 8., r.h - 8.), graph, color, |_| &label) {
				error = Some(e)
			}
		});
		if m.mode == ModeId::Edit
			&& let Some(id) = m.selected
			&& let Some(b) = flow_codegen::guides(&boxes, id, 0.5, |g| c.rect(g, 0., SEA, 0.))
		{
			c.rect(b, 8., GOLD, 2.);
			size = Some(b);
		}
	})
	.map_err(|_| "stage clip")?;
	if let Some(err) = error {
		return Err(format!("chart {err:?}").into());
	}
	if let Some(b) = size {
		text(
			c,
			l.bounds.local(l.bounds.w - 165., 6., 160., 26.),
			&format!("{:.1} × {:.1} DIP", b.w, b.h),
			13.,
			GOLD,
		);
	}

	Ok(())
}
fn pointer(m: &mut Host, _: Id, _: Bounds, e: DockEvent) -> bool {
	use dock_ui::Phase::*;
	let DockEvent::Pointer { pointer: p, .. } = e else { return false };
	let cache = m.screen.borrow();
	let Some((frame, scene)) = cache.as_ref() else { return false };
	if frame.revision != m.revision || p.phase == Cancel || p.at.is_none() {
		m.edit.cancel();
		m.pressed = None;
		return p.phase != Press;
	}
	let (x, y) = p.at.unwrap();
	match p.phase {
		Press => {
			if m.mode == ModeId::Sample {
				return false;
			}
			let hit = scene.pick(*frame, x, y).filter(|id| *id <= 4);
			if m.mode == ModeId::Edit && hit.is_some() {
				m.edit.press(scene, *frame, x, y);
			}
			m.pressed = hit;
			return hit.is_some();
		}
		Release => {
			let Some(id) = m.pressed.take() else { return true };
			if m.mode == ModeId::Run && scene.pick(*frame, x, y) == Some(id) {
				let n = &mut m.levels[id as usize - 1];
				*n = (*n + 1) % 24;
				m.graphs[id as usize - 1] = chart(*n);
			} else if m.mode == ModeId::Edit {
				m.selected = Some(id);
				match m.edit.release(scene, *frame, x, y) {
					Ok(Some(doc)) => {
						m.journal.record(frame.page, &m.pages[m.page], &doc);
						m.pages[m.page] = doc;
						m.status = format!("CH {id} を移動しました");
					}
					Err(err) => m.status = err,
					Ok(None) => {}
				}
			}
			m.revision += 1;
		}
		_ => {}
	}
	true
}
fn channels(source: &str) -> Result<Document, String> {
	let doc = Document::parse(source)?;
	use flow_codegen::Kind;
	if !doc
		.items()
		.all(|(id, k)| matches!((id, k), (1..=4, Kind::View) | (5.., Kind::Stack(_) | Kind::Row(_))))
		|| !(1..=4).all(|i| doc.kind(i) == Some(Kind::View))
	{
		return Err("expected channel views 1–4 and containers above 4".into());
	}
	Ok(doc)
}
#[test]
fn validate_channels() {
	for p in PAGES {
		assert!(channels(p.source).is_ok());
	}
	assert!(channels(&PAGES[0].source.replace("view|4|", "view|9|")).is_err());
}
pub(super) fn run() -> native::Result<()> {
	let mut samples = Samples::default();
	for id in 1..=4 {
		samples.register_picture(id, 148, chart(id * 4))?
	}
	let levels = [6, 11, 16, 21];
	let mut args = std::env::args_os().skip(2);
	let path = args.next();
	if args.next().is_some() {
		return Err("--stage [tools.unui|design.unstage]".into());
	}
	let design = Design::open(path.as_deref().map(std::path::Path::new))?;
	let (form, mut commands) = design.toolbar()?;
	let inspector = design.inspector()?;
	let host = Host {
		design,
		undo: Vec::new(),
		pages: PAGES.iter().map(|s| channels(s.source)).collect::<Result<_, _>>()?,
		page: 0,
		journal: Journal::default(),
		revision: 0,
		edit: DirectEdit::default(),
		mode: ModeId::Run,
		graphs: levels.map(chart),
		selected: None,
		pressed: None,
		levels,
		samples,
		screen: RefCell::new(None),
		status: "グラフをクリックして値を変更".into(),
	};
	let mut o = Options::new("UNUIT Stage", 1010);
	o.style = style();
	o.background = BG;
	o.attributes = o.attributes.with_inner_size(winit::dpi::LogicalSize::new(1210., 790.));
	Desktop::new(
		host,
		WindowSpec::new(0, o, Page::new(0, form).pane(2, inspector).compose(680., layout, draw)),
	)
	.dock_events(pointer)
	.run_with_root(move |m, _, _, f, sig: Signal<Id, ()>, reply| {
		let id = match sig {
			Signal::Input(Outcome::Activate(id)) => id,
			Signal::CloseRequested | Signal::Escape => return (Effect::Quit, None),
			_ => return (Effect::Keep, None),
		};
		m.edit.cancel();
		m.pressed = None;
		if reply.pane() == Some(2) {
			let previous = m.design.clone();
			m.status = match m.design.edit(id, m.page, f, &mut m.undo) {
				Ok(msg) => msg,
				Err(err) => err.to_string(),
			};
			m.revision += 1;
			let mut replacement = None;
			if m.design.toolbar_changed(&previous) {
				let (new, bindings) = m.design.toolbar().expect("validated toolbar");
				commands = bindings;
				replacement = Some(new);
			}
			return (Effect::Changed, replacement);
		}
		m.selected = None;
		m.status.clear();
		match commands.get(&id).copied() {
			Some(Command::Mode(mode, help)) => {
				m.mode = mode;
				m.status = help.into()
			}
			Some(Command::Next) => m.page = m.design.next(m.page),
			Some(action @ (Command::Undo | Command::Redo)) => {
				if !m.journal.step(matches!(action, Command::Redo), |p, old, new| {
					let i = p as usize;
					if m.pages[i] != *old {
						return false;
					}
					m.page = i;
					m.pages[i] = new.clone();
					true
				}) {
					m.status = "履歴の端です".into()
				}
			}
			Some(Command::Diff) => {
				m.status = if let Some((page, to, from)) = m.journal.candidate(false) {
					format!(
						"画面 {}    /    変更 ID  {:?}",
						page + 1,
						from.differences(to).iter().map(|d| d.id).collect::<Vec<_>>()
					)
				} else {
					"変更はありません".into()
				}
			}
			_ => return (Effect::Keep, None),
		}
		m.revision += 1;
		(Effect::Changed, None)
	})
	.map(|_| ())
}
