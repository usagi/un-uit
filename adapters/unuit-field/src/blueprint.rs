// Shared verbatim by the native designer and build-time compiler.
use std::collections::HashSet;
#[derive(Clone, Debug, PartialEq)]
struct Row {
	id: Id,
	name: String,
	detail: String,
}
#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
	Action,
	Primary,
	Check,
	Radio,
	List,
	Text,
	Slider,
	Numeric,
	Group,
	PathList,
	Search,
	CaptionInput,
	#[cfg(feature = "data")]
	Table,
	#[cfg(feature = "data")]
	TreeView,
}
use Kind::*;
const ITEMS: &[(Kind, &str, &str)] = &[
	(Action, "ボタン", "キャンセル"),
	(Primary, "主操作", "再生する"),
	(Check, "チェック", "自動再生"),
	(Radio, "ラジオ", "円窓"),
	(List, "選択リスト", "録音 A"),
	(Text, "入力欄", "新しい曲"),
	(Slider, "スライダー", "音量"),
	(Numeric, "数値", "感度"),
	(Group, "グループ", "新規グループ"),
	(PathList, "パス一覧", "Project / Library / Version 1.0.0"),
	(Search, "検索欄", ""),
	(CaptionInput, "名前欄", ""),
	#[cfg(feature = "data")]
	(Table, "テーブル", "Track A"),
	#[cfg(feature = "data")]
	(TreeView, "ツリー", "Library"),
];
const LIMIT: usize = 128;
const MAX_LABEL: usize = 4096;
#[derive(Clone, Debug, PartialEq)]
struct Node {
	id: Id,
	kind: Kind,
	label: String,
	input_label: String,
	value: i64,
	enabled: bool,
	group: Id,
	// Group: track preset, gutter and vertical growth. Leaf: cell span (0 = full row).
	preset: u16,
	gap: u8,
	grow: u8,
	span: u8,
	link: String,
	wiring: Wiring,
	rows: Vec<Row>,
}
impl Kind {
	fn default_label(self) -> &'static str {
		match self {
			Text => "タイトル",
			Search => "カタログ検索",
			CaptionInput => "表示文字 / 初期値",
			_ => "",
		}
	}
}
impl Node {
	fn maximum(&self) -> i64 {
		if self.kind == Slider && self.label == "感度" { 200 } else { 100 }
	}
	fn code(&self) -> String {
		let Self { id, label, value, .. } = self;
		let mut s = match self.kind {
			PathList => format!(
				"Control::list({id}, [Choice::new(1, {label:?}), Choice::new(2, \"標準\")], Some({value}), 2).unwrap().middle_ellipsis()"
			),
			Search | CaptionInput => format!(
				"Input::new({id}, {:?}).initial(Editor::new({label:?}.into()).unwrap()).history(32).build()",
				self.input_label
			),
			#[cfg(feature = "data")]
			Table | TreeView => {
				let entries = self
					.rows
					.iter()
					.map(|r| {
						if self.kind == Table {
							format!("Record::new({},[{:?},{:?}])", r.id, r.name, r.detail)
						} else {
							format!(
								"unuit_field::Node::new({},{},{:?}).expanded()",
								r.id,
								r.detail.parse::<usize>().unwrap(),
								r.name
							)
						}
					})
					.collect::<Vec<_>>()
					.join(",");
				let ctor = if self.kind == Table { "table" } else { "tree" };
				let cols = if self.kind == Table {
					"[Column::new(\"名前\",130.),Column::new(\"状態\",80.)],"
				} else {
					""
				};
				format!(
					"Control::{ctor}({id},{cols}[{entries}],{:?},{}).unwrap()",
					self.initial(),
					self.visible()
				)
			}
			Group => unreachable!(),
			Action | Primary => format!(
				"Action::new({id}, {label:?}){}.build()",
				if self.kind == Primary { ".primary()" } else { "" }
			),
			Check => format!("Control::checkbox({id}, {label:?}, {})", *value != 0),
			Radio | List => format!(
				"Control::{}({id}, [Choice::new(1, {label:?}), Choice::new(2, \"標準\")], Some({value}){}).unwrap()",
				if self.kind == Radio { "radio" } else { "list" },
				if self.kind == List { ", 2" } else { "" }
			),
			Text => format!(
				"Input::new({id}, {:?}).initial(Editor::new({label:?}.into()).unwrap()).build()",
				self.input_label
			),
			Slider | Numeric => format!(
				"Control::number({id}, {label:?}, Number::new(0, {}, 1, {value}, Unit::new(\"%\", 1, 0).unwrap()).unwrap(){})",
				self.maximum(),
				if self.kind == Slider { ".slider()" } else { "" }
			),
		};
		if self.span == 0 {
			s.push_str(".full_row()")
		} else if self.span > 1 {
			write!(s, ".span({})", self.span).unwrap()
		}
		if !self.enabled {
			s.push_str(".disabled()")
		}
		s
	}
}
#[derive(Clone, PartialEq)]
struct Document {
	nodes: Vec<Node>,
	#[cfg_attr(feature = "codegen", allow(dead_code))]
	selected: Id,
}
fn defaults(_kind: Kind, _label: &str) -> Vec<Row> {
	#[cfg(feature = "data")]
	if matches!(_kind, Table | TreeView) {
		let tree = _kind == TreeView;
		return vec![
			Row {
				id: 1,
				name: _label.into(),
				detail: if tree { "0" } else { "待機" }.into(),
			},
			Row {
				id: 2,
				name: "Track B".into(),
				detail: if tree { "1" } else { "完了" }.into(),
			},
		];
	}
	vec![]
}
fn valid_name(s: &str) -> bool {
	!s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}
