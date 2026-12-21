//! Host rectangles, independent of the host's rendering backend and event loop.
use super::{
	geometry::{Map, Slot},
	*,
};
use dock_ui::Phase;
use std::{cell::Cell, path::PathBuf};
use unuit_field::Action;
#[derive(Clone, Copy, PartialEq)]
struct Frame {
	canvas: Bounds,
	scale: f32,
	delta: [f32; 2],
}
impl Frame {
	fn new(b: Bounds, map: &Map, minimum: bool) -> Self {
		let [w, h] = if minimum { map.min } else { map.base };
		let scale = ((b.w - 24.) / w).min((b.h - 132.) / h).max(0.001);
		let canvas = b.local((b.w - w * scale) / 2., 86. + (b.h - 132. - h * scale) / 2., w * scale, h * scale);
		Self {
			canvas,
			scale,
			delta: [w - map.base[0], h - map.base[1]],
		}
	}
	fn rect(self, s: Slot) -> Bounds {
		let r = s.resolve(self.delta[0], self.delta[1]);
		let z = self.scale;
		self.canvas.local(r.x * z, r.y * z, r.w * z, r.h * z)
	}
}
struct Drag {
	frame: Frame,
	start: (f32, f32),
	resize: bool,
	original: Slot,
}
struct EditorState {
	doc: Document,
	background: Option<Vec<u32>>,
	map: Map,
	dir: PathBuf,
	frame: Cell<Option<Frame>>,
	minimum: bool,
	selected: usize,
	drag: Option<Drag>,
	undo: Vec<(usize, Slot)>,
	redo: Vec<(usize, Slot)>,
	revision: u64,
	status: String,
}
impl EditorState {
	fn cancel(&mut self) {
		if let Some(d) = self.drag.take() {
			self.map.slots[self.selected] = d.original
		}
	}
	fn finish(&mut self, old: Slot) {
		if let Err(msg) = self.map.validate() {
			self.map.slots[self.selected] = old;
			self.status = msg;
		} else if self.map.slots[self.selected] != old {
			if self.undo.len() == 128 {
				self.undo.remove(0);
			}
			self.undo.push((self.selected, old));
			self.redo.clear();
			self.status = "未保存".into();
		}
	}
	fn pointer(&mut self, phase: Phase, at: Option<(f32, f32)>) -> bool {
		if phase == Phase::Cancel || at.is_none() {
			let active = self.drag.is_some();
			self.cancel();
			self.revision += 1;
			return active;
		}
		let Some(frame) = self.frame.get() else { return false };
		let (x, y) = at.unwrap();
		if phase == Phase::Press {
			self.cancel();
			let Some(i) = self.map.slots.iter().position(|&s| frame.rect(s).contains(x, y)) else {
				return false;
			};
			self.selected = i;
			let original = self.map.slots[i];
			let r = frame.rect(original);
			self.drag = Some(Drag {
				frame,
				start: (x, y),
				original,
				resize: x >= r.right() - 12f32.min(r.w / 2.) && y >= r.bottom() - 12f32.min(r.h / 2.),
			});
		} else {
			let Some(d) = &self.drag else { return false };
			if frame != d.frame {
				self.cancel();
				self.revision += 1;
				return true;
			}
			let dx = ((x - d.start.0) / frame.scale).round();
			let dy = ((y - d.start.1) / frame.scale).round();
			let original = d.original;
			let mut r = original.rect;
			if d.resize {
				r.w = (r.w + dx).max(1.);
				r.h = (r.h + dy).max(1.)
			} else {
				r.x += dx;
				r.y += dy
			}
			self.map.slots[self.selected].rect = r;
			if phase == Phase::Release {
				self.drag = None;
				self.finish(original)
			}
		}
		self.revision += 1;
		true
	}
	fn command(&mut self, id: Id) -> native::Result<()> {
		self.cancel();
		let i = self.selected;
		let mut slot = self.map.slots[i];
		match id {
			1 => {
				self.map.validate()?;
				let path = document::save(&self.dir, ".unrect", &self.map.encode(&self.doc))?;
				self.status = format!("保存   {}", path.file_name().unwrap().to_string_lossy());
			}
			2 | 3 => {
				let (from, to) = if id == 2 {
					(&mut self.undo, &mut self.redo)
				} else {
					(&mut self.redo, &mut self.undo)
				};
				if let Some((j, v)) = from.pop() {
					self.selected = j;
					to.push((j, self.map.slots[j]));
					self.map.slots[j] = v;
					self.status = "未保存".into();
				}
			}
			4 => {
				self.minimum = !self.minimum;
				self.frame.set(None)
			}
			5 => self.selected = (i + 1) % self.map.slots.len(),
			6 | 7 => {
				if id == 6 {
					slot.anchor[0] = match slot.anchor[0] {
						b'L' => b'R',
						b'R' => b'X',
						b'X' => b'C',
						_ => b'L',
					}
				} else {
					slot.anchor[1] = match slot.anchor[1] {
						b'T' => b'B',
						b'B' => b'Y',
						b'Y' => b'C',
						_ => b'T',
					}
				}
				let old = self.map.slots[i];
				self.map.slots[i] = slot;
				self.finish(old)
			}
			_ => {}
		}
		Ok(())
	}
}
fn layout(m: &EditorState, b: Bounds) -> Layout<Id> {
	Layout::new(
		b.local(0., 0., 198., b.h),
		0,
		[Layer::new(1, b.local(212., 0., b.w - 212., b.h), m.revision)],
	)
}
fn draw(m: &EditorState, l: Layer<Id>, c: &mut Canvas<'_>) -> native::Result<()> {
	let b = l.bounds;
	let f = Frame::new(b, &m.map, m.minimum);
	m.frame.set(Some(f));
	let current = m.map.slots[m.selected];
	let r = current.resolve(f.delta[0], f.delta[1]);
	let invalid = m.map.validate().err();
	let color = if invalid.is_some() { 0xff8377 } else { GOLD };
	let mode = if m.minimum { "MIN" } else { "BASE" };
	text(
		c,
		b.local(12., 3., b.w - 24., 30.),
		&format!(
			"LAYOUT   /   {mode}    {} × {} DIP       #{}    {}",
			(f.canvas.w / f.scale).round(),
			(f.canvas.h / f.scale).round(),
			current.id,
			m.doc.get(current.id).label
		),
		18.,
		SEA,
	);
	text(
		c,
		b.local(12., 38., b.w - 24., 30.),
		&format!(
			"X {}     Y {}      W {}     H {}       {}{}      /     {}",
			r.x,
			r.y,
			r.w,
			r.h,
			current.anchor[0] as char,
			current.anchor[1] as char,
			invalid.as_deref().unwrap_or(&m.status)
		),
		15.,
		color,
	);
	c.rect(f.canvas, 3., CARD, 0.);
	c.clipped(f.canvas, |c| {
		if let Some(pixels) = m.background.as_ref().filter(|_| !m.minimum) {
			let [w, h] = m.map.base.map(|v| v as usize);
			let image = unuit_field::software::Rgb::new(pixels, w, h, w).expect("validated reference frame");
			c.blit(image, f.canvas, 210).expect("fitted canvas");
		} else {
			for n in 1..4 {
				c.rect(f.canvas.local(n as f32 * f.canvas.w / 4., 0., 1., f.canvas.h), 0., 0x233751, 0.);
				c.rect(f.canvas.local(0., n as f32 * f.canvas.h / 4., f.canvas.w, 1.), 0., 0x233751, 0.);
			}
		}
		let mut boxes = Vec::new();
		for &slot in &m.map.slots {
			let rect = f.rect(slot);
			boxes.push((slot.id, rect));
			if rect.w < 1. || rect.h < 1. {
				continue;
			}
			let selected = slot.id == current.id;
			c.rect(rect, 4., if selected { 0x44382c } else { 0x263d59 }, 0.);
			c.rect(rect, 4., if selected { color } else { DIM }, 1.);
			if rect.w > 25. && rect.h > 12. {
				text(
					c,
					rect.local(6., 0., rect.w - 20., rect.h),
					&m.doc.get(slot.id).label,
					13f32.min(rect.h - 1.),
					TEXT,
				);
			}
			let grip = 10f32.min(rect.h / 2.).min(rect.w / 2.);
			c.rect(
				rect.local(rect.w - grip, rect.h - grip, grip, grip),
				1.,
				if selected { color } else { SEA },
				0.,
			);
		}
		if m.drag.is_some() {
			flow_codegen::guides(&boxes, current.id, 0.5, |r| c.rect(r, 0., SEA, 0.));
		}
	})
	.map_err(|_| "canvas clip")?;
	text(
		c,
		b.local(12., b.h - 37., b.w - 24., 26.),
		"本体をドラッグして移動   /   右下で伸縮     •     L 左  R 右  X 伸縮     T 上  B 下  Y 伸縮",
		14.,
		DIM,
	);
	Ok(())
}
// Import only the IDs explicitly sampled by the host. Freeze the reviewed
// kind and binding on first import so later ID reuse is caught at build time.
fn import(doc: &Document, raw: &str) -> Result<Map, String> {
	use std::fmt::Write;
	let mut lines = raw.lines().filter(|l| !l.trim().is_empty());
	let mut full = lines.next().ok_or("missing UNRECT header")?.to_owned();
	for line in lines {
		let fields = line.split_whitespace().collect::<Vec<_>>();
		let [id, anchor, x, y, w, h] = fields.as_slice() else {
			return Err("expected id anchor x y width height".into());
		};
		let id = id.parse::<u32>().map_err(|_| "expected a numeric ID")?;
		let n = doc.nodes.iter().find(|n| n.id == id).ok_or_else(|| format!("unknown #{id}"))?;
		write!(
			full,
			"\n{id} {} {} {anchor} {x} {y} {w} {h}",
			n.kind.tag(),
			if n.link.is_empty() { "~" } else { &n.link }
		)
		.unwrap();
	}
	Map::parse(doc, &full)
}
pub(super) fn run() -> native::Result<()> {
	let args: Vec<_> = std::env::args_os().skip(1).collect();
	let [mode, source, path, rest @ ..] = args.as_slice() else {
		return Err("expected --layout FILE.unui FILE.unrect".into());
	};
	let (doc, _) = document::read_file(source.as_ref())?;
	let path = PathBuf::from(path);
	if mode == "--infer-layout" {
		use unuit_field::LayoutCapture;
		let frames = rest
			.iter()
			.map(|p| -> native::Result<_> { Ok(LayoutCapture::parse(&project::read(p.as_ref(), false)?)?) })
			.collect::<native::Result<Vec<_>>>()?;
		let map = import(&doc, &LayoutCapture::infer(&frames)?)?;
		return scaffold::create(&path, &map.encode(&doc));
	}
	let source = project::read(&path, false)?;
	if mode == "--import-layout" {
		let [out] = rest else {
			return Err("expected --import-layout FILE.unui CAPTURE OUT.unrect".into());
		};
		return scaffold::create(out.as_ref(), &import(&doc, &source)?.encode(&doc));
	}
	let map = Map::parse(&doc, &source)?;
	if mode == "--export-layout" {
		let [out] = rest else {
			return Err("expected --export-layout FILE.unui FILE.unrect OUT.rs".into());
		};
		return scaffold::create(out.as_ref(), &map.rust());
	}
	let background = match rest {
		[] => None,
		[file] => {
			use std::io::Read;
			let [w, h] = map.base;
			if w.fract() != 0. || h.fract() != 0. || w * h > 16_777_216. {
				return Err("invalid reference dimensions".into());
			}
			let len = w as usize * h as usize * 4;
			let mut bytes = Vec::new();
			let path = std::path::Path::new(file);
			if !path.symlink_metadata()?.is_file() {
				return Err("expected a reference file".into());
			}
			std::fs::File::open(path)?.take(len as u64 + 1).read_to_end(&mut bytes)?;
			if bytes.len() != len {
				return Err("expected one BGRX pixel per base DIP".into());
			}
			Some(
				bytes
					.as_chunks::<4>()
					.0
					.iter()
					.map(|p| u32::from_le_bytes([p[0], p[1], p[2], 0]))
					.collect(),
			)
		}
		_ => return Err("expected --layout FILE.unui FILE.unrect [REFERENCE.bgrx]".into()),
	};
	let m = EditorState {
		background,
		doc,
		map,
		dir: path.canonicalize()?.parent().unwrap().into(),
		frame: Cell::new(None),
		minimum: false,
		selected: 0,
		drag: None,
		undo: vec![],
		redo: vec![],
		revision: 1,
		status: "読み込み完了".into(),
	};
	let form = Form::new([
		Action::new(1, "新しい版を保存").primary().build(),
		Action::new(2, "元に戻す").build(),
		Action::new(3, "やり直す").build(),
		Action::new(4, "基準寸法 / 最小寸法").build(),
		Action::new(5, "次の部品").build(),
		Action::new(6, "横の基準を切替").build(),
		Action::new(7, "縦の基準を切替").build(),
	])
	.map_err(|_| "layout tools")?;
	let mut o = Options::new("UNUIT Layout", 1010);
	o.style = style();
	o.background = BG;
	o.attributes = o.attributes.with_inner_size(winit::dpi::LogicalSize::new(1200., 800.));
	Desktop::new(m, WindowSpec::new(0, o, Page::new(0, form).compose(570., layout, draw)))
		.dock_events(|m, _, _, event| match event {
			DockEvent::Pointer { pointer: p, .. } => m.pointer(p.phase, p.at),
			_ => false,
		})
		.run(|m, _, _, _, sig: Signal<Id, ()>, _| match sig {
			Signal::Input(Outcome::Activate(id)) => {
				if let Err(e) = m.command(id) {
					m.status = e.to_string()
				}
				m.revision += 1;
				Effect::Changed
			}
			Signal::CloseRequested => Effect::Quit,
			Signal::Escape => {
				m.cancel();
				m.revision += 1;
				Effect::Changed
			}
			_ => Effect::Keep,
		})
		.map(|_| ())
}

