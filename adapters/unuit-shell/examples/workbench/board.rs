//! Product-neutral layout editing. Product pixels require an explicit one-shot request.
use super::*;
use unuit_workbench::PictureCanvas;
const ROWS: usize = 12;
#[derive(Clone, Copy, Default, PartialEq)]
enum Placement {
	#[default]
	Exchange,
	Insert,
	Horizontal,
	Vertical,
	Tabs,
}
/// Only structural identities. No copies of input values in the undo stack.
pub(super) struct Structure(Vec<(Id, Id)>);
impl Structure {
	fn from(d: &Document) -> Self {
		Self(d.nodes.iter().map(|n| (n.id, n.group)).collect())
	}
	pub(super) fn restore(&self, d: &mut Document) {
		let mut nodes = std::mem::take(&mut d.nodes);
		for &(id, parent) in &self.0 {
			let mut n = nodes.swap_remove(nodes.iter().position(|n| n.id == id).unwrap());
			n.group = parent;
			d.nodes.push(n)
		}
	}
}
fn arrange(d: &mut Document, src: Id, dst: Id, mode: Placement, next: Id) -> Option<Structure> {
	let mut updated = d.clone();
	if mode == Placement::Insert {
		if !updated.drop_at(src, dst) {
			return None;
		}
	} else {
		let target = if d.get(dst).kind == Group { dst } else { d.get(dst).group };
		if src == target || src == dst {
			return None;
		}
		let mut id = next.max(d.nodes.iter().map(|n| n.id + 1).max()?);
		if id >= MAX_ID - 1 {
			return None;
		}
		let mut wrapper = Node::new(id, Group, "分割", d.get(target).group);
		wrapper.link = match mode {
			Placement::Tabs => "tabs",
			Placement::Horizontal => "split-x",
			_ => "split-y",
		}
		.into();
		wrapper.grow = d.get(target).grow;
		let i = updated.nodes.iter().position(|n| n.id == target)?;
		updated.nodes[i].group = id;
		updated.nodes.insert(i, wrapper);
		let mut parent = id;
		if d.get(src).kind != Group {
			id += 1;
			let name = if mode == Placement::Tabs {
				d.get(src).label.as_str()
			} else {
				"パネル"
			};
			updated
				.nodes
				.push(Node::new(id, Group, if name.is_empty() { "パネル" } else { name }, parent));
			parent = id;
		}
		let mut moved = updated.nodes.remove(updated.nodes.iter().position(|n| n.id == src)?);
		moved.group = parent;
		updated.nodes.push(moved);
	}
	Document::parse(&updated.encode(MAX_ID))?;
	if updated.nodes.iter().any(|n| {
		!n.link.is_empty()
			&& n.kind == Group
			&& ((n.link.starts_with("view:") && updated.nodes.iter().any(|k| k.group == n.id))
				|| (!n.link.starts_with("view:")
					&& (updated.children(n.id).next().is_some()
						|| updated.nodes.iter().filter(|c| c.group == n.id && c.kind == Group).count() < 2)))
	}) {
		return None;
	}
	let old = Structure::from(d);
	*d = updated;
	Some(old)
}

