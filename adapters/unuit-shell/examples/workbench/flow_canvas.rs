//! Native preview of a Flow document. Product data never enters this process.
use super::*;
use flow_codegen::{Document as Flow, Kind as Item, Scene as Tree};
use std::{
	cell::RefCell,
	sync::{Arc, mpsc::SyncSender},
};
use tools::*;
use unuit_ui::{software::Run, standard::Prepared};
use unuit_workbench::PictureCanvas;
type Preview = Tree<Arc<Run>>;
struct Cache {
	scene: Option<Preview>,
	scale: f32,
	hits: Vec<(Id, Bounds)>,
	height: f32,
	source: String,
	width: f32,
}
enum Message {
	Edit(Edit),
	Snapshot(String),
}
struct StudioFlow {
	pages: Vec<(PathBuf, Flow)>,
	current: usize,
	positions: Vec<(Option<Id>, f32)>,
	journal: flow_codegen::Journal,
	diff: Option<(Vec<flow_codegen::Difference>, usize)>,
	epoch: u64,
	samples: flow_codegen::Samples,
	history: Revisions,
	conflict: Option<(u64, Vec<String>)>,
	inspecting: bool,

	editor: EditorState,
	cache: RefCell<Cache>,
	revision: u64,
	scroll: f32,
	reply: Option<ReplyTo<Id, Message>>,
	drag: Option<Id>,
	hover: Option<Id>,
	send: Option<SyncSender<String>>,
	pending: Option<String>,
}
fn key(row: &str) -> Option<u32> {
	row.split('|').nth(1)?.parse().ok()
}
impl StudioFlow {
	fn source(&self) -> String {
		format!("UNFLOW|1\n{}\n", self.editor.rows.join("\n"))
	}
	fn select(&mut self, k: Id) -> native::Result<()> {
		self.editor.index = self
			.editor
			.rows
			.iter()
			.position(|line| key(line) == Some(k))
			.ok_or("対象が変更されました")?;
		Ok(())
	}
	fn snapshot(&mut self, f: &mut Form<Id>, data: &str) -> native::Result<()> {
		let (header, body) = data.split_once('\n').ok_or("header")?;
		let (epoch, id) = header.split_once(' ').ok_or("version")?;
		let (epoch, id) = (epoch.parse::<u64>()?, id.parse::<Id>()?);
		if epoch < self.epoch {
			return Ok(());
		}
		let (samples, doc) = body
			.split_once("\n\n")
			.or_else(|| body.strip_prefix('\n').map(|s| ("", s)))
			.ok_or("snapshot")?;
		let samples = flow_codegen::Samples::parse(samples).ok_or("samples")?;
		let doc = Flow::parse(doc)?;
		let rows: Vec<String> = doc.encode().lines().skip(1).map(String::from).collect();
		if samples != self.samples {
			self.samples = samples;
			self.cache.borrow_mut().scene = None;
		}
		let clean = self.pending.is_none()
			&& !f.composing()
			&& self.drag.is_none()
			&& self.editor.rows == self.history.entries[self.history.cursor];
		if epoch != self.epoch {
			if !clean || self.conflict.is_some() {
				self.conflict = Some((epoch, rows));
				return Err("実行側に変更あり。編集中の配置を保護しました".into());
			}
			self.epoch = epoch;
			self.editor.rows = rows;
			self.history = Revisions::new(&self.editor.rows);
			self.editor.index = 0;
		} else if !clean || id == 0 {
			return Ok(());
		}
		if id != 0 {
			self.select(id)?;
		}
		*f = self.editor.form()?;
		f.notice(Severity::Info, format!("実行側と同期   /   版 {epoch}"));
		Ok(())
	}
	fn checkpoint(&mut self) -> native::Result<()> {
		let doc = Flow::parse(&self.source())?;
		let prev = &mut self.pages[self.current].1;
		if *prev != doc {
			self.journal.record(self.current as u32, prev, &doc);
			*prev = doc;
			self.diff = None;
		}
		Ok(())
	}
	fn navigate(&mut self, f: &mut Form<Id>, action: Id) -> native::Result<()> {
		self.checkpoint()?;
		self.positions[self.current] = (key(&self.editor.rows[self.editor.index]), self.scroll);
		if action == DIFF {
			if let Some((rows, index)) = &mut self.diff {
				*index = (*index + 1) % rows.len();
			} else {
				let (id, new, old) = self.journal.candidate(false).ok_or("変更はありません")?;
				self.diff = Some((old.differences(new), 0));
				self.current = id as usize;
			}
		} else {
			self.diff = None;
			if action == NEXT {
				self.current = (self.current + 1) % self.pages.len();
			} else if !self.journal.step(action == REDO, |id, old, new| {
				let page = &mut self.pages[id as usize].1;
				if page != old {
					return false;
				}
				*page = new.clone();
				self.current = id as usize;
				true
			}) {
				return Err("履歴の端です".into());
			}
		}
		let (app, doc) = &self.pages[self.current];
		self.editor.app = app.clone();
		self.editor.rows = doc.encode().lines().skip(1).map(String::from).collect();
		let (mut selected, scroll) = self.positions[self.current];
		if let Some((rows, i)) = &self.diff {
			selected = Some(rows[*i].id);
		}
		self.editor.index = self.editor.rows.iter().position(|r| key(r) == selected).unwrap_or(0);
		self.scroll = scroll;
		self.drag = None;
		self.hover = None;
		*f = self.editor.form()?;
		#[cfg(feature = "data")]
		f.reveal_selected(1);
		if let Some((rows, i)) = &self.diff {
			let d = &rows[*i];
			let show = |p: &Option<flow_codegen::Placement>| {
				p.as_ref()
					.map(|v| format!("{:?} / {}.{}", v.kind, v.parent.unwrap_or(0), v.index + 1))
					.unwrap_or_else(|| "—".to_string())
			};
			f.notice(
				Severity::Info,
				format!("{}/{}  #{}   {} → {}", i + 1, rows.len(), d.id, show(&d.before), show(&d.after)),
			);
		}
		Ok(())
	}
	fn change(&mut self, f: &mut Form<Id>, e: Edit) -> native::Result<()> {
		self.editor.store(f)?;
		if !self.pages.is_empty() {
			if let Edit::Action(id @ (NEXT | DIFF | UNDO | REDO)) = e {
				return self.navigate(f, id);
			}
			// Allow temporarily incomplete subtrees while adding and deleting nodes.
			if Flow::parse(&self.source()).is_ok() {
				self.checkpoint()?;
			}
		}
		let i = self.editor.index;
		match e {
			Edit::Select(k) => self.select(k)?,
			Edit::Drop(from, to) => {
				let tree = Flow::parse(&self.source())?;
				let next = tree.dropped(from, to)?;
				self.editor.rows = next.encode().lines().skip(1).map(String::from).collect();
				self.select(from)?;
			}
			Edit::Action(PARENT) => {
				let tree = Flow::parse(&self.source())?;
				self.select(tree.parent(key(&self.editor.rows[i]).unwrap()).ok_or("根です")?)?
			}
			Edit::Action(AXIS) => {
				let row = &mut self.editor.rows[i];
				let (k, body) = row.split_once('|').unwrap();
				let new = match k {
					"stack" => "row",
					"row" => "stack",
					_ => return Err("縦積みか横並びを選択してください".into()),
				};
				*row = format!("{new}|{body}");
			}
			Edit::Action(UP | DOWN) => {
				let source = Flow::parse(&self.source())?;
				let k = key(&self.editor.rows[i]).unwrap();
				let siblings: Vec<_> = self
					.editor
					.rows
					.iter()
					.filter_map(|s| key(s))
					.filter(|&n| source.parent(n) == source.parent(k))
					.collect();
				let index = siblings.iter().position(|&n| n == k).unwrap();
				let dest = if matches!(e, Edit::Action(UP)) {
					index.checked_sub(1)
				} else {
					Some(index + 1)
				};
				let target = dest.and_then(|j| siblings.get(j)).ok_or("これ以上移動できません")?;
				return self.change(f, Edit::Drop(k, *target));
			}
			Edit::Action(RELOAD) => {
				if self.pending.is_some() {
					return Err("応答待ちです".into());
				}
				if let Some((epoch, rows)) = self.conflict.take() {
					self.epoch = epoch;
					self.history = Revisions::new(&rows)
				}
				self.editor.rows = self.history.entries[self.history.cursor].clone();
				self.editor.index = 0;
			}
			Edit::Action(id @ (APPLY | INSPECT | BACK | FORWARD)) => {
				if self.pending.is_some() {
					return Err("応答待ちです".into());
				}
				if self.conflict.is_some() {
					return Err("競合中です。新版を保存後、実行側の配置を読込".into());
				}
				let current = &self.history.entries[self.history.cursor];
				if id != APPLY && current != &self.editor.rows {
					return Err("先に配置を反映、または実行側の配置を読込".into());
				}
				let target = match id {
					BACK => self.history.cursor.checked_sub(1).ok_or("これ以上戻せません")?,
					FORWARD => self.history.cursor + 1,
					_ => usize::MAX,
				};
				let rows = if target == usize::MAX {
					&self.editor.rows
				} else {
					self.history.entries.get(target).ok_or("これ以上やり直せません")?
				};
				let body = if id == INSPECT {
					format!("INSPECT {}", key(&rows[i]).ok_or("ID")?)
				} else {
					let src = format!("UNFLOW|1\n{}\n", rows.join("\n"));
					Flow::parse(&src)?;
					src
				};
				let sent = self.source();
				self.send
					.as_ref()
					.ok_or("未接続です")?
					.try_send(format!("{}\n{body}", self.epoch))?;
				self.inspecting = id == INSPECT;
				if !self.inspecting {
					self.history.pending = Some((target, rows.clone()))
				}
				self.pending = Some(sent);
				f.notice(Severity::Info, "反映結果を待っています");
				return Ok(());
			}
			Edit::Action(id) => return self.editor.update(f, id),
			_ => return Ok(()),
		}
		*f = self.editor.form()?;
		#[cfg(feature = "data")]
		f.reveal_selected(1);
		Ok(())
	}
}
#[path="studio.rs"]
#[rustfmt::skip]
#[allow(clippy::let_and_return)]
mod studio;
fn layout(m: &StudioFlow, b: Bounds) -> Layout<Id> {
	use unuit_ui::flow_tree::Node;
	let root = studio::flow(|_| "", |id| id);
	let (vertical, gap, children) = match root {
		Node::Row { gap, children } => (false, gap, children),
		Node::Stack { gap, children } => (true, gap, children),
		_ => unreachable!("studio needs a split"),
	};
	let first = matches!(children[0], Node::View { view: 2, .. });
	let extent = if vertical { b.h } else { b.w };
	let gap = gap.min(extent * 0.25);
	let w = if vertical {
		(extent - gap) * 0.5
	} else {
		(extent * 0.46).min(550.)
	};
	let size = if first { w } else { extent - w - gap };
	let pane = |at, len| {
		if vertical {
			b.local(0., at, b.w, len)
		} else {
			b.local(at, 0., len, b.h)
		}
	};
	let (a, z) = (pane(0., size), pane(size + gap, extent - size - gap));
	let (panel, view) = if first { (a, z) } else { (z, a) };
	Layout::new(panel, m.revision, [Layer::new(1, view, m.revision)])
}
#[test]
fn regenerate_studio() {
	let src = include_str!("studio.unflow");
	assert_eq!(flow_codegen::compile(src).unwrap(), include_str!("studio.rs").replace("\r\n", "\n"));
	use unuit_ui::flow_tree::Node;
	let (Node::Row { children, .. } | Node::Stack { children, .. }) = studio::flow(|_| "", |id| id) else {
		panic!()
	};
	assert!(matches!(
		children.as_slice(),
		[Node::View { view: 2, .. }, Node::View { view: 3, .. }] | [Node::View { view: 3, .. }, Node::View { view: 2, .. }]
	));
}
fn draw(m: &StudioFlow, l: Layer<Id>, c: &mut Canvas<'_>) -> native::Result<()> {
	let b = l.bounds;
	c.rect(b, 12., CARD, 0.);
	let name = m.editor.app.file_name().unwrap_or_default().to_string_lossy();
	text(
		c,
		b.local(20., 12., b.w - 40., 26.),
		&format!("FLOW   /   {name}    {} / {}", m.current + 1, m.pages.len().max(1)),
		16.,
		SEA,
	);
	text(
		c,
		b.local(20., 40., b.w - 40., 24.),
		"ドラッグで並べ替え    ·    別の親の子に重ねて移動",
		13.,
		DIM,
	);
	let v = b.local(20., 80., b.w - 40., b.h - 124.);
	let mut cache = m.cache.borrow_mut();
	cache.hits.clear();
	let src = m.source();
	let scale = c.geometry().2;
	if cache.scene.is_none() || cache.source != src || cache.width != v.w || cache.scale != scale {
		let doc = match Flow::parse(&src) {
			Ok(d) => d,
			Err(e) => {
				text(c, v.local(0., 0., v.w, 40.), &e, 14., GOLD);
				return Ok(());
			}
		};

		let mut measure = |id, kind, _w| match kind {
			Item::Text { size, leading } if (1.0..=512.).contains(&size) && leading <= 1024. => {
				let label = format!("#{id}    風の記録   /   Field notes    観測地点の状況を確認します。");
				let run = c.prepare(&label, size, leading, Mode::Wrap(_w))?;
				let h = run.plan().lines().len() as f32 * leading;
				Ok((run, h))
			}
			Item::View if m.samples.get(id).is_some() => {
				Ok((c.prepare("", 14., 20., Mode::Natural)?, m.samples.get(id).unwrap().height as f32))
			}
			Item::View => Ok((c.prepare(&format!("VIEW   /   {id:02}"), 15., 24., Mode::End(_w))?, 94.)),
			_ => Err(unuit_ui::Error::InvalidMetric),
		};
		let result = if cache.scale == scale
			&& let Some(scene) = cache.scene.as_mut()
		{
			scene.apply(doc, v.w, &[], &mut measure).map(|_| ())
		} else {
			Tree::new(doc, v.w, &mut measure).map(|tree| {
				cache.scene = Some(tree);
				cache.scale = scale
			})
		};
		if result.is_err() {
			text(c, v.local(0., 0., v.w, 40.), "幅・文字サイズ・行送りを確認してください", 14., GOLD);
			return Ok(());
		}
		cache.source = src;
		cache.width = v.w;
	}
	let Cache { scene, hits, height, .. } = &mut *cache;
	let scene = scene.as_ref().unwrap();
	*height = scene.height();
	let scroll = m.scroll.min((*height - v.h).max(0.));
	let selected = key(&m.editor.rows[m.editor.index]);
	let mut dimensions = None;
	let mut picture_error = None;
	c.clipped(v, |c| {
		scene.visit(v, scroll, |k, kind, r, leaf| {
			hits.push((k, r));
			if let Some(run) = leaf {
				if kind == Item::View {
					c.rect(r, 8., 0x233950, 0.);
					if let Some(pic) = m.samples.picture(k) {
						if let Err(err) = c.picture(
							r,
							pic,
							|ink| match ink {
								flow_codegen::SampleInk::Accent => SEA,
								flow_codegen::SampleInk::Primary => GOLD,
								flow_codegen::SampleInk::Muted => DIM,
							},
							|slot| match slot {
								0 => "SAMPLE",
								1 => "見本",
								_ => "Aa",
							},
						) {
							picture_error = Some(err)
						}
						return;
					}
					if let Some(sample) = m.samples.get(k) {
						sample.visit(r, |rect, radius, ink| {
							use flow_codegen::SampleInk::*;
							c.rect(
								rect,
								radius,
								match ink {
									Accent => SEA,
									Primary => GOLD,
									Muted => DIM,
								},
								0.,
							);
						});
						return;
					}
					c.text(r.local(0., 12., r.w, 24.), run, SEA, 0.);
					for (i, val) in [0.31, 0.7, 0.53, 0.88, 0.43, 0.61, 0.77, 0.47, 0.86, 0.64, 0.32, 0.42]
						.into_iter()
						.enumerate()
					{
						let w = r.w / 14.;
						c.rect(
							r.local((i + 1) as f32 * w, 80. - val * 38., w * 0.66, val * 38.),
							2.,
							if i == 3 { GOLD } else { SEA },
							0.,
						);
					}
				} else {
					c.text(r, run, TEXT, 0.)
				}
			}
		});
		if let Some(id) = m.hover.filter(|_| m.drag.is_some()).or(selected) {
			dimensions = flow_codegen::guides(hits, id, 0.5, |line| c.rect(line, 0., 0x416375, 0.));
		}
		for &(k, r) in hits.iter() {
			if Some(k) == selected || m.hover == Some(k) {
				c.rect(r, 4., if Some(k) == selected { GOLD } else { SEA }, 2.)
			}
		}
	})
	.map_err(|_| "flow clip")?;
	if let Some(err) = picture_error {
		return Err(format!("preview {err:?}").into());
	}
	hits.retain_mut(|(_, r)| {
		*r = Layer::new(1, *r, 0).within(v).visible();
		r.w > 0. && r.h > 0.
	});
	text(
		c,
		b.local(20., b.h - 37., b.w - 40., 24.),
		&dimensions
			.map(|r| {
				format!(
					"X {:.1}   Y {:.1}      {:.1} × {:.1} DIP     /    合成データ",
					r.x - v.x,
					r.y - v.y + scroll,
					r.w,
					r.h
				)
			})
			.unwrap_or_else(|| format!("幅 {:.1} DIP    /    Y {:.0}", v.w, scroll)),
		13.,
		DIM,
	);
	Ok(())
}

