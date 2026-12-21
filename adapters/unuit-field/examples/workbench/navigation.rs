//! Edit the command graph without running product code.
use super::*;
#[path = "board.rs"]
mod board;
enum Undo {
	Wires(usize, Vec<(Id, Wiring)>),
	Edge(usize, Id, String),
	Layout(usize, Id, board::Structure),
	Order(usize, Id, Id),
	Link(usize, Option<usize>),
	Place(usize, u32, u32, u32, String),
}
struct EditorWindow {
	dir: std::path::PathBuf,
	child: std::process::Child,
	base: String,
	applied: u32,
}
struct ProjectPreview {
	send: std::sync::mpsc::SyncSender<String>,
	manifest: Vec<String>,
	accepted: String,
	pending: Option<(Step, Revision)>,
	undo: Vec<Revision>,
	redo: Vec<Revision>,
}
fn signature(app: &project::Project) -> Vec<String> {
	let mut lines: Vec<_> = app
		.encode()
		.lines()
		.map(|line| {
			// The document carries the editable target. Keep every other manifest field exact.
			if !line.starts_with(">\t") {
				return line.to_owned();
			}
			let mut parts: Vec<_> = line.split('\t').collect();
			if let Some((name, _)) = parts[3].split_once('@') {
				parts[3] = name
			}
			if parts.len() == 6 && parts[4] == "none" {
				parts[5] = "-";
			}
			parts.join("\t")
		})
		.collect();
	lines.sort();
	lines
}
pub(super) fn snapshot(app: &project::Project) -> native::Result<String> {
	app.check()?;
	let mut packet = String::new();
	// Mirror the compiler: the project manifest owns command destinations.
	for (i, page) in app.pages.iter().enumerate() {
		let source = app.connected(i).encode(MAX_ID);
		if packet.len() + source.len() + 40 > 16_000_000 {
			return Err("project exceeds preview limit".into());
		}
		writeln!(packet, "{} {} {}", page.window, page.page, source.len())?;
		packet.push_str(&source)
	}
	Ok(packet)
}
#[derive(Clone)]
struct Revision {
	docs: String,
	placement: Option<(Id, bool)>,
}
#[derive(Clone, Copy)]
enum Step {
	Apply,
	Undo,
	Redo,
}
impl ProjectPreview {
	fn submit(&mut self, app: &project::Project, step: Step, placement: Option<(Id, bool)>) -> native::Result<String> {
		if self.pending.is_some() {
			return Err("反映結果を待っています".into());
		}
		let next = match step {
			Step::Apply => {
				if signature(app) != self.manifest {
					return Err("画面・遷移の変更には再生成が必要です".into());
				}
				Revision {
					docs: snapshot(app)?,
					placement,
				}
			}
			Step::Undo => self.undo.last().ok_or("復帰する版がありません")?.clone(),
			Step::Redo => self.redo.last().ok_or("再適用できる版がありません")?.clone(),
		};
		let mut packet = String::new();
		if let Some((id, join)) = next.placement {
			writeln!(packet, "WINDOW {id} {}", if join { "join" } else { "detach" })?;
		}
		packet.push_str(&next.docs);
		if packet.len() > 16_000_000 {
			return Err("project exceeds preview limit".into());
		}
		self.send.try_send(packet)?;
		self.pending = Some((step, next));
		Ok("実行中の全画面を照合中".into())
	}
	fn finish(&mut self, ok: bool) {
		let Some((step, next)) = self.pending.take() else { return };
		if !ok {
			return;
		}
		if next.docs == self.accepted && next.placement.is_none() {
			return;
		}
		let inverse = Revision {
			docs: std::mem::replace(&mut self.accepted, next.docs),
			placement: next.placement.map(|(id, join)| (id, !join)),
		};
		match step {
			Step::Apply => {
				self.redo.clear();
				self.undo.push(inverse)
			}
			Step::Undo => {
				self.undo.pop();
				self.redo.push(inverse)
			}
			Step::Redo => {
				self.redo.pop();
				self.undo.push(inverse)
			}
		}
		while self.undo.len() > 32 || self.undo.len() > 1 && self.undo.iter().map(|d| d.docs.len()).sum::<usize>() > 32 * 1024 * 1024 {
			self.undo.remove(0);
		}
	}
}
type Raster = ([u32; 6], Vec<u32>);
type Incoming = (Raster, Option<[u32; 5]>);
struct Graph {
	serial: u32,
	inbox: std::sync::Arc<std::sync::Mutex<Option<Incoming>>>,
	samples: std::collections::BTreeMap<(u32, u32), flow_codegen::Samples>,
	board: Option<board::Board>,
	live: Option<ProjectPreview>,
	app: project::Project,
	origin: std::path::PathBuf,
	dir: std::path::PathBuf,
	rev: u64,
	cmd: usize,
	selected: usize,
	top: usize,
	dest: usize,
	status: String,
	failed: bool,
	history: Vec<Undo>,
	editors: std::collections::BTreeMap<usize, EditorWindow>,
}
fn layout(m: &Graph, b: Bounds) -> Layout<Id> {
	if let Some(panel) = &m.board {
		return panel.layout(m, b);
	}
	let mut layers = vec![Layer::new(0, b, m.rev)];
	let mut button = |id, x, y, w, h| layers.push(Layer::new(id, b.local(x, y, w, h), m.rev).action(id));
	for j in 0..9 {
		if m.top + j < m.app.actions.len() {
			button(100 + j as Id, 26., 139. + j as f32 * 54., b.w * 0.56 - 43., 47.)
		}
		if m.dest + j < m.app.pages.len() {
			button(200 + j as Id, b.w * 0.56 + 16., 139. + j as f32 * 54., b.w * 0.44 - 120., 47.);
			button(300 + j as Id, b.w - 98., 139. + j as f32 * 54., 72., 47.)
		}
	}
	for (id, x) in [(1, 26.), (2, 86.), (3, b.w * 0.56 + 16.), (4, b.w * 0.56 + 76.)] {
		button(id, x, 633., 52., 35.)
	}
	for (id, x) in [(5, b.w - 557.), (6, b.w - 424.), (7, b.w - 291.), (8, b.w - 158.)] {
		button(id, x, 21., 125., 40.)
	}
	for id in 11..=14 {
		button(id, 26. + 118. * (id - 11) as f32, 675., 110., 40.)
	}
	if m.live.is_some() {
		button(16, 508., 675., 116., 40.);
		button(17, 630., 675., 116., 40.);
		button(44, 750., 675., 105., 40.)
	}
	button(18, b.w * 0.56 - 160., 83., 134., 42.);
	button(15, b.w - 690., 21., 125., 40.);
	button(9, b.w - 273., 675., 116., 40.);
	button(10, b.w - 146., 675., 120., 40.);
	Layout::new(b.local(26., 81., 180., 48.), m.rev, layers)
}
fn draw(m: &Graph, l: Layer<Id>, c: &mut Canvas<'_>) -> native::Result<()> {
	if let Some(panel) = &m.board {
		return panel.draw(m, l, c);
	}
	let b = l.bounds;
	let a = |x, y, w, h| b.local(x, y, w, h);
	let app = &m.app;
	let sel = app.actions.get(m.cmd);
	if l.id == 0 {
		c.rect(b, 0., BG, 0.);
		text(
			c,
			a(26., 18., b.w - 735., 46.),
			&format!("UI Workbench    /    {}", app.name),
			24.,
			TEXT,
		);
		c.rect(a(26., 79., b.w - 52., 1.), 0., 0x314961, 0.);
		text(c, a(26., 90., 530., 38.), "01     起点の操作を選択     /     COMMAND", 16., SEA);
		text(
			c,
			a(b.w * 0.56 + 16., 90., 385., 38.),
			"02     遷移先を指定     /     SCREEN",
			16.,
			GOLD,
		);
		text(
			c,
			a(157., 631., 300., 38.),
			&format!("{} / {} 操作", m.top + 1, app.actions.len()),
			14.,
			DIM,
		);
		text(
			c,
			a(b.w * 0.56 + 150., 631., 260., 38.),
			&format!("{} / {} 画面", m.dest + 1, app.pages.len()),
			14.,
			DIM,
		);
		text(
			c,
			a(508., 675., b.w - 790., 40.),
			&if m.live.is_some() {
				String::new()
			} else {
				format!("編集   /   {}", app.pages[m.selected].name)
			},
			15.,
			SEA,
		);
		let status = app.check();
		let label = match &status {
			Ok(()) if m.failed => format!("確認が必要です    /    {}", m.status),
			Ok(()) => format!("遷移 OK    /    {}", m.status),
			Err(e) => format!("接続エラー    /    {e}    /    {}", m.status),
		};
		text(
			c,
			a(26., 714., b.w - 52., 26.),
			&label.replace(['\n', '\r', '\t'], " "),
			16.,
			if status.is_ok() && !m.failed { SEA } else { 0xff9689 },
		);
		return Ok(());
	}
	let (left, right, on, color) = if l.id >= 300 {
		("選択".into(), String::new(), m.selected == m.dest + (l.id - 300) as usize, SEA)
	} else if l.id >= 200 {
		let i = m.dest + (l.id - 200) as usize;
		let p = &app.pages[i];
		(
			format!(
				"{}{}    /    {}",
				if m.editors.contains_key(&i) { "● " } else { "" },
				p.name,
				p.title
			),
			format!("窓 {}    画面 {}", p.window, p.page),
			sel.is_some_and(|s| s.target == Some(i)),
			GOLD,
		)
	} else if l.id >= 100 {
		let i = m.top + (l.id - 100) as usize;
		let t = &app.actions[i];
		let p = &app.pages[t.source];
		(
			format!("{}    #{}    {}", p.name, t.id, t.link),
			t.target.map_or("製品処理".into(), |j| format!("→    {}", app.pages[j].name)),
			m.cmd == i,
			SEA,
		)
	} else {
		let label: &str = match l.id {
			1 | 3 => "‹",
			2 | 4 => "›",
			5 => "取り消す",
			18 => "配置を編集",
			15 => "接続診断",
			16 => "一括反映",
			17 => "前版に戻す",
			44 => "再適用",
			6 => "接続を外す",
			7 => "別名保存",
			9 => "別窓へ分離",
			10 => "起点窓へ",
			11 => "画面編集",
			12 => "編集取込",
			13 => "画面複製",
			14 => "製品雛形",
			_ => "Rust 生成",
		};
		(label.into(), String::new(), l.id == 8, SEA)
	};
	c.rect(b, 7., if on { 0x213e51 } else { CARD }, 0.);
	if on {
		c.rect(a(1., 8., 4., b.h - 16.), 2., color, 0.)
	}
	let width = if right.is_empty() { b.w - 22. } else { b.w - 158. };
	text(c, a(14., 0., width, b.h), &left, 16., if on { color } else { TEXT });
	if !right.is_empty() {
		text(c, a(b.w - 138., 0., 130., b.h), &right, 14., if on { color } else { DIM })
	}
	Ok(())
}
pub(super) fn run(path: &std::path::Path) -> native::Result<()> {
	let app = project::Project::load(path, false)?;

	let live = std::env::args_os().nth(1).is_some_and(|s| s == "--live-project");
	let mut samples = std::collections::BTreeMap::new();
	if let Some(root) = std::env::var_os("UNUIT_WORKBENCH_SAMPLES") {
		for page in &app.pages {
			let (w, p) = (page.window, page.page);
			let file = std::path::Path::new(&root).join(format!("{w}-{p}.samples"));
			if file.try_exists()? {
				let packet = project::read(&file, false)?;
				let set = flow_codegen::Samples::parse(&packet).ok_or_else(|| format!("invalid samples: {}", file.display()))?;
				samples.insert((w, p), set);
			}
		}
	}
	let model = Graph {
		serial: 0,
		inbox: Default::default(),
		samples,
		board: None,
		live: None,
		origin: std::path::absolute(path)?,
		app,
		dir: std::path::absolute(path)?.parent().unwrap().to_owned(),
		rev: 0,
		cmd: 0,
		selected: 0,
		top: 0,
		dest: 0,
		failed: false,
		status: "操作を選び、右側の遷移先を指定".into(),
		history: vec![],
		editors: Default::default(),
	};
	let mut o = Options::new("UNUIT Project", 1040);
	o.margin = 0;
	o.background = BG;
	o.style = style();
	o.attributes = o.attributes.with_inner_size(winit::dpi::LogicalSize::new(1410., 875.));
	let p = Page::new(0, Form::new([]).unwrap())
		.compose(740., layout, draw)
		.view_input(board::input)
		.tab_actions(
			(1..=if live { 17 } else { 15 })
				.chain(18..=44)
				.chain(400..412)
				.chain(100..109)
				.chain(200..209)
				.chain(300..309),
		);
	let mut fonts = unuit_field::software::Fonts::system()?;
	if let Some(p) = model.app.presentation() {
		p.apply_fonts(&mut fonts)?;
	}
	if let Ok(symbols) = std::env::var("UNUIT_WORKBENCH_SYMBOLS") {
		for symbol in symbols.chars() {
			fonts.ensure_symbol(symbol)?;
		}
	}
	Desktop::new(model, WindowSpec::new(0, o, p))
		.with_fonts(fonts)
		.run(|m, _, _, _, s: Signal<Id, Edit>, reply| {
			let k = match s {
				Signal::Opened if live && m.live.is_none() => {
					match snapshot(&m.app) {
						Ok(accepted) => {
							m.live = Some(ProjectPreview {
								send: {
									let inbox = m.inbox.clone();
									let wake = reply.clone();
									preview::pipe_frames(
										move |e| reply.post(e),
										|_| false,
										move |header, delta, data| {
											*inbox.lock().unwrap() = Some(((header, data), delta));
											wake.post(Edit::Action(31))
										},
									)
								},
								manifest: signature(&m.app),
								accepted,
								pending: None,
								undo: vec![],
								redo: vec![],
							});
							m.status = "ライブ接続   /   編集取込後に一括反映".into()
						}
						Err(e) => {
							m.status = e.to_string();
							m.failed = true;
						}
					}
					m.rev += 1;
					return Effect::Changed;
				}
				Signal::Message(Edit::Action(31)) => {
					let packet = m.inbox.lock().unwrap().take();
					if let (Some(panel), Some(frame)) = (&mut m.board, packet)
						&& let Some(result) = panel.update(frame)
					{
						m.failed = result.is_err();
						m.status = result.unwrap_or_else(|e| e.to_string());
						if let Err(e) = panel.pump(&mut m.serial, None) {
							m.failed = true;
							m.status = e.to_string()
						}
						m.rev += 1;
						return Effect::Changed;
					}
					return Effect::Keep;
				}
				Signal::Message(Edit::Inspection(words)) => {
					let result = board::inspect(m, words);
					m.failed = result.is_err();
					m.status = result.unwrap_or_else(|e| e.to_string());
					m.rev += 1;
					return Effect::Changed;
				}
				Signal::Message(Edit::Feedback(code @ 0x80000001..=0xbfffffff)) => {
					if let Some(panel) = &mut m.board
						&& let Err(e) = panel.pump(&mut m.serial, Some(code & 0x3fffffff))
					{
						m.failed = true;
						m.status = e.to_string();
						m.rev += 1;
						return Effect::Changed;
					}
					return Effect::Keep;
				}
				Signal::Message(Edit::Feedback(code)) => {
					if let Some(l) = &mut m.live
						&& l.pending.is_some()
					{
						m.failed = code != 0;
						l.finish(!m.failed);
						if m.failed {
							m.status = "一括反映を拒否  /  すべての画面を維持".into()
						} else {
							m.status = "全画面に反映済み".into()
						}
					}
					m.rev += 1;
					return Effect::Changed;
				}
				Signal::Message(Edit::Disconnected) => {
					m.live = None;
					if let Some(panel) = &mut m.board {
						panel.cancel()
					}
					m.status = "接続終了".into();
					m.rev += 1;
					return Effect::Changed;
				}

				Signal::Input(Outcome::Activate(id)) => id,
				Signal::CloseRequested | Signal::Escape => return Effect::Quit,
				_ => return Effect::Keep,
			};
			if k == 18 || m.board.is_some() && !matches!(k, 5 | 16 | 17 | 44) {
				let result = board::handle(m, k);
				m.failed = result.is_err();
				m.status = result.unwrap_or_else(|e| e.to_string());
				m.rev += 1;
				return Effect::Changed;
			}
			if k == 7
				&& m.history
					.iter()
					.any(|h| matches!(h, Undo::Order(..) | Undo::Layout(..) | Undo::Edge(..) | Undo::Wires(..)))
			{
				let result = manage(m, 18);
				m.failed = result.is_err();
				m.status = result.unwrap_or_else(|e| e.to_string());
				m.rev += 1;
				return Effect::Changed;
			}
			if k == 44 || (11..=17).contains(&k) {
				if let Some(panel) = &mut m.board {
					panel.cancel()
				}
				let result = manage(m, k);
				m.failed = result.is_err();
				m.status = result.unwrap_or_else(|e| e.to_string());
				m.rev += 1;
				return Effect::Changed;
			}
			if m.failed {
				m.status.clear();
				m.failed = false;
			}
			let g = &mut m.app;
			match k {
				300..=308 if m.dest + ((k - 300) as usize) < g.pages.len() => {
					m.selected = m.dest + (k - 300) as usize;
					m.status = format!("編集対象   {}", g.pages[m.selected].name)
				}
				1 => m.top = m.top.saturating_sub(9),
				2 if m.top + 9 < g.actions.len() => m.top += 9,
				3 => m.dest = m.dest.saturating_sub(9),
				4 if m.dest + 9 < g.pages.len() => m.dest += 9,
				5 => {
					match m.history.pop() {
						Some(Undo::Wires(i, changes)) => {
							let id = changes[0].0;
							let d = &mut g.pages[i].document;
							for (key, wiring) in changes {
								d.nodes.iter_mut().find(|n| n.id == key).unwrap().wiring = wiring
							}
							if let Some(panel) = &mut m.board {
								panel.cancel();
								m.selected = i;
								panel.pick(d, id)
							}
						}
						Some(Undo::Edge(i, id, old)) => {
							board::set_edge(g, i, id, old);
							if let Some(panel) = &mut m.board {
								panel.cancel();
								m.selected = i;
								panel.pick(&g.pages[i].document, id)
							}
						}
						Some(Undo::Layout(i, id, tree)) => {
							let d = &mut g.pages[i].document;
							tree.restore(d);
							if let Some(panel) = &mut m.board {
								panel.cancel();
								m.selected = i;
								panel.pick(d, id)
							}
						}
						Some(Undo::Order(i, a, b)) => {
							board::swap(&mut g.pages[i].document, a, b);
							if let Some(panel) = &mut m.board {
								panel.cancel();
								m.selected = i;
								panel.pick(&g.pages[i].document, a);
							}
						}
						Some(Undo::Place(i, w, p, width, title)) => {
							let s = &mut g.pages[i];
							s.window = w;
							s.page = p;
							s.width = width;
							s.title = title;
						}
						Some(Undo::Link(i, to)) => {
							g.actions[i].target = to;
							m.cmd = i;
							m.top = i / 9 * 9;
						}
						None => (),
					}
					m.status = "直前の変更を取り消しました".into()
				}
				9 | 10 if !g.actions.is_empty() => {
					if let Some(i) = g.actions[m.cmd].target.filter(|&i| i != 0) {
						let from = &g.pages[g.actions[m.cmd].source];
						let p = &g.pages[i];
						let (w, page, width, title) = if k == 9 {
							let w = (1..).find(|v| !g.pages.iter().any(|q| q.window == *v)).unwrap();
							(w, 1, p.width, p.name.clone())
						} else {
							let page = (1..)
								.find(|v| !g.pages.iter().any(|q| q.window == from.window && q.page == *v))
								.unwrap();
							(from.window, page, from.width, from.title.clone())
						};
						m.history.push(Undo::Place(i, p.window, p.page, p.width, p.title.clone()));
						let p = &mut g.pages[i];
						p.window = w;
						p.page = page;
						p.width = width;
						p.title = title;
						m.status = "遷移先の所属を変更しました".into()
					} else {
						m.status = "主画面以外の遷移先を選択してください".into()
					}
				}
				7 | 8 => {
					let result = g.check().and_then(|_| {
						let (ext, data) = if k == 7 { (".unapp", g.encode()) } else { (".rs", g.rust()?) };
						document::save(&m.dir, ext, &data).map_err(|e| e.to_string())
					});
					m.failed = result.is_err();
					m.status = match result {
						Ok(p) => format!("保存   {}", p.display()),
						Err(e) => e,
					};
				}
				100..=108 if m.top + ((k - 100) as usize) < g.actions.len() => m.cmd = m.top + (k - 100) as usize,
				6 | 200..=208 if !g.actions.is_empty() => {
					let next = if k == 6 { None } else { Some(m.dest + (k - 200) as usize) };
					if next.is_none_or(|i| i < g.pages.len()) {
						let a = &mut g.actions[m.cmd];
						if a.target != next {
							m.history.push(Undo::Link(m.cmd, a.target));
							a.target = next;
							m.status = "変更あり".into();
						}
					}
				}
				_ => (),
			}
			m.rev += 1;
			Effect::Changed
		})?;
	Ok(())
}

