//! Edit a revision without modifying the input project.
use super::*;
#[path = "flow_canvas.rs"]
mod canvas;
use crate::studio_spec::{TYPES, flow_tools as tools, inspector_fields};
use std::path::PathBuf;
use unuit_field::{Action as Button, Severity};
fn spec(line: &str) -> native::Result<usize> {
	TYPES
		.iter()
		.position(|(_, s, _)| s.split('|').next() == line.split('|').next())
		.ok_or_else(|| "unknown component record".into())
}
struct Revisions {
	entries: Vec<Vec<String>>,
	cursor: usize,
	pending: Option<(usize, Vec<String>)>,
}
impl Revisions {
	fn new(rows: &[String]) -> Self {
		Self {
			entries: vec![rows.to_vec()],
			cursor: 0,
			pending: None,
		}
	}
	fn accept(&mut self, ok: bool) -> Option<Vec<String>> {
		let (target, rows) = self.pending.take()?;
		if !ok {
			return None;
		}
		if target == usize::MAX {
			if self.entries[self.cursor] != rows {
				self.entries.truncate(self.cursor + 1);
				self.entries.push(rows);
				if self.entries.len() > 32 {
					self.entries.remove(0);
				}
				self.cursor = self.entries.len() - 1;
			}
			None
		} else {
			self.cursor = target;
			Some(rows)
		}
	}
}
struct Live {
	history: Revisions,
	send: std::sync::mpsc::SyncSender<String>,
	feedback: std::sync::mpsc::Receiver<Edit>,
	waiting: bool,
}
struct EditorState {
	flow: bool,
	live: Option<Live>,
	original_rules: Vec<String>,
	rows: Vec<String>,
	index: usize,
	app: PathBuf,
}
impl EditorState {
	fn form(&self) -> native::Result<Form<Id>> {
		let row = &self.rows[self.index];
		let t = spec(row)?;
		let choices = self.rows.iter().enumerate().map(|(i, r)| {
			Choice::new(
				i as Id + 100,
				format!(
					"{:02}    {}    /    {}",
					i + 1,
					TYPES[spec(r).unwrap()].0,
					r.split_once('|').unwrap().1.replace('|', "   ·   ")
				),
			)
		});
		let list = Control::list(1, choices, Some(100 + self.index as Id), if self.flow { 3 } else { 5 }).map_err(|_| "bad record list")?;
		let mut controls = vec![list.full_row()];
		if std::env::args_os().nth(1).is_some_and(|s| s == "--flow") {
			tools::pages(&mut controls);
		}
		inspector_fields(&mut controls, row, TYPES[t].2)?;
		for (i, (title, _, _)) in TYPES.iter().enumerate() {
			if self.flow != (i >= 6) {
				continue;
			}
			controls.push(
				Button::new(
					if i >= 6 {
						34 + i as Id - 6
					} else if i == 5 {
						30
					} else {
						20 + i as Id
					},
					format!("＋  {title}"),
				)
				.build(),
			)
		}
		for (id, title) in [
			(25, "複製"),
			(26, "削除"),
			(
				27,
				if self.flow {
					"構造を検査"
				} else if self.live.is_some() {
					"検査して一括反映"
				} else {
					"接続を検査"
				},
			),
			(
				28,
				if self.flow {
					"Rust を生成"
				} else {
					"展開してデザイナーへ"
				},
			),
		] {
			controls.push(Button::new(id, title).build())
		}
		controls.push(Button::new(29, "検査して新版を保存").primary().build());
		if self.flow {
			tools::layout(&mut controls);
			if std::env::args_os().nth(1).is_some_and(|s| s == "--live-flow") {
				tools::live(&mut controls)
			}
		}
		if self.live.is_some() {
			for (id, label) in [(31, "画面から選択"), (32, "構造を戻す"), (33, "構造をやり直す")] {
				controls.push(Button::new(id, label).build())
			}
		}
		let mut form = Form::new(controls).map_err(|_| "duplicate ID")?;
		form.columns(12., [Track::fill(1); 2]).map_err(|_| "columns")?;
		if self.flow {
			form.scrollable(740.).map_err(|_| "flow panel height")?;
		}
		form.notice(
			Severity::Info,
			format!(
				"{} / {}    {}",
				self.index + 1,
				self.rows.len(),
				if self.flow {
					"親を先に配置。本文とビューは実行時に ID で接続。"
				} else {
					"定義では $name で引数を参照。複製後は ID 加算値を変更。"
				}
			),
		);
		Ok(form)
	}
	fn store(&mut self, f: &Form<Id>) -> native::Result<()> {
		let row = &mut self.rows[self.index];
		let t = spec(row)?;
		let mut next = row.split_once('|').unwrap().0.to_string();
		for i in 0..TYPES[t].2.len() {
			let v = f.field(10 + i as Id).unwrap().value();
			if v.contains('|') && (!(2..5).contains(&t) || i + 1 != TYPES[t].2.len()) {
				return Err("この欄には | を使えません".into());
			}
			if (2..=4).contains(&t) && i + 1 == TYPES[t].2.len() && v.is_empty() {
				break;
			}
			next.push('|');
			next.push_str(v)
		}
		*row = next;
		Ok(())
	}
	fn update(&mut self, f: &mut Form<Id>, id: Id) -> native::Result<()> {
		self.store(f)?;
		let t = spec(&self.rows[self.index])?;
		if let Some(link) = &mut self.live {
			if link.waiting {
				return Err("反映を待っています".into());
			}
			if id == 31 {
				link.send.try_send("PICK".into())?;
				f.notice(Severity::Info, "実行画面で部品をクリックしてください。Esc で取消");
				return Ok(());
			}
			if id == 32 || id == 33 {
				let h = &mut link.history;
				if h.entries[h.cursor] != self.rows {
					return Err("先に編集内容を一括反映してください".into());
				}
				let target = if id == 32 { h.cursor.checked_sub(1) } else { Some(h.cursor + 1) }
					.filter(|&i| i < h.entries.len())
					.ok_or("これ以上の履歴はありません")?;
				let rows = &h.entries[target];
				let app = parts::compose(&self.app, &format!("UNPARTS|1\n{}\n", rows.join("\n")), false)?;
				link.send.try_send(navigation::snapshot(&app)?)?;
				h.pending = Some((target, rows.clone()));
				link.waiting = true;
				return Ok(());
			}
		}
		match id {
			1 => self.index = f.selected(1).ok_or("no record")? as usize - 100,
			20..=25 | 30 | 34..=37 => {
				if self.rows.len() >= 1024 {
					return Err("行数の上限です".into());
				}
				let mut copy = if id == 25 {
					self.rows[self.index].clone()
				} else {
					TYPES[if id >= 34 {
						id as usize - 34 + 6
					} else if id == 30 {
						5
					} else {
						id as usize - 20
					}]
					.1
					.into()
				};
				if self.flow {
					let ids = self
						.rows
						.iter()
						.filter_map(|r| r.split('|').nth(1)?.parse::<u32>().ok())
						.collect::<std::collections::BTreeSet<_>>();
					let fresh = (1..=1024).find(|k| !ids.contains(k)).unwrap().to_string();
					let mut fields: Vec<_> = copy.split('|').collect();
					fields[1] = &fresh;
					let mut selected = self.rows[self.index].split('|');
					let container = matches!(selected.next(), Some("stack" | "row"));
					let key = selected.next().unwrap();
					let parent = selected.next().unwrap();
					fields[2] = if container && (id != 25 || parent == "0") { key } else { parent };
					copy = fields.join("|");
				}
				self.index += 1;
				self.rows.insert(self.index, copy)
			}
			26 if self.rows.len() > 1 => {
				self.rows.remove(self.index);
				self.index = self.index.min(self.rows.len() - 1)
			}
			27..=29 if self.flow => {
				let src = format!("UNFLOW|1\n{}\n", self.rows.join("\n"));
				let rust = flow_codegen::compile(&src)?;
				let dir = self.app.parent().unwrap();
				let msg = match id {
					28 => format!("Rust   {}", document::save(dir, ".rs", &rust)?.display()),
					29 => format!("保存   {}", document::save(dir, ".unflow", &src)?.display()),
					_ => "構造を確認しました".into(),
				};
				*f = self.form()?;
				f.notice(Severity::Success, msg);
				return Ok(());
			}
			27..=29 => {
				let src = format!("UNPARTS|1\n{}\n", self.rows.join("\n"));
				let app = parts::compose(&self.app, &src, false)?;
				let dir = self.app.parent().unwrap();
				let msg = match id {
					29 => format!("保存  {}", document::save(dir, ".unparts", &src)?.display()),
					28 => {
						let screen = self.rows[self.index].split('|').nth(1);
						let page = app
							.pages
							.iter()
							.find(|p| t >= 3 && Some(p.name.as_str()) == screen)
							.unwrap_or(&app.pages[0]);
						let path = document::save(dir, ".unui", &page.document.encode(MAX_ID))?;
						let mut child = std::process::Command::new(std::env::current_exe()?)
							.arg("--design")
							.arg(path)
							.spawn()?;
						std::thread::spawn(move || {
							let _ = child.wait();
						});
						format!("展開結果   /   {}", page.name)
					}
					_ if self.live.is_some() => {
						if !self.rows.iter().filter(|s| s.starts_with("each|")).eq(self.original_rules.iter()) {
							return Err("反復の接続変更は再生成が必要です".into());
						}
						let link = self.live.as_mut().unwrap();
						if link.waiting {
							return Err("前の反映結果を待っています".into());
						}
						link.send.try_send(navigation::snapshot(&app)?)?;
						link.history.pending = Some((usize::MAX, self.rows.clone()));
						link.waiting = true;
						"反映結果を待っています".into()
					}
					_ => format!("接続確認   /   {} 画面", app.pages.len()),
				};
				*f = self.form()?;
				f.notice(Severity::Success, msg);
				return Ok(());
			}
			_ => return Err("最後の行は削除できません".into()),
		}
		*f = self.form()?;
		if id == 1 {
			f.focus_on(1);
		}
		Ok(())
	}
}
pub(super) fn run() -> native::Result<()> {
	let mut args = std::env::args_os().skip(2);
	let app = PathBuf::from(args.next().ok_or("--parts APP.unapp [LIB.unparts]")?).canonicalize()?;
	let flow = std::env::args_os().nth(1).is_some_and(|a| a == "--flow" || a == "--live-flow");
	let rows = if flow {
		let src = project::read(&app, false)?;
		flow_codegen::compile(&src)?;
		src.lines().skip(1).map(String::from).collect()
	} else if let Some(file) = args.next() {
		let src = project::read(file.as_ref(), false)?;
		let mut lines = src.lines();
		if lines.next() != Some("UNPARTS|1") {
			return Err("expected UNPARTS|1".into());
		}
		lines.map(String::from).collect::<Vec<_>>()
	} else {
		vec![TYPES[0].1.into()]
	};
	let mut pages = vec![];
	if flow && std::env::args_os().nth(1).is_some_and(|s| s == "--flow") {
		for arg in args.by_ref() {
			let p = PathBuf::from(arg).canonicalize()?;
			if p == app || pages.iter().any(|(q, _)| q == &p) {
				return Err("duplicate page".into());
			}
			pages.push((p.clone(), flow_codegen::Document::parse(&project::read(&p, false)?)?));
		}
	}
	if rows.is_empty() || rows.len() > 1024 || args.next().is_some() {
		return Err("invalid record count or arguments".into());
	}
	for line in &rows {
		let i = spec(line)?;
		let count = line.split('|').count();
		if flow != (i >= 6) || count < 2 || (i < 2 || i == 5) && count != TYPES[i].2.len() + 1 {
			return Err("bad record".into());
		}
	}
	let live = std::env::args_os().nth(1).is_some_and(|s| s == "--live-parts");
	let mut state = EditorState {
		flow,
		live: None,
		original_rules: rows.iter().filter(|s| s.starts_with("each|")).cloned().collect(),
		app,
		rows,
		index: 0,
	};
	if flow {
		return canvas::run(state, pages);
	}
	let mut f = state.form()?;
	let mut o = Options::new("UNUIT Components", 760);
	o.style = style();
	o.background = BG;
	native::run(o, &mut f, &mut software::Fonts::system()?, |f, event| {
		match event {
			native::Event::Ready(wake) if live => {
				let (tx, feedback) = std::sync::mpsc::channel();
				let send = preview::pipe(move |msg| tx.send(msg).is_ok() && wake.wake());
				state.live = Some(Live {
					send,
					feedback,
					waiting: false,
					history: Revisions::new(&state.rows),
				});
				*f = state.form().unwrap();
				return native::Response::Redraw;
			}
			native::Event::Refresh if live => {
				let mut restore = None;
				let mut selected = None;
				if let Some(link) = state.live.as_mut() {
					for msg in link.feedback.try_iter() {
						if let Edit::Inspection([0, w, p, g, slot, id, lo, hi, depth, event, focused, x, y, width, height, ..]) = msg {
							if event == 9 {
								let [x, y, width, height] = [x, y, width, height].map(f32::from_bits);
								let role = ["—", "段落", "指標", "操作", "面"].get(id as usize).unwrap_or(&"不明");
								f.notice(
									Severity::Info,
									format!(
										"固有ビュー #{g}  {role} #{slot}    ({x:.1}, {y:.1})   {width:.1} × {height:.1}   世代 {}",
										(u64::from(hi) << 32) | u64::from(lo)
									),
								);
								continue;
							}
							if event == 7 && state.rows == link.history.entries[link.history.cursor] {
								let src = format!("UNPARTS|1\n{}\n", state.rows.join("\n"));
								if let Ok(app) = parts::compose(&state.app, &src, false)
									&& let Some(page) = app.pages.iter().find(|page| (page.window, page.page) == (w, p))
									&& let Some(&index) = app.origins.get(&(page.name.clone(), slot))
								{
									selected = Some((index, id, slot, g, lo, hi));
								}
							}
							let kind = ["—", "焦点", "切替", "編集", "実行", "確定", "再配置で押下取消", "選択", "選択取消"]
								.get(event as usize)
								.unwrap_or(&"不明");
							let generation = (u64::from(hi) << 32) | u64::from(lo);
							f.notice(
								Severity::Info,
								format!("{kind}  {w}/{p}  #{g} → #{slot}   実体 {id}   世代 {generation}   深さ {depth}   焦点 {focused}"),
							);
							continue;
						}
						link.waiting = false;
						restore = link.history.accept(matches!(msg, Edit::Feedback(0)));
						match msg {
							Edit::Feedback(0) => f.notice(Severity::Success, "全画面に反映しました"),
							Edit::Disconnected => f.notice(Severity::Error, "接続が終了しました"),
							_ => f.notice(Severity::Error, "変更を拒否しました。操作中または構造・接続に変更があります"),
						}
					}
				}
				if let Some((index, id, slot, g, lo, hi)) = selected {
					let fields = TYPES[spec(&state.rows[state.index]).unwrap()].2.len();
					let unchanged = state.rows[state.index]
						.splitn(fields + 1, '|')
						.skip(1)
						.enumerate()
						.all(|(i, s)| f.field(i as Id + 10).is_some_and(|v| v.value() == s));
					if unchanged && !f.composing() {
						state.index = index;
						*f = state.form().unwrap();
						f.notice(
							Severity::Info,
							format!(
								"選択   #{} → #{}   実体 {}   配置世代 {}   定義 {} 行",
								g,
								slot,
								id,
								(u64::from(hi) << 32) | u64::from(lo),
								index + 2
							),
						)
					}
				}
				if let Some(rows) = restore {
					state.rows = rows;
					state.index = state.index.min(state.rows.len() - 1);
					*f = state.form().unwrap();
					f.notice(Severity::Success, "構造を復元しました");
				}
				return native::Response::Redraw;
			}
			native::Event::CloseRequested => return native::Response::Exit(()),
			native::Event::Input(Outcome::Activate(id @ 20..=37) | Outcome::Changed(id @ 1)) => {
				if let Err(e) = state.update(f, id) {
					f.notice(Severity::Error, e.to_string());
				}
				return native::Response::Redraw;
			}
			_ => {}
		}
		native::Response::Keep
	})?;
	Ok(())
}

#[test]
fn revision_history_only_tracks_accepted_designs() {
	let mut h = Revisions::new(&["A".into()]);
	let step = |x: &str| (usize::MAX, vec![x.to_string()]);
	h.pending = Some(step("B"));
	h.accept(false);
	assert_eq!(h.entries.len(), 1);
	h.pending = Some(step("B"));
	h.accept(true);
	h.pending = Some((0, h.entries[0].clone()));
	h.accept(false);
	assert_eq!(h.cursor, 1);
	h.pending = Some((0, h.entries[0].clone()));
	assert_eq!(h.accept(true).unwrap(), ["A"]);
	h.pending = Some(step("C"));
	h.accept(true);
	assert_eq!(h.entries.len(), 2);
	assert_eq!(h.entries[1], ["C"]);
	for i in 0..40 {
		h.pending = Some(step(&i.to_string()));
		h.accept(true);
	}
	assert_eq!(h.entries.len(), 32);
	assert_eq!(h.cursor, 31);
}