#[derive(Clone, Copy, PartialEq)]
enum Edge {
	Reference,
	Model,
	Watch,
}
fn reference_target(d: &Document, n: &Node, t: &Node) -> bool {
	d.can_connect(n, t)
		&& d.edge(n).is_some_and(|(prefix, old)| {
			old.id != t.id && (n.kind == Group || !d.nodes.iter().any(|k| k.link.strip_prefix(prefix) == Some(t.link.as_str())))
		})
}
fn event_source(n: &Node, t: &Node) -> bool {
	(matches!(n.kind, Primary | Action | Slider | Numeric | Check) || n.link.starts_with("view:"))
		&& n.id != t.id
		&& !n.link.is_empty()
		&& !t.link.is_empty()
		&& matches!(t.kind, Check | Radio | List | Slider | Numeric)
}
pub(super) struct Board {
	mode: Placement,
	graph: bool,
	connecting: Option<Edge>,
	watching: bool,
	pins: Vec<Raster>,
	dirty: std::collections::VecDeque<u32>,
	sender: Option<std::sync::mpsc::SyncSender<String>>,
	observation: Option<[u32; 18]>,
	id: Id,
	top: usize,
	right: bool,
	full: bool,
	hits: RefCell<Vec<(Id, Bounds)>>,
	drag: Option<Id>,
	over: Option<Id>,
	pan: [f32; 2],
	epoch: u64,
	raster: Option<Raster>,
	pending: Option<[u32; 6]>,
}
pub(super) fn swap(d: &mut Document, a: Id, b: Id) {
	let index = |id| d.nodes.iter().position(|n| n.id == id).unwrap();
	let pair = (index(a), index(b));
	let (pa, pb) = (d.nodes[pair.0].group, d.nodes[pair.1].group);
	d.nodes.swap(pair.0, pair.1);
	d.nodes[pair.0].group = pa;
	d.nodes[pair.1].group = pb;
}
fn shift(d: &mut Document, id: Id, forward: bool) -> native::Result<Id> {
	let n = d.get(id);
	let mut siblings = d
		.nodes
		.iter()
		.filter(|v| v.group == n.group && (v.kind == Group) == (n.kind == Group));
	let other = if forward {
		siblings.find(|v| v.id == id);
		siblings.next()
	} else {
		siblings.take_while(|v| v.id != id).last()
	}
	.ok_or("同じ階層の端です")?
	.id;
	swap(d, id, other);
	if Document::parse(&d.encode(MAX_ID)).is_none() {
		swap(d, id, other);
		return Err("この移動は画面の構造を壊します".into());
	}
	Ok(other)
}
impl Board {
	pub(super) fn pick(&mut self, d: &Document, id: Id) {
		self.id = id;
		self.top = d.tree().iter().position(|r| r.0 == id).unwrap() / ROWS * ROWS
	}
	pub(super) fn layout(&self, m: &Graph, b: Bounds) -> Layout<Id> {
		let h = (b.h - 240.).max(490.);
		let mut layers = vec![Layer::new(0, b, m.rev)];
		let mut add = |id, x, y, w, h| layers.push(Layer::new(id, b.local(x, y, w, h), m.rev).action(id));
		let x = if self.right { b.w - 333. } else { 20. };
		let v = if self.right { 20. } else { 349. };
		for j in 0..ROWS.min(m.app.pages[m.selected].document.nodes.len().saturating_sub(self.top)) {
			add(400 + j as Id, x, 99. + j as f32 * 43., 313., 39.)
		}
		for (j, id) in [19, 20, 21, 22].iter().enumerate() {
			add(*id, x + j as f32 * 80., 623., 73., 38.)
		}
		for (j, id) in [18, 23, 24, 25, 5, 26].iter().enumerate() {
			add(*id, b.w - 770. + 125. * j as f32, 16., 117., 40.)
		}
		for (i, key) in [32, 33, 34, 35].iter().enumerate() {
			add(*key, x + i as f32 * 79., 670., 74., 35.)
		}
		if !self.graph {
			add(39, v + 865., 113. + h, 105., 38.);
			if m.live.is_some() && m.app.pages[m.selected].window != m.app.pages[0].window {
				add(40, x + 180., 713., 65., 38.);
				add(41, x + 249., 713., 65., 38.);
			}
		}
		if self.graph {
			add(42, v + 495., 113. + h, 110., 38.);
			add(43, v + 610., 113. + h, 110., 38.);
			add(36, v + 725., 113. + h, 132., 38.);
		}
		add(27, v, 113. + h, 145., 38.);
		add(28, v + 150., 113. + h, 110., 38.);
		if m.live.is_some() {
			if !self.graph {
				add(37, v + 725., 113. + h, 132., 38.);
			}
			add(16, v + 265., 113. + h, 110., 38.);
			if !self.graph {
				add(30, v + 610., 113. + h, 110., 38.);
				add(29, v + 495., 113. + h, 110., 38.);
			} else {
				add(29, v + 865., 113. + h, 105., 38.)
			}
			add(44, b.w - 895., 16., 117., 40.);
			add(17, v + 380., 113. + h, 110., 38.)
		}
		let layer = Layer::new(50, b.local(v, 99., b.w - 369., h), m.rev);
		layers.push(if self.full { layer.interactive(self.epoch) } else { layer });
		Layout::new(b.local(x, 710., 176., 55.), m.rev, layers)
	}
	pub(super) fn draw(&self, m: &Graph, l: Layer<Id>, c: &mut Canvas<'_>) -> native::Result<()> {
		let page = &m.app.pages[m.selected];
		let d = &page.document;
		let n = d.get(self.id);
		let group = if n.kind == Group { n } else { d.get(n.group) };
		let b = l.bounds;
		let a = |x, y, w, h| b.local(x, y, w, h);
		if l.id == 0 {
			c.rect(b, 0., BG, 0.);
			text(
				c,
				a(20., 13., b.w - 930., 45.),
				&format!("{}   /   {}", m.app.name, page.name),
				22.,
				TEXT,
			);
			let (x, v) = if self.right { (b.w - 333., 20.) } else { (20., 349.) };
			text(c, a(x, 65., 313., 30.), "階層    /    部品を選択", 15., SEA);
			text(
				c,
				a(v, 65., b.w - 369., 30.),
				&format!(
					"{}   /   {} × {} DIP     ·   #{}   {}   ·   親 #{}   {}  {}  {}",
					if self.full { "実寸  1:1" } else { "グループ見本" },
					page.width,
					page.height,
					n.id,
					n.link,
					n.group,
					if n.wiring.member.is_empty() {
						String::new()
					} else {
						format!("モデル ↔ {}", n.wiring.member)
					},
					if n.wiring.watch.is_empty() {
						String::new()
					} else {
						format!("監視 ← {}", n.wiring.watch)
					},
					if n.wiring.destination.is_empty() {
						String::new()
					} else {
						format!("遷移 → {}", n.wiring.destination)
					}
				),
				15.,
				GOLD,
			);
			text(
				c,
				a(20., b.h - 74., b.w - 40., 47.),
				&m.status,
				16.,
				if m.failed { 0xff9980 } else { TEXT },
			);
			return Ok(());
		}
		if l.id == 50 && self.graph {
			self.diagram(d, b, c);
			return Ok(());
		}
		if l.id == 50 && self.full {
			return self.canvas(page, m.app.presentation(), m.samples.get(&(page.window, page.page)), b, c);
		}
		if l.id == 50 {
			c.rect(b, 7., CARD, 0.);
			let viewport = b.inset(14., 14.);
			c.clipped(viewport, |c| -> native::Result<()> {
				if d.children(group.id).next().is_some() {
					let mut f = d.form(group.id, false);
					f.set_active(true);
					f.focus_on(n.id);
					if let Err(err) = f.paint_all(viewport, m.app.presentation().map_or_else(style, |p| p.style()), c, |_| {}) {
						text(c, viewport, &format!("表示範囲を確認してください  {err:?}"), 16., GOLD)
					}
				} else {
					let children: Vec<_> = d.nodes.iter().filter(|child| child.group == group.id).collect();
					if children.is_empty() {
						text(c, viewport, &format!("{}   {}", group.label, group.link), 20., GOLD)
					} else {
						let horizontal = group.link == "tabs" || SplitRule::parse(&group.link).is_some_and(|r| !r.stacked(viewport.w));
						let total = children.iter().map(|v| v.grow.max(1) as f32).sum::<f32>();
						let mut pos = 0.;
						for child in children {
							let len = child.grow.max(1) as f32 / total * if horizontal { viewport.w } else { viewport.h };
							let tile = if horizontal {
								viewport.local(pos, 0., len, viewport.h)
							} else {
								viewport.local(0., pos, viewport.w, len)
							};
							if len > 10. {
								c.rect(tile.inset(4., 4.), 4., BG, 0.);
								text(c, tile.inset(5., 5.), &child.label, 16., SEA)
							}
							pos += len
						}
					}
				}
				Ok(())
			})
			.map_err(|e| format!("{e:?}"))??;
			return Ok(());
		}
		let subscribed = self.pins.iter().any(|r| r.0[1..4] == [page.window, page.page, self.id]);
		let mut on = matches!(
			(l.id, self.mode),
			(32, Placement::Insert) | (33, Placement::Horizontal) | (34, Placement::Vertical) | (39, Placement::Tabs)
		) || l.id == 35 && self.graph
			|| matches!(
				(l.id, self.connecting),
				(36, Some(Edge::Reference)) | (42, Some(Edge::Model)) | (43, Some(Edge::Watch))
			)
			|| l.id == 37 && subscribed;
		let label = if l.id >= 400 {
			let (id, depth) = d.tree()[self.top + (l.id - 400) as usize];
			let node = d.get(id);
			on = id == n.id;
			format!(
				"{}{} #{}   {}",
				"  ".repeat(depth.min(6)),
				if node.kind == Group { "▸" } else { "·" },
				id,
				if node.label.is_empty() { &node.link } else { &node.label }
			)
		} else {
			match l.id {
				32 => "挿入",
				33 => "左右",
				34 => "上下",
				35 => "接続図",
				39 => "タブ化",
				44 => "再適用",
				40 => "結合",
				41 => "分離",
				36 => "参照先変更",
				42 => "モデル交換",
				43 => "変更イベント",
				18 => "遷移図へ",
				19 => "前頁",
				20 => "次頁",
				21 => "↑ 前へ",
				22 => "↓ 後へ",
				23 => "前の画面",
				24 => "次の画面",
				25 => "検査欄左右",
				5 => "取り消す",
				26 => "新版を保存",
				27 => "命令の接続へ",
				28 => {
					if self.full {
						"グループ"
					} else {
						"実寸表示"
					}
				}
				29 => "実機で選択",
				30 => "描画取得",
				37 => {
					if subscribed {
						"購読停止"
					} else {
						"差分購読"
					}
				}
				16 => "一括反映",
				17 => "前版に戻す",
				_ => return Ok(()),
			}
			.into()
		};
		c.rect(b, 6., if on { 0x204355 } else { CARD }, 0.);
		if on {
			c.rect(a(0., 6., 3., b.h - 12.), 1., SEA, 0.)
		}
		text(c, b.inset(7., 1.), &label, 15., if on { SEA } else { TEXT });
		Ok(())
	}
}
pub(super) fn handle(m: &mut Graph, key: Id) -> native::Result<String> {
	if key == 18 {
		if let Some(panel) = &mut m.board {
			panel.cancel()
		}
		m.board = if m.board.is_some() {
			None
		} else {
			let d = &m.app.pages[m.selected].document;
			Some(Board {
				mode: Placement::default(),
				graph: false,
				connecting: None,
				watching: false,
				pins: vec![],
				dirty: Default::default(),
				sender: None,
				observation: None,
				id: d.tree()[0].0,
				top: 0,
				right: false,
				full: true,
				hits: RefCell::default(),
				drag: None,
				over: None,
				pan: [0., 0.],
				epoch: 0,
				raster: None,
				pending: None,
			})
		};
		return Ok("操作は設計のみ。製品の命令は実行しません".into());
	}
	let panel = m.board.as_mut().ok_or("配置編集が閉じています")?;
	let page = &mut m.app.pages[m.selected];
	let (w, p) = (page.window, page.page);
	let d = &mut page.document;
	if matches!(key, 40 | 41) {
		let live = m.live.as_mut().ok_or("未接続")?;
		if live.pending.is_some() || panel.pending.is_some() {
			return Err("応答待ち".into());
		}
		live.submit(&m.app, Step::Apply, Some((w, key == 40)))?;
		panel.cancel();
		return Ok("補助窓の切替を要求".into());
	}
	if matches!(key, 30 | 37) {
		let live = m.live.as_ref().ok_or("未接続")?;
		if live.pending.is_some() || panel.pending.is_some() {
			return Err("応答待ち".into());
		}
		let id = panel.id;
		if let Some(i) = panel.pins.iter().position(|r| r.0[1..4] == [w, p, id]) {
			if key == 30 {
				return Err("購読中です".into());
			}
			live.send.try_send(format!("UNWATCH {}", panel.pins[i].0[0]))?;
			panel.pins.remove(i);
			return Ok("差分購読を停止".into());
		}
		if panel.pins.len() >= 4 {
			return Err("同時購読は4件までです".into());
		}
		panel.sender = Some(live.send.clone());
		if panel.graph || !panel.full || !d.get(id).link.starts_with("view:") {
			return Err("実寸表示で固有ビューを選択してください".into());
		}
		let r = panel.hits.borrow().iter().rev().find(|r| r.0 == id).ok_or("非表示のビュー")?.1;
		let content = unuit_shell::shell::screen::View::content_bounds(r);
		let (width, height) = (content.w.round() as u32, content.h.round() as u32);
		if width == 0 || height == 0 || width > 4096 || height > 4096 || width * height > 4_194_304 {
			return Err("描画サイズが範囲外です".into());
		}
		m.serial = m.serial.checked_add(1).ok_or("描画番号上限")?;
		let seq = m.serial;
		if seq > 0x3fffffff {
			return Err("購読番号上限".into());
		}
		let base = panel.raster.as_ref().filter(|r| r.0[1..4] == [w, p, id]).map_or(0, |r| r.0[0]);
		let verb = if key == 30 { "RASTER" } else { "WATCH" };
		live.send.try_send(format!("{verb} {seq} {w} {p} {id} {width} {height} {base}"))?;
		panel.watching = key != 30;
		panel.pending = Some([seq, w, p, id, width, height]);
		return Ok("製品の許可した描画を取得中".into());
	}
	if matches!(key, 36 | 42 | 43) && panel.graph {
		let mode = match key {
			42 => Edge::Model,
			43 => Edge::Watch,
			_ => Edge::Reference,
		};
		if key == 36 && d.edge(d.get(panel.id)).is_none() {
			return Err("参照元を持つ命令かビューを選択してください".into());
		}
		panel.connecting = (panel.connecting != Some(mode)).then_some(mode);
		return Ok(if panel.connecting.is_some() {
			"中央から候補へドラッグ、または階層で参照先を選択"
		} else {
			"変更を中止"
		}
		.into());
	}
	if panel.connecting.is_some() && (400..=411).contains(&key) {
		let dst = d.tree().get(panel.top + (key - 400) as usize).ok_or("古い選択")?.0;
		return connect(m, dst);
	}
	let last = panel.observation;
	if matches!(key, 19 | 20 | 23 | 24 | 25 | 400..=411) && panel.mode == Placement::Exchange {
		panel.deselect()
	} else {
		panel.cancel()
	}
	if key == 35 {
		panel.observation = last
	}
	match key {
		32..=34 | 39 => {
			let mode = match key {
				32 => Placement::Insert,
				33 => Placement::Horizontal,
				39 => Placement::Tabs,
				_ => Placement::Vertical,
			};
			panel.mode = if panel.mode == mode { Placement::Exchange } else { mode };
			panel.graph = false;
			panel.full = true;
			return Ok(if panel.mode == Placement::Exchange {
				"交換モード"
			} else {
				"部品をドラッグ、または階層から移動先を選択"
			}
			.into());
		}
		35 => {
			panel.graph = !panel.graph;
			panel.mode = Placement::Exchange;
			panel.full = true
		}
		19 => panel.top = panel.top.saturating_sub(ROWS),
		20 if panel.top + ROWS < d.nodes.len() => panel.top += ROWS,
		21 | 22 => {
			if !m.editors.is_empty() {
				return Err("編集取込後に移動してください".into());
			}
			let other = shift(d, panel.id, key == 22)?;
			m.history.push(Undo::Order(m.selected, panel.id, other));
			panel.pick(d, panel.id)
		}
		23 | 24 => {
			let count = m.app.pages.len();
			m.selected = (m.selected + if key == 23 { count - 1 } else { 1 }) % count;
			let d = &m.app.pages[m.selected].document;
			panel.pan = [0., 0.];
			panel.pick(d, d.tree()[0].0)
		}
		25 => panel.right = !panel.right,
		28 => {
			panel.graph = false;
			panel.full = !panel.full
		}
		29 => {
			let live = m.live.as_ref().ok_or("未接続")?;
			if live.pending.is_some() {
				return Err("反映待ち".into());
			}
			live.send.try_send("PICK".into())?;
			return Ok("実行窓で対象を選択してください".into());
		}
		26 => return manage(m, 18),
		27 => {
			m.cmd = m
				.app
				.actions
				.iter()
				.position(|a| a.source == m.selected && a.id == panel.id)
				.ok_or("命令ボタンを選択してください")?;
			m.top = m.cmd / 9 * 9;
			m.dest = m.app.actions[m.cmd].target.unwrap_or(m.selected) / 9 * 9;
			m.board = None;
			return Ok("選択した命令の遷移先を指定".into());
		}
		400..=411 if panel.mode != Placement::Exchange => {
			let dst = d.tree().get(panel.top + (key - 400) as usize).ok_or("選択先がありません")?.0;
			let src = panel.id;
			return place(m, src, dst);
		}
		400..=411 => panel.id = d.tree().get(panel.top + (key - 400) as usize).ok_or("古い選択です")?.0,
		_ => (),
	}
	Ok(if panel.graph {
		"接続図   /   部品を選択して参照元と接続先を表示"
	} else {
		"ドラッグで交換  ·  挿入と分割は移動先を指定"
	}
	.into())
}