fn directory(base: &std::path::Path) -> native::Result<std::path::PathBuf> {
	for i in 1..=10000 {
		let dir = base.join(format!("studio_{i:05}"));
		match std::fs::create_dir(&dir) {
			Ok(()) => return Ok(dir),
			Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
			Err(e) => return Err(e.into()),
		}
	}
	Err("no available revision".into())
}
fn manage(m: &mut Graph, action: Id) -> native::Result<String> {
	let g = &mut m.app;
	if matches!(action, 16 | 17 | 44) {
		return m.live.as_mut().ok_or("未接続")?.submit(
			g,
			match action {
				17 => Step::Undo,
				44 => Step::Redo,
				_ => Step::Apply,
			},
			None,
		);
	}
	if action == 15 {
		let baseline = m.origin.with_extension("ports");
		let model = m.origin.with_extension("unmodel");
		let mut checked = vec![];
		if model.try_exists()? {
			g.check_model(&project::read(&model, false)?, None)?;
			checked.push("型")
		}
		if baseline.try_exists()? {
			g.compare_contract(&project::read(&baseline, false)?, None)?;
			checked.push("契約")
		}
		if checked.is_empty() {
			return Err("比較用の .unmodel または .ports がありません".into());
		}
		return Ok(format!("{} を照合しました", checked.join("・")));
	}
	let selected = m.selected;
	let mut edits = std::collections::BTreeMap::new();
	if action == 11 {
		if m.editors.contains_key(&selected) {
			return Err("この画面は編集中です".into());
		}
		let page = &g.pages[selected];
		let input = m.dir.join(format!("{}.unui", page.name));
		let (doc, next) = document::read_file(&input)?;
		let base = doc.encode(next);
		if page.document.encode(next) != base {
			return Err("別の編集が保存されています".into());
		}
		let dir = directory(&m.dir)?;
		let mut cmd = std::process::Command::new(std::env::current_exe()?);
		cmd.arg("--design").arg(input).current_dir(&dir);
		let model = m.origin.with_extension("unmodel");
		if model.try_exists()? {
			cmd.arg("--schema").arg(model);
		}
		let child = cmd.spawn()?;
		m.editors.insert(
			selected,
			EditorWindow {
				dir,
				child,
				base,
				applied: 0,
			},
		);
		return Ok(format!("{} 画面を編集中   /   各窓で保存して編集取込", m.editors.len()));
	}
	if action == 12 {
		let mut closed = vec![];
		for (&i, e) in &mut m.editors {
			let status = e.child.try_wait()?;
			if status.is_some() {
				closed.push(i)
			}
			let rev = document::revisions(&e.dir, ".unui")?;
			if rev == e.applied {
				continue;
			}
			let name = &g.pages[i].name;
			let (base, n) = document::read_file(&m.dir.join(format!("{name}.unui")))?;
			if base.encode(n) != e.base || base.encode(n) != g.pages[i].document.encode(n) {
				return Err(format!("{name}: revision conflict").into());
			}
			let (doc, next) = document::read_file(&e.dir.join(format!("workbench_form_{rev:06}.unui")))?;
			edits.insert(i, (doc.encode(next), rev));
		}
		if edits.is_empty() {
			for i in closed {
				m.editors.remove(&i);
			}
			return Ok("新しい保存はありません".into());
		}
	}
	if action == 18 && !m.editors.is_empty() {
		return Err("画面編集を取り込んでください".into());
	}
	if matches!(action, 14 | 18) {
		g.check()?
	}
	let dir = directory(&m.dir)?;
	let write = |name: &str, code: &str| -> native::Result<()> {
		let mut f = std::fs::File::create_new(dir.join(name))?;
		f.write_all(code.as_bytes())?;
		f.sync_all()?;
		Ok(())
	};
	let mut manifest = g.encode();
	let mut docs = vec![];
	for (i, p) in g.pages.iter().enumerate() {
		let file = format!("{}.unui", p.name);
		let data = if let Some((data, _)) = edits.get(&i) {
			data.clone()
		} else {
			let (doc, next) = document::read_file(&m.dir.join(&file))?;
			let mut expected = p.document.clone();
			for edit in m.history.iter().rev() {
				if let Undo::Wires(j, changes) = edit
					&& *j == i
				{
					for (id, wiring) in changes {
						expected.nodes.iter_mut().find(|n| n.id == *id).unwrap().wiring.clone_from(wiring)
					}
				}
				if let Undo::Edge(j, id, old) = edit
					&& *j == i
				{
					expected.nodes.iter_mut().find(|n| n.id == *id).unwrap().link.clone_from(old)
				}
				if let Undo::Layout(j, _, tree) = edit
					&& *j == i
				{
					tree.restore(&mut expected)
				}
				if let Undo::Order(j, a, b) = *edit
					&& j == i
				{
					board::swap(&mut expected, a, b)
				}
			}
			if doc.encode(next) != expected.encode(next) {
				return Err(format!("{} has changed on disk", p.name).into());
			}
			p.document
				.encode(next.max(p.document.nodes.iter().map(|n| n.id + 1).max().unwrap()))
		};
		write(&file, &data)?;
		docs.push(data);
	}
	if action == 13 {
		let p = &g.pages[selected];
		let id = (1..)
			.find(|i| !g.pages.iter().any(|a| a.window == p.window && a.page == *i))
			.unwrap();
		let name = (1..)
			.map(|n| format!("screen_{n}"))
			.find(|n| n != &g.name && !g.pages.iter().any(|p| &p.name == n))
			.unwrap();
		write(&format!("{name}.unui"), &docs[selected])?;
		writeln!(manifest, "{name}\t{}\t{id}\t{}\t{}\t{}", p.window, p.width, p.height, p.title)?;
		for a in g.actions.iter().filter(|a| a.source == selected) {
			writeln!(manifest, ">\t{name}\t{}\t{}\t{}\t-", a.id, a.link, a.kind)?;
		}
	}
	for &index in edits.keys() {
		let page = &g.pages[index];
		let prefix = format!(">\t{}\t", page.name);
		manifest = manifest
			.lines()
			.filter(|l| !l.starts_with(&prefix))
			.map(|s| format!("{s}\n"))
			.collect();
		let doc = Document::parse(&docs[index]).ok_or("invalid document")?.0;
		for n in doc.nodes.iter().filter(|n| matches!(n.kind, Kind::Action | Kind::Primary)) {
			let kind = if let Some((_, k)) = n.link.split_once('@') {
				match doc.target(k).ok_or("missing target")?.kind {
					Kind::Check => "flag",
					Kind::Slider | Kind::Numeric => "number",
					_ => "row",
				}
			} else {
				"none"
			};
			let to = g
				.actions
				.iter()
				.find(|a| a.source == index && a.id == n.id && a.link == n.link && a.kind == kind)
				.and_then(|a| a.target)
				.map_or("-", |j| g.pages[j].name.as_str());
			writeln!(manifest, "{prefix}{}\t{}\t{kind}\t{to}", n.id, n.link)?;
		}
	}
	let name = format!("{}.unapp", g.name);
	write(&name, &manifest)?;
	let path = dir.join(name);
	let next = project::Project::load(&path, false)?;
	if action == 14 {
		scaffold::generate(&path, &dir.join("app"))?;
		return Ok(format!("製品雛形   {}", dir.join("app").display()));
	}
	let diff = next.compare_contract(&g.contract(None), None);
	for (i, (base, rev)) in edits {
		let e = m.editors.get_mut(&i).unwrap();
		e.base = base;
		e.applied = rev;
	}
	if action == 12 {
		m.editors
			.retain(|_, e| !matches!(e.child.try_wait(), Ok(Some(_))) || document::revisions(&e.dir, ".unui").ok() != Some(e.applied));
	}
	*g = next;
	m.board = None;
	m.history.clear();
	m.cmd = 0;
	m.selected = 0;
	m.top = 0;
	m.dest = 0;
	m.dir = dir;
	Ok(format!("{}   {}", diff.err().unwrap_or_else(|| "新版".into()), path.display()))
}