impl Node {
	fn data(&self) -> bool {
		#[cfg(feature = "data")]
		{
			matches!(self.kind, Table | TreeView)
		}
		#[cfg(not(feature = "data"))]
		{
			false
		}
	}
	fn tree_data(&self) -> bool {
		#[cfg(feature = "data")]
		{
			self.kind == TreeView
		}
		#[cfg(not(feature = "data"))]
		{
			false
		}
	}
	#[cfg(feature = "data")]
	fn visible(&self) -> usize {
		self.rows.len().clamp(2, 8)
	}
	fn initial(&self) -> Option<Id> {
		self.rows.first().map(|r| r.id)
	}
	fn valid_links(&self) -> bool {
		let link = self.link.as_str();
		if !link.is_empty()
			&& !match self.kind {
				Group => {
					matches!(link, "tabs" | "split-y")
						|| SplitRule::parse(link).is_some()
						|| link.strip_prefix("view:").is_some_and(valid_name)
				}
				Action | Primary => link
					.split_once('@')
					.map_or_else(|| valid_name(link), |(a, b)| valid_name(a) && valid_name(b)),
				_ => valid_name(link),
			} {
			return false;
		}
		if !self.data() {
			return self.rows.is_empty();
		}
		let mut ids = std::collections::HashSet::new();
		let mut max = 0;
		self.rows.len() <= 256
			&& self.rows.iter().all(|r| {
				if self.tree_data() {
					let Ok(depth) = r.detail.parse::<usize>() else { return false };
					if depth > max || depth > 32 {
						return false;
					}
					max = depth + 1;
				}
				r.id != 0
					&& ids.insert(r.id)
					&& [&r.name, &r.detail]
						.iter()
						.all(|s| s.len() <= MAX_LABEL && !s.contains(char::is_control))
			})
	}
}
impl Kind {
	fn tag(self) -> &'static str {
		match self {
			Action => "action",
			Primary => "primary",
			Check => "check",
			Radio => "radio",
			List => "list",
			Text => "text",
			Slider => "slider",
			Numeric => "number",
			Group => "group",
			PathList => "path",
			Search => "search",
			CaptionInput => "caption",
			#[cfg(feature = "data")]
			Table => "table",
			#[cfg(feature = "data")]
			TreeView => "tree",
		}
	}
}
const MAX_ID: Id = 1_000_000_000;
impl Node {
	fn tracks(&self) -> [Track; 3] {
		let mut t = [Track::fill(1); 3];
		match self.preset {
			w @ 56.. => {
				for track in &mut t {
					track.min = w as f32;
					track.preferred = w as f32;
				}
			}
			1 => t[0] = Track::fill(2),
			2 => t[1] = Track::fill(2),
			3 => t[0] = Track::fixed(112.),
			4 => {
				t[0] = Track {
					min: 96.,
					preferred: 144.,
					max: 180.,
					grow: 1,
				}
			}
			_ => {}
		}
		t
	}
}
impl Document {
	fn encode(&self, next: Id) -> String {
		let version = if self.nodes.iter().any(|n| n.input_label != n.kind.default_label()) {
			5
		} else if self.nodes.iter().any(|n| n.wiring != Wiring::default()) {
			4
		} else {
			3
		};
		let mut s = format!("UNUIT\t{version}\t{next}\t{}\n", self.nodes.len());
		for n in &self.nodes {
			let tag = n.kind.tag();
			writeln!(
				s,
				"{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
				n.id,
				n.group,
				tag,
				n.value,
				u8::from(n.enabled),
				if n.preset >= 56 {
					format!("min:{}", n.preset)
				} else {
					n.preset.to_string()
				},
				n.gap,
				n.grow,
				n.span,
				if version >= 4 {
					format!(
						"{}\t{}\t{}\t{}\t{}",
						n.link, n.wiring.member, n.wiring.watch, n.wiring.destination, n.wiring.item
					)
				} else {
					n.link.clone()
				},
				n.rows.len(),
				if version == 5 {
					format!("{}\t{}", n.input_label, n.label)
				} else {
					n.label.clone()
				}
			)
			.unwrap();
			for r in &n.rows {
				writeln!(s, "@\t{}\t{}\t{}", r.id, r.name, r.detail).unwrap();
			}
		}
		s
	}
	fn get(&self, id: Id) -> &Node {
		self.nodes.iter().find(|n| n.id == id).unwrap()
	}
	fn children(&self, id: Id) -> impl Iterator<Item = &Node> {
		self.nodes.iter().filter(move |n| n.group == id && n.kind != Group)
	}
	// Forms are rendered before child sections. Preserve sibling order within each class.
	fn tree(&self) -> Vec<(Id, usize)> {
		let mut rows = Vec::new();
		let mut stack = vec![(0, 0)];
		while let Some((parent, d)) = stack.pop() {
			if parent != 0 {
				rows.push((parent, d - 1));
				rows.extend(self.children(parent).map(|n| (n.id, d)));
			}
			stack.extend(
				self.nodes
					.iter()
					.rev()
					.filter(|n| n.kind == Group && n.group == parent)
					.map(|n| (n.id, d + 1)),
			)
		}
		rows
	}
	#[allow(dead_code)]
	fn edge<'a>(&'a self, node: &'a Node) -> Option<(&'a str, &'a Node)> {
		let (prefix, key) = match node.kind {
			Group => ("view:", node.link.strip_prefix("view:")?),
			Action | Primary => {
				let (_, key) = node.link.split_once('@')?;
				(&node.link[..node.link.len() - key.len()], key)
			}
			_ => return None,
		};
		Some((prefix, self.target(key)?))
	}
	// Shared by the graph editor and live compiler. Do not infer permission
	// from the field label or treat arbitrary strings as routable values.
	#[allow(dead_code)]
	fn can_connect(&self, node: &Node, target: &Node) -> bool {
		!target.link.is_empty()
			&& matches!(target.kind, Check | Slider | Numeric | Radio | List)
			&& self.edge(node).is_some_and(|(_, old)| {
				old.kind == target.kind || matches!((old.kind, target.kind), (Slider, Numeric) | (Numeric, Slider))
			})
	}
	#[allow(dead_code)]
	fn model_pair(&self, a: &Node, b: &Node) -> bool {
		a.id != b.id && a.kind == b.kind && matches!(a.kind, Check | Numeric | Slider)
			&& a.maximum() == b.maximum() && !a.wiring.member.is_empty() && !b.wiring.member.is_empty()
			&& a.wiring.member != b.wiring.member
	}
	fn target(&self, key: &str) -> Option<&Node> {
		let mut it = self
			.nodes
			.iter()
			.filter(|n| !matches!(n.kind, Action | Primary | Group) && n.link == key);
		let n = it.next()?;
		it.next().is_none().then_some(n)
	}
	// A host projection intentionally owns model access, navigation and dispatch.
	// Never pull sibling data, model types or a second event loop into a fragment.
	fn region(&self, group: Id, actions: bool, contract: Option<&[Port<'_>]>) -> Result<String, String> {
		let root = self
			.nodes
			.iter()
			.find(|n| n.id == group && n.kind == Group)
			.ok_or_else(|| format!("#{group}: expected a group"))?;
		if !root.link.is_empty() || self.nodes.iter().any(|n| n.group == group && n.kind == Group) || self.children(group).next().is_none()
		{
			return Err(format!("#{group}: choose a nonempty leaf form"));
		}
		let mut nodes = vec![root.clone()];
		nodes[0].group = 0;
		let mut names = HashSet::new();
		let mut buttons = String::new();
		let mut variants = String::new();
		let mut ports = Vec::new();
		for n in self.children(group) {
			let id = n.id;
			let link = n.link.as_str();
			let button = matches!(n.kind, Action | Primary);
			if actions && !button {
				return Err(format!("#{id}: mixed controls require a form"));
			}
			if button && link.is_empty() || !link.is_empty() && !names.insert((button, link)) {
				return Err(format!("#{id}: missing or duplicate link {link}"));
			}
			if !link.is_empty() {
				ports.push((id, n.kind.tag(), link));
			}
			if button && let Some((_, key)) = link.split_once('@') {
				let target = self.target(key).ok_or_else(|| format!("#{id}: unresolved argument {key}"))?;
				if matches!(target.kind, Text | CaptionInput | Search) || !actions && target.group != group {
					return Err(format!("#{id}: unsupported argument {key} in this region"));
				}
			}
			if actions {
				// Injective even for punctuation, digits and Rust keywords.
				let mut ident = String::from("C_");
				for b in link.bytes() {
					if b.is_ascii_alphanumeric() {
						ident.push(b as char);
					} else {
						write!(ident, "_{b:02x}").unwrap();
					}
				}
				writeln!(variants, "    {ident} = {id},").unwrap();
				writeln!(
					buttons,
					"    Button {{ command: Command::{ident}, label: {:?}, enabled: {}, primary: {}, span: {} }},",
					n.label,
					n.enabled,
					n.kind == Primary,
					n.span
				)
				.unwrap();
			} else {
				let mut local = n.clone();
				local.wiring = Wiring::default();
				nodes.push(local);
			}
		}
		if let Some(expected) = contract {
			let mut expected = expected.to_vec();
			expected.sort_unstable();
			ports.sort_unstable();
			if ports != expected {
				return Err(format!("#{group}: expected ports {expected:?}, found {ports:?}"));
			}
		}
		if actions {
			return Ok(format!(
				r#"// Generated by UNUIT Workbench. The host supplies command arguments and state.
#[allow(non_camel_case_types)]
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Command {{
{variants}}}
#[derive(Clone, Copy, Debug)]
pub struct Button<'a> {{
    pub command: Command, pub label: &'a str,
    pub enabled: bool, pub primary: bool, pub span: u8,
}}
impl Button<'_> {{
    pub const fn id(self) -> u32 {{ self.command as u32 }}
    /// Compare this pair on both pointer edges. Skip hidden buttons before layout.
    pub fn target<T>(self, selection: T) -> Option<(Command, T)> {{
        self.enabled.then_some((self.command, selection))
    }}
}}
pub const COLUMNS: usize = {};
pub const GAP: u8 = {};
pub const ACTIONS: [Button<'static>; {}] = [
{buttons}];
"#,
				root.value,
				root.gap,
				ports.len()
			));
		}
		let mut rust = Self { nodes, selected: group }.source();
		rust.push_str("pub fn form() -> Form<u32> { let [form] = build(); form }\n");
		Ok(rust)
	}
	fn source(&self) -> String {
		let mut s = String::from("// Generated by UNUIT Workbench. Keep handlers in the host.\nuse unuit_field::*;\n");
		let groups: Vec<_> = self
			.tree()
			.into_iter()
			.map(|(id, _)| self.get(id))
			.filter(|n| n.kind == Group)
			.collect();
		writeln!(s, "pub const GROUPS: &[(u32,u32,&str)] = &[").unwrap();
		for n in &groups {
			writeln!(s, "    ({}, {}, {:?}),", n.id, n.group, n.label).unwrap()
		}
		writeln!(
			s,
			"];\npub const ROW_GROW: &[u8] = &{:?};",
			groups.iter().map(|n| n.grow).collect::<Vec<_>>()
		)
		.unwrap();
		s.push_str("pub const LINKS: &[(u32,&str,&str)] = &[\n");
		for n in &self.nodes {
			if !n.link.is_empty() {
				writeln!(s, "    ({}, {:?}, {:?}),", n.id, n.kind.tag(), n.link).unwrap()
			}
		}
		s.push_str("];\n");
		// Resolve from the retained live form, including inactive tabs. No host side effects.
		s.push_str(
			r#"pub fn command(id:u32, forms:&[Form<u32>])->Option<(&'static str, Option<i64>)>{
    let _ = forms;
    match id {
"#,
		);
		for cmd in self
			.nodes
			.iter()
			.filter(|n| n.enabled && matches!(n.kind, Action | Primary) && !n.link.is_empty())
		{
			if let Some((action, key)) = cmd.link.split_once('@') {
				if let Some(target) = self.target(key) {
					let i = groups.iter().position(|n| n.id == target.group).unwrap();
					let id = target.id;
					let form = if i == 0 {
						"forms.first()".to_owned()
					} else {
						format!("forms.get({i})")
					};
					let expr = match target.kind {
						Numeric | Slider => format!("{form}?.number({id})?.parse({form}?.field({id})?.value()).ok()?"),
						Check => format!("i64::from({form}?.checked({id})?)"),
						Text | Search | CaptionInput => continue,
						_ => format!("i64::from({form}?.selected({id})?)"),
					};
					writeln!(s, "        {} => Some(({action:?},Some({expr}))),", cmd.id).unwrap()
				}
			} else {
				writeln!(s, "        {} => Some(({:?},None)),", cmd.id, cmd.link).unwrap()
			}
		}
		s.push_str("        _ => None,\n    }\n}\n");
		writeln!(s, "pub fn build() -> [Form<u32>; {}] {{", groups.len()).unwrap();
		for n in &groups {
			let g = n.id;
			writeln!(s, "    let {}g{g}: Form<u32> = Form::new([", if n.value > 1 { "mut " } else { "" }).unwrap();
			for child in self.children(g) {
				writeln!(s, "        {},", child.code()).unwrap()
			}
			s.push_str("    ]).unwrap();\n");
			if n.value > 1 {
				let tracks = n.tracks()[..n.value as usize]
					.iter()
					.map(|t| {
						if t.max.is_infinite() && t.min > 0. {
							format!(
								"unuit_field::ColumnTrack {{ min: {:.1}, preferred: {:.1}, ..unuit_field::ColumnTrack::fill({}) }}",
								t.min, t.preferred, t.grow
							)
						} else if t.max.is_infinite() {
							format!("unuit_field::ColumnTrack::fill({})", t.grow)
						} else {
							format!(
								"unuit_field::ColumnTrack {{ min: {:.1}, preferred: {:.1}, max: {:.1}, grow: {} }}",
								t.min, t.preferred, t.max, t.grow
							)
						}
					})
					.collect::<Vec<_>>()
					.join(", ");
				writeln!(s, "    g{g}.columns({}., [{tracks}]).unwrap();", n.gap).unwrap();
			}
		}
		writeln!(
			s,
			"    [{}]\n}}",
			groups.iter().map(|n| format!("g{}", n.id)).collect::<Vec<_>>().join(", ")
		)
		.unwrap();
		s.push_str(&self.connections().unwrap_or_else(|e| format!("compile_error!({e:?});")));
		s
	}
	fn parse(text: &str) -> Option<(Self, Id)> {
		if text.len() > 2_000_000 || !text.ends_with('\n') {
			return None;
		}
		let mut lines = text.lines();
		let mut h = lines.next()?.split('\t');
		if h.next()? != "UNUIT" {
			return None;
		}
		let version = h.next()?;
		let v2 = match version {
			"1" => false,
			"2" | "3" | "4" | "5" => true,
			_ => return None,
		};
		let next: Id = h.next()?.parse().ok()?;
		let count: usize = h.next()?.parse().ok()?;
		if h.next().is_some() || next > MAX_ID || !(1..=LIMIT).contains(&count) {
			return None;
		}
		let mut nodes = Vec::new();
		let mut ids = HashSet::new();
		while let Some(line) = lines.next() {
			let mut r = line.splitn(
				if version == "5" {
					17
				} else if version == "4" {
					16
				} else if version == "3" {
					12
				} else if v2 {
					10
				} else {
					6
				},
				'\t',
			);
			let id: Id = r.next()?.parse().ok()?;
			let group: Id = r.next()?.parse().ok()?;
			let tag = r.next()?;
			let (kind, _, default) = ITEMS.iter().copied().find(|(kind, _, _)| kind.tag() == tag)?;
			let value = r.next()?.parse().ok()?;
			let enabled = match r.next()? {
				"1" => true,
				"0" => false,
				_ => return None,
			};
			let (preset, gap, grow, span): (u16, u8, u8, u8) = if v2 {
				let t = r.next()?;
				let preset = if let Some(w) = t.strip_prefix("min:") {
					w.parse::<u16>().ok().filter(|v| *v >= 56)?
				} else {
					t.parse::<u16>().ok().filter(|v| *v <= 4)?
				};
				(preset, r.next()?.parse().ok()?, r.next()?.parse().ok()?, r.next()?.parse().ok()?)
			} else {
				(0, 8, 0, 1)
			};
			if gap > 16
				|| gap % 4 != 0
				|| grow > 3
				|| span > 3
				|| kind == Group && span != 1
				|| kind != Group && (preset != 0 || gap != 8 || grow != 0)
			{
				return None;
			}
			let mut link = String::new();
			let mut wiring = Wiring::default();
			let mut rows = Vec::new();
			if matches!(version, "3" | "4" | "5") {
				link = r.next()?.to_owned();
				if matches!(version, "4" | "5") {
					wiring = Wiring {
						member: r.next()?.into(),
						watch: r.next()?.into(),
						destination: r.next()?.into(),
						item: r.next()?.into(),
					};
				}
				let size = r.next()?.parse::<usize>().ok()?;
				if size > 256 {
					return None;
				}
				for _ in 0..size {
					let mut fields = lines.next()?.split('\t');
					if fields.next()? != "@" {
						return None;
					}
					rows.push(Row {
						id: fields.next()?.parse().ok()?,
						name: fields.next()?.into(),
						detail: fields.next()?.into(),
					});
					if fields.next().is_some() {
						return None;
					}
				}
			}
			let input_label = if version == "5" { r.next()? } else { kind.default_label() };
			if input_label.len() > MAX_LABEL
				|| (kind.default_label().is_empty() && !input_label.is_empty())
				|| Editor::new(input_label.into()).is_err()
			{
				return None;
			}
			let label = match r.next() {
				Some(label) => label,
				None if v2 && matches!(kind, Search | CaptionInput) => "",
				None => return None,
			};
			let valid = match kind {
				Check => (0..=1).contains(&value),
				Slider if matches!(version, "3" | "4" | "5") && label == "感度" => (0..=200).contains(&value),
				Slider | Numeric => label == default && (0..=100).contains(&value),
				List | Radio | PathList => (1..=2).contains(&value),
				Group => enabled && (1..=if v2 { 3 } else { 2 }).contains(&value),
				_ => value == 1,
			};
			if !valid
				|| id == 0
				|| id >= next
				|| !ids.insert(id)
				|| nodes.len() >= count
				|| label.len() > MAX_LABEL
				|| Editor::new(label.into()).is_err()
			{
				return None;
			}
			if !matches!(version, "3" | "4" | "5") {
				rows = defaults(kind, label)
			}
			nodes.push(Node {
				wiring,
				link,
				rows,
				id,
				group,
				kind,
				value,
				enabled,
				input_label: input_label.into(),
				label: label.into(),
				preset,
				gap,
				grow,
				span,
			});
		}
		if nodes.len() != count
			|| nodes.iter().any(|n| {
				if n.group == 0 {
					n.kind != Group
				} else {
					!nodes.iter().any(|p| p.kind == Group && p.id == n.group)
				}
			}) {
			return None;
		}
		for n in nodes
			.iter()
			.filter(|n| matches!(SplitRule::parse(&n.link), Some(SplitRule::Fold(_))))
		{
			let mut kids = nodes.iter().filter(|c| c.group == n.id && c.kind == Group);
			if !kids.next()?.link.starts_with("view:") || kids.count() != 1 {
				return None;
			}
		}
		let doc = Self {
			selected: nodes[0].id,
			nodes,
		};
		// A cycle with one parent per node cannot be reached from the root.
		(doc.tree().len() == count && doc.nodes.iter().all(Node::valid_links) && doc.connections().is_ok()).then_some((doc, next))
	}
}
/// Exact public ports: (stable control/group ID, Workbench kind, binding or
/// command expression). Unlinked non-buttons are local state.
pub type Port<'a> = (u32, &'a str, &'a str);