#[test]
fn nested_placement_roundtrips_and_rejects_cycles() {
	let src = "UNUIT\t3\t9\t6\n1\t0\tgroup\t1\t1\t0\t8\t0\t1\tsplit-x\t0\tRoot\n3\t1\tgroup\t1\t1\t0\t8\t0\t1\t\t0\tA\n6\t3\tslider\t132\t1\t0\t8\t0\t1\tgain\t0\t感度\n8\t3\taction\t1\t1\t0\t8\t0\t1\treset\t0\tReset\n4\t1\tgroup\t1\t1\t0\t8\t0\t1\t\t0\tB\n7\t4\taction\t1\t1\t0\t8\t0\t1\tuse@gain\t0\tUse\n";
	let (mut d, next) = Document::parse(src).unwrap();
	let original = d.encode(next);
	for mode in [Placement::Insert, Placement::Horizontal, Placement::Vertical, Placement::Tabs] {
		assert!(arrange(&mut d, 1, 3, mode, next).is_none());
		let before = arrange(&mut d, 6, 7, mode, next).unwrap();
		assert_eq!(d.get(6).group, if mode == Placement::Insert { 4 } else { next + 1 });
		assert_eq!(d.get(7).link, "use@gain");
		measure(&d, 6, unuit::area(0., 0., 1024., 620.)).unwrap();
		before.restore(&mut d);
		assert_eq!(d.encode(next), original);
	}
}
#[test]
fn moving_keeps_command_bound_to_id() {
	let mut doc = Document::parse(include_str!("stage.unui")).unwrap().0;
	let old = doc.clone();
	let other = shift(&mut doc, 1, true).unwrap();
	assert_eq!(other, 2);
	assert_eq!(doc.get(1).link, "run");
	assert_eq!(doc.tree()[1].0, 2);
	assert!(shift(&mut doc, 2, false).is_err());
	swap(&mut doc, 1, 2);
	assert!(doc == old)
}

