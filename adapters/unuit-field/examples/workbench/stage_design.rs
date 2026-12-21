//! In-process editor. The host owns the live model; only layout and links change.
use super::*;
use crate::studio_spec::{PAGES, TOOLS};
use std::path::Path;
const SLOT: Id = 2001;
const LINK: Id = 2002;
const DEST: Id = 2003;
const APPLY: Id = 2010;
const EARLIER: Id = 2011;
const LATER: Id = 2012;
const ROUTE: Id = 2013;
const TOOL: Id = 2014;
const PANEL: Id = 2015;
const SAVE: Id = 2016;
const BACK: Id = 2017;

#[derive(Clone, PartialEq)]
pub(crate) struct Design {
	doc: Document,
	routes: Vec<usize>,
	pub(crate) tools_right: bool,
	pub(crate) inspector_right: bool,
}
impl Design {
	pub(crate) fn open(path: Option<&Path>) -> native::Result<Self> {
		let mut routes = PAGES.iter().map(|p| p.next).collect::<Vec<_>>();
		let (mut tools_right, mut inspector_right) = (false, true);
		let data = match path {
			Some(p) => project::read(p, false)?,
			None => include_str!("stage.unui").into(),
		};
		let body = if data.starts_with("UNSTAGE|") {
			let (first, doc) = data.split_once('\n').ok_or("stage header")?;
			let mut parts = first.split('|');
			if parts.next() != Some("UNSTAGE") || parts.next() != Some("1") {
				return Err("stage version".into());
			}
			tools_right = parts.next().ok_or("toolbar side")?.parse()?;
			inspector_right = parts.next().ok_or("inspector side")?.parse()?;
			for route in &mut routes {
				*route = parts.next().ok_or("missing destination")?.parse()?;
				if *route >= PAGES.len() {
					return Err("unknown destination".into());
				}
			}
			if parts.next().is_some() {
				return Err("extra destination".into());
			}
			doc
		} else {
			&data
		};
		let (doc, _) = Document::parse(body).ok_or("invalid tools document")?;
		bind_tools(&doc)?;
		Ok(Self {
			doc,
			routes,
			tools_right,
			inspector_right,
		})
	}
	fn encode(&self) -> String {
		let mut s = format!("UNSTAGE|1|{}|{}", self.tools_right, self.inspector_right);
		for r in &self.routes {
			write!(s, "|{r}").unwrap()
		}
		s.push('\n');
		s.push_str(&self.doc.encode(MAX_ID));
		s
	}
	pub(crate) fn next(&self, page: usize) -> usize {
		self.routes[page]
	}
	pub(crate) fn toolbar_changed(&self, old: &Self) -> bool {
		self.doc != old.doc
	}
	pub(crate) fn toolbar(&self) -> native::Result<StageBar> {
		bind_tools(&self.doc)
	}
	fn buttons(&self) -> impl Iterator<Item = &Node> {
		self.doc.nodes.iter().filter(|n| n.kind != Group)
	}
	fn slots(&self) -> impl Iterator<Item = Choice<Id>> + '_ {
		self.buttons().map(|n| Choice::new(n.id, format!("{} · {}", n.label, n.link)))
	}
	pub(crate) fn inspector(&self) -> native::Result<Form<Id>> {
		let first = self.buttons().next().ok_or("no tools")?.id;
		let action = |id, label| unuit_field::Action::new(id, label).build();
		let mut f = Form::new([
			Control::list(SLOT, self.slots(), Some(first), 4).map_err(|_| "slots")?.full_row(),
			action(EARLIER, "↑  上へ"),
			action(LATER, "↓  下へ"),
			Control::list(
				LINK,
				TOOLS
					.iter()
					.enumerate()
					.map(|(i, (name, title, _))| Choice::new(i as Id + 1, format!("{title} / {name}"))),
				Some(1),
				3,
			)
			.map_err(|_| "actions")?
			.full_row(),
			unuit_field::Action::new(APPLY, "選んだ命令と交換").primary().build().full_row(),
			Control::list(
				DEST,
				PAGES
					.iter()
					.enumerate()
					.map(|(i, p)| Choice::new(i as Id + 1, format!("→   {}", p.title))),
				Some(1),
				3,
			)
			.map_err(|_| "pages")?
			.full_row(),
			action(ROUTE, "現在の画面から接続").full_row(),
			action(TOOL, "ツール左右"),
			action(PANEL, "検査欄左右"),
			action(BACK, "変更を戻す"),
			action(SAVE, "新版を保存"),
		])
		.map_err(|_| "inspector")?;
		f.columns(8., [Track::fill(1); 2]).map_err(|_| "inspector tracks")?;
		f.scrollable(660.).map_err(|_| "inspector height")?;
		Ok(f)
	}
	pub(crate) fn edit(&mut self, id: Id, page: usize, f: &mut Form<Id>, undo: &mut Vec<Self>) -> native::Result<String> {
		if id == SAVE {
			let file = document::save(Path::new("."), ".unstage", &self.encode())?;
			return Ok(format!("保存   {}", file.display()));
		}
		let mut next = self.clone();
		match id {
			BACK => next = undo.last().ok_or("戻せる変更がありません")?.clone(),
			TOOL => next.tools_right = !next.tools_right,
			PANEL => next.inspector_right = !next.inspector_right,
			ROUTE => next.routes[page] = f.selected(DEST).ok_or("遷移先")? as usize - 1,
			EARLIER | LATER | APPLY => {
				let key = f.selected(SLOT).ok_or("位置")?;
				let slots: Vec<_> = next
					.doc
					.nodes
					.iter()
					.enumerate()
					.filter(|(_, n)| n.kind != Group)
					.map(|(i, _)| i)
					.collect();
				let i = slots.iter().position(|&i| next.doc.nodes[i].id == key).ok_or("ボタン")?;
				let a = slots[i];
				if id == APPLY {
					let command = TOOLS[f.selected(LINK).ok_or("命令")? as usize - 1].0;
					let b = next.doc.nodes.iter().position(|n| n.link == command).ok_or("接続先")?;
					// Exchange command and caption together; the button ID and emphasis stay in place.
					let nodes = &mut next.doc.nodes;
					if a != b {
						let [u, v] = nodes.get_disjoint_mut([a, b]).map_err(|_| "button index")?;
						std::mem::swap(&mut u.link, &mut v.link);
						std::mem::swap(&mut u.label, &mut v.label);
					}
				} else {
					let j = if id == EARLIER { i.checked_sub(1) } else { Some(i + 1) };
					let b = *j.and_then(|j| slots.get(j)).ok_or("移動範囲の端です")?;
					next.doc.nodes.swap(a, b);
				}
			}
			_ => return Err("unknown edit".into()),
		}
		if *self == next {
			return Ok("変更なし".into());
		}
		if next.toolbar_changed(self) {
			next.toolbar()?;
			f.replace_choices(SLOT, next.slots()).map_err(|_| "toolbar reference")?;
		}
		if id == BACK {
			undo.pop();
		} else {
			if undo.len() == 32 {
				undo.remove(0);
			}
			undo.push(self.clone());
		}
		*self = next;
		Ok("反映しました".into())
	}
}

#[test]
fn swap_route_and_restore() {
	let mut d = Design::open(None).unwrap();
	let mut f = d.inspector().unwrap();
	let mut undo = vec![];
	f.set_active(true);
	let _ = f.click(Hit { id: LINK, item: Some(4) });
	let old = d.clone();
	d.edit(APPLY, 0, &mut f, &mut undo).unwrap();
	assert_eq!(d.buttons().next().unwrap().link, "next");
	d.edit(ROUTE, 0, &mut f, &mut undo).unwrap();
	assert_eq!(d.next(0), 0);
	for _ in 0..2 {
		d.edit(BACK, 0, &mut f, &mut undo).unwrap();
	}
	assert!(d == old);
}