type Mapping<'a> = (&'a str, &'a [(Id, &'a str)]);
fn adapters(contract: &[Port<'_>], (model, fields): Mapping<'_>) -> Result<String, String> {
	if fields.is_empty() {
		return Err("empty mapping: use generate for an unbound screen".into());
	}
	if !ident(model) {
		return Err("invalid model name".into());
	}
	let mut read = String::new();
	let mut write = String::new();
	for (i, &(id, member)) in fields.iter().enumerate() {
		if !ident(member) || fields[..i].iter().any(|&(k, m)| k == id || m == member) {
			return Err(format!("#{id}: invalid or duplicate member {member}"));
		}
		let &(_, tag, key) = contract
			.iter()
			.find(|p| p.0 == id)
			.ok_or_else(|| format!("#{id}: unknown member"))?;
		let (kind, ty) = model_type(tag).ok_or_else(|| format!("#{id}: not a model field"))?;
		let rhs = if kind == "Text" { "field.as_str()" } else { "*field" };
		let set = if kind == "Text" {
			"value.clone_into(field)"
		} else {
			"*field=value"
		};
		writeln!(read, r#"{key:?}=>{{let field:&{ty}=&model.{member};Data::{kind}({rhs})}},"#).unwrap();
		writeln!(
			write,
			r#"({key:?},Data::{kind}(value))=>{{let field:&mut {ty}=&mut model.{member};{set}}},"#
		)
		.unwrap();
	}
	Ok(format!(
		r#"
pub(super) fn read<'a>(model:&'a super::{model},key:&str)->Option<unuit_field::native::shell::screen::Data<'a>>{{
 use unuit_field::native::shell::screen::Data;
 Some(match key{{{read}_=>return None}})
}}
pub(super) fn write(model:&mut super::{model},key:&str,value:unuit_field::native::shell::screen::Data<'_>)->unuit_field::native::Result<()>{{
 use unuit_field::native::shell::screen::Data;
 match (key,value){{{write}_=>return Err("unmapped key or incorrect value type".into())}}
 Ok(())
}}
"#
	))
}