fn pointer(m: &mut StudioFlow, _: Id, _: Bounds, event: DockEvent) -> bool {
	use dock_ui::Phase::*;
	let DockEvent::Pointer { pointer: p, .. } = event else {
		return false;
	};
	let hit =
		p.at.and_then(|(x, y)| m.cache.borrow().hits.iter().rev().find(|(_, b)| b.contains(x, y)).map(|t| t.0));
	match p.phase {
		Press => {
			m.drag = hit;
			hit.is_some()
		}
		Motion => {
			if m.hover != hit {
				m.hover = hit;
				m.revision += 1
			}
			true
		}
		Cancel => {
			m.drag = None;
			m.hover = None;
			m.revision += 1;
			true
		}
		Release => {
			m.hover = None;
			m.revision += 1;
			if let (Some(from), Some(to), Some(reply)) = (m.drag.take(), hit, &m.reply) {
				reply.post(Message::Edit(if from == to { Edit::Select(to) } else { Edit::Drop(from, to) }));
			}
			true
		}
	}
}
pub(super) fn run(editor: EditorState, mut pages: Vec<(PathBuf, Flow)>) -> native::Result<()> {
	let live = std::env::args_os().nth(1).is_some_and(|s| s == "--live-flow");
	let mut o = Options::new("UNUIT Flow", 960);
	o.style = style();
	o.background = BG;
	o.attributes = o.attributes.with_inner_size(winit::dpi::LogicalSize::new(1170., 850.));
	let p = Page::new(0, editor.form()?).compose(790., layout, draw);
	if !live {
		pages.insert(
			0,
			(editor.app.clone(), Flow::parse(&format!("UNFLOW|1\n{}", editor.rows.join("\n")))?),
		);
	}
	let m = StudioFlow {
		positions: vec![(None, 0.); pages.len()],
		pages,
		current: 0,
		journal: Default::default(),
		diff: None,
		epoch: 0,
		samples: Default::default(),
		history: Revisions::new(&editor.rows),
		conflict: None,
		inspecting: false,
		editor,
		cache: RefCell::new(Cache {
			scene: None,
			scale: 0.,
			hits: vec![],
			height: 0.,
			source: String::new(),
			width: 0.,
		}),
		revision: 0,
		scroll: 0.,
		reply: None,
		drag: None,
		hover: None,
		send: None,
		pending: None,
	};
	Desktop::new(m, WindowSpec::new(0, o, p))
		.dock_events(pointer)
		.run(move |m, _, _, f, signal, reply| {
			let task = match signal {
				Signal::Opened => {
					m.reply = Some(reply.clone());
					if live {
						let r = reply.clone();
						m.send = Some(preview::pipe_with(
							move |e| r.post(Message::Edit(e)),
							move |data| reply.post(Message::Snapshot(data)),
						))
					}
					return Effect::Changed;
				}
				Signal::CloseRequested | Signal::Escape => return Effect::Quit,
				Signal::Message(Message::Snapshot(data)) => {
					if let Err(e) = m.snapshot(f, &data) {
						f.notice(Severity::Error, e.to_string())
					}
					m.revision += 1;
					return Effect::Changed;
				}
				Signal::Message(Message::Edit(Edit::Feedback(n))) => {
					let same = m.pending.take().is_some_and(|s| s == m.source()) && !f.composing();
					if m.inspecting {
						m.inspecting = false;
						f.notice(
							Severity::Info,
							if n == 0 {
								"実行側で強調しました"
							} else {
								"強調できませんでした"
							},
						);
					} else {
						let restored = m.history.accept(n == 0);
						if n == 0 {
							m.epoch += 1;
							if let Some(rows) = restored
								&& same
							{
								let k = key(&m.editor.rows[m.editor.index]);
								m.editor.rows = rows;
								m.editor.index = m.editor.rows.iter().position(|r| key(r) == k).unwrap_or(0);
								*f = m.editor.form().unwrap();
							}
							f.notice(
								Severity::Success,
								if same {
									"実行画面に反映しました"
								} else {
									"前の版を反映しました。編集中の変更は未反映です"
								},
							)
						} else {
							f.notice(Severity::Error, "実行側が拒否しました。以前の配置を維持します")
						}
					}
					m.revision += 1;
					return Effect::Changed;
				}
				Signal::Message(Message::Edit(Edit::Disconnected)) => {
					m.send = None;
					m.pending = None;
					m.history.pending = None;
					f.notice(Severity::Error, "接続終了");
					return Effect::Redraw;
				}
				Signal::Message(Message::Edit(e)) => e,
				Signal::Input(Outcome::Activate(n @ (PREV_RANGE | NEXT_RANGE))) => {
					m.scroll = (m.scroll + if n == PREV_RANGE { -230. } else { 230. }).clamp(0., m.cache.borrow().height);
					m.revision += 1;
					return Effect::Changed;
				}
				Signal::Input(Outcome::Activate(n)) => Edit::Action(n),
				Signal::Input(Outcome::Changed(1)) => Edit::Action(1),
				Signal::Input(Outcome::Changed(_)) => {
					if !f.composing() && m.editor.store(f).is_ok() {
						m.revision += 1;
						return Effect::Changed;
					}
					return Effect::Keep;
				}
				_ => return Effect::Keep,
			};
			if !f.composing()
				&& let Err(err) = m.change(f, task)
			{
				f.notice(Severity::Error, err.to_string())
			}
			m.revision += 1;
			Effect::Changed
		})
		.map(|_| ())
}