#[test]
fn accepted_workspace_history_only() {
	let mut p = ProjectPreview {
		send: std::sync::mpsc::sync_channel(1).0,
		manifest: vec![],
		accepted: "A".into(),
		pending: None,
		undo: vec![],
		redo: vec![],
	};
	let submit = |p: &mut ProjectPreview, step, doc: &str, placement, ok| {
		p.pending = Some((
			step,
			Revision {
				docs: doc.into(),
				placement,
			},
		));
		p.finish(ok)
	};
	submit(&mut p, Step::Apply, "B", Some((2, true)), true);
	submit(&mut p, Step::Apply, "C", None, true);
	submit(&mut p, Step::Undo, "B", None, false);
	assert_eq!((p.accepted.as_str(), p.undo.len()), ("C", 2));
	submit(&mut p, Step::Undo, "B", None, true);
	assert_eq!(p.undo.last().unwrap().placement, Some((2, false)));
	submit(&mut p, Step::Undo, "A", Some((2, false)), true);
	assert_eq!(p.redo.last().unwrap().placement, Some((2, true)));
	submit(&mut p, Step::Redo, "B", Some((2, true)), true);
	assert_eq!(p.redo.last().unwrap().docs, "C");
	submit(&mut p, Step::Apply, "D", None, true);
	assert!(p.redo.is_empty());
}
