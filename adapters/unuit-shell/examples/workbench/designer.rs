//! Native form designer. Previews never dispatch commands to a product.
use super::*;
use unuit_ui::{SplitRule, standard::Presentation};
#[path = "audit.rs"]
mod audit;
#[path = "document.rs"]
mod document;
#[path = "links.rs"]
mod links;
#[path = "matrix.rs"]
mod matrix;
#[path = "preview.rs"]
mod preview;
#[path = "tape.rs"]
mod tape;
#[path = "trial.rs"]
mod trial;
include!("../../../unuit-workbench/src/blueprint.rs");
#[path = "../../../unuit-workbench/src/geometry.rs"]
mod geometry;
#[path = "geometry_editor.rs"]
mod geometry_editor;
include!("../../../unuit-workbench/src/project.rs");
#[path = "components.rs"]
mod components;
use unuit_workbench::flow_codegen;
#[path = "navigation.rs"]
mod navigation;
#[path = "../../../unuit-workbench/src/codegen/parts.rs"]
mod parts;
#[path = "scaffold.rs"]
mod scaffold;
use std::fmt::Write;
use std::io::Write as _;
use std::{cell::RefCell, collections::VecDeque};

impl Node {
	fn new(id: Id, kind: Kind, label: &str, group: Id) -> Self {
		Self {
			id,
			kind,
			input_label: kind.default_label().into(),
			label: label.into(),
			value: if matches!(kind, Slider | Numeric) { 60 } else { 1 },
			enabled: true,
			group,
			preset: 0,
			gap: 8,
			grow: 0,
			span: 1,
			link: String::new(),
			wiring: Wiring::default(),
			rows: defaults(kind, label),
		}
	}
	fn name(&self) -> &'static str {
		ITEMS.iter().find(|v| v.0 == self.kind).unwrap().1
	}
	fn control(&self, long: bool) -> Control<Id> {
		let id = self.id;
		let s = if long {
			format!("{}  /  春の七草・オーケストラ版 2026 – Alternate take", self.label)
		} else {
			self.label.clone()
		};
		let choices = || [Choice::new(1, s.clone()), Choice::new(2, "標準")];
		let c = match self.kind {
			PathList => Control::list(id, choices(), Some(self.value as Id), 2).unwrap().middle_ellipsis(),
			Text | Search | CaptionInput => Input::new(id, "")
				.owned_label(self.input_label.clone())
				.initial(Editor::new(s).unwrap())
				.history(32)
				.build(),
			#[cfg(feature = "data")]
			Table => Control::table(
				id,
				[Column::new("名前", 130.), Column::new("状態", 80.)],
				self.rows.iter().map(|r| Record::new(r.id, [r.name.clone(), r.detail.clone()])),
				self.initial(),
				self.visible(),
			)
			.unwrap(),
			#[cfg(feature = "data")]
			TreeView => Control::tree(
				id,
				self.rows
					.iter()
					.map(|r| unuit_ui::Node::new(r.id, r.detail.parse().unwrap(), r.name.clone()).expanded()),
				self.initial(),
				self.visible(),
			)
			.unwrap(),
			Group => unreachable!(),
			Action => unuit_ui::Action::new(id, s).build(),
			Primary => unuit_ui::Action::new(id, s).primary().build(),
			Check => Control::checkbox(id, s, self.value != 0),
			Radio => Control::radio(id, choices(), Some(self.value as Id)).unwrap(),
			List => Control::list(id, choices(), Some(self.value as Id), 2).unwrap(),
			Slider | Numeric => {
				let n = Number::new(0, self.maximum(), 1, self.value, Unit::new("%", 1, 0).unwrap()).unwrap();
				if self.kind == Slider {
					Control::number(id, if self.label == "感度" { "感度" } else { "音量" }, n.slider())
				} else {
					Control::number(id, "感度", n)
				}
			}
		};
		let c = if self.span == 0 { c.full_row() } else { c.span(self.span as usize) };
		if self.enabled { c } else { c.disabled() }
	}
}
#[derive(Clone, Copy)]
struct Sample {
	theme: usize,
	scale: usize,
	long: bool,
	scroll: f32,
	issue: usize,
}
const SCALES: [f32; 5] = [1., 1.25, 1.5, 1.75, 2.];
type Hits = Vec<(Id, Bounds)>;
type Findings = Vec<(Id, &'static str, f32)>;
struct Studio {
	schema: Option<std::path::PathBuf>,
	repairs: Vec<String>,
	preview: Option<preview::Link>,
	tape: tape::Tape,
	previous: Option<Form<Id>>,
	rows_open: bool,
	row: usize,
	catalog: usize,
	design_epoch: Id,
	trial_start: usize,
	trial_width: usize,
	baseline: Option<Document>,
	pending: Option<u64>,
	report: std::sync::Arc<std::sync::Mutex<Option<String>>>,
	reply: Option<ReplyTo<Id, Edit>>,
	hits: RefCell<[Hits; 2]>,
	metrics: RefCell<std::collections::BTreeMap<Id, (i32, i32, i64, usize)>>,
	issues: RefCell<[Findings; 2]>,
	range: RefCell<[(f32, f32); 2]>,
	drag: Option<Id>,
	hover: Option<Id>,
	top: usize,
	undo: VecDeque<Document>,
	redo: VecDeque<Document>,
	doc: Document,
	next: Id,
	query: String,
	views: [Sample; 2],
	revision: u64,
	status: String,
	source: bool,
	clipboard: SystemClipboard,
}
impl Studio {
	fn new() -> Self {
		let a = Sample {
			theme: 0,
			scale: 0,
			long: false,
			scroll: 0.,
			issue: 0,
		};
		Self {
			reply: None,
			tape: Default::default(),
			previous: None,
			rows_open: false,
			row: 0,
			catalog: 0,
			design_epoch: 0,
			trial_start: 0,
			trial_width: 0,
			baseline: None,
			pending: None,
			report: Default::default(),
			hits: RefCell::default(),
			metrics: RefCell::default(),
			schema: None,
			repairs: vec![],
			preview: None,
			issues: RefCell::default(),
			range: RefCell::default(),
			drag: None,
			hover: None,
			top: 0,
			undo: VecDeque::new(),
			redo: VecDeque::new(),
			doc: Document {
				nodes: vec![
					Node::new(1, Group, "再生", 0),
					Node::new(2, Group, "オプション", 0),
					Node::new(101, Text, "夜明けの手稿", 1),
					Node::new(102, Slider, "音量", 1),
					Node::new(103, Primary, "一時停止", 1),
					Node::new(104, Check, "リピート再生", 2),
					Node::new(105, Radio, "蓄音機", 2),
				],
				selected: 103,
			},
			next: 106,
			views: [
				a,
				Sample {
					theme: 1,
					scale: 2,
					long: true,
					..a
				},
			],
			query: String::new(),
			revision: 1,
			status: "キャンバスで選択・ドラッグ移動    /    下の診断行で対象を選択".into(),
			source: false,
			clipboard: SystemClipboard::default(),
		}
	}
}

fn layout(m: &Studio, b: Bounds) -> Layout<Id> {
	let w = b.w;
	let h = b.h;
	let mut layers = vec![Layer::new(0, b, m.revision)];
	let mut add = |k, x, y, width, height| layers.push(Layer::new(k, b.local(x, y, width, height), m.revision).action(k));
	for (i, (item, _)) in ITEMS
		.iter()
		.enumerate()
		.filter(|(i, _)| *i != 8)
		.filter(|(_, (_, name, label))| name.contains(&m.query) || label.contains(&m.query))
		.skip(if m.query.is_empty() { m.catalog } else { 0 })
		.take(8)
		.enumerate()
	{
		add(
			10 + item as u32,
			22. + (i % 2) as f32 * 109.,
			135. + (i / 2) as f32 * 43.,
			104.,
			37.,
		);
	}
	for i in 0..4 {
		add(70 + i, w - 550. + i as f32 * 133., 18., 125., 36.)
	}
	add(25, 150., 94., 86., 32.);
	add(30, w - 932., 18., 104., 36.);
	add(26, w - 820., 18., 124., 36.);
	add(27, w - 688., 18., 126., 36.);
	add(28, 22., h - 55., 104., 35.);
	add(29, 133., h - 55., 105., 35.);
	if m.catalog != 0 && m.query.is_empty() || !m.query.is_empty() && "ツールバー".contains(&m.query) {
		add(24, 22., 266., 213., 34.)
	}
	add(18, 22., 316., 122., 32.);
	add(74, 150., 316., 40., 32.);
	add(75, 195., 316., 40., 32.);
	for (i, (id, depth)) in m.doc.tree().into_iter().skip(m.top).take(11).enumerate() {
		let indent = (depth as f32 * 10.).min(65.);
		add(1000 + id, 22. + indent, 358. + i as f32 * 33., 213. - indent, 30.);
	}
	for i in 0..2 {
		let width = (w - 548.) / 2.;
		let x = 258. + i as f32 * (width + 12.);
		if (!m.source && m.previous.is_none()) || i == 0 {
			add(76 + i, x, h - 104., width - 100., 32.);
			for j in 0..3 {
				add(
					60 + i * 5 + j,
					x + 10. + j as f32 * ((width - 20.) / 3.),
					135.,
					(width - 20.) / 3. - 5.,
					32.,
				)
			}
		}
		for j in 0..2 {
			add(63 + i * 5 + j, x + width - 98. + j as f32 * 44., h - 103., 39., 30.)
		}
	}
	for layer in &mut layers {
		if layer.id >= 1000 {
			layer.action = Some(100 + m.doc.nodes.iter().position(|n| n.id + 1000 == layer.id).unwrap() as Id)
		}
	}
	Layout::new(b.local(w - 247., 160., 223., h - 230.), m.revision, layers)
}
fn palette(i: usize) -> PanelStyle<Id> {
	let mut p = style();
	if i == 1 {
		p.field.colors = Colors {
			fill: 0xffffff,
			border: 0x8395a9,
			text: 0x162035,
			muted: 0x425269,
			selection: 0xcce6fa,
			focus: 0x154ed4,
			error: 0xaf1838,
			alert: 0xffe8ec,
		};
		p.primary = 0x194dc3;
		p.on_primary = 0xffffff;
	} else if i == 2 {
		p.field.colors = Colors {
			fill: 0,
			border: 0xffffff,
			text: 0xffffff,
			muted: 0xeeeeee,
			selection: 0x003879,
			focus: 0xffff00,
			error: 0xff877b,
			alert: 0x460000,
		};
		p.primary = 0xffff00;
		p.on_primary = 0;
	}
	p
}
fn render(m: &Studio, c: &mut Canvas<'_>, b: Bounds, i: usize) {
	use standard::Prepared;
	let v = m.views[i];
	let z = SCALES[v.scale];
	let p = palette(v.theme);
	let color = p.field.colors;
	c.rect(b, 8., [CARD, 0xeaf0f7, 0][v.theme], 0.);
	let area = unuit::area(b.x / z, b.y / z, b.w / z, b.h / z);
	let width = area.w - 24.;
	let mut issues = Vec::new();
	let mut metrics = m.metrics.borrow_mut();
	metrics.clear();
	let mut positions = std::collections::BTreeMap::new();
	let mut hits = Vec::new();
	let mut group_id = 0;
	let result = c.clipped(b, |c| {
		c.scaled(z, |c| {
			let mut sections = Vec::new();
			let mut total = 0.;
			for (id, depth) in m.doc.tree() {
				let n = m.doc.get(id);
				if n.kind != Group {
					continue;
				}
				group_id = id;
				let indent = (depth as f32 * 12.).min((width - 148.).max(0.));
				let mut f = m.doc.form(id, v.long);
				let h = if m.doc.children(id).next().is_none() {
					36.
				} else {
					f.measure_panel(width - indent, p.field, c)? + 52.
				};
				sections.push((n, indent, h, f));
				total += h;
			}
			let extra = (area.h - total).max(0.);
			let weights = sections.iter().map(|(n, ..)| n.grow as f32).sum::<f32>().max(1.);
			let overflow = (total - area.h).max(0.);
			m.range.borrow_mut()[i] = (overflow, area.h * 0.75);
			let offset = v.scroll.min(overflow);
			let mut y = 10. - offset;
			let mut mark = |id, r: Bounds, c: &mut Canvas<'_>| {
				if id == m.doc.selected || m.hover == Some(id) {
					c.rect(
						r.local(-5., 1., 3., r.h - 2.),
						1.,
						if m.hover == Some(id) { GOLD } else { color.focus },
						0.,
					)
				}
				positions
					.entry(id)
					.or_insert((r.y + offset - area.y - area.h * 0.33).clamp(0., overflow));
				let b = audit::intersect(area, r);
				if b.w > 0. && b.h > 0. {
					hits.push((id, unuit::area(b.x * z, b.y * z, b.w * z, b.h * z)))
				}
			};
			for (n, indent, h, mut f) in sections {
				group_id = n.id;
				let group = area.local(12. + indent, y, width - indent, h);
				let head = group.local(0., 0., group.w, 24.);
				let title = c.prepare(&n.label, 14., 23., Mode::End(head.w)).unwrap();
				if title.plan().elided() {
					issues.push((n.id, "見出し省略"))
				}
				c.text(head, &title, color.muted, 0.);
				mark(n.id, head, c);
				if h > 36. {
					let mut rects = Vec::new();
					let mut captions = Vec::new();
					let mut fields = std::collections::HashMap::new();
					let mut audit = audit::Audit {
						canvas: c,
						runs: vec![],
						cuts: vec![],
						clip: None,
					};
					f.paint_all(group.local(0., 30., group.w, h - 30.), p, &mut audit, |placed| {
						rects.push(match placed {
							Placed::Field(p) => {
								if let Some(label) = p.label {
									captions.push((p.id, label, false))
								}
								fields.insert(p.id, p.viewport.w);
								(p.id, p.bounds.frame, p.enabled)
							}
							Placed::Widget {
								target, bounds, enabled, ..
							} => (target.id, bounds, enabled),
						});
					})?;
					audit::check(&rects, &audit.cuts, &mut issues);
					audit::check(&captions, &audit.cuts, &mut issues);
					let count = f.resolved_columns(group)?;
					metrics.insert(n.id, (group.w.floor() as i32, 0, n.value, count));
					if count < n.value as usize {
						issues.push((n.id, "列縮退"));
					}
					let mut labels = std::collections::HashMap::new();
					for &(id, r, _) in &rects {
						let action = matches!(m.doc.get(id).kind, Action | Primary);
						let room = if action {
							(r.w - 18.).max(0.)
						} else {
							fields.get(&id).copied().unwrap_or(r.w)
						};
						metrics.insert(id, (r.w.floor() as i32, room.floor() as i32, n.value, count));
						if action
							&& let Some((_, text, cut)) = audit.runs.iter().find(|(b, _, _)| r.contains(b.x + b.w / 2., b.y + b.h / 2.))
						{
							if text.trim_matches(['…', ' ', '.']).is_empty() {
								issues.push((id, "識別不能"))
							}
							if let Some((other, truncated)) = labels.insert(text, (id, *cut))
								&& (*cut || truncated)
								&& m.doc.get(other).label != m.doc.get(id).label
							{
								issues.extend([(other, "識別不能"), (id, "識別不能")]);
							}
						}
					}
					for (id, r, _) in rects {
						mark(id, r, c);
						if issues.iter().any(|t| t.0 == id) {
							c.rect(r.local(r.w - 7., 1., 6., 6.), 3., color.error, 0.)
						}
					}
				}
				y += h + extra * n.grow as f32 / weights;
			}
			if overflow > 0. {
				let height = area.h * area.h / (area.h + overflow);
				c.rect(
					area.local(area.w - 5., offset / overflow * (area.h - height), 3., height),
					1.,
					color.focus,
					0.,
				);
			}
			Ok::<_, standard::PaintError>(overflow)
		})
	});
	issues.sort_unstable();
	issues.dedup();
	let mut msg = if let Ok(Ok(Ok(h))) = result {
		if h > 0. {
			format!("高さ +{h:.0}")
		} else {
			format!("{width:.0} dip")
		}
	} else {
		issues.push((group_id, "描画不可"));
		hits.clear();
		String::new()
	};
	if !issues.is_empty() {
		let (id, why) = issues[v.issue.saturating_sub(1) % issues.len()];
		msg = format!("! {}   #{}  {}   {}", issues.len(), id, why, msg)
	}
	text(
		c,
		b.local(4., b.h + 6., b.w - 104., 30.),
		&msg,
		13.,
		if issues.is_empty() { DIM } else { GOLD },
	);
	m.hits.borrow_mut()[i] = hits;
	m.issues.borrow_mut()[i] = issues
		.into_iter()
		.map(|(id, why)| (id, why, positions.get(&id).copied().unwrap_or(0.)))
		.collect();
}
fn draw(m: &Studio, l: Layer<Id>, c: &mut Canvas<'_>) -> native::Result<()> {
	let b = l.bounds;
	let a = |x, y, w, h| b.local(x, y, w, h);
	let w = b.w;
	let h = b.h;
	let n = m.doc.current();
	if l.id == 0 {
		c.rect(b, 0., BG, 0.);
		for (x, y, d, col) in [(22., 22., 31., SEA), (38., 22., 13., GOLD), (38., 39., 14., 0x789aff)] {
			c.rect(a(x, y, 13., d), 3., col, 0.)
		}
		text(c, a(65., 14., 236., 44.), "UI Workbench", 26., TEXT);

		c.rect(a(20., 70., w - 40., 1.), 0., 0x30465e, 0.);
		c.rect(a(14., 86., 230., h - 146.), 10., CARD, 0.);
		c.rect(a(w - 260., 86., 248., h - 146.), 10., CARD, 0.);
		text(c, a(29., 98., 196., 28.), "部品カタログ", 16., SEA);
		if !"ツールバー".contains(&m.query)
			&& !ITEMS
				.iter()
				.any(|(_, name, label)| name.contains(&m.query) || label.contains(&m.query))
		{
			text(c, a(29., 140., 202., 32.), "該当する部品なし", 14., DIM)
		}
		text(c, a(w - 246., 97., 212., 26.), "インスペクター", 16., SEA);
		text(c, a(w - 246., 124., 212., 26.), &format!("#{}   /   {}", n.id, n.name()), 14., TEXT);
		text(c, a(255., h - 54., w - 275., 34.), &m.status, 14., SEA);
		for i in 0..2 {
			let width = (w - 548.) / 2.;
			let x = 258. + i as f32 * (width + 12.);
			let v = m.views[i];
			text(
				c,
				a(x + 8., 88., width - 16., 40.),
				if i == 0 {
					"A   /   基準"
				} else if m.previous.is_some() {
					"接続図   /   適用済み"
				} else {
					"B   /   比較"
				},
				18.,
				if i == 0 { SEA } else { GOLD },
			);
			let panel = a(x, 180., width, h - 290.);
			if m.previous.is_some() && i == 1 {
				m.hits.borrow_mut()[1].clear();
				let wire = &n.wiring;
				let line = |v: &str| if v.is_empty() { "—".to_string() } else { v.to_string() };
				let y = panel.y - 36.;
				let mid = panel.x + width * 0.5;
				let rows = [
					(
						"SOURCE   /   入力",
						if wire.member.is_empty() {
							line(&wire.item)
						} else {
							wire.member.clone()
						},
						SEA,
					),
					("CONTROL   /   選択中", format!("#{}    {}    {}", n.id, n.name(), n.label), TEXT),
					("PORT   /   接続", line(&n.link), SEA),
					("WATCH   /   再評価", line(&wire.watch), GOLD),
					("DIALOG   /   遷移先", line(&wire.destination), 0xb9a6ff),
				];
				for (j, (title, v, color)) in rows.into_iter().enumerate() {
					let y = y + j as f32 * 99.;
					let x = panel.x + 6.;
					if j > 0 {
						c.rect(
							Bounds {
								x: mid,
								y: y - 20.,
								w: 2.,
								h: 20.,
							},
							0.,
							0x506683,
							0.,
						)
					}
					c.rect(
						Bounds {
							x,
							y,
							w: width - 12.,
							h: 80.,
						},
						10.,
						CARD,
						0.,
					);
					c.rect(
						Bounds {
							x: x + 10.,
							y: y + 16.,
							w: 4.,
							h: 48.,
						},
						2.,
						color,
						0.,
					);
					text(
						c,
						Bounds {
							x: x + 26.,
							y: y + 9.,
							w: width - 50.,
							h: 24.,
						},
						title,
						13.,
						color,
					);
					text(
						c,
						Bounds {
							x: x + 26.,
							y: y + 34.,
							w: width - 52.,
							h: 32.,
						},
						&v,
						16.,
						TEXT,
					);
				}
			} else if m.source && i == 1 {
				text(c, a(x + 10., 134., width - 20., 34.), "Rust    /    build + GROUPS", 16., SEA);
				c.rect(panel, 7., CARD, 0.);
				let s = m.doc.source();
				use standard::Prepared;
				let runs: Vec<_> = s
					.lines()
					.map(|line| c.prepare(line, 13., 21., Mode::Wrap(width - 16.)).unwrap())
					.collect();
				let full = runs.iter().map(|r| r.plan().lines().len()).sum::<usize>() as f32 * 21.;
				let max = (full - panel.h).max(0.);
				m.range.borrow_mut()[i] = (max, panel.h * 0.75);
				let mut y = -v.scroll.min(max);
				c.clipped(panel, |c| {
					for r in runs {
						let h = r.plan().lines().len() as f32 * 21.;
						c.text(
							panel.local(8., y, width - 16., h),
							&r,
							if r.plan().original().contains("Control::") { SEA } else { TEXT },
							0.,
						);
						y += h;
					}
				})
				.unwrap();
				text(c, panel.local(6., panel.h + 7., width - 102., 29.), "Rust   /   build()", 13., DIM);
			} else {
				render(m, c, panel, i)
			}
		}
		return Ok(());
	}
	let id = l.id;
	if matches!(id, 76 | 77) {
		return Ok(());
	}
	let selected = id == 1000 + n.id
		|| match n.kind {
			Check => id == 46 + n.value as u32,
			Radio | List => id == 45 + n.value as u32,
			_ => false,
		};
	let label = match id {
		18 => "+ グループ".into(),
		70 => "戻す   F3".into(),
		71 => "やり直す   F4".into(),
		72 => "設計を保存".into(),
		73 => "最新を読込".into(),
		74 => "↑".into(),
		75 => "↓".into(),
		24 => "+ ツールバー".into(),
		25 => if m.catalog == 0 { "次へ  ›" } else { "‹  戻る" }.into(),
		30 => if m.previous.is_some() { "閉じる" } else { "接続 / 行" }.into(),
		26 => "▶  実操作".into(),
		27 => "一括診断".into(),
		28 => "基準に設定".into(),
		29 => "差分確認".into(),
		10..=23 => format!("+ {}", ITEMS[(id - 10) as usize].1),
		60..=69 => {
			let v = m.views[((id - 60) / 5) as usize];
			match id % 5 {
				0 => ["Dark", "Light", "Contrast"][v.theme].into(),
				1 => format!("{} %", (SCALES[v.scale] * 100.) as i32),
				2 => if v.long { "長文" } else { "原文" }.into(),
				3 => "↑".into(),
				_ => "↓".into(),
			}
		}
		_ => {
			let node = m.doc.nodes.iter().find(|n| n.id + 1000 == id).unwrap();
			if node.kind == Group {
				format!("▾ {}   {}列", node.label, node.value)
			} else {
				format!("{}  {}", node.id, node.label)
			}
		}
	};
	let primary = id == 26;
	c.rect(
		b,
		5.,
		if primary {
			SEA
		} else if selected {
			0x204862
		} else {
			0x1e3047
		},
		0.,
	);
	if selected {
		c.rect(a(0., 3., 3., h - 6.), 1., SEA, 0.)
	}
	text(
		c,
		b.inset(8., 1.),
		&label,
		14.,
		if primary {
			BG
		} else if id == 45 {
			0xff9d98
		} else {
			TEXT
		},
	);
	Ok(())
}

