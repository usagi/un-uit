//! A second native page. No design mutations or product hooks here.
use super::*;
const BACK: Id = Id::MAX;
const WIDTH: Id = BACK - 1;
const PREV: Id = BACK - 2;
const NEXT: Id = BACK - 3;
const SAVE: Id = BACK - 4;
const REPLAY: Id = BACK - 5;
const TAB: Id = 2_000_000_000;
const RESET: Id = BACK - 6;
const PAGE: usize = 4;
const WIDTHS: [f32; 5] = [0., 320., 390., 768., 1000.];
fn groups(doc: &Document) -> impl Iterator<Item = (Id, usize)> + '_ {
	doc.tree().into_iter().filter(|(id, _)| doc.get(*id).kind == Group)
}
fn sections(d: &Document, parent: Id) -> impl Iterator<Item = &Node> {
	d.nodes.iter().filter(move |n| n.kind == Group && n.group == parent)
}
fn structured(d: &Document) -> bool {
	d.nodes.iter().any(|n| n.kind == Group && !n.link.is_empty())
}
pub(super) fn validate(d: &Document) -> Result<(), String> {
	for n in &d.nodes {
		let key = match n.kind {
			Action | Primary => n.link.split_once('@').map(|(_, k)| k),
			Group => n.link.strip_prefix("view:"),
			_ => None,
		};
		if let Some(k) = key {
			let Some(source) = d.target(k) else {
				return Err(format!("#{}   接続先 {k} が不明または重複", n.id));
			};
			if n.kind != Group && matches!(source.kind, Text | Search | CaptionInput) {
				return Err(format!("#{}   文字入力は記録対象外", n.id));
			}
		}
	}
	if !structured(d) {
		return Ok(());
	}
	for n in d.nodes.iter().filter(|n| n.kind == Group) {
		let count = sections(d, n.id).count();
		let branch = matches!(n.link.as_str(), "split-y" | "tabs") || SplitRule::parse(&n.link).is_some();
		if matches!(SplitRule::parse(&n.link), Some(SplitRule::Fold(_)))
			&& (count != 2 || !sections(d, n.id).next().unwrap().link.starts_with("view:"))
		{
			return Err(format!("#{}: fold requires a leading view and a body", n.id));
		}
		if (branch && count < 2) || (!branch && count > 0) || (!n.link.is_empty() && d.children(n.id).next().is_some()) {
			return Err(format!("#{}   分割・タブは子グループ2個以上、ビューは空、通常欄は部品のみ", n.id));
		}
	}
	Ok(())
}
fn arrange(
	m: &Studio,
	parent: Id,
	b: Bounds,
	layers: &mut Vec<Layer<Id>>,
) -> Result<(), unuit_field::native::shell::screen::PanelShortage> {
	let nodes: Vec<_> = sections(&m.doc, parent).collect();
	let mode = if parent == 0 { "split-y" } else { m.doc.get(parent).link.as_str() };
	unuit_field::native::shell::screen::PanelShortage::check(parent, b, if mode == "tabs" { nodes.len() } else { 0 })?;
	if mode == "tabs" {
		let active = m.tape.tabs.get(&parent).copied().unwrap_or(nodes[0].id);
		let w = b.w / nodes.len() as f32;
		for (i, n) in nodes.iter().enumerate() {
			let index = m.doc.nodes.iter().position(|x| x.id == n.id).unwrap() as Id;
			let id = TAB + index;
			layers.push(Layer::new(id, b.local(i as f32 * w, 0., w - 4., 36.), m.revision).action(id));
			if active == n.id {
				arrange(m, n.id, b.local(0., 42., b.w, b.h - 42.), layers)?
			}
		}
	} else if nodes.is_empty() {
		layers.push(Layer::new(parent + 1_000_000_000, b, m.revision));
		if m.doc.children(parent).next().is_some() {
			layers.push(Layer::new(parent, b.local(10., 34., b.w - 20., b.h - 40.), 0))
		}
	} else {
		let rule = SplitRule::parse(mode);
		if nodes.len() == 2 && rule.is_some_and(|r| r.folded(b.w)) {
			return arrange(m, nodes[1].id, b, layers);
		}
		let x = rule.is_some_and(|r| !r.stacked(b.w));
		let sum: f32 = nodes.iter().map(|n| n.grow.max(1) as f32).sum();
		let mut start = 0.;
		for n in nodes {
			let size = (if x { b.w } else { b.h }) * n.grow.max(1) as f32 / sum;
			let rect = if x {
				b.local(start, 0., size - 6., b.h)
			} else {
				b.local(0., start, b.w, size - 6.)
			};
			arrange(m, n.id, rect, layers)?;
			start += size
		}
	}
	Ok(())
}
fn layout(m: &Studio, b: Bounds) -> Layout<Id> {
	let mut layers = vec![Layer::new(0, b, m.revision)];
	let mut width = WIDTHS[m.trial_width];
	if width == 0. {
		width = b.w - 48.
	}
	let region = b.local((b.w - width) / 2., 90., width, b.h - 216.);
	if structured(&m.doc) {
		if arrange(m, 0, region, &mut layers).is_err() {
			layers.truncate(1);
			layers.push(Layer::new(3_000_000_000, region, m.revision))
		}
		return Layout::new(b.local(24., b.h - 70., b.w - 48., 64.), 0, layers);
	}
	let group: Vec<_> = groups(&m.doc).skip(m.trial_start).take(PAGE).collect();
	let height = region.h / group.len() as f32;
	let weight = group.iter().map(|(id, _)| m.doc.get(*id).grow as f32).sum::<f32>();
	let min = height.min(134.);
	let mut y = 0.;
	for (id, d) in group {
		let indent = (d as f32 * 12.).min(72.);
		let share = if weight == 0. {
			height
		} else {
			min + (height - min) * (region.h / height) * (m.doc.get(id).grow as f32 / weight)
		};
		let frame = region.local(indent, y, width - indent, share - 6.);
		layers.push(Layer::new(id + 1_000_000_000, frame, m.revision));
		if m.doc.children(id).next().is_some() {
			layers.push(Layer::new(id, frame.local(10., 34., frame.w - 20., frame.h - 40.), 0))
		}
		y += share;
	}
	Layout::new(b.local(24., b.h - 70., b.w - 48., 64.), 0, layers)
}
fn draw(m: &Studio, l: Layer<Id>, c: &mut Canvas<'_>) -> native::Result<()> {
	let b = l.bounds;
	if l.id == 0 {
		c.rect(b, 0., BG, 0.);
		text(c, b.local(24., 12., 380., 44.), "UI Workbench   /   実操作", 24., SEA);
		text(
			c,
			b.local(24., 55., b.w - 50., 26.),
			"操作をメモリーに記録中   /   本文は除外。初期化で試し入力と記録を消去します。",
			14.,
			DIM,
		);
		text(
			c,
			b.local(b.w - 275., 24., 245., 34.),
			&format!(
				"{}   /   {} ページ    ·    {}",
				m.trial_start / PAGE + 1,
				if structured(&m.doc) {
					1
				} else {
					groups(&m.doc).count().div_ceil(PAGE)
				},
				if m.trial_width == 0 {
					"全幅".into()
				} else {
					format!("{} dip", WIDTHS[m.trial_width])
				}
			),
			16.,
			GOLD,
		);
		text(c, b.local(24., b.h - 114., b.w - 48., 36.), &m.status, 15., SEA);
	} else {
		if l.id == 3_000_000_000 {
			if let Err(e) = arrange(m, 0, b, &mut vec![]) {
				text(c, b, &e.to_string(), 16., GOLD);
			}
			return Ok(());
		}
		if l.id >= TAB {
			let n = &m.doc.nodes[(l.id - TAB) as usize];
			let active = m
				.tape
				.tabs
				.get(&n.group)
				.copied()
				.unwrap_or_else(|| sections(&m.doc, n.group).next().unwrap().id)
				== n.id;
			c.rect(b, 6., if active { SEA } else { CARD }, 0.);
			text(c, b.local(14., 0., b.w - 18., b.h), &n.label, 16., if active { BG } else { TEXT });
			return Ok(());
		}
		let n = m.doc.get(l.id - 1_000_000_000);
		c.rect(b, 9., CARD, 0.);
		if let Some(key) = n.link.strip_prefix("view:") {
			let value = m.tape.view(&m.doc, key);
			text(c, b.local(22., b.h * 0.36, b.w - 44., 44.), &value, 24., SEA);
			if let Some(node) = m.doc.target(key)
				&& matches!(node.kind, Slider | Numeric)
			{
				let ratio = m.tape.read(node) as f32 / node.maximum() as f32;
				for i in 0..=20 {
					let x = 22. + (b.w - 46.) * i as f32 / 20.;
					let length = if i % 5 == 0 { 14. } else { 6. };
					c.rect(b.local(x, b.h * 0.7 - length - 4., 2., length), 1., DIM, 0.)
				}
				c.rect(b.local(22., b.h * 0.7, b.w - 44., 6.), 3., BG, 0.);
				c.rect(b.local(22., b.h * 0.7, (b.w - 44.) * ratio, 6.), 3., GOLD, 0.)
			}
		}
		text(c, b.local(12., 3., b.w - 24., 28.), &format!("#{}    {}", n.id, n.label), 15., TEXT)
	}
	Ok(())
}
pub(super) fn page() -> Page<Studio, Id> {
	let mut nav = Form::new(
		[
			(BACK, "編集に戻る"),
			(WIDTH, "表示幅を切替"),
			(PREV, "前のページ"),
			(NEXT, "次のページ"),
			(SAVE, "記録を保存"),
			(REPLAY, "再生・照合"),
			(RESET, "初期化して戻る"),
		]
		.map(|(id, label)| unuit_field::Action::new(id, label).build()),
	)
	.unwrap();
	nav.columns(8., [Track::fill(1); 7]).unwrap();
	Page::new(1, nav)
		.tab_actions(TAB..TAB + LIMIT as Id)
		.compose(790., layout, draw)
		.scoped_panes(
			|m| m.design_epoch as u64,
			|m| groups(&m.doc).map(|(id, _)| (id, m.doc.form(id, false))).collect(),
		)
}
pub(super) fn handle(m: &mut Studio, s: Signal<Id, Edit>, pane: Option<Id>, f: &Form<Id>) -> Effect<Id> {
	match s {
		Signal::Message(Edit::Report) => matrix::finish(m),
		Signal::CloseRequested => return Effect::Quit,
		Signal::Escape | Signal::Input(Outcome::Activate(BACK)) => return Effect::Back,
		Signal::Input(Outcome::Activate(k @ (SAVE | REPLAY))) => m.status = m.tape.check(&m.doc, k == SAVE).unwrap_or_else(|e| e),
		Signal::Input(Outcome::Activate(k)) if (TAB..TAB + LIMIT as Id).contains(&k) => {
			m.status = m.tape.tab(&m.doc.nodes[(k - TAB) as usize])
		}
		Signal::Input(Outcome::Activate(RESET)) => {
			m.design_epoch += 1;
			m.tape = Default::default();
			m.trial_start = 0;
			m.status = "記録と試し入力を初期化".into();
			m.revision += 1;
			return Effect::Back;
		}
		Signal::Input(Outcome::Activate(WIDTH)) => m.trial_width = (m.trial_width + 1) % WIDTHS.len(),
		Signal::Input(Outcome::Activate(PREV)) => m.trial_start = m.trial_start.saturating_sub(PAGE),
		Signal::Input(Outcome::Activate(NEXT)) => {
			if !structured(&m.doc) && m.trial_start + PAGE < groups(&m.doc).count() {
				m.trial_start += PAGE
			}
		}
		Signal::Input(out) if pane.is_some() && !matches!(out, Outcome::Forward | Outcome::Consumed) => {
			if let Some(status) = m.tape.observe(&m.doc, f, out) {
				m.status = status
			} else {
				return Effect::Keep;
			}
		}
		_ => return Effect::Keep,
	}
	m.revision += 1;
	Effect::Changed
}