impl Board {
	fn subscribed(&self, seq: u32) -> bool {
		self.pins.iter().any(|r| r.0[0] == seq)
	}
	pub(super) fn pump(&mut self, serial: &mut u32, notice: Option<u32>) -> native::Result<()> {
		if let Some(seq) = notice
			&& self.subscribed(seq)
			&& !self.dirty.contains(&seq)
		{
			self.dirty.push_back(seq)
		}
		if self.pending.is_some() {
			return Ok(());
		}
		while let Some(seq) = self.dirty.pop_front() {
			let Some(r) = self.pins.iter().find(|r| r.0[0] == seq) else {
				continue;
			};
			let [_, w, p, id, width, height] = r.0;
			if *serial >= 0x3fffffff {
				return Err("購読番号上限".into());
			}
			*serial += 1;
			self.sender
				.as_ref()
				.ok_or("未接続")?
				.try_send(format!("WATCH {serial} {w} {p} {id} {width} {height} {seq}"))?;
			self.pending = Some([*serial, w, p, id, width, height]);
			self.watching = true;
			break;
		}
		Ok(())
	}
	#[cfg(test)]
	fn receive(&mut self, frame: Raster) -> Option<native::Result<String>> {
		self.update((frame, None))
	}
	pub(super) fn update(&mut self, ((header, data), delta): Incoming) -> Option<native::Result<String>> {
		let expected = self.pending?;
		if header[0] != expected[0] {
			return None;
		}
		self.pending = None;
		let [_, w, p, id, width, height] = expected;
		let mut prior = self
			.pins
			.iter()
			.position(|r| r.0[1..4] == [w, p, id])
			.map(|i| self.pins.remove(i))
			.or_else(|| self.raster.take().filter(|r| r.0[1..4] == [w, p, id]));
		let paused = header[1..4] == expected[1..4] && header[4..] == [0, 1] && self.watching && delta.is_none() && data.is_empty();
		if header != expected && !paused {
			return Some(Err("描画が許可されませんでした".into()));
		}
		let (pixels, status) = if let Some([base, x, y, r, b]) = delta {
			let Some((old, mut pixels)) = prior.take() else {
				return Some(Err("基準画像なし".into()));
			};
			if old[0] != base
				|| old[1..] != expected[1..]
				|| x > width
				|| r > width - x
				|| y > height
				|| b > height - y
				|| data.len() != (r * b) as usize
				|| pixels.len() != (width * height) as usize
			{
				return Some(Err("差分の基準または寸法が不一致".into()));
			}
			for j in 0..b {
				let start = ((y + j) * width + x) as usize;
				pixels[start..start + r as usize].copy_from_slice(&data[(j * r) as usize..((j + 1) * r) as usize])
			}
			(pixels, format!("差分同期 {w}/{p}  #{id}   {r} × {b} px   {} B", data.len() * 4))
		} else if paused {
			(vec![], format!("#{id} 非表示のため休止中"))
		} else if data.len() == (width * height) as usize {
			(data, format!("製品描画 {w}/{p}  #{id}   {width} × {height} px"))
		} else {
			return Some(Err("画素数が不一致".into()));
		};
		if self.watching {
			self.pins.push((expected, pixels))
		} else {
			self.raster = Some((expected, pixels))
		}
		Some(Ok(format!("{status}   /   購読 {} 件", self.pins.len())))
	}
	fn deselect(&mut self) {
		self.connecting = None;
		self.observation = None;
		self.raster = None;
		self.drag = None;
		self.over = None;
		self.epoch = self.epoch.wrapping_add(1);
		self.hits.get_mut().clear();
	}
	pub(super) fn cancel(&mut self) {
		if let Some(tx) = self.sender.take() {
			for seq in self.pins.iter().map(|r| r.0[0]).chain(self.pending.map(|h| h[0])) {
				let _ = tx.try_send(format!("UNWATCH {seq}"));
			}
		}
		self.pins.clear();
		self.dirty.clear();
		self.pending = None;
		self.watching = false;
		self.deselect()
	}
	fn canvas(
		&self,
		page: &project::ScreenSpec,
		presentation: Option<Presentation<'_>>,
		samples: Option<&flow_codegen::Samples>,
		b: Bounds,
		c: &mut Canvas<'_>,
	) -> native::Result<()> {
		let d = &page.document;
		let mut hits = self.hits.borrow_mut();
		hits.clear();
		let frame = b.local(-self.pan[0], -self.pan[1], page.width as f32, page.height as f32);
		let Preview { parts, mut forms } = match measure(d, self.id, frame) {
			Ok(v) => v,
			Err(e) => {
				text(c, b, &e.to_string(), 16., GOLD);
				return Ok(());
			}
		};
		c.clipped(b, |c| -> native::Result<()> {
			let skin = presentation.map_or_else(style, |p| p.style());
			let colors = skin.field.colors;
			c.rect(frame, 0., presentation.map_or(0x0a111d, |p| p.background()), 0.);
			for (id, kind, r) in parts {
				let n = d.get(id);
				match kind {
					ScreenPart::Tab(active) => {
						c.rect(
							r,
							5.,
							if active {
								skin.primary
							} else if presentation.is_some() {
								colors.fill
							} else {
								CARD
							},
							0.,
						);
						text(
							c,
							r.inset(9., 0.),
							&n.label,
							15.,
							if active { skin.on_primary } else { colors.text },
						);
						hits.push((id, r))
					}
					ScreenPart::Panel => {
						c.rect(r, 7., if presentation.is_some() { colors.fill } else { CARD }, 0.);
						let header = r.local(0., 0., r.w, 32.);
						text(c, header.inset(12., 0.), &n.label, 15., colors.muted);
						hits.push((id, header));
						if let Some(view) = n.link.strip_prefix("view:") {
							let inner = unuit_shell::shell::screen::View::content_bounds(r);
							if let Some(([_, w, p, key, width, height], data)) = self
								.pins
								.iter()
								.chain(self.raster.iter())
								.find(|r| r.0[1..4] == [page.window, page.page, id] && !r.1.is_empty())
								&& (*w, *p, *key) == (page.window, page.page, id)
							{
								let rgb = unuit_ui::software::Rgb::new(data, *width as usize, *height as usize, *width as usize)
									.map_err(|_| "invalid RGB")?;
								c.blit(rgb, inner, 255).map_err(|_| "invalid image extent")?;
							} else if let Some(pic) = samples.and_then(|s| s.picture(id)) {
								if c.picture(inner, pic, crate::stage::color, |_| &n.label).is_err() {
									text(c, inner, "描画見本を表示できません", 15., GOLD)
								}
							} else if let Some(sample) = samples.and_then(|s| s.get(id)) {
								sample.visit(inner, |rect, radius, ink| c.rect(rect, radius, crate::stage::color(ink), 0.))
							} else {
								text(c, inner, &format!("VIEW   /   {view}"), 16., GOLD);
							}
							hits.push((id, r))
						}
					}
					ScreenPart::Form => {
						let f = forms.get_mut(&id).unwrap();
						let start = hits.len();
						let result = c.clipped(r, |c| {
							f.paint_all(r, skin, c, |p| {
								let (key, rect) = match p {
									Placed::Field(f) => (f.id, f.bounds.frame),
									Placed::Widget { target, bounds, .. } => (target.id, bounds),
								};
								let visible = Layer::new(key, rect, 0).within(r).visible();
								if visible.w > 0. && visible.h > 0. {
									hits.push((key, visible))
								}
							})
						});
						for (key, rect) in &mut hits[start..] {
							if let Some(track) = f.number(*key).and_then(|n| n.track_bounds()) {
								let left = track.x.max(r.x).min(rect.x);
								rect.w = rect.right() - left;
								rect.x = left;
							}
						}
						if !matches!(result, Ok(Ok(_))) {
							text(c, r, "表示領域不足", 15., GOLD)
						}
					}
				}
			}
			for &(id, r) in hits.iter() {
				if Some(id) == self.over || self.id == id {
					c.rect(r, 5., if self.over == Some(id) { GOLD } else { SEA }, 2.)
				}
			}
			Ok(())
		})
		.map_err(|e| format!("canvas: {e:?}"))??;
		Ok(())
	}
	fn hit(&self, b: Bounds, x: f32, y: f32) -> Option<Id> {
		self.hits
			.borrow()
			.iter()
			.rev()
			.find(|(_, r)| r.contains(x + b.x, y + b.y))
			.map(|v| v.0)
	}
}
pub(super) fn set_edge(app: &mut project::Project, i: usize, id: Id, link: String) -> String {
	if let Some(a) = app.actions.iter_mut().find(|a| a.source == i && a.id == id) {
		a.link.clone_from(&link)
	}
	std::mem::replace(&mut app.pages[i].document.nodes.iter_mut().find(|v| v.id == id).unwrap().link, link)
}
fn connect(m: &mut Graph, to: Id) -> native::Result<String> {
	if !m.editors.is_empty() {
		return Err("別窓の編集を先に終了してください".into());
	}
	let panel = m.board.as_mut().unwrap();
	let i = m.selected;
	let d = &m.app.pages[i].document;
	let n = d.get(panel.id);
	let t = d.get(to);
	if matches!(panel.connecting, Some(Edge::Model | Edge::Watch)) {
		let mut updated = d.clone();
		let mut changes = vec![(panel.id, n.wiring.clone())];
		if panel.connecting == Some(Edge::Model) {
			if !d.model_pair(n, t) {
				return Err("交換できないモデル項目です".into());
			}
			changes.push((to, t.wiring.clone()));
			for v in &mut updated.nodes {
				if v.id == n.id {
					v.wiring.member.clone_from(&t.wiring.member)
				}
				if v.id == to {
					v.wiring.member.clone_from(&n.wiring.member)
				}
			}
		} else {
			if !event_source(n, t) {
				return Err("監視できない対象です".into());
			}
			let mut keys: Vec<_> = n.wiring.watch.split(',').filter(|k| !k.is_empty()).collect();
			if keys.contains(&t.link.as_str()) {
				keys.retain(|k| *k != t.link)
			} else {
				keys.push(&t.link)
			}
			updated.nodes.iter_mut().find(|v| v.id == n.id).unwrap().wiring.watch = keys.join(",");
		}
		Document::parse(&updated.encode(MAX_ID)).ok_or("接続の検査に失敗しました")?;
		m.app.pages[i].document = updated;
		m.history.push(Undo::Wires(i, changes));
		panel.cancel();
		return Ok(format!("#{} ↔ #{to}  /  一括反映前", panel.id));
	}
	let (prefix, old) = d.edge(n).ok_or("参照元なし")?;
	let new = format!("{prefix}{}", t.link);
	if !reference_target(d, n, t) {
		return Err(format!("#{} → #{to}  型不一致または重複した接続", panel.id).into());
	}
	let before = old.id;
	let old = set_edge(&mut m.app, i, panel.id, new);
	if Document::parse(&m.app.pages[i].document.encode(MAX_ID)).is_none() || m.app.check().is_err() {
		set_edge(&mut m.app, i, panel.id, old);
		return Err("無効な接続".into());
	}
	m.history.push(Undo::Edge(i, panel.id, old));
	panel.cancel();
	Ok(format!("#{}  参照先 #{before} → #{to}  /  一括反映前", panel.id))
}
fn place(m: &mut Graph, src: Id, dst: Id) -> native::Result<String> {
	if !m.editors.is_empty() {
		return Err("別窓の編集を先に終了してください".into());
	}
	let panel = m.board.as_mut().unwrap();
	let page = &mut m.app.pages[m.selected];
	let next = if panel.mode == Placement::Insert {
		0
	} else {
		document::read_file(&m.dir.join(format!("{}.unui", page.name)))?.1
	};
	let d = &mut page.document;
	let change = arrange(d, src, dst, panel.mode, next).ok_or("循環または配置の制約により移動できません")?;
	if let Err(e) = measure(d, src, unuit::area(0., 0., page.width as f32, page.height as f32)) {
		change.restore(d);
		return Err(format!("配置できません   /   {e}").into());
	}
	m.history.push(Undo::Layout(m.selected, src, change));
	panel.cancel();
	panel.mode = Placement::Exchange;
	panel.pick(d, src);
	Ok(format!("#{src} → 親 #{}   /   一括反映で実行窓へ", d.get(src).group))
}
pub(super) fn input(m: &mut Graph, _layer: Id, b: Bounds, e: ViewInput) -> bool {
	let Some(panel) = &mut m.board else { return false };
	let page = &mut m.app.pages[m.selected];
	let d = &mut page.document;
	match e {
		ViewInput::Press(x, y) => {
			panel.drag = panel.hit(b, x, y);
			panel.over = None;
		}
		ViewInput::Drag(x, y) => {
			let hit = panel.hit(b, x, y);
			if panel.over == hit {
				return false;
			}
			panel.over = hit;
		}
		ViewInput::Release(x, y) => {
			let dest = panel.hit(b, x, y);
			let from = panel.drag.take();
			panel.over = None;
			if let (Some(src), Some(dst)) = (from, dest) {
				if panel.graph && panel.connecting.is_some() && src == panel.id && src != dst {
					let result = connect(m, dst);
					m.failed = result.is_err();
					m.status = result.unwrap_or_else(|e| e.to_string());
					m.rev += 1;
					return true;
				}
				if src == dst || panel.graph {
					if panel.id != src {
						panel.deselect()
					}
					panel.pick(d, src);
					m.status = format!("選択   #{src}")
				} else if panel.mode != Placement::Exchange {
					panel.cancel();
					let result = place(m, src, dst);
					m.failed = result.is_err();
					m.status = result.unwrap_or_else(|e| e.to_string());
					m.rev += 1;
					return true;
				} else if m.editors.is_empty()
					&& (d.get(src).group == 0) == (d.get(dst).group == 0)
					&& (d.get(src).kind == Group) == (d.get(dst).kind == Group)
				{
					swap(d, src, dst);
					if Document::parse(&d.encode(MAX_ID)).is_none() {
						swap(d, src, dst);
						m.status = "制約により移動できません".into()
					} else {
						m.history.push(Undo::Order(m.selected, src, dst));
						panel.pick(d, src);
						m.status = if d.get(src).group != d.get(dst).group && d.get(src).kind != Group {
							format!("親間交換  #{src} ↔ #{dst}  /  フォーム間の移送")
						} else {
							format!("配置交換   #{src} ↔ #{dst}    /    命令と ID を保持")
						}
					}
				} else {
					m.status = "部品同士またはグループ同士を交換できます。別窓の編集は先に終了してください".into()
				}
			}
			if from != dest {
				panel.cancel();
			}
		}
		ViewInput::Cancel => {
			panel.drag = None;
			panel.over = None
		}
		ViewInput::Key(k) if panel.drag.is_none() => {
			let [dx, dy] = match k {
				ViewKey::Left => [-64., 0.],
				ViewKey::Right => [64., 0.],
				ViewKey::Up => [0., -64.],
				ViewKey::Down => [0., 64.],
				_ => return false,
			};
			panel.pan = [
				(panel.pan[0] + dx).clamp(0., (page.width as f32 - b.w).max(0.)),
				(panel.pan[1] + dy).clamp(0., (page.height as f32 - b.h).max(0.)),
			]
		}
		_ => return false,
	}
	m.rev += 1;
	true
}
pub(super) fn inspect(m: &mut Graph, words: [u32; 18]) -> native::Result<String> {
	let [0, w, p, group, slot, _, _, _, _, event, ..] = words else {
		return Err("検査応答の形式が違います".into());
	};
	let index = m.app.pages.iter().position(|v| (v.window, v.page) == (w, p)).ok_or("未知の画面")?;
	let d = &m.app.pages[index].document;
	let id = match event {
		7 if d.nodes.iter().any(|n| n.id == slot && n.group == group) => slot,
		9 if d.nodes.iter().any(|n| n.id == group && n.link.starts_with("view:")) => group,
		_ => return Err("対象を取得できませんでした".into()),
	};
	m.selected = index;
	if m.board.is_none() {
		handle(m, 18)?;
	}
	let panel = m.board.as_mut().unwrap();
	panel.cancel();
	panel.full = true;
	panel.pan = [0., 0.];
	panel.pick(&m.app.pages[index].document, id);
	panel.observation = Some(words);
	let generation = u64::from(words[6]) | (u64::from(words[7]) << 32);
	let enabled = match (event, words[15]) {
		(7, 1) => "無効  /  ",
		(7, 2) => "有効  /  ",
		_ => "",
	};
	let state = if event == 9 {
		"固有ビュー"
	} else if words[10] != 0 {
		"フォーカスあり"
	} else {
		"フォーカスなし"
	};
	Ok(format!(
		"実行窓 {w} / 画面 {p} → #{id}   ·   {enabled}{state}   ·   世代 {generation}   ·   階層 {}",
		words[8]
	))
}

