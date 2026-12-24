//! Generate once into a product-owned directory. Normal builds regenerate
//! only OUT_DIR. Later scaffolds are reviewable, never merged by markers.
use super::*;
use std::{collections::BTreeMap, fs, path::Path};

fn product(g: &project::Project) -> native::Result<String> {
	let mut models = BTreeMap::<&str, BTreeMap<&str, (&str, String)>>::new();
	let mut rows = BTreeMap::new();
	let mut read = String::new();
	let mut write = String::new();
	for p in &g.pages {
		let mut model = None;
		for n in &p.document.nodes {
			if !n.wiring.item.is_empty() {
				let tree = n.tree_data();
				if rows.insert(&n.wiring.item, tree).is_some_and(|v| v != tree) {
					return Err("mixed table/tree type".into());
				}
			}
			if let Some((ty, key)) = n.wiring.member.split_once('.') {
				model = Some(ty);
				let (_, field) = model_type(n.kind.tag()).ok_or("invalid model field")?;
				let default = match field {
					"bool" => (n.value != 0).to_string(),
					"i64" => n.value.to_string(),
					"String" => "String::new()".into(),
					_ => "None".into(),
				};
				let fields = models.entry(ty).or_default();
				if fields.get(key).is_some_and(|v| v.0 != field) {
					return Err(format!("inconsistent model member {ty}.{key}").into());
				}
				fields.entry(key).or_insert((field, default));
			}
		}
		if let Some(ty) = model {
			let page = &p.name;
			writeln!(read, "{page}::SITE=>{page}::read(&self.model_{ty},key),")?;
			writeln!(write, "{page}::SITE=>{page}::write(&mut self.model_{ty},key,v),")?;
		}
	}
	let mut out = String::from("#![allow(dead_code,non_snake_case)]\nuse unuit_shell::{Result, Options,shell::{screen::*,ReplyTo}};\n");
	let app = &g.name;
	writeln!(out, "include!(concat!(env!(\"OUT_DIR\"),\"/{app}.rs\"));")?;
	for (item, tree) in rows {
		if models.contains_key(item.as_str()) {
			return Err("model and row type collide".into());
		}
		let (kind, method, ty) = if tree {
			("TreeRow", "node", "Node")
		} else {
			("TableRow", "record", "Record")
		};
		writeln!(
			out,
			"struct {item}(unuit_ui::{ty}<u32>);\nimpl {kind} for {item}{{fn {method}(&self)->unuit_ui::{ty}<u32>{{self.0.clone()}}}}"
		)?;
	}
	let mut root = String::new();
	for (ty, fields) in models {
		writeln!(root, "model_{ty}:{ty},")?;
		writeln!(out, "struct {ty}{{")?;
		for (key, (field, _)) in &fields {
			writeln!(out, "{key}:{field},")?;
		}
		writeln!(out, "}}\nimpl Default for {ty}{{fn default()->Self{{Self{{")?;
		for (key, (_, value)) in fields {
			writeln!(out, "{key}:{value},")?;
		}
		out.push_str("}}}\n");
	}
	let mut handlers = String::new();
	let mut enabled = String::new();
	for a in &g.actions {
		let page = &g.pages[a.source].name;
		let id = a.id;
		let arg = if a.kind == "none" { "" } else { "(_value)" };
		writeln!(handlers, "// {}\n{app}::Command::{page}_{id}{arg}=>", a.link)?;
		if a.target.is_some() {
			handlers.push_str("match to { Some(Destination::Page(p))=>ui.push(p),Some(Destination::Window((w,_)))=>ui.open(w),None=>return Err(\"missing route\".into()) },\n")
		} else {
			writeln!(enabled, "({page}::SITE,{id})=>Some(false),")?;
			writeln!(handlers, "return Err(\"{page} #{id} requires a product handler\".into()),")?;
		}
	}
	writeln!(
		out,
		r#"
#[derive(Default)] struct ProductState{{{root}}}
fn configure(_id:u32,_options:&mut Options<u32>){{}}
fn product()->Result<ProductState>{{Ok(ProductState::default())}}
impl Application for ProductState{{
 type Message=();
 fn read(&self,site:Site,key:&str)->Option<Data<'_>>{{let _=key; match site{{{read}_=>None}}}}
 fn write(&mut self,site:Site,key:&str,v:Data<'_>)->Result<()>{{let _=(key,v);match site{{{write}_=>Err("unknown binding".into())}}}}
 fn event(&mut self,e:Event<()>,ui:&mut Ui<'_>,_:ReplyTo<u32,()>)->Result<()>{{match e{{Event::CloseRequested=>ui.close(), Event::Escape=>ui.back(),_=>()}} Ok(())}}
 fn command_enabled(&self,s:Site,i:u32,_:&str)->Option<bool>{{match(s,i){{{enabled}_=>None}}}}
}}
impl {app}::Product for ProductState{{
 #[allow(unreachable_code)]
 fn command(&mut self,c:{app}::Command,to:Option<Destination>,ui:&mut Ui<'_>,_:ReplyTo<u32,()>)->Result<()>{{
 let _=(&ui,to); match c{{{handlers}}} Ok(())
 }}
}}"#
	)?;
	Ok(out)
}
pub(super) fn create(path: &Path, s: &str) -> native::Result<()> {
	let mut f = fs::File::create_new(path)?;
	f.write_all(s.as_bytes())?;
	f.sync_all()?;
	Ok(())
}
pub(super) fn generate(input: &Path, dir: &Path) -> native::Result<()> {
	let path = input.canonicalize()?;
	let g = project::Project::load(&path, false)?;
	g.check()?;
	let code = product(&g)?;
	let source = path.to_str().ok_or("non UTF-8 path")?;
	let cargo = manifest()?;
	let build = format!("fn main(){{unuit_workbench::codegen::generate_binary({source:?}).unwrap()}}\n");
	if dir.exists() {
		for (file, expected) in [("Cargo.toml", &cargo), ("build.rs", &build)] {
			if fs::read_to_string(dir.join(file))? != *expected {
				return Err("project or build script changed; choose a fresh directory".into());
			}
		}
		if fs::read_to_string(dir.join("product.rs"))? != code {
			println!("{}", document::save(dir, ".suggested.rs", &code)?.display())
		}
	} else {
		fs::create_dir(dir)?;
		create(&dir.join("product.rs"), &code)?;
		create(&dir.join("build.rs"), &build)?;
		create(&dir.join("Cargo.toml"), &cargo)?;
	}
	Ok(())
}
fn manifest() -> native::Result<String> {
	let shell_dir = Path::new(env!("CARGO_MANIFEST_DIR")).canonicalize()?;
	let adapters_dir = shell_dir.parent().ok_or("missing adapters directory")?;
	let norm =
		|p: &Path| -> native::Result<String> { Ok(p.to_str().ok_or("non UTF-8 path")?.trim_start_matches(r"\\?\").replace('\\', "/")) };
	let shell = norm(&shell_dir)?;
	let ui = norm(&adapters_dir.join("unuit-ui"))?;
	let workbench = norm(&adapters_dir.join("unuit-workbench"))?;
	let cargo = format!(
		r#"[workspace]

[package]
name="workbench-application"
version="0.1.0"
edition="2024"
publish=false
[[bin]]
name="app"
path="product.rs"
[dependencies]
unuit-shell={{path={shell:?},features=["desktop"]}}
unuit-ui={{path={ui:?},features=["forms","data"]}}
[build-dependencies]
unuit-workbench={{path={workbench:?},features=["data"]}}
"#
	);
	Ok(cargo)
}
/// One standalone Cargo package. The design is relative to the package and
/// build.rs only writes OUT_DIR. The application owns its handwritten hooks.
pub(super) fn starter(dir: &Path) -> native::Result<()> {
	let cargo = manifest()? + "\n[features]\nworkbench=[\"unuit-shell/live\"]\n";
	fs::create_dir(dir)?;
	create(
		&dir.join("home.unui"),
		"UNUIT\t3\t5\t4\n1\t0\tgroup\t1\t1\t0\t8\t0\t1\t\t0\tSettings\n2\t1\tcheck\t1\t1\t0\t8\t0\t1\tenabled\t0\tHighlight waveform\n3\t1\tprimary\t1\t1\t0\t8\t0\t1\tfinish\t0\tClose\n4\t0\tgroup\t1\t1\t0\t8\t0\t1\tview:enabled\t0\tWaveform   /   Click to toggle\n",
	)?;
	let path = dir.join("viewer.unapp");
	create(
		&path,
		"UNAPP\t1\tviewer\n@ui\tdark\t15\tnatural\t-\nhome\t1\t1\t640\t344\tViewer\n>\thome\t3\tfinish\tnone\t-\n",
	)?;
	project::Project::load(&path, false)?.check()?;
	create(
		&dir.join("build.rs"),
		r#"fn main() {
    if std::env::var_os("CARGO_FEATURE_WORKBENCH").is_some() {
        unuit_workbench::codegen::generate_live_application("viewer.unapp").unwrap();
    } else {
        unuit_workbench::codegen::generate_application("viewer.unapp").unwrap();
    }
}
"#,
	)?;
	create(
		&dir.join("product.rs"),
		r#"use unuit_shell::{Result, shell::{ReplyTo, screen::*}};
use unuit_ui::{software::Canvas, standard::Surface};
include!(concat!(env!("OUT_DIR"), "/viewer.rs"));

#[derive(Default)]
struct Viewer {
    #[cfg(feature = "workbench")]
    editor: Option<Box<dev::Editor>>,
}
enum Message {
    Toggle(bool),
    #[cfg(feature = "workbench")]
    EditorRequest,
}
#[cfg(feature = "workbench")]
mod dev;
impl Application for Viewer {
    type Message = Message;
    const TRACK_VIEWS: bool = true;
    fn sample_message(&mut self, v: &View, _: f32, _: f32, press: bool) -> (bool, Option<Message>) {
        let toggle = press && v.key == "enabled";
        (false, toggle.then_some(Message::Toggle(v.value != Some(Value::Flag(true)))))
    }
    fn event(&mut self, e: Event<Message>, ui: &mut Ui<'_>, _reply: ReplyTo<u32, Message>) -> Result<()> {
        match e {
            Event::Message(Message::Toggle(on)) => { ui.set_flag("enabled", on)?; }
            #[cfg(feature = "workbench")]
            Event::Opened if self.editor.is_none() => self.editor = dev::open(ui, _reply)?,
            #[cfg(feature = "workbench")]
            Event::Message(Message::EditorRequest) => {
                if let Some(editor) = self.editor.as_mut() { editor.update(ui)?; }
            }
            Event::CloseRequested => ui.close(),
            _ => {}
        }
        Ok(())
    }
    fn paint(&self, view: &View, canvas: &mut Canvas<'_>) -> Result<bool> {
        if view.key != "enabled" { return Ok(false); }
        let on = view.value == Some(Value::Flag(true));
        let b = view.bounds;
        let ink = if on { 0x8dd9cd } else { 0x647892 };
        canvas.rect(b, 0., 0x11151d, 0.);
        let count = ((b.w / 8.) as usize).clamp(5, 161) | 1;
        let step = b.w / count as f32;
        for i in 0..count {
            let t = (i as f32 + 0.5) / count as f32;
            let envelope = (t * std::f32::consts::PI).sin();
            let h = b.h * (0.08 + envelope * (0.34 + 0.21 * (t * 39.).sin() + 0.17 * (t * 113.).cos()));
            canvas.rect(b.local(step * (i as f32 + 0.2), (b.h - h) * 0.5, step * 0.6, h), 2., ink, 0.);
        }
        Ok(true)
    }
}
impl viewer::Product for Viewer {
    fn command(&mut self, cmd: viewer::Command, _: Option<Destination>, ui: &mut Ui<'_>, _: ReplyTo<u32, Message>) -> Result<()> {
        match cmd { viewer::Command::home_3 => ui.close() }
        Ok(())
    }
}
#[test]
fn isolated_preview() -> Result<()> {
    let mut preview = viewer::view_preview(Viewer::default())?;
    assert!(View::from_links(home::SITE, 4, home::LINKS, [80., 40.], Some(Value::Row(1))).is_err());
    let mut view = View::from_links(home::SITE, 4, home::LINKS, [80., 40.], Some(Value::Flag(false)))?;
    let mut pixels = vec![0; 120 * 60];
    assert!(preview.paint(&view, 120, &mut pixels, 1.5)?);
    assert_eq!(pixels[30 * 120 + 60], 0x647892);
    assert!(preview.sample(&view, 80., 20., true).1.is_none());
    assert!(matches!(preview.sample(&view, 40., 20., true).1, Some(Message::Toggle(true))));
    view.value = Some(Value::Flag(true));
    assert!(preview.paint(&view, 120, &mut pixels, 1.5)?);
    assert_eq!(pixels[30 * 120 + 60], 0x8dd9cd);
    Ok(())
}
fn main() -> Result<()> {
    viewer::start(Viewer::default())?;
    Ok(())
}
"#,
	)?;
	create(
		&dir.join("dev.rs"),
		r#"//! Development only. Use --workbench followed by a trusted executable path.
use super::*;
pub struct Editor {
    link: ProjectLink,
    preview: ViewPreview<Viewer>,
}
pub fn open(ui: &mut Ui<'_>, reply: ReplyTo<u32, Message>) -> Result<Option<Box<Editor>>> {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new("--workbench")) { return Ok(None); }
    let exe = args.next().ok_or("missing Workbench executable")?;
    if !std::path::Path::new(&exe).is_absolute() { return Err("use an absolute Workbench path".into()); }
    let manifest = concat!(env!("CARGO_MANIFEST_DIR"), "/viewer.unapp");
    let preview = viewer::view_preview(Viewer::default())?;
    let link = ProjectLink::open(ui, exe, manifest, move || reply.post(Message::EditorRequest))?;
    Ok(Some(Box::new(Editor { link, preview })))
}
impl Editor {
    pub fn update(&mut self, ui: &mut Ui<'_>) -> Result<()> {
        self.link.stage_fixture(ui, true, &mut self.preview, |v| {
            (v.site == home::SITE && v.id == 4 && v.key == "enabled")
                .then_some(Value::Flag(true))
        })?;
        Ok(())
    }
}
"#,
	)?;
	create(&dir.join("Cargo.toml"), &cargo)?;
	println!("{}", path.display());
	Ok(())
}
