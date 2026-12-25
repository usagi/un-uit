//! Logical view rectangles. Layers are painted back to front, then the form.
//! Revisions cover everything visible inside the corresponding clip.
use super::*;
use softbuffer::Rect;
use unuit::layout::{Dock, Edge};

/// A retained form in page tab order. Folding never rebuilds the form.
pub struct StagePane<K> {
	pub(super) id: K,
	pub(super) form: Form<K>,
	pub(super) dock: Dock,
	pub(super) compact: Option<Dock>,
}
impl<K> StagePane<K> {
	pub fn new(id: K, form: Form<K>, dock: Dock) -> Self {
		Self {
			id,
			form,
			dock,
			compact: None,
		}
	}
	/// Reserve a second position inside the remaining center when folded.
	/// Its minimum must fit alongside the center minimum.
	pub fn compact(mut self, dock: Dock) -> Self {
		self.compact = Some(dock);
		self
	}
}

/// Root strip and a custom center surrounded by optional panes.
/// Return a folded pane ID from the model to temporarily replace the center.
#[derive(Clone, Copy)]
pub struct StageLayout<K> {
	pub root: Dock,
	pub center: K,
	pub minimum: [f32; 2],
}
impl<K: Copy + Eq> StageLayout<K> {
	/// Geometry-only entry point for hosts that need to add overlays or
	/// configure interactive layers before returning the layout.
	pub fn arrange<const N: usize>(
		&self,
		b: Bounds,
		panes: [(K, Dock, Option<Dock>); N],
		revision: u64,
		open: Option<K>,
	) -> Result<Layout<K>> {
		let stage = |e| format!("invalid stage layout: {e:?}");
		let header = b.stage(self.minimum, [self.root]).map_err(stage)?;
		if header.panels[0].folded || !valid(header.panels[0].bounds) {
			return Err("stage root must remain visible".into());
		}
		let body = header.center.stage(self.minimum, panes.map(|p| p.1)).map_err(stage)?;
		let mut projected = None;
		let mut fallback = [Dock::fixed(Edge::Bottom, 0.); N];
		for (i, (id, _, compact)) in panes.iter().copied().enumerate() {
			if id == self.center || panes[..i].iter().any(|p| p.0 == id) {
				return Err("duplicate stage ID".into());
			}
			if body.panels[i].folded {
				if open == Some(id) {
					projected = Some(id)
				} else if let Some(dock) = compact {
					fallback[i] = dock
				}
			}
		}
		let inner = body.center.stage(self.minimum, fallback).map_err(stage)?;
		let mut layers = Vec::with_capacity(N + 1);
		layers.push(Layer::new(
			projected.unwrap_or(self.center),
			inner.center,
			if projected.is_some() { 0 } else { revision },
		));
		for (i, (id, _, compact)) in panes.into_iter().enumerate() {
			let slot = body.panels[i];
			if !slot.folded {
				layers.push(Layer::new(id, slot.bounds, 0));
			} else if compact.is_some() && projected != Some(id) {
				let dest = inner.panels[i];
				if dest.folded || !valid(dest.bounds) {
					return Err("compact pane must remain visible".into());
				}
				layers.push(Layer::new(id, dest.bounds, 0));
			}
		}
		let layout = Layout::new(header.panels[0].bounds, 0, layers);
		layout.validate()?;
		Ok(layout)
	}
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layer<K> {
	pub id: K,
	pub bounds: Bounds,
	clip: Option<Bounds>,
	pub revision: u64,
	pub(super) local: u64,
	pub(super) damage: Option<(u64, Bounds)>,
	pub(super) passive: bool,
	pub action: Option<K>,
	pub(super) input: Option<u64>,
}
impl<K> Layer<K> {
	pub fn new(id: K, bounds: Bounds, revision: u64) -> Self {
		Self {
			id,
			bounds,
			revision,
			local: 0,
			damage: None,
			passive: false,
			action: None,
			input: None,
			clip: None,
		}
	}
	/// Preserve local layout while clipping to a parent viewport.
	pub fn within(mut self, b: Bounds) -> Self {
		self.clip = Some(b);
		self
	}
	pub fn visible(&self) -> Bounds {
		let Some(c) = self.clip else { return self.bounds };
		let b = self.bounds;
		let x = b.x.max(c.x);
		let y = b.y.max(c.y);
		area(
			x,
			y,
			(b.right().min(c.right()) - x).max(0.),
			(b.bottom().min(c.bottom()) - y).max(0.),
		)
	}
	/// Decorative overlay. Route pointer events to the visible content below.
	pub fn pass_through(mut self) -> Self {
		self.passive = true;
		self.action = None;
		self
	}
	/// Independent of paint revisions. Change epoch when picking semantics change.
	pub fn interactive(mut self, epoch: u64) -> Self {
		self.input = Some(epoch);
		self.passive = false;
		self
	}
	pub fn action(mut self, id: K) -> Self {
		self.passive = false;
		self.action = Some(id);
		self
	}
}
#[derive(Clone, Debug, PartialEq)]
pub struct Layout<K> {
	pub form: Bounds,
	pub form_revision: u64,
	pub layers: Vec<Layer<K>>,
}
fn valid(b: Bounds) -> bool {
	b.w > 0. && b.h > 0. && [b.x, b.y, b.w, b.h, b.right(), b.bottom()].into_iter().all(f32::is_finite)
}
impl<K: Copy + Eq> Layout<K> {
	pub fn new(form: Bounds, form_revision: u64, layers: impl IntoIterator<Item = Layer<K>>) -> Self {
		Self {
			form,
			form_revision,
			layers: layers.into_iter().collect(),
		}
	}
	fn validate(&self) -> Result<()> {
		if !valid(self.form) || self.layers.iter().any(|v| !valid(v.bounds) || v.clip.is_some_and(|b| !valid(b))) {
			return Err("invalid layer or form rectangle".into());
		}
		Ok(())
	}
	pub(super) fn top(&self, x: f32, y: f32) -> Option<&Layer<K>> {
		if self.form.contains(x, y) {
			return None;
		}
		self.layers.iter().rev().find(|l| !l.passive && l.visible().contains(x, y))
	}
	fn hit(&self, x: f32, y: f32) -> Option<(K, K, Bounds)> {
		self.top(x, y).and_then(|l| Some((l.id, l.action?, l.visible())))
	}
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Pixels([usize; 4]);
impl Pixels {
	fn intersects(self, b: Self) -> bool {
		let [l, t, r, d] = self.0;
		let [x, y, u, v] = b.0;
		l < r && t < d && x < u && y < v && l < u && r > x && t < v && d > y
	}
	fn union(self, b: Self) -> Self {
		let [l, t, r, d] = self.0;
		let [x, y, u, v] = b.0;
		Self([l.min(x), t.min(y), r.max(u), d.max(v)])
	}
	fn insert(mut self, dirty: &mut Vec<Self>) {
		let [l, t, r, b] = self.0;
		if l >= r || t >= b {
			return;
		}
		while let Some(i) = dirty.iter().position(|&p| self.intersects(p)) {
			self = self.union(dirty.swap_remove(i))
		}
		dirty.push(self)
	}
	fn rect(self) -> Rect {
		let [l, t, r, b] = self.0;
		Rect {
			x: l as u32,
			y: t as u32,
			width: ((r - l) as u32).try_into().unwrap(),
			height: ((b - t) as u32).try_into().unwrap(),
		}
	}
}
/// Physical regions actually repainted, including any buffer repairs.
pub struct Damage {
	pub rects: Vec<Rect>,
	pub form_painted: bool,
	pub draws: usize,
}
impl Damage {
	pub fn pixels(&self) -> u64 {
		self.rects
			.iter()
			.map(|r| u64::from(r.width.get()) * u64::from(r.height.get()))
			.sum()
	}
}
/// One cache per surface. Keep the last two layouts for double buffering.
/// Age zero, unknown ages and changed surface geometry require a full repaint.
pub struct Cache<K> {
	frames: [Option<Layout<K>>; 2],
	form_dirty: [bool; 2],
	size: (usize, usize, f32, u32),
}
impl<K> Default for Cache<K> {
	fn default() -> Self {
		Self {
			frames: [None, None],
			form_dirty: [false; 2],
			size: (0, 0, 0., 0),
		}
	}
}
impl<K: Copy + Eq> Cache<K> {
	/// Keyboard, focus or pointer changes can alter the form independently
	/// of model revisions. Invalidate both generations, including the back buffer.
	pub fn invalidate_form(&mut self) {
		self.form_dirty = [true; 2]
	}
	/// Forget stored layouts on theme, font, page or surface changes.
	pub fn reset(&mut self) {
		self.frames = [None, None]
	}
	#[cfg(test)]
	pub(crate) fn has_cached_frame(&self) -> bool {
		self.frames.iter().any(Option::is_some)
	}
	/// Paint against a buffer of the indicated age. Pass zero if its contents
	/// are not trusted. Present the returned rectangles, including buffer repairs.
	/// The form callback can be skipped only if the host's input layout is current.
	pub fn paint(
		&mut self,
		c: &mut Canvas<'_>,
		layout: &Layout<K>,
		background: u32,
		age: u8,
		mut draw: impl FnMut(Layer<K>, &mut Canvas<'_>) -> Result<()>,
		mut form: impl FnMut(Bounds, &mut Canvas<'_>) -> Result<()>,
	) -> Result<Damage> {
		layout.validate()?;
		let (width, height, z) = c.geometry();
		let size = (width, height, z, background);
		if self.size != size {
			self.reset();
			self.size = size
		}
		let full = Pixels([0, 0, width, height]);
		if c.clip_pixels() != full.0 {
			return Err("cache requires the whole canvas".into());
		}
		let mut dirty = Vec::new();
		// Damage is relative both to the previous presentation and to the
		// actual buffer. The former is needed even when a change is undone.
		if !(1..=2).contains(&age) || self.frames[age as usize - 1].is_none() {
			dirty.push(full)
		} else {
			for (i, old) in self.frames.iter().take(age as usize).flatten().enumerate() {
				if self.form_dirty[i] || old.form != layout.form || old.form_revision != layout.form_revision {
					Pixels(c.region(old.form)).insert(&mut dirty);
					Pixels(c.region(layout.form)).insert(&mut dirty)
				}
				for i in 0..old.layers.len().max(layout.layers.len()) {
					let a = old.layers.get(i);
					let b = layout.layers.get(i);
					if let (Some(prev), Some(next)) = (a, b) {
						let mut comparable = *prev;
						comparable.damage = next.damage;
						if comparable == *next {
							continue;
						}
						if let Some((base, rect)) = next.damage
							&& base == prev.local
						{
							comparable.local = next.local;
							if comparable == *next {
								Pixels(c.region(rect)).insert(&mut dirty);
								continue;
							}
						}
					}
					if a != b {
						for v in [a, b].into_iter().flatten() {
							Pixels(c.region(v.visible())).insert(&mut dirty)
						}
					}
					if dirty.len() > 32 {
						dirty.clear();
						dirty.push(full);
						break;
					}
				}
			}
		}
		let fb = Pixels(c.region(layout.form));
		// Redraw the form at most once. Repaint its entire backdrop first.
		let form_painted = dirty.iter().any(|r| r.intersects(fb));
		if form_painted {
			fb.insert(&mut dirty)
		}
		let mut draws = 0;
		for &region in &dirty {
			c.repaint(region.0, background, |c| {
				for &v in &layout.layers {
					if region.intersects(Pixels(c.region(v.visible()))) {
						c.clipped(v.visible(), |c| draw(v, c)).map_err(|e| format!("layer clip: {e:?}"))??;
						draws += 1;
					}
				}
				Ok::<(), Box<dyn std::error::Error>>(())
			})?;
		}
		if form_painted {
			c.clipped(layout.form, |c| form(layout.form, c))
				.map_err(|e| format!("form clip: {e:?}"))??
		}
		self.form_dirty = [false, self.form_dirty[0]];
		self.frames.swap(0, 1);
		if let Some(previous) = &mut self.frames[0] {
			previous.layers.clone_from(&layout.layers);
			previous.form = layout.form;
			previous.form_revision = layout.form_revision;
		} else {
			self.frames[0] = Some(layout.clone())
		}
		Ok(Damage {
			rects: dirty.into_iter().map(Pixels::rect).collect(),
			form_painted,
			draws,
		})
	}
}
pub(super) struct Composition<S, K> {
	pub height: f32,
	pub renderer: Renderer<S, K>,
}
type ScopedDraw<S, K> = fn(&S, (K, K), Layer<K>, &mut Canvas<'_>) -> Result<()>;
type Arrange<S, K> = dyn Fn(&S, Bounds) -> Result<Layout<K>>;
type CapturedDraw<S, K> = dyn Fn(&S, Layer<K>, &mut Canvas<'_>) -> Result<()>;
pub(super) enum Renderer<S, K> {
	Captured(Box<Arrange<S, K>>, Box<CapturedDraw<S, K>>),
	Plain(fn(&S, Bounds) -> Layout<K>, fn(&S, Layer<K>, &mut Canvas<'_>) -> Result<()>),
	Scoped(fn(&S, (K, K), Bounds) -> Layout<K>, ScopedDraw<S, K>),
}
pub(in crate::native) struct State<K> {
	pub cache: Cache<K>,
	pub layout: Option<Layout<K>>,
	pub viewport: Bounds,
	pub press: Option<(K, K, Bounds)>,
}
impl<K> Default for State<K> {
	fn default() -> Self {
		Self {
			cache: Cache::default(),
			layout: None,
			viewport: Bounds::default(),
			press: None,
		}
	}
}
impl<K: Copy + Eq> State<K> {
	pub fn update(&mut self, next: Layout<K>, viewport: Bounds) -> bool {
		if self.layout.as_ref() == Some(&next) && self.viewport == viewport {
			return false;
		}
		if self
			.press
			.is_some_and(|(id, a, b)| !next.layers.iter().any(|v| v.id == id && v.action == Some(a) && v.visible() == b))
		{
			self.press = None
		}
		self.layout = Some(next);
		self.viewport = viewport;
		true
	}
	pub fn button(&mut self, at: Option<(f32, f32)>, down: bool) -> Option<K> {
		let hit = at.and_then(|(x, y)| self.layout.as_ref()?.hit(x, y));
		if down {
			self.press = hit;
			None
		} else {
			self.press.take().filter(|p| Some(*p) == hit).map(|p| p.1)
		}
	}
}
type DrawLayer<'a, K> = dyn FnMut(Layer<K>, &mut Canvas<'_>) -> Result<()> + 'a;
pub(in crate::native) struct Mount<'a, K> {
	pub state: &'a mut State<K>,
	pub height: f32,
	pub draw: &'a mut DrawLayer<'a, K>,
}

#[cfg(test)]
mod tests {
	use super::*;
	fn paint(cache: &mut Cache<u32>, pixels: &mut [u32], layout: &Layout<u32>, age: u8, color: u32) -> Damage {
		let mut fonts = Fonts::empty();
		let mut c = Canvas::new(pixels, 200, 1.25, &mut fonts).unwrap();
		cache
			.paint(
				&mut c,
				layout,
				3,
				age,
				|v, c| {
					c.rect(v.bounds, 4., v.id + v.revision as u32 + 20, 0.);
					Ok(())
				},
				|b, c| {
					c.rect(b, 2., color, 0.);
					Ok(())
				},
			)
			.unwrap()
	}
	#[test]
	fn buffer_repair_matches_fresh_render() {
		let form = area(110., 10., 50., 70.);
		let a = Layer::new(1, area(-2., 3.5, 122., 60.), 1).within(area(5., 1., 97., 70.));
		let b = Layer::new(2, area(40., 9., 90., 45.), 2);
		let moved = Layer::new(2, area(22., 11., 32., 41.), 2);
		for depth in 1..=3 {
			let mut cache = Cache::default();
			let mut buffers = vec![vec![0; 20000]; depth];
			for (i, layers) in [
				vec![a, b],
				vec![b, a],
				vec![a, b],
				vec![a, moved],
				vec![a],
				vec![],
				vec![],
				vec![],
				vec![],
			]
			.into_iter()
			.enumerate()
			{
				let layout = Layout::new(form, 0, layers);
				let buf = &mut buffers[i % depth];
				let color = if i >= 6 { 91 } else { 83 };
				if i == 6 {
					cache.invalidate_form()
				}
				let d = paint(&mut cache, buf, &layout, if i < depth { 0 } else { depth as u8 }, color);
				let mut expected = vec![0; 20000];
				paint(&mut Cache::default(), &mut expected, &layout, 0, color);
				assert_eq!(buf.iter().zip(expected).position(|(x, y)| *x != y), None, "{depth} frame {i}");
				if i == 8 && depth <= 2 {
					assert_eq!(d.pixels(), 0)
				}
			}
		}
	}
	#[test]
	fn isolated_row_and_fragment_limit() {
		let mut layout = Layout::new(
			area(100., 0., 60., 80.),
			0,
			(0..1000).map(|i| Layer::new(i, area(0., (i as f32 - 500.) * 2., 80., 1.), 0)),
		);
		let mut cache = Cache::default();
		let mut buf = vec![0; 20000];
		paint(&mut cache, &mut buf, &layout, 0, 0);
		layout.layers[505].revision += 1;
		let d = paint(&mut cache, &mut buf, &layout, 1, 0);
		assert_eq!(d.draws, 1);
		assert!(!d.form_painted);
		assert_eq!(d.rects.len(), 1);
		for l in &mut layout.layers {
			l.revision += 1
		}
		assert_eq!(paint(&mut cache, &mut buf, &layout, 1, 0).pixels(), 20000);
	}
	#[test]
	fn overlay_blocks_actions_unless_explicitly_passive() {
		let b = area(0., 0., 120., 40.);
		let button = Layer::new(1, b, 0).action(8);
		let hud = Layer::new(2, b, 0);
		let layout = |v| Layout::new(area(140., 0., 40., 40.), 0, [button, v]);
		let mut s = State::default();
		s.update(layout(hud.pass_through()), b);
		s.button(Some((15., 20.)), true);
		s.update(layout(hud), b);
		assert_eq!(s.button(Some((15., 20.)), false), None);
		assert_eq!(layout(hud).hit(15., 20.), None);
		assert_eq!(layout(hud.pass_through()).hit(15., 20.), Some((1, 8, b)));
	}
	#[test]
	fn moving_or_replacing_a_pressed_view_cancels_activation() {
		let mut s = State::default();
		let b = area(0., 0., 40., 40.);
		let at = Some((10., 10.));
		let layout = |id, b| Layout::new(area(80., 0., 20., 30.), 0, [Layer::new(id, b, 1).action(4)]);
		for next in [layout(2, b), layout(1, area(1., 0., 40., 40.)), Layout::new(b, 0, [])] {
			s.update(layout(1, b), b);
			s.button(at, true);
			s.update(next, b);
			s.update(layout(1, b), b);
			assert_eq!(s.button(at, false), None);
		}
		s.button(at, true);
		assert_eq!(s.button(at, false), Some(4));
	}
}

#[test]
fn folded_pane_reuses_id_and_preserves_center_minimum() {
	let stage = StageLayout {
		root: Dock::fixed(Edge::Top, 100.),
		center: 3,
		minimum: [300., 180.],
	};
	let spec = [
		(1, Dock::new(Edge::Left, 220., 260.).collapse(2, 40.), None),
		(
			2,
			Dock::new(Edge::Right, 220., 260.).collapse(1, 0.),
			Some(Dock::fixed(Edge::Bottom, 70.)),
		),
	];
	let layout = |w, open| stage.arrange(area(0., 0., w, 380.), spec, 10, open).unwrap();
	let wide = layout(940., None);
	assert_eq!(wide.layers[2].id, 2);
	let narrow = layout(605., None);
	assert_eq!(narrow.layers[2].bounds.y, 310.);
	let small = layout(400., Some(1));
	assert_eq!(small.layers.iter().map(|v| v.id).collect::<Vec<_>>(), [1, 2]);
	assert!(small.layers[0].bounds.h >= 180.);
	assert_eq!(layout(940., Some(1)), wide);
	assert!(stage.arrange(area(0., 0., 605., 300.), spec, 10, None).is_err());
	let mut state = State::default();
	let b = area(0., 0., 100., 100.);
	let button = |x, revision| {
		Layout::new(
			area(0., 80., 100., 20.),
			0,
			[Layer::new(1, area(x, 0., 60., 30.), revision).action(7)],
		)
	};
	for (x, expected) in [(0., Some(7)), (5., None)] {
		state.update(button(0., 0), b);
		state.button(Some((15., 15.)), true);
		state.update(button(x, 1), b);
		assert_eq!(state.button(Some((15., 15.)), false), expected);
	}
}
