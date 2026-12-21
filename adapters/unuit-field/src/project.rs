// Shared by the designer and build scripts. Paths are siblings of the manifest.
mod project {
	use super::{Document, Kind, ident};
	use std::{collections::HashSet, fmt::Write, io::Read, path::Path};
	pub(super) struct ScreenSpec {
		pub name: String,
		pub window: u32,
		pub page: u32,
		pub width: u32,
		pub height: u32,
		pub title: String,
		pub document: Document,
	}
	pub(super) struct ActionSpec {
		pub source: usize,
		pub id: u32,
		pub link: String,
		pub kind: &'static str,
		pub target: Option<usize>,
	}
	pub(super) struct Project {
		pub name: String,
		presentation: Option<(bool, u8, bool, String)>,
		pub pages: Vec<ScreenSpec>,
		pub actions: Vec<ActionSpec>,
		pub repeats: String,
		pub origins: std::collections::BTreeMap<(String, u32), usize>,
	}
	pub(super) fn read(path: &Path, watch: bool) -> Result<String, String> {
		let name = path.to_str().filter(|s| !s.contains(['\n', '\r'])).ok_or("invalid path")?;
		if watch {
			println!("cargo:rerun-if-changed={name}")
		}
		let mut s = String::new();
		if !path.symlink_metadata().is_ok_and(|m| m.is_file() && m.len() <= 2_000_000) {
			return Err(format!("{name}: missing, oversized or not a file"));
		}
		std::fs::File::open(path)
			.and_then(|f| f.take(2_000_001).read_to_string(&mut s))
			.map_err(|e| format!("{name}: {e}"))?;
		Ok(s)
	}
	impl Project {
		pub fn load(path: &Path, watch: bool) -> Result<Self, String> {
			Self::load_with(path, watch, |_, _| Ok(()))
		}
		pub fn load_with(
			path: &Path,
			watch: bool,
			mut expand: impl FnMut(&str, &mut Document) -> Result<(), String>,
		) -> Result<Self, String> {
			let source = read(path, watch)?;
			let mut lines = source.lines();
			let name = lines
				.next()
				.and_then(|l| l.strip_prefix("UNAPP\t1\t"))
				.filter(|s| ident(s))
				.ok_or("invalid UNAPP header")?
				.to_string();
			let mut presentation = None;
			let mut pages = Vec::<ScreenSpec>::new();
			let mut routes = std::collections::BTreeMap::new();
			let mut names = HashSet::new();
			let mut bytes = 0;
			for (i, line) in lines.enumerate() {
				let error = || format!("invalid or duplicate project entry at line {}", i + 2);
				let num = |s: &str| s.parse::<u32>().ok().filter(|v| *v > 0).ok_or_else(error);
				match line.split('\t').collect::<Vec<_>>().as_slice() {
					["@ui", mode, size, digits, symbols] => {
						if presentation.is_some()
							|| !matches!(*mode, "light" | "dark")
							|| !matches!(*digits, "natural" | "tabular")
							|| symbols.chars().count() > 64
							|| symbols.chars().any(char::is_control)
						{
							return Err(error());
						}
						let size = num(size)?;
						if !(10..=24).contains(&size) {
							return Err(error());
						}
						presentation = Some((
							*mode == "dark",
							size as u8,
							*digits == "tabular",
							if *symbols == "-" { String::new() } else { symbols.to_string() },
						));
					}
					[">", from, id, link, kind, to] => {
						if routes.insert((*from, num(id)?), (*link, *kind, *to)).is_some() {
							return Err(error());
						}
					}
					[module, w, p, width, height, title] => {
						let (window, page, width, height) = (num(w)?, num(p)?, num(width)?, num(height)?);
						if pages.len() >= 128
							|| !ident(module)
							|| !names.insert(module.to_ascii_lowercase())
							|| *module == name
							|| title.is_empty()
							|| title.chars().any(char::is_control)
							|| !(120..=16384).contains(&width)
							|| !(96..=16384).contains(&height)
							|| pages
								.iter()
								.any(|s| s.window == window && (s.page == page || s.title != *title || s.width != width))
						{
							return Err(error());
						}
						let s = read(&path.with_file_name(format!("{module}.unui")), watch)?;
						bytes += s.len();
						if bytes > 16_000_000 {
							return Err(error());
						}
						let (mut document, _) = Document::parse(&s).ok_or_else(|| format!("{module}: invalid .unui"))?;
						expand(module, &mut document)?;
						pages.push(ScreenSpec {
							name: module.to_string(),
							window,
							page,
							width,
							height,
							title: title.to_string(),
							document,
						});
					}
					_ => return Err(error()),
				}
			}
			if pages.is_empty() {
				return Err("empty project".into());
			}
			let mut actions = Vec::new();
			for (i, s) in pages.iter().enumerate() {
				let mut links = HashSet::new();
				let doc = &s.document;
				let structured = doc.nodes.iter().any(|n| n.kind == Kind::Group && !n.link.is_empty());
				for n in &doc.nodes {
					let id = n.id;
					let bad = || format!("{} #{id}: invalid layout or connection", s.name);
					let link = n.link.as_str();
					match n.kind {
						Kind::Group => {
							let count = doc.nodes.iter().filter(|g| g.kind == Kind::Group && g.group == id).count();
							let branch = matches!(link, "tabs" | "split-y") || super::SplitRule::parse(link).is_some();
							if structured
								&& ((branch && count < 2)
									|| (!branch && count != 0)
									|| (!link.is_empty() && doc.children(id).next().is_some()))
							{
								return Err(bad());
							}
							if let Some(k) = link.strip_prefix("view:") {
								doc.target(k).ok_or_else(bad)?;
							}
						}
						Kind::Primary | Kind::Action => {
							if link.is_empty() || !links.insert(link) {
								return Err(bad());
							}
							let kind = if let Some((_, key)) = link.split_once('@') {
								match doc.target(key).ok_or_else(bad)?.kind {
									Kind::Check => "flag",
									Kind::Slider | Kind::Numeric => "number",
									Kind::Text | Kind::Search | Kind::CaptionInput => return Err(bad()),
									_ => "row",
								}
							} else {
								"none"
							};
							let (command, expected, to) = routes
								.remove(&(s.name.as_str(), id))
								.ok_or_else(|| format!("{} #{id}: missing command {link}", s.name))?;
							if command != link || expected != kind {
								return Err(format!("{} #{id}: expected {link} {kind}", s.name));
							}
							let target = if to == "-" {
								None
							} else {
								Some(
									pages
										.iter()
										.position(|t| t.name == to)
										.ok_or_else(|| format!("unknown destination {to}"))?,
								)
							};
							actions.push(ActionSpec {
								source: i,
								id,
								link: link.to_string(),
								kind,
								target,
							});
						}
						_ if !link.is_empty() && doc.target(link).is_none() => return Err(bad()),
						_ => (),
					}
				}
			}
			if !routes.is_empty() {
				return Err("extra command in project".into());
			}
			Ok(Self {
				presentation,
				name,
				pages,
				actions,
				repeats: String::new(),
				origins: Default::default(),
			})
		}
		pub fn check(&self) -> Result<(), String> {
			let mut reached = HashSet::from([0]);
			for a in &self.actions {
				if let Some(j) = a.target {
					let from = &self.pages[a.source];
					let to = &self.pages[j];
					if j == a.source
						|| from.window != to.window
							&& (to.window == self.pages[0].window || self.pages[..j].iter().any(|p| p.window == to.window))
					{
						return Err(format!("{} #{} → {}: invalid window entry", from.name, a.id, to.name));
					}
				}
			}
			loop {
				let old = reached.len();
				for a in &self.actions {
					if let Some(j) = a.target
						&& reached.contains(&a.source)
					{
						reached.insert(j);
					}
				}
				if reached.len() == old {
					break;
				}
			}
			if let Some((_, page)) = self.pages.iter().enumerate().find(|(i, _)| !reached.contains(i)) {
				return Err(format!("unreachable: {}", page.name));
			}
			Ok(())
		}
		pub fn presentation(&self) -> Option<super::Presentation<'_>> {
			self.presentation
				.as_ref()
				.map(|(dark, size, tabular, symbols)| super::Presentation {
					dark: *dark,
					size: *size,
					tabular: *tabular,
					symbols,
				})
		}
		#[allow(dead_code)]
		pub fn encode(&self) -> String {
			let mut out = format!("UNAPP\t1\t{}\n", self.name);
			if let Some(p) = self.presentation() {
				writeln!(
					out,
					"@ui\t{}\t{}\t{}\t{}",
					if p.dark { "dark" } else { "light" },
					p.size,
					if p.tabular { "tabular" } else { "natural" },
					if p.symbols.is_empty() { "-" } else { p.symbols }
				)
				.unwrap();
			}
			for s in &self.pages {
				writeln!(out, "{}\t{}\t{}\t{}\t{}\t{}", s.name, s.window, s.page, s.width, s.height, s.title).unwrap();
			}
			for a in &self.actions {
				writeln!(
					out,
					">\t{}\t{}\t{}\t{}\t{}",
					self.pages[a.source].name,
					a.id,
					a.link,
					a.kind,
					a.target.map_or("-", |i| self.pages[i].name.as_str())
				)
				.unwrap();
			}
			out
		}