#[derive(Clone, Default, Debug, PartialEq)]
struct Wiring {
	member: String,
	watch: String,
	destination: String,
	item: String,
}
fn model_type(tag: &str) -> Option<(&'static str, &'static str)> {
	Some(match tag {
		"check" => ("Flag", "bool"),
		"number" | "slider" => ("Number", "i64"),
		"radio" | "list" | "path" | "table" | "tree" => ("Row", "Option<u32>"),
		"search" | "text" | "caption" => ("Text", "String"),
		_ => return None,
	})
}
fn ident(s: &str) -> bool {
	const KEYWORDS: &str = concat!(
		"as break const continue crate else enum extern false fn for if impl in let loop match mod move mut pub ref return ",
		"self Self static struct super trait true type unsafe use where while async await dyn abstract become box do final ",
		"macro override priv typeof unsized virtual yield try gen"
	);
	valid_name(s)
		&& s != "_"
		&& !s.as_bytes()[0].is_ascii_digit()
		&& s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
		&& !KEYWORDS.split_whitespace().any(|k| k == s)
}
impl Document {
	fn connections(&self) -> std::result::Result<String, String> {
		let mut code = String::new();
		let mut model = None;
		let mut fields = vec![];
		let mut deps = String::new();
		let mut dialogs = String::new();
		let mut watched = HashSet::new();
		for n in &self.nodes {
			let w = &n.wiring;
			if w == &Wiring::default() {
				continue;
			}
			let id = n.id;
			let err = || format!("#{id}: invalid connection");
			if n.link.is_empty() || n.kind == Group && !n.link.starts_with("view:") {
				return Err(err());
			}
			if !matches!(n.kind, Group | Action | Primary) && self.target(&n.link).is_none() {
				return Err(err());
			}
			if !w.member.is_empty() {
				let (ty, member) = w.member.split_once('.').ok_or_else(err)?;
				if !ident(ty) || !ident(member) || model.replace(ty).is_some_and(|prev| prev != ty) {
					return Err(err());
				}
				fields.push((id, member));
			}
			if !w.item.is_empty() {
				if !n.data() || !ident(&w.item) {
					return Err(err());
				}
				let method = if n.tree_data() { "tree" } else { "table" };
				writeln!(code,"pub(super) fn rows_{id}<'a>(ui:&mut unuit_field::native::shell::screen::Ui<'_>,rows:impl IntoIterator<Item=&'a super::{}>)->unuit_field::native::Result<()>{{ui.{method}({:?},rows)}}",w.item,n.link).unwrap();
			}
			if !w.watch.is_empty() {
				let keys: Vec<_> = w.watch.split(',').collect();
				if keys.len() > 32 || !keys.iter().all(|s| valid_name(s)) {
					return Err(err());
				}
				let pattern = match n.kind {
					Group => format!("View({id},_)"),
					Action | Primary => format!("Command({id},_)"),
					_ => format!("Field({:?})", n.link),
				};
				if !watched.insert(pattern.clone()) {
					return Err(err());
				}
				writeln!(deps, "D::{pattern}=>&{keys:?},").unwrap();
			}
			if !w.destination.is_empty() {
				if !matches!(n.kind, Action | Primary) {
					return Err(err());
				}
				let number = |s: &str| s.parse::<u32>().ok().filter(|v| *v > 0).ok_or_else(err);
				let to = match w.destination.split(':').collect::<Vec<_>>().as_slice() {
					["page", p] => format!("Page({})", number(p)?),
					["window", win, p] => format!("Window(({},{}))", number(win)?, number(p)?),
					_ => return Err(err()),
				};
				writeln!(dialogs, "{id}=>Some(D::{to}),").unwrap();
			}
		}
		if let Some(m) = model {
			let ports: Vec<_> = self.nodes.iter().map(|n| (n.id, n.kind.tag(), n.link.as_str())).collect();
			code.push_str(&adapters(&ports, (m, &fields))?);
		}
		if !deps.is_empty() {
			writeln!(code,"pub(super) fn dependencies(out:unuit_field::native::shell::screen::Dependency)->&'static [&'static str]{{use unuit_field::native::shell::screen::Dependency as D;match out{{{deps}_=>&[]}}}}").unwrap();
		}
		if !dialogs.is_empty() {
			writeln!(code,"pub(super) fn destination(id:u32)->Option<unuit_field::native::shell::screen::Destination>{{use unuit_field::native::shell::screen::Destination as D;match id{{{dialogs}_=>None}}}}").unwrap();
		}
		Ok(code)
	}
}