#[test]
fn stale_pixels_cannot_follow_a_moved_view() {
	let mut board = Board {
		mode: Placement::default(),
		graph: false,
		connecting: None,
		watching: false,
		pins: vec![],
		dirty: Default::default(),
		sender: None,
		observation: None,
		id: 7,
		top: 0,
		right: false,
		full: true,
		hits: Default::default(),
		drag: None,
		over: None,
		pan: [0., 0.],
		epoch: 0,
		raster: None,
		pending: Some([3, 1, 1, 7, 2, 1]),
	};
	assert!(board.receive(([2, 1, 1, 7, 2, 1], vec![1, 2])).is_none());
	assert!(board.receive(([3, 1, 1, 7, 2, 1], vec![1, 2])).unwrap().is_ok());
	board.watching = true;
	board.pins.push(board.raster.take().unwrap());
	assert!(board.subscribed(3));
	assert!(!board.subscribed(2));
	board.pending = Some([4, 1, 1, 7, 2, 1]);
	assert!(board.pending.is_some());
	assert!(
		board
			.update((([4, 1, 1, 7, 2, 1], vec![8]), Some([3, 1, 0, 1, 1])))
			.unwrap()
			.is_ok()
	);
	assert_eq!(board.pins[0].1, [1, 8]);
	assert!(!board.subscribed(3));
	assert!(board.subscribed(4));
	board.pending = Some([5, 1, 1, 7, 2, 1]);
	assert!(
		board
			.update((([5, 1, 1, 7, 2, 1], vec![9]), Some([3, 1, 0, 1, 1])))
			.unwrap()
			.is_err()
	);
	assert!(board.raster.is_none());
	board.pending = Some([6, 1, 1, 7, 2, 1]);
	assert!(board.receive(([6, 1, 1, 7, 2, 1], vec![1, 2])).unwrap().is_ok());
	board.cancel();
	assert!(!board.subscribed(6));
	assert!(board.raster.is_none());
	assert!(board.receive(([3, 1, 1, 7, 2, 1], vec![1, 2])).is_none());
	board.pending = Some([4, 1, 1, 7, 2, 1]);
	assert!(board.receive(([4, 2, 1, 7, 2, 1], vec![1, 2])).unwrap().is_err());
	assert!(board.raster.is_none());
}