#[derive(Clone, Copy)]
enum Edit {
	Inspection([u32; 18]),
	Feedback(Id),
	Disconnected,
	Report,
	Action(Id),
	Drop(Id, Id),
	Select(Id),
}
fn pointer(m: &mut Studio, _: Id, _: Bounds, ev: DockEvent) -> bool {
	use dock_ui::Phase::*;
	let request = match ev {
		DockEvent::Key(DockKey::Undo, _) => Edit::Action(70),
		DockEvent::Key(DockKey::Redo, _) => Edit::Action(71),
		DockEvent::Key(..) => return false,
		DockEvent::Pointer { pointer, .. } => {
			let hit = pointer
				.at
				.and_then(|(x, y)| m.hits.borrow().iter().flatten().find(|(_, r)| r.contains(x, y)).map(|r| r.0));
			match pointer.phase {
				Press => {
					m.drag = hit;
					return hit.is_some();
				}
				Motion => {
					if m.hover != hit {
						m.hover = hit;
						m.revision += 1
					}
					return true;
				}
				Cancel => {
					m.drag = None;
					m.hover = None;
					m.revision += 1;
					return true;
				}
				Release => {
					m.hover = None;
					m.revision += 1;
					let (Some(source), Some(dest)) = (m.drag.take(), hit) else {
						return true;
					};
					if source == dest {
						Edit::Select(source)
					} else {
						Edit::Drop(source, dest)
					}
				}
			}
		}
	};
	m.reply.as_ref().is_some_and(|r| r.post(request))
}
impl Studio {
	fn record(&mut self, old: Document) {
		if old.nodes != self.doc.nodes {
			self.design_epoch += 1;
			self.publish();
			self.tape = Default::default();
			self.trial_start = 0;
			if self.undo.len() == 64 {
				self.undo.pop_front();
			}
			self.undo.push_back(old);
			self.redo.clear()
		}
	}
	fn history(&mut self, redo: bool) {
		let (from, to) = if redo {
			(&mut self.redo, &mut self.undo)
		} else {
			(&mut self.undo, &mut self.redo)
		};
		if let Some(prev) = from.pop_back() {
			self.design_epoch += 1;
			self.tape = Default::default();
			self.trial_start = 0;
			to.push_back(std::mem::replace(&mut self.doc, prev));
			self.publish()
		}
	}
	fn select(&mut self, id: Id) {
		self.doc.selected = id;
		if let Some(pos) = self.doc.tree().iter().position(|r| r.0 == id) {
			self.top = self.top.clamp(pos.saturating_sub(10), pos)
		}
	}
	fn dispatch(&mut self, e: Edit) -> Result<(), String> {
		let before = self.doc.clone();
		match e {
			Edit::Report | Edit::Feedback(_) | Edit::Inspection(_) | Edit::Disconnected => return Ok(()),
			Edit::Action(70 | 71) => {
				self.history(matches!(e, Edit::Action(71)));
				self.select(self.doc.selected);
				return Ok(());
			}
			Edit::Action(73) => {
				let (doc, next) = document::read(std::path::Path::new(".")).map_err(|e| format!("読込失敗   {e}"))?;
				self.doc = doc;
				self.next = self.next.max(next);
				self.status = "最新の設計を読み込んだ".into();
			}
			Edit::Action(k) => self.doc.edit(k, &mut self.next)?,
			Edit::Drop(from, to) => {
				if !self.doc.nodes.iter().any(|n| n.id == from) || !self.doc.nodes.iter().any(|n| n.id == to) || !self.doc.drop_at(from, to)
				{
					return Err("移動先が無効です".into());
				}
			}
			Edit::Select(id) => {
				if !self.doc.nodes.iter().any(|n| n.id == id) {
					return Err("対象が変更されました".into());
				}
				self.doc.selected = id;
			}
		}
		if self.doc.encode(self.next).len() > 2_000_000 {
			self.doc = before;
			return Err("文書サイズ上限".into());
		}
		self.select(self.doc.selected);
		self.record(before);
		Ok(())
	}
}
fn activate(m: &mut Studio, f: &mut Form<Id>, e: Edit) {
	if f.composing() {
		return;
	}
	m.status.clear();
	match e {
		Edit::Action(25) => {
			m.catalog = 8 - m.catalog;
			m.query.clear();
			let field = f.field_mut(2).unwrap();
			field.clear();
			field.clear_history();
		}
		Edit::Action(28) => {
			m.baseline = Some(m.doc.clone());
			m.status = "現在の設計を比較基準に設定".into()
		}
		Edit::Action(27 | 29) => matrix::launch(m, matches!(e, Edit::Action(29))),
		Edit::Action(50) => {
			m.source = !m.source;
			m.views[1].scroll = 0.;
			m.hits.borrow_mut()[1].clear();
			m.issues.borrow_mut()[1].clear()
		}
		Edit::Action(51) => {
			m.status = match m.clipboard.write(&m.doc.source()) {
				Ok(()) => "Rust 宣言をコピーした".into(),
				Err(e) => e.to_string(),
			}
		}
		Edit::Action(k @ (52 | 72)) => {
			let (ext, s) = if k == 72 {
				(".unui", m.doc.encode(m.next))
			} else {
				(".rs", m.doc.source())
			};
			m.status = match document::save(std::path::Path::new("."), ext, &s) {
				Ok(path) => format!("保存   {}", path.display()),
				Err(e) => format!("保存失敗   {e}"),
			};
		}
		Edit::Action(74) => m.top = m.top.saturating_sub(5),
		Edit::Action(75) => m.top = (m.top + 5).min(m.doc.nodes.len().saturating_sub(11)),
		Edit::Action(k @ 60..=69) => {
			let index = ((k - 60) / 5) as usize;
			let (end, step) = m.range.borrow()[index];
			let v = &mut m.views[index];
			match k % 5 {
				0 => v.theme = (v.theme + 1) % 3,
				1 => v.scale = (v.scale + 1) % 5,
				2 => v.long = !v.long,
				3 => v.scroll = (v.scroll.min(end) - step).max(0.),
				_ => v.scroll = (v.scroll + step).min(end),
			}
			if k % 5 < 3 {
				v.scroll = 0.;
				v.issue = 0
			}
		}
		_ => {
			let action = match e {
				Edit::Action(k @ 76..=77) => {
					let i = (k - 76) as usize;
					let list = m.issues.borrow();
					let issues = &list[i];
					if issues.is_empty() {
						m.status = "検出した問題なし".into();
						return;
					}
					let v = &mut m.views[i];
					let (id, why, scroll) = issues[v.issue % issues.len()];
					v.scroll = scroll;
					v.issue = v.issue % issues.len() + 1;
					let mut path = format!("#{id}");
					let mut parent = m.doc.get(id).group;
					while parent != 0 {
						let p = m.doc.get(parent);
						path = format!("{} / {path}", p.label);
						parent = p.group;
					}
					m.status = format!("{}   {why}    {path}", if i == 0 { "A" } else { "B" });
					Edit::Select(id)
				}
				Edit::Action(k) if k >= 100 => Edit::Select(m.doc.nodes[(k - 100) as usize].id),
				_ => e,
			};
			let old = m.doc.selected;
			if let Err(error) = m.dispatch(action) {
				m.status = error;
				return;
			}
			let n = m.doc.current();
			if f.field(1).unwrap().value() != n.label || old != n.id {
				let field = f.field_mut(1).unwrap();
				field.clear();
				field.insert(&n.label).unwrap();
				field.clear_history();
			}
			f.set_enabled(1, !matches!(n.kind, Numeric | Slider));
			if m.status.is_empty() {
				m.status = format!("選択   #{}    {}    /    親 #{}", n.id, n.name(), n.group)
			}
		}
	}
	if m.status.is_empty() {
		m.status = "キャンバスで選択・ドラッグ移動    /    下の診断行で対象を選択".into()
	}
}
fn inspector(m: &Studio, custom: Option<Document>) -> native::Result<Form<Id>> {
	let (doc, _) = Document::parse(include_str!("inspector.unui")).ok_or("invalid inspector.unui")?;
	let spec = custom.as_ref().unwrap_or(&doc);
	if spec.nodes.len() != doc.nodes.len()
		|| doc.nodes.iter().any(|expected| {
			!spec
				.nodes
				.iter()
				.any(|n| n.id == expected.id && n.group == expected.group && n.kind == expected.kind && n.enabled)
		}) {
		return Err("inspector must retain the built-in IDs, parents, kinds and enabled controls".into());
	}
	let mut f = spec.form(100, false);
	let required = f
		.panel_height(unuit::area(0., 0., 223., 1e6), style().field)
		.map_err(|e| format!("inspector layout: {e:?}"))?;
	if required > 560. {
		return Err(format!("inspector requires {required} dip, limit is 560").into());
	}
	f.field_mut(1).unwrap().clear();
	f.field_mut(2).unwrap().clear();
	f.field_mut(2).unwrap().clear_history();
	f.field_mut(1)
		.ok_or("missing label")?
		.insert(&m.doc.current().label)
		.map_err(|_| "invalid initial label")?;
	f.field_mut(1).unwrap().clear_history();
	sync_inspector(m, &mut f);
	Ok(f)
}
type StageBar = (Form<Id>, std::collections::BTreeMap<Id, crate::studio_spec::Command>);
#[path = "stage_design.rs"]
pub(crate) mod stage_design;
fn bind_tools(doc: &Document) -> native::Result<StageBar> {
	use crate::studio_spec::TOOLS;
	let root = doc.nodes.iter().find(|n| n.kind == Group).ok_or("toolbar group")?.id;
	if doc.nodes.len() != TOOLS.len() + 1 {
		return Err("unexpected toolbar size".into());
	}
	let mut commands = std::collections::BTreeMap::new();
	for &(key, _, cmd) in TOOLS {
		let node = doc
			.nodes
			.iter()
			.find(|n| n.group == root && n.enabled && matches!(n.kind, Action | Primary) && n.link == key)
			.ok_or_else(|| format!("missing toolbar command {key}"))?;
		if commands.insert(node.id, cmd).is_some() {
			return Err("duplicate command".into());
		}
	}
	Ok((doc.form(root, false), commands))
}
#[test]
fn stage_links_survive_renumbering() {
	let src = include_str!("stage.unui");
	let parse = |s: &str| bind_tools(&Document::parse(s).unwrap().0);
	let (_, map) = parse(&src.replace("4\t100\taction", "44\t100\tprimary")).unwrap();
	assert!(matches!(map.get(&44), Some(crate::studio_spec::Command::Next)));
	assert!(parse(&src.replace("\tnext\t", "\tunknown\t")).is_err());
}
fn sync_inspector(m: &Studio, f: &mut Form<Id>) {
	let n = m.doc.current();
	let group = n.kind == Group;
	let g = if group { n } else { m.doc.get(n.group) };
	f.set_enabled(1, !matches!(n.kind, Numeric | Slider));
	f.set_enabled(44, !group);
	f.set_enabled(56, !group);
	f.set_enabled(45, m.doc.nodes.len() > 1 && !m.doc.nodes.iter().any(|p| p.group == n.id));
	f.set_action_label(43, format!("列数   {}", g.value));
	f.set_action_label(
		53,
		if g.preset >= 56 {
			format!("最小 {} dip", g.preset)
		} else {
			format!("幅   {}", ["均等", "先頭×2", "次列×2", "固定112", "可変"][g.preset as usize])
		},
	);
	f.set_action_label(54, format!("列間   {}", g.gap));
	f.set_action_label(55, format!("行伸縮   {}", g.grow));
	f.set_action_label(56, format!("占有   {}", ["全幅", "1列", "2列", "3列"][n.span as usize]));
	f.set_action_label(44, if n.enabled { "有効 ✓" } else { "無効" });
	for k in 46..=47 {
		let label = match n.kind {
			Check => {
				if k == 46 {
					"OFF".into()
				} else {
					"ON".into()
				}
			}
			Slider | Numeric => {
				if k == 46 {
					format!("−  {} %", n.value)
				} else {
					"+  5 %".into()
				}
			}
			Radio | List | PathList => format!("候補 {}", k - 45),
			_ => "—".into(),
		};
		f.set_enabled(k, label != "—");
		f.set_action_label(k, label);
	}
	f.set_action_label(50, if m.source { "比較に戻る" } else { "Rust 表示" });
}