#[test]
fn drag_cancel_resize_and_history() {
	let src = "UNUIT\t3\t4\t3\n1\t0\tgroup\t1\t1\t0\t8\t0\t1\t\t0\tRoot\n2\t1\taction\t1\t1\t0\t8\t0\t1\tstart\t0\tStart\n3\t1\taction\t1\t1\t0\t8\t0\t1\tstop\t0\tStop\n";
	let (doc, _) = Document::parse(src).unwrap();
	let map = import(&doc, "UNRECT 1 240 160 180 150\n2 LT 10 10 60 40\n3 LT 100 10 60 40").unwrap();
	let f = Frame {
		canvas: unuit::area(10., 10., 480., 320.),
		scale: 2.,
		delta: [0.; 2],
	};
	let mut m = EditorState {
		doc,
		map,
		background: None,
		dir: PathBuf::new(),
		frame: Cell::new(Some(f)),
		minimum: false,
		selected: 0,
		drag: None,
		undo: vec![],
		redo: vec![],
		revision: 0,
		status: String::new(),
	};
	assert!(m.pointer(Phase::Press, Some((50., 50.))));
	m.pointer(Phase::Motion, Some((66., 50.)));
	assert_eq!(m.map.slots[0].rect.x, 18.);
	m.pointer(Phase::Cancel, None);
	assert_eq!(m.map.slots[0].rect.x, 10.);
	m.pointer(Phase::Press, Some((50., 50.)));
	m.pointer(Phase::Release, Some((150., 50.)));
	assert!(m.undo.is_empty());
	assert_eq!(m.map.slots[0].rect.x, 10.);
	m.pointer(Phase::Press, Some((146., 106.)));
	m.pointer(Phase::Release, Some((166., 106.)));
	assert_eq!(m.map.slots[0].rect.w, 70.);
	m.command(2).unwrap();
	assert_eq!(m.map.slots[0].rect.w, 60.);
	m.command(3).unwrap();
	assert_eq!(m.map.slots[0].rect.w, 70.);
}