impl Board {
	fn diagram(&self, d: &Document, b: Bounds, c: &mut Canvas<'_>) {
		let mut hits = self.hits.borrow_mut();
		hits.clear();
		let n = d.get(self.id);
		let snap = self.observation;
		let w = (b.w - 120.) / 3.;
		let mid = b.h / 2.;
		let rect = |col: f32, y: f32| b.local(16. + col * (w + 44.), y - 35., w, 70.);
		let mut sources = Vec::<(String, String, Option<Id>)>::new();
		let mut outputs = Vec::new();
		let dependency = |s: &Node| {
			s.link
				.strip_prefix("view:")
				.or_else(|| s.link.split_once('@').map(|v| v.1))
				.and_then(|key| d.target(key))
				.map(|v| v.id)
		};
		if !n.wiring.member.is_empty() {
			sources.push(("MODEL".into(), n.wiring.member.clone(), None))
		}
		if let Some(id) = dependency(n) {
			sources.push(("SOURCE".into(), format!("#{}   {}", id, d.get(id).kind.tag()), Some(id)))
		}
		for key in n.wiring.watch.split(',').filter(|s| !s.is_empty()) {
			sources.push(("WATCH".into(), key.into(), d.target(key).map(|v| v.id)))
		}
		for node in &d.nodes {
			if dependency(node) == Some(n.id) || (!n.link.is_empty() && node.wiring.watch.split(',').any(|s| s == n.link)) {
				outputs.push((format!("{}   #{}", node.kind.tag(), node.id), node.link.clone(), Some(node.id)))
			}
		}
		if !n.wiring.destination.is_empty() {
			outputs.push(("ROUTE".into(), n.wiring.destination.clone(), None))
		}
		c.rect(b, 6., BG, 0.);
		if let Some(mode) = self.connecting {
			outputs = d
				.nodes
				.iter()
				.filter(|v| match mode {
					Edge::Reference => reference_target(d, n, v),
					Edge::Watch => event_source(n, v),
					Edge::Model => d.model_pair(n, v),
				})
				.map(|v| {
					let (title, detail) = match mode {
						Edge::Reference => ("候補", &v.link),
						Edge::Model => ("交換", &v.wiring.member),
						Edge::Watch => (
							if n.wiring.watch.split(',').any(|k| k == v.link) {
								"監視解除"
							} else {
								"監視追加"
							},
							&v.link,
						),
					};
					(format!("{title}   #{}", v.id), detail.clone(), Some(v.id))
				})
				.collect()
		}
		let info = match snap {
			_ if self.connecting.is_some() && outputs.is_empty() => "同じ型の接続候補がありません".into(),
			_ if self.connecting.is_some() => "接続編集   /   中央から右の候補へドラッグ".into(),
			Some(words) => format!(
				"実行時   /   世代 {}    ·    {}    {}",
				u64::from(words[6]) | (u64::from(words[7]) << 32),
				match words[15] {
					1 => "無効",
					2 => "有効",
					_ => "ビュー",
				},
				if words[10] != 0 { "フォーカス" } else { "" }
			),
			None => "設計時    /    実機で選択すると接続先を照合します".into(),
		};
		text(c, b.local(16., 6., b.w - 32., 36.), &info, 16., SEA);
		let center = rect(1., mid);
		let mut card = |c: &mut Canvas<'_>, r: Bounds, title: &str, detail: &str, id: Option<Id>, accent| {
			c.rect(r, 7., CARD, 0.);
			c.rect(r.local(0., 9., 3., 52.), 1., accent, 0.);
			text(c, r.local(13., 4., r.w - 24., 28.), title, 14., accent);
			text(c, r.local(13., 31., r.w - 24., 32.), detail, 17., TEXT);
			if let Some(i) = id {
				hits.push((i, r))
			}
		};
		for (col, nodes) in [(0., sources), (2., outputs)] {
			let count = nodes.len().min(((b.h - 100.) / 84.) as usize);
			if nodes.len() > count {
				text(c, rect(col, b.h - 38.), &format!("ほか {} 件", nodes.len() - count), 14., DIM)
			}
			for (i, (title, detail, id)) in nodes.iter().take(count).enumerate() {
				let y = mid + (i as f32 - (count as f32 - 1.) / 2.) * 84.;
				let r = rect(col, y);
				let x = if col == 0. { r.right() } else { center.right() };
				let (y1, y2) = if col == 0. { (y, mid) } else { (mid, y) };
				c.rect(unuit::area(x, b.y + y1, 22., 2.), 0., DIM, 0.);
				c.rect(unuit::area(x + 21., b.y + y1.min(y2), 2., (y1 - y2).abs() + 2.), 0., DIM, 0.);
				c.rect(unuit::area(x + 22., b.y + y2, 22., 2.), 0., DIM, 0.);
				card(c, r, title, detail, *id, if col == 0. { SEA } else { GOLD });
			}
		}
		card(
			c,
			center,
			&format!("{}    #{}", n.kind.tag(), n.id),
			if n.link.is_empty() { "ローカル" } else { &n.link },
			Some(n.id),
			SEA,
		);
		if let Some(words) = snap {
			let expected = if n.link.starts_with("view:") {
				3
			} else if n.link.is_empty() || n.kind == Group {
				0
			} else if matches!(n.kind, Action | Primary) {
				2
			} else {
				1
			};
			let ok = words[16] == expected && words[17] == dependency(n).unwrap_or(0);
			let status = if !ok {
				"接続差分あり".to_string()
			} else if words[17] > 0 {
				format!("接続一致   ← #{}", words[17])
			} else if expected == 0 {
				"ローカル".into()
			} else {
				"接続種別一致".into()
			};
			text(
				c,
				b.local(center.x - b.x, mid + 43., w, 30.),
				&status,
				15.,
				if ok { SEA } else { GOLD },
			);
		}
	}
}

use unuit_shell::shell::screen::{Screen, ScreenPart};
struct Preview {
	parts: Vec<(Id, ScreenPart, Bounds)>,
	forms: std::collections::BTreeMap<Id, Form<Id>>,
}
fn measure(d: &Document, selected: Id, frame: Bounds) -> native::Result<Preview> {
	let mut groups = vec![];
	let mut grow = vec![];
	let mut links = vec![];
	let mut forms = vec![];
	for (id, _) in d.tree() {
		let n = d.get(id);
		if n.kind != Group {
			continue;
		}
		groups.push((id, n.group, ""));
		grow.push(n.grow);
		links.push((id, "group", n.link.as_str()));
		forms.push(d.form(id, false))
	}
	let mut tabs = vec![];
	let mut current = d.get(selected);
	while current.group != 0 {
		tabs.push((current.group, current.id));
		current = d.get(current.group)
	}

	let parts = Screen::measure_layout(&groups, &grow, &links, &forms, &tabs, frame)?;
	Ok(Preview {
		parts,
		forms: groups.into_iter().map(|g| g.0).zip(forms).collect(),
	})
}