pub(super) fn run() -> native::Result<()> {
	if std::env::args_os()
		.nth(1)
		.is_some_and(|s| s == "--layout" || s == "--infer-layout" || s == "--import-layout" || s == "--export-layout")
	{
		return geometry_editor::run();
	}
	if std::env::args_os()
		.nth(1)
		.is_some_and(|x| x == "--live-flow" || x == "--flow" || x == "--live-parts" || x == "--parts")
	{
		return components::run();
	}
	if let Some(flag) = std::env::args()
		.nth(1)
		.filter(|s| matches!(s.as_str(), "--model" | "--contract" | "--diff" | "--component"))
	{
		let args: Vec<_> = std::env::args_os().skip(2).collect();
		let file = args.first().ok_or("expected APP.unapp")?;
		let g = project::Project::load(file.as_ref(), false)?;
		match (flag.as_str(), args.as_slice()) {
			("--model", [_, input]) => {
				g.check_model(&project::read(input.as_ref(), false)?, None)?;
				println!("compatible")
			}
			("--contract", [_, out]) => {
				g.check()?;
				scaffold::create(out.as_ref(), &g.contract(None))?
			}
			("--diff", [_, baseline]) => {
				g.compare_contract(&project::read(baseline.as_ref(), false)?, None)?;
				g.check()?;
				println!("compatible")
			}
			("--component", [_, name, out]) => scaffold::create(out.as_ref(), &g.component(name.to_str().ok_or("invalid module")?)?)?,
			_ => return Err("expected --model APP FILE, --contract APP FILE, --diff APP FILE or --component APP MODULE FILE".into()),
		}
		return Ok(());
	}

	if let Some(mode) = std::env::args_os()
		.nth(1)
		.filter(|m| m == "--export-actions" || m == "--export-form")
	{
		let args: Vec<_> = std::env::args_os().skip(2).collect();
		let [file, group, out] = args.as_slice() else {
			return Err("expected --export-actions or --export-form FILE.unui GROUP_ID OUTPUT.rs".into());
		};
		let source = project::read(file.as_ref(), false)?;
		let (doc, _) = Document::parse(&source).ok_or("invalid .unui")?;
		let rust = doc.region(group.to_str().ok_or("group ID")?.parse()?, mode == "--export-actions", None)?;
		return scaffold::create(out.as_ref(), &rust);
	}
	if std::env::args_os().nth(1).is_some_and(|s| s == "--new-app") {
		let dir = std::env::args_os().nth(2).ok_or("--new-app DIR")?;
		return scaffold::starter(dir.as_ref());
	}
	if std::env::args_os().nth(1).is_some_and(|s| s == "--new-project") {
		let dir = std::path::PathBuf::from(std::env::args_os().nth(2).ok_or("--new-project DIR")?);
		std::fs::create_dir(&dir)?;
		scaffold::create(
			&dir.join("home.unui"),
			"UNUIT\t3\t4\t3\n1\t0\tgroup\t1\t1\t0\t8\t0\t1\t\t0\tHome\n2\t1\tcheck\t1\t1\t0\t8\t0\t1\tenabled\t0\tEnabled\n3\t1\taction\t1\t1\t0\t8\t0\t1\tapply@enabled\t0\tApply\n",
		)?;
		let path = dir.join("viewer.unapp");
		scaffold::create(
			&path,
			"UNAPP\t1\tviewer\nhome\t1\t1\t640\t420\tViewer\n>\thome\t3\tapply@enabled\tflag\t-\n",
		)?;
		project::Project::load(&path, false)?.check()?;
		println!("{}", path.display());
		return Ok(());
	}

	if std::env::args_os().nth(1).is_some_and(|s| s == "--scaffold") {
		let args: Vec<_> = std::env::args_os().skip(2).collect();
		let [file, dir] = args.as_slice() else {
			return Err("--scaffold APP.unapp DIR".into());
		};
		return scaffold::generate(file.as_ref(), dir.as_ref());
	}
	if std::env::args_os()
		.nth(1)
		.is_some_and(|s| s == "--project" || s == "--live-project")
	{
		let path = std::env::args_os().nth(2).ok_or("expected --project FILE.unapp")?;
		return navigation::run(std::path::Path::new(&path));
	}
	if std::env::args_os().nth(1).is_some_and(|v| v == "--generate") {
		let args: Vec<_> = std::env::args_os().skip(2).collect();
		let [input, output] = args.as_slice() else {
			return Err("--generate INPUT.unui OUTPUT.rs".into());
		};
		let path = std::path::Path::new(input);
		if path.extension().is_some_and(|s| s == "unflow") {
			let source = flow_codegen::compile(&project::read(path, false)?)?;
			std::fs::File::create_new(output)?.write_all(source.as_bytes())?;
			return Ok(());
		}
		if path.extension().is_some_and(|s| s == "unapp") {
			let source = project::Project::load(path, false)?.rust()?;
			std::fs::File::create_new(output)?.write_all(source.as_bytes())?;
			return Ok(());
		}
		let doc = document::read_file(path)?.0;
		trial::validate(&doc)?;
		std::fs::File::create_new(output)?.write_all(doc.source().as_bytes())?;
		return Ok(());
	}
	if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--audit-routes")) {
		return tape::routes_cli();
	}
	if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--audit")) {
		return matrix::cli();
	}
	if std::env::args_os().nth(1).is_some_and(|a| a == "--replay") {
		return tape::cli();
	}
	let mut m = Studio::new();
	let mut args = std::env::args_os().skip(2).peekable();
	if let Some(path) = args.next_if(|s| s != "--inspector") {
		let (doc, next) = document::read_file(std::path::Path::new(&path))?;
		m.doc = doc;
		m.next = next;
		m.status = format!("読込   {}", std::path::Path::new(&path).display());
	}
	if args.next_if(|a| a == "--schema").is_some() {
		m.schema = Some(args.next().ok_or("missing .unmodel")?.into());
	}
	let custom = match args.next() {
		None => None,
		Some(flag) if flag == "--inspector" => {
			let path = args.next().ok_or("missing inspector.unui path")?;
			if args.next().is_some() {
				return Err("unexpected arguments".into());
			}
			Some(document::read_file(std::path::Path::new(&path))?.0)
		}
		_ => return Err("expected --inspector FILE".into()),
	};
	let live = std::env::args_os().nth(1).is_some_and(|s| s == "--preview");
	let f = inspector(&m, custom)?;
	let mut o = Options::new("UNUIT Designer", 1200);
	o.margin = 0;
	o.style = style();
	o.background = BG;
	o.attributes = o.attributes.with_inner_size(winit::dpi::LogicalSize::new(1420., 840.));
	let p = Page::new(0, f)
		.compose(790., layout, draw)
		.tab_actions((10..31).chain(60..78).chain(100..100 + LIMIT as Id));
	Desktop::new(m, WindowSpec::new(0, o, p).page(trial::page()))
		.dock_events(pointer)
		.run(|m, _, page, f, signal: Signal<Id, Edit>, reply| {
			if let Signal::Message(e @ (Edit::Feedback(_) | Edit::Inspection(_) | Edit::Disconnected)) = signal {
				if page == 0 {
					m.feedback(e, f);
					if m.previous.is_none() {
						sync_inspector(m, f);
					}
					m.revision += 1;
					return Effect::Changed;
				}
				if matches!(e, Edit::Feedback(0 | u32::MAX) | Edit::Disconnected) {
					m.feedback(e, f);
				}
				return Effect::Keep;
			}
			if page == 1 {
				return trial::handle(m, signal, reply.pane(), f);
			}
			if let Signal::Input(Outcome::Activate(k @ (30 | 301..=309 | 320..=322 | 330..=333 | 340..=343))) = signal {
				if !f.composing() {
					links::edit(m, f, k);
					m.revision += 1;
				}
				return Effect::Changed;
			}
			if m.previous.is_some() {
				match signal {
					Signal::Escape => {
						links::edit(m, f, 30);
						m.revision += 1;
						return Effect::Changed;
					}
					Signal::Input(Outcome::Activate(_)) | Signal::Message(Edit::Drop(..) | Edit::Select(_)) => {
						m.status = "接続 / 行を閉じてください".into();
						m.revision += 1;
						return Effect::Changed;
					}
					Signal::CloseRequested => return Effect::Quit,
					Signal::Message(Edit::Report) => {
						matrix::finish(m);
						m.revision += 1;
						return Effect::Changed;
					}
					_ => return Effect::Keep,
				}
			}
			if matches!(signal, Signal::Input(Outcome::Activate(26))) && !f.composing() {
				if let Err(e) = trial::validate(&m.doc) {
					m.status = e;
					m.revision += 1;
					return Effect::Changed;
				}
				m.status = "実操作   /   製品の処理には接続していません".into();
				m.revision += 1;
				return Effect::Push(1);
			}

			match signal {
				Signal::Opened => {
					if live && m.reply.is_none() {
						m.connect(reply.clone())
					}
					m.reply = Some(reply);
					return Effect::Keep;
				}
				Signal::Message(Edit::Report) => matrix::finish(m),
				Signal::Message(e) => activate(m, f, e),
				Signal::Input(Outcome::Changed(1)) => {
					let text = f.field(1).unwrap().value();
					if text.len() > MAX_LABEL || m.doc.encode(m.next).len() - m.doc.current().label.len() + text.len() > 2_000_000 {
						let field = f.field_mut(1).unwrap();
						field.clear();
						field.insert(&m.doc.current().label).unwrap();
						field.clear_history();
						m.status = "文字列または文書の上限を超えたため変更を取り消した".into()
					} else {
						let old = m.doc.clone();
						m.doc.current_mut().label = text.into();
						m.record(old)
					}
				}
				Signal::Input(Outcome::Changed(2)) => m.query = f.field(2).unwrap().value().into(),
				Signal::Input(Outcome::Activate(k)) => activate(m, f, Edit::Action(k)),
				Signal::CloseRequested => return Effect::Quit,
				_ => return Effect::Keep,
			}
			sync_inspector(m, f);
			m.revision += 1;
			Effect::Changed
		})?;
	Ok(())
}
#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn v5_labels_and_projected_model() {
		let src = "UNUIT\t4\t303\t2\n1\t0\tgroup\t2\t1\t0\t8\t0\t1\t\t\t\t\t\t0\tSetup\n301\t1\ttext\t1\t1\t0\t8\t0\t1\tfield\tModel.old\t\t\t\t0\t101\n";
		let (mut doc, next) = Document::parse(src).unwrap();
		assert_eq!(doc.get(301).input_label, "タイトル");
		doc.selected = 301;
		doc.current_mut().input_label = "アプリ ID".into();
		let text = doc.encode(next);
		assert!(text.starts_with("UNUIT\t5"));
		let (new, _) = Document::parse(&text).unwrap();
		assert_eq!(new.get(301).label, "101");
		assert_eq!(new.get(301).input_label, "アプリ ID");
		assert!(new.source().contains("Input::new(301, \"アプリ ID\")"));
		let fields = project::Project::model_fields("UNMODEL\t1\nModel.id\tString\nOther.x\tString\nModel.old\tbool").unwrap();
		assert_eq!(project::Project::candidates(&new, 301, &fields), ["Model.id"]);
		assert!(new.source().contains("unuit_ui::ColumnTrack"));
	}
	#[test]
	fn wiring_roundtrip_and_history() {
		let mut m = Studio::new();
		let mut f = inspector(&m, None).unwrap();
		links::edit(&mut m, &mut f, 30);
		f.field_mut(310).unwrap().insert("adjust").unwrap();
		f.field_mut(314).unwrap().insert("track,revision").unwrap();
		links::edit(&mut m, &mut f, 322);
		links::edit(&mut m, &mut f, 301);
		links::edit(&mut m, &mut f, 302);
		m.select(104);
		links::edit(&mut m, &mut f, 30);
		f.field_mut(310).unwrap().insert("repeat").unwrap();
		f.field_mut(313).unwrap().insert("Player.looping").unwrap();
		links::edit(&mut m, &mut f, 301);
		links::edit(&mut m, &mut f, 302);
		let src = m.doc.source();
		assert!(
			src.contains("model.looping") && src.contains("Window((2,1))") && src.contains("Command(103,_") && src.contains("revision")
		);
		let file = m.doc.encode(m.next);
		assert!(file.starts_with("UNUIT\t4"));
		assert_eq!(Document::parse(&file).unwrap().0.source(), src);
		for bad in ["Player.fn", "Player.x()", "Player.a.b"] {
			assert!(Document::parse(&file.replace("Player.looping", bad)).is_none());
		}
		m.history(false);
		assert!(!m.doc.source().contains("model.looping"));
		m.history(true);
		assert_eq!(m.doc.source(), src);
	}
	#[test]
	fn move_reparent_and_delete_preserve_identity() {
		let mut m = Studio::new();
		let before = m.doc.source();
		m.doc.edit(40, &mut m.next).unwrap();
		assert_eq!(m.doc.nodes[3].id, 103);
		m.doc.edit(41, &mut m.next).unwrap();
		assert_eq!(m.doc.source(), before);
		m.doc.edit(42, &mut m.next).unwrap();
		assert!(!m.doc.form(1, false).enabled(103));
		assert_eq!(m.doc.form(2, false).activate(103), Outcome::Activate(103));
		m.doc.edit(45, &mut m.next).unwrap();
		m.doc.edit(10, &mut m.next).unwrap();
		assert_eq!(m.doc.selected, 106);
		assert!(!m.doc.nodes.iter().any(|n| n.id == 103));
	}
	#[test]
	fn comparison_and_serialization_do_not_change_drafts() {
		let mut m = Studio::new();
		let label = "\"; } // \u{202e} \\ 🐇";
		m.doc.current_mut().label = label.into();
		let s = m.doc.source();
		assert!(s.contains(&format!("{label:?}")));
		for g in 1..=2 {
			let _ = m.doc.form(g, true);
		}
		assert_eq!(m.doc.source(), s);
		assert!(!s.contains("Alternate take"));
	}
	#[test]
	fn can_design_own_inspector() {
		let m = Studio::new();
		let (mut doc, next) = Document::parse(include_str!("inspector.unui")).unwrap();
		let f = inspector(&m, None).unwrap();
		assert_eq!(f.field(1).unwrap().value(), m.doc.current().label);
		assert!(f.enabled(40));
		assert!(!f.enabled(46));
		doc.selected = 40;
		doc.current_mut().label = "一つ戻す".into();
		let round = Document::parse(&doc.encode(next)).unwrap().0;
		assert_eq!(doc.source(), round.source());
		assert_eq!(inspector(&m, Some(round)).unwrap().activate(40), Outcome::Activate(40));
		doc.current_mut().id = 90;
		assert!(inspector(&m, Some(doc)).is_err());
	}
	#[test]
	fn v1_and_v2_tracks_and_spans() {
		let (mut doc, mut next) = Document::parse("UNUIT\t1\t3\t2\n1\t0\tgroup\t2\t1\tA\n2\t1\taction\t1\t1\tB\n").unwrap();
		doc.selected = 2;
		for k in [43, 53, 53, 53, 54, 55, 56] {
			doc.edit(k, &mut next).unwrap();
		}
		let round = Document::parse(&doc.encode(next)).unwrap().0;
		assert_eq!(round.nodes, doc.nodes);
		assert_eq!(round.get(1).value, 3);
		assert_eq!(round.get(1).grow, 1);
		assert!(round.source().contains(".span(2)"));
		assert!(round.source().contains("112.0"));
		let mut form = round.form(1, false);
		assert_eq!(form.activate(2), Outcome::Activate(2));
	}
	#[test]
	fn catalog_and_limits() {
		let mut m = Studio::new();
		m.doc.nodes.truncate(1);
		m.doc.selected = 1;
		for k in 10..=17 {
			m.doc.edit(k, &mut m.next).unwrap()
		}
		while m.doc.nodes.len() < LIMIT {
			m.doc.edit(10, &mut m.next).unwrap()
		}
		let before = m.doc.source();
		assert!(m.doc.edit(10, &mut m.next).is_err());
		assert_eq!(before, m.doc.source());
		let f = m.doc.form(1, false);
		for n in m.doc.children(1) {
			assert!(f.enabled(n.id))
		}
		m.doc.edit(44, &mut m.next).unwrap();
		assert!(!m.doc.form(1, false).enabled(m.doc.selected));
	}
	#[test]
	fn round_trip_nested_and_history() {
		let mut m = Studio::new();
		let base = m.doc.source();
		for _ in 0..12 {
			m.dispatch(Edit::Action(18)).unwrap()
		}
		let bottom = m.doc.selected;
		m.doc.current_mut().label = "曲名　「🌙」\\ \" ".into();
		let before = m.doc.source();
		m.dispatch(Edit::Drop(103, bottom)).unwrap();
		assert_eq!(m.doc.form(bottom, false).activate(103), Outcome::Activate(103));
		let changed = m.doc.source();
		let (doc, next) = Document::parse(&m.doc.encode(m.next)).unwrap();
		assert_eq!(next, m.next);
		assert_eq!(changed, doc.source());
		assert!(m.dispatch(Edit::Drop(1, bottom)).is_err());
		assert_eq!(m.doc.source(), changed);
		m.history(false);
		assert_eq!(m.doc.source(), before);
		m.history(true);
		assert_eq!(m.doc.source(), changed);
		for _ in 0..13 {
			m.history(false)
		}
		assert_eq!(base, m.doc.source());
		m.dispatch(Edit::Action(10)).unwrap();
		assert!(m.doc.selected > bottom);
		assert!(m.redo.is_empty());
	}
	#[test]
	fn reject_invalid_documents() {
		let m = Studio::new();
		let src = m.doc.encode(m.next);
		for bad in [
			src.replace("UNUIT\t3", "UNUIT\t4"),
			src.replace("101\t1", "102\t1"),
			src.replace("101\t1", "101\t100"),
			src.replace("1\t0\tgroup", "1\t1\tgroup"),
			src.replace("slider\t60", "slider\t201"),
			src.replace("夜明け", "夜\t明け"),
			src.trim_end().to_owned(),
			src.replace("text\t", "unknown\t"),
		] {
			assert!(Document::parse(&bad).is_none(), "{bad}")
		}
	}
	#[test]
	fn small_targets_and_intersections() {
		let mut out = Vec::new();
		let r = unuit::area(0., 0., 31., 40.);
		audit::check(
			&[(101, r, true), (102, r.local(30., 0., 32., 40.), true), (103, r, false)],
			&[(r, "省略のみ")],
			&mut out,
		);
		assert!(out.contains(&(101, "省略のみ")));
		assert!(out.contains(&(101, "操作域 <32")));
		assert!(out.contains(&(102, "操作域重複")));
		assert!(!out.contains(&(103, "操作域重複")));
	}
}