		pub(super) fn connected(&self, i: usize) -> Document {
			let p = &self.pages[i];
			let mut doc = p.document.clone();
			for a in self.actions.iter().filter(|a| a.source == i) {
				doc.nodes.iter_mut().find(|n| n.id == a.id).unwrap().wiring.destination = a.target.map_or_else(String::new, |j| {
					let q = &self.pages[j];
					if q.window == p.window {
						format!("page:{}", q.page)
					} else {
						format!("window:{}:{}", q.window, q.page)
					}
				});
			}

			doc
		}
		/// Stable, value-free ports. Dimensions, captions and sample records are not part of this interface.
		pub fn contract(&self, only: Option<&str>) -> String {
			let mut out = format!("UNPORTS\t1\t{}\n", self.name);
			for (i, p) in self.pages.iter().enumerate().filter(|(_, p)| only.is_none_or(|n| n == p.name)) {
				let m = &p.name;
				writeln!(out, "{m}#0\tsite\t{}:{}\t\t\t\t", p.window, p.page).unwrap();
				let doc = self.connected(i);
				for n in doc
					.nodes
					.iter()
					.filter(|n| !n.link.is_empty() && (n.kind != Kind::Group || n.link.starts_with("view:")))
				{
					let w = &n.wiring;
					writeln!(
						out,
						"{m}#{}\t{}\t{}\t{}\t{}\t{}\t{}",
						n.id,
						n.kind.tag(),
						n.link,
						w.member,
						w.item,
						w.watch,
						w.destination
					)
					.unwrap();
				}
			}
			out
		}
		pub fn compare_contract(&self, expected: &str, only: Option<&str>) -> Result<(), String> {
			use std::collections::BTreeMap;
			fn ports(s: &str, only: Option<&str>) -> Result<BTreeMap<String, Vec<String>>, String> {
				let mut map = BTreeMap::new();
				for line in s.lines().skip(1) {
					let mut fields = line.split('\t');
					let key = fields.next().ok_or("missing port")?;
					let (name, id) = key.split_once('#').ok_or("invalid port")?;
					let values: Vec<_> = fields.map(String::from).collect();
					if !ident(name) || id.parse::<u32>().is_err() || values.len() != 6 {
						return Err("invalid interface".into());
					}
					if only.is_none_or(|v| v == name) && map.insert(key.to_owned(), values).is_some() {
						return Err("duplicate port".into());
					}
				}
				Ok(map)
			}
			let now = self.contract(only);
			if expected.lines().next() != now.lines().next() {
				return Err("different project or interface version".into());
			}
			let mut old = ports(expected, only)?;
			let mut errors = vec![];
			for (key, values) in ports(&now, only)? {
				let Some(before) = old.remove(&key) else {
					errors.push(format!("{key} added"));
					continue;
				};
				for (i, role) in ["type", "binding", "member", "row type", "dependency", "destination"]
					.into_iter()
					.enumerate()
				{
					if values[i] != before[i] {
						errors.push(format!("{key} {role} changed"))
					}
				}
			}
			errors.extend(old.into_keys().map(|k| format!("{k} removed")));
			if errors.is_empty() { Ok(()) } else { Err(errors.join("\n")) }
		}
		pub(super) fn model_fields(model: &str) -> Result<std::collections::BTreeMap<&str, &str>, String> {
			let mut lines = model.lines();
			if lines.next() != Some("UNMODEL\t1") {
				return Err("invalid model header".into());
			}
			let mut fields = std::collections::BTreeMap::new();
			for (i, line) in lines.enumerate() {
				let err = || format!("invalid or duplicate model field at line {}", i + 2);
				let (path, ty) = line.split_once('\t').ok_or_else(err)?;
				let (owner, field) = path.split_once('.').ok_or_else(err)?;
				if !ident(owner)
					|| !ident(field)
					|| !matches!(ty, "bool" | "i64" | "Option<u32>" | "String")
					|| fields.insert(path, ty).is_some()
				{
					return Err(err());
				}
			}
			Ok(fields)
		}
		pub(super) fn candidates(doc: &Document, id: u32, fields: &std::collections::BTreeMap<&str, &str>) -> Vec<String> {
			let n = doc.get(id);
			let Some((owner, _)) = n.wiring.member.split_once('.') else {
				return vec![];
			};
			let Some((_, ty)) = super::model_type(n.kind.tag()) else {
				return vec![];
			};
			if fields.get(n.wiring.member.as_str()) == Some(&ty) {
				return vec![];
			}
			fields
				.iter()
				.filter(|(path, kind)| {
					**kind == ty
						&& path.split_once('.').is_some_and(|(o, _)| o == owner)
						&& !doc.nodes.iter().any(|p| p.wiring.member == **path)
				})
				.map(|(key, _)| key.to_string())
				.collect()
		}
		/// Compare projected product fields only. Unbound model members are allowed.
		pub fn check_model(&self, model: &str, only: Option<&str>) -> Result<(), String> {
			let fields = Self::model_fields(model)?;
			let mut errors = Vec::new();
			let mut found = false;
			for p in self.pages.iter().filter(|p| only.is_none_or(|s| p.name == s)) {
				found = true;
				for n in p.document.nodes.iter().filter(|n| !n.wiring.member.is_empty()) {
					let path = n.wiring.member.as_str();
					let (_, need) = super::model_type(n.kind.tag()).ok_or("invalid binding")?;
					let actual = fields.get(path).copied().unwrap_or("missing");
					if actual != need {
						let choices = Self::candidates(&p.document, n.id, &fields);
						let hint = if choices.is_empty() {
							String::new()
						} else {
							format!(" → {}", choices.iter().take(4).cloned().collect::<Vec<_>>().join(", "))
						};
						errors.push(format!("{}#{} {path}: expected {need}, found {actual}{hint}", p.name, n.id))
					}
				}
			}
			if !found {
				return Err("unknown component".into());
			}
			if errors.is_empty() { Ok(()) } else { Err(errors.join("\n")) }
		}
		pub fn component(&self, module: &str) -> Result<String, String> {
			let i = self.pages.iter().position(|p| p.name == module).ok_or("unknown component")?;
			let p = &self.pages[i];
			Ok(format!(
				"pub const SITE:(u32,u32)=({},{});\n{}\npub fn screen()->unuit_field::native::Result<unuit_field::native::shell::screen::Screen>{{unuit_field::native::shell::screen::Screen::new(GROUPS,ROW_GROW,LINKS,build())}}",
				p.window,
				p.page,
				self.connected(i).source()
			))
		}
		pub fn rust(&self) -> Result<String, String> {
			self.render(None)
		}
		pub fn render(&self, live: Option<&Path>) -> Result<String, String> {
			self.check()?;
			let mut out = String::from("// Generated UI application. Product logic lives in the parent module.\n");
			out.push_str(&self.repeats);
			let mut windows = vec![];
			let mut deps = String::new();
			let mut body = String::new();
			for (i, p) in self.pages.iter().enumerate() {
				let doc = self.connected(i);
				let m = &p.name;
				let w = p.window;
				let id = p.page;
				let h = p.height;
				writeln!(
					out,
					"#[allow(dead_code)] mod {m}{{\n pub const SITE:(u32,u32)=({w},{id});\n{}\n}}",
					doc.source()
				)
				.unwrap();
				if doc.nodes.iter().any(|n| !n.wiring.watch.is_empty()) {
					writeln!(deps, "({w},{id})=>super::{m}::dependencies(output),").unwrap();
				}
				let suffix = if live.is_some() {
					format!(".with_design({:?})?", doc.encode(super::MAX_ID))
				} else {
					String::new()
				};
				let screen =
					format!("{{use super::{m} as page; Screen::new(page::GROUPS,page::ROW_GROW,page::LINKS,page::build())?{suffix}}}");
				if !windows.contains(&w) {
					windows.push(w);
					writeln!(
						body,
						"let mut options=Options::new({:?},{}); if let Some(p)=presentation(){{options.background=p.background();options.style=p.style();}} configure({w},&mut options); let w{w}=Window::new({w},options,{id},{h}.,{screen});",
						p.title, p.width
					)
					.unwrap();
				} else {
					writeln!(body, "let w{w}=w{w}.page({id},{h}.,{screen});").unwrap();
				}
			}
			write!(body, "Ok(Session::new(w{})", windows[0]).unwrap();
			for w in &windows[1..] {
				write!(body, ".window(w{w})").unwrap();
			}
			body.push(')');
			let mut variants = String::new();
			let mut dispatch = String::new();
			for a in &self.actions {
				let s = &self.pages[a.source];
				let w = s.window;
				let p = s.page;
				let id = a.id;
				let tag = format!("{}_{}", s.name, id);
				let (ty, arg, val) = match a.kind {
					"flag" => ("(bool)", "Some(Value::Flag(x))", "(x)"),
					"number" => ("(i64)", "Some(Value::Number(x))", "(x)"),
					"row" => ("(u32)", "Some(Value::Row(x))", "(x)"),
					_ => ("", "None", ""),
				};
				let to = if a.target.is_some() {
					format!("super::{}::destination({id})", s.name)
				} else {
					"None".into()
				};
				let command = a.link.split('@').next().unwrap();
				writeln!(variants, "/// {} / {}\n{tag}{ty},", s.name, a.link).unwrap();
				writeln!(dispatch, "(({w},{p}),{id},{command:?},{arg})=>(Command::{tag}{val},{to}),").unwrap();
			}
			writeln!(out, "mod {} {{", self.name).unwrap();
			let look = self.presentation().map_or_else(
				|| "None".to_owned(),
				|p| {
					format!(
						"Some(unuit_field::standard::Presentation{{dark:{},size:{},tabular:{},symbols:{:?}}})",
						p.dark, p.size, p.tabular, p.symbols
					)
				},
			);
			writeln!(
				out,
				"pub fn presentation()->Option<unuit_field::standard::Presentation<'static>>{{{look}}}"
			)
			.unwrap();
			out.push_str("use unuit_field::{native::{Options,Result,shell::{ReplyTo,screen::*}},software::Canvas};\n");
			writeln!(
				out,
				"#[allow(non_camel_case_types)] pub enum Command{{{variants}}}
 pub fn session(mut configure:impl FnMut(u32,&mut Options<u32>))->Result<Session>{{{body}}}
 pub fn dependencies(site:Site,output:Dependency)->&'static [&'static str]{{let _=output;match site{{{deps}_=>&[]}}}}
 pub fn resolve(site:Site,id:u32,name:&str,target:Option<Value>)->Result<(Command,Option<Destination>)>{{
 Ok(match (site,id,name,target){{{dispatch}_=>return Err(\"unknown command or invalid payload\".into())}})}}"
			)
			.unwrap();
			out.push_str(
				r#"
 pub trait Product:Application{
 fn command(&mut self,command:Command,to:Option<Destination>,ui:&mut Ui<'_>,reply:ReplyTo<u32,Self::Message>)->Result<()>;
 }
 struct Runtime<A>(A);
 impl<A:Product> Application for Runtime<A>{
 type Message=A::Message;
 fn fonts(&self)->Result<unuit_field::software::Fonts>{self.0.project_fonts(presentation())}
 const DIFFERENTIAL:bool=A::DIFFERENTIAL;
 const TRACK_VIEWS:bool=A::TRACK_VIEWS;
 fn read(&self,s:Site,k:&str)->Option<Data<'_>>{self.0.read(s,k)}
 fn write(&mut self,s:Site,k:&str,v:Data<'_>)->Result<()>{self.0.write(s,k,v)}
 fn allow_preview_navigation(&self,s:Site,id:u32,to:Destination)->bool{self.0.allow_preview_navigation(s,id,to)}
 fn command_enabled(&self,s:Site,i:u32,n:&str)->Option<bool>{self.0.command_enabled(s,i,n)}
 fn view_revision(&self,s:Site,k:&str)->u64{self.0.view_revision(s,k)}
 fn dependencies(s:Site,d:Dependency)->&'static [&'static str]{A::dependencies(s,d)}
 fn declared_dependencies(s:Site,d:Dependency)->&'static [&'static str]{dependencies(s,d)}
 fn probe(&self,v:&View,x:f32,y:f32)->Option<Probe>{self.0.probe(v,x,y)}
 fn sample(&mut self,v:&View,x:f32,y:f32,b:bool)->bool{self.0.sample(v,x,y,b)}
 fn sample_message(&mut self,v:&View,x:f32,y:f32,b:bool)->(bool,Option<Self::Message>){self.0.sample_message(v,x,y,b)}
 fn paint(&self,v:&View,c:&mut Canvas<'_>)->Result<bool>{self.0.paint(v,c)}
 fn event(&mut self,e:Event<Self::Message>,ui:&mut Ui<'_>,reply:ReplyTo<u32,Self::Message>)->Result<()>{
 if let Event::Command{id,name,target}=e{
 let (cmd,to)=resolve(ui.site(),id,name,target)?;
 self.0.command(cmd,to,ui,reply)
 }else{self.0.event(e,ui,reply)}
 }
 }
 #[allow(dead_code)]
 pub fn view_preview<A:Application>(fixture:A)->Result<ViewPreview<A>>{ViewPreview::new(fixture,presentation())}
 #[allow(dead_code)]
 pub fn start<A:Product>(app:A)->Result<A>{run(app,|_,_|{})}
 pub fn run<A:Product>(app:A,configure:impl FnMut(u32,&mut Options<u32>))->Result<A>{
 Ok(session(configure)?.run(Runtime(app))?.0)
 }
 }
"#,
			);
			Ok(out)
		}
	}
}

#[cfg(test)]
mod project_checks {
	use super::project::Project;
	#[test]
	fn checked_routes_and_stable_identity() {
		let root = std::env::temp_dir().join(format!(
			"unuit-graph-{}-{}",
			std::process::id(),
			std::time::SystemTime::now()
				.duration_since(std::time::UNIX_EPOCH)
				.unwrap()
				.as_nanos()
		));
		std::fs::create_dir(&root).unwrap();
		let p = root.join("app.unapp");
		for name in ["first", "second"] {
			std::fs::write(
				root.join(format!("{name}.unui")),
				"UNUIT\t3\t3\t2\n1\t0\tgroup\t1\t1\t0\t8\t0\t1\t\t0\tRoot\n2\t1\taction\t1\t1\t0\t8\t0\t1\tgo\t0\tGo\n",
			)
			.unwrap();
		}
		let s = "UNAPP\t1\tapp\nfirst\t1\t1\t400\t300\tTest\nsecond\t2\t1\t400\t300\tTest\n>\tfirst\t2\tgo\tnone\tsecond\n>\tsecond\t2\tgo\tnone\t-\n";
		let compile = |text: &str| {
			std::fs::write(&p, text).unwrap();
			Project::load(&p, false).and_then(|a| a.rust())
		};
		let rust = compile(s).unwrap();
		let styled = s.replace("first\t1\t1", "@ui\tdark\t16\ttabular\t🌙\nfirst\t1\t1");
		assert!(compile(&styled).unwrap().contains("dark:true,size:16,tabular:true"));
		assert_eq!(Project::load(&p, false).unwrap().encode(), styled);
		for bad in [
			"@ui\tbad\t16\tnatural\t",
			"@ui\tlight\t256\tnatural\t",
			"@ui\tdark\t15\tbad\t",
			"@ui\tlight\t12\tnatural\t\n@ui\tdark\t12\tnatural\t",
		] {
			assert!(compile(&s.replace("first\t1\t1", &format!("{bad}\nfirst\t1\t1"))).is_err());
		}
		compile(s).unwrap();
		let parts = "UNPARTS|1
part|Pair|1|$title|$cols|8|130|
slot|Pair|2|text|$name|
slot|Pair|3|check|保持|
part|Box|1|編集|1|8|0|split-y
nest|Box|Pair|10|title=A|cols=$width|name=左
nest|Box|Pair|20|title=B|cols=2|name=右
place|first|0|Box|100|width=2
place|first|0|Box|200|width=1
bind|second|0|Pair|0|title=bad|cols=1|name=未使用
";
		let expand = |src: &str| super::parts::compose(&p, src, false);
		assert!(expand(parts).is_err());
		let ok = parts.split("bind|").next().unwrap();
		let each = format!("{ok}each|first|111|pair|112:title:on:write,113:on:*:toggle");
		let generated = expand(&each).unwrap().rust().unwrap();
		assert!(generated.contains("mod repeat_pair") && generated.contains("local_checked(row.key(),113)"));
		for bad in [
			each.replace(":on:write", ":missing:write"),
			each.replace("113:on:*", "113:on:title"),
			each.replace("toggle", "write"),
			each.replace("113:on", "112:on"),
			each.replace("|pair|", "|type|"),
		] {
			assert!(expand(&bad).is_err());
		}
		assert!(expand(&each.replace(":on:write", ":@2+:write")).is_ok());
		let g = expand(ok).unwrap();
		let d = &g.pages[0].document;
		assert_eq!(g.origins[&("first".into(), 112)], 1);
		assert_eq!(g.origins[&("first".into(), 222)], 1);
		assert_eq!(d.get(112).input_label, "左");
		assert_eq!(d.get(222).input_label, "右");
		assert_eq!(d.get(111).value, 2);
		assert_eq!(d.get(211).value, 1);
		assert_eq!(d.get(111).group, 101);
		assert!(g.rust().unwrap().contains("編集"));
		let reordered = ok.replace(
			"Box|100|width=2\nplace|first|0|Box|200|width=1",
			"Box|200|width=1\nplace|first|0|Box|100|width=2",
		);
		assert_ne!(reordered, ok);
		assert_eq!(expand(&reordered).unwrap().pages[0].document.get(112), d.get(112));
		for bad in [
			ok.replace("width=1", "width=x"),
			ok.replace("$title", "$cols"),
			ok.replace("title=A", "title=$width"),
			ok.replace("width=2", "missing=2"),
			ok.replace("|200|", "|100|"),
			ok.replace("nest|Box|Pair", "nest|Box|Box"),
			ok.replace("|100|", "|999999999|"),
			ok.replace("|width=2", "|width=2|width=3"),
		] {
			assert!(expand(&bad).is_err());
		}

		let g = Project::load(&p, false).unwrap();
		let baseline = g.contract(None);
		assert!(g.check_model("UNMODEL\t1\nExtra.value\tString", None).is_ok());
		assert!(g.check_model("UNMODEL\t1\nExtra.value\tString\nExtra.value\ti64", None).is_err());
		assert!(g.check_model("UNMODEL\t1\nExtra.value\tbool", Some("absent")).is_err());
		assert!(!baseline.contains("Root") && !baseline.contains("Test"));
		let changed = baseline.replace("second#2\taction", "second#2\tprimary");
		assert_eq!(g.compare_contract(&changed, None).unwrap_err(), "second#2 type changed");
		assert!(g.compare_contract(&changed, Some("first")).is_ok());
		let component = g.component("first").unwrap();
		assert!(component.contains("pub fn screen()") && component.contains("Window((2,1))") && !component.contains("mod second"));
		assert!(g.component("missing").is_err());
		assert!(!rust.contains(".with_design("));
		assert!(g.render(Some(&p)).unwrap().contains(".with_design("));
		assert!(rust.contains("Window((2,1))") && rust.contains("second_2"));
		let single = compile(&s.replace("second\t2\t1", "second\t1\t2")).unwrap();
		assert!(single.contains("Page(2)") && single.contains("second_2"));
		for (from, to) in [
			("second\t2\t1", "second\t1\t1"),
			("go\tnone", "go\trow"),
			("none\tsecond", "none\t-"),
			("none\tsecond", "none\tmissing"),
			(">\tsecond\t2\tgo\tnone\t-\n", ""),
			("first\t1\t1", "../first\t1\t1"),
		] {
			assert!(compile(&s.replace(from, to)).is_err());
		}
		for name in ["first.unui", "second.unui", "app.unapp"] {
			std::fs::remove_file(root.join(name)).unwrap()
		}
		std::fs::remove_dir(root).unwrap();
	}
}
