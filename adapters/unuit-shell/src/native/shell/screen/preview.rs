//! Explicit development-only pipe to a trusted Workbench executable.
//! One outstanding frame. Pixels require a separate, explicit offscreen renderer.
use super::{Site, Ui};
use std::{
	io::{self, Read, Write},
	path::Path,
	process::{Command, Stdio},
	sync::{
		Arc, Mutex,
		mpsc::{SyncSender, sync_channel},
	},
	thread,
};

pub(super) enum Packet {
	Code(u32),
	Dirty(u32, std::time::Instant),
	Raster([u32; 6], Option<[u32; 5]>, Vec<u32>),
	Sync(String, Arc<()>),
}
pub struct WorkbenchLink {
	site: Site,
	send: SyncSender<Packet>,
	focus: Arc<Mutex<Option<[u32; 19]>>>,
	pending: std::sync::mpsc::Receiver<io::Result<String>>,
	base: u64,
	instance: Arc<u32>,
}
fn frame(reader: &mut impl Read) -> io::Result<Option<String>> {
	let mut size = [0; 4];
	if reader.read(&mut size[..1])? == 0 {
		return Ok(None);
	}
	reader.read_exact(&mut size[1..])?;
	let n = u32::from_le_bytes(size) as usize;
	if !(1..=16_000_000).contains(&n) {
		return Err(io::ErrorKind::InvalidData.into());
	}
	let mut bytes = vec![0; n];
	reader.read_exact(&mut bytes)?;
	String::from_utf8(bytes).map(Some).map_err(|_| io::ErrorKind::InvalidData.into())
}
impl WorkbenchLink {
	/// Post a wake-up to this screen's ReplyTo. Call receive from that event.
	pub fn open(
		ui: &Ui<'_>,
		workbench: impl AsRef<Path>,
		document: impl AsRef<Path>,
		wake: impl Fn() -> bool + Send + 'static,
	) -> io::Result<Self> {
		Self::launch(ui, workbench.as_ref(), document.as_ref(), wake, "--preview", None)
	}
	fn launch(
		ui: &Ui<'_>,
		workbench: &Path,
		document: &Path,
		wake: impl Fn() -> bool + Send + 'static,
		flag: &str,
		library: Option<&Path>,
	) -> io::Result<Self> {
		let base = ui.design_revision().ok_or(io::ErrorKind::InvalidInput)?;
		let mut child = Command::new(workbench.canonicalize()?)
			.arg(flag)
			.arg(document.canonicalize()?)
			.args(library.map(Path::canonicalize).transpose()?)
			.stdin(Stdio::piped())
			.stdout(Stdio::piped())
			.spawn()?;
		let mut input = child.stdin.take().unwrap();
		let mut output = child.stdout.take().unwrap();
		let (send, rx) = sync_channel::<Packet>(8);
		// At most one frame acknowledgement and one coalesced inspection can be queued.
		let focus = Arc::new(Mutex::new(None::<[u32; 19]>));
		let selected = focus.clone();
		let (tx, pending) = sync_channel(1);
		thread::spawn(move || {
			// Wait for an invalidation deadline only while a changed frame is pending.
			// New requests and acknowledgements bypass the rate limit.
			let mut delayed = std::collections::BTreeSet::<(std::time::Instant, u32)>::new();
			loop {
				let message = if let Some((until, seq)) = delayed.pop_first() {
					use std::sync::mpsc::RecvTimeoutError;
					match rx.recv_timeout(until.saturating_duration_since(std::time::Instant::now())) {
						Ok(packet) => {
							delayed.insert((until, seq));
							packet
						}
						Err(RecvTimeoutError::Timeout) => Packet::Code(0x80000000 | seq),
						Err(RecvTimeoutError::Disconnected) => break,
					}
				} else if let Ok(m) = rx.recv() {
					m
				} else {
					break;
				};

				let code = match message {
					Packet::Code(c) => c,
					Packet::Dirty(seq, until) => {
						delayed.insert((until, seq));
						continue;
					}
					Packet::Raster(header, patch, pixels) => {
						let mut out = io::BufWriter::new(&mut input);
						if std::iter::once(if patch.is_some() { u32::MAX - 4 } else { u32::MAX - 3 })
							.chain(header)
							.chain(patch.into_iter().flatten())
							.chain(pixels.into_iter().map(|p| p & 0xffffff))
							.try_for_each(|v| out.write_all(&v.to_le_bytes()))
							.and_then(|_| out.flush())
							.is_err()
						{
							break;
						}
						continue;
					}
					Packet::Sync(data, _permit) => {
						if input
							.write_all(&(u32::MAX - 2).to_le_bytes())
							.and_then(|_| input.write_all(&(data.len() as u32).to_le_bytes()))
							.and_then(|_| input.write_all(data.as_bytes()))
							.is_err()
						{
							break;
						}
						continue;
					}
				};

				if code == 1 {
					let Some(words) = selected.lock().unwrap().take() else { continue };
					if words.into_iter().any(|v| input.write_all(&v.to_le_bytes()).is_err()) {
						break;
					}
				} else if input.write_all(&code.to_le_bytes()).is_err() {
					break;
				}
			}
		});
		thread::spawn(move || {
			loop {
				let data = match frame(&mut output) {
					Ok(None) => break,
					Ok(Some(s)) => Ok(s),
					Err(e) => Err(e),
				};
				let failed = data.is_err();
				if tx.send(data).is_err() || !wake() || failed {
					break;
				}
			}
			drop(output);
			let _ = child.wait();
		});
		Ok(Self {
			site: ui.site(),
			instance: ui.design.as_ref().unwrap().2.clone(),
			focus,
			send,
			pending,
			base,
		})
	}
	/// Apply a single frame on the UI thread. Never issue product commands.
	pub fn receive(&mut self, ui: &mut Ui<'_>) -> Result<bool, String> {
		self.receive_if(ui, true)
	}
	fn current(&self, ui: &Ui<'_>) -> bool {
		self.site == ui.site()
			&& ui
				.design
				.as_ref()
				.is_some_and(|d| d.1 == self.base && Arc::ptr_eq(&self.instance, &d.2))
	}
	/// Reject a pending revision when the host's target or operation has changed.
	pub fn receive_if(&mut self, ui: &mut Ui<'_>, allow: bool) -> Result<bool, String> {
		let source = self.pending.try_recv().map_err(|e| e.to_string())?.map_err(|e| e.to_string())?;
		let result = if !allow {
			Err("blocked by host".into())
		} else if self.current(ui) {
			ui.apply_design(&source)
		} else {
			Err("preview site or revision changed".into())
		};
		if result.is_ok() {
			self.base = ui.design_revision().unwrap()
		}
		self.send
			.try_send(Packet::Code(if result.is_ok() { 0 } else { u32::MAX }))
			.map_err(|_| "preview disconnected or busy")?;
		result
	}
	/// Send design ID and layout metrics, never an editor value or model snapshot.
	pub fn inspect(&self, ui: &Ui<'_>, id: u32) -> bool {
		if !self.current(ui) || id == 0 || id >= super::HEADER || !ui.design.as_ref().is_some_and(|d| d.contains(id)) {
			return false;
		}
		let mut words = [0u32; 19];
		words[..5].copy_from_slice(&[u32::MAX - 1, id, self.site.0, self.site.1, 0]);
		if let Some(m) = ui.inspect_control(id) {
			words[4..].copy_from_slice(&[
				m.group,
				m.bounds.x.to_bits(),
				m.bounds.y.to_bits(),
				m.bounds.w.to_bits(),
				m.bounds.h.to_bits(),
				m.text.map_or(0., |b| b.w).to_bits(),
				m.columns as u32,
				m.offset.to_bits(),
				m.scale.to_bits(),
				u32::from(m.focused),
				u32::from(m.enabled),
				m.frame.w.to_bits(),
				m.instance,
				m.generation as u32,
				(m.generation >> 32) as u32,
			]);
		}
		self.report(words)
	}
	fn report(&self, words: [u32; 19]) -> bool {
		let mut pending = self.focus.lock().unwrap();
		if pending.replace(words).is_some() {
			return true;
		}
		if self.send.try_send(Packet::Code(1)).is_ok() {
			return true;
		}
		*pending = None;
		false
	}
	pub fn inspect_focus(&self, ui: &Ui<'_>) -> bool {
		ui.deck
			.id()
			.and_then(|id| ui.deck.get(id))
			.and_then(|f| f.focus())
			.is_some_and(|id| self.inspect(ui, id))
	}
}
/// Bounded approved RGB baselines keyed by window, page and view. Keep this in the development host only.
/// Clear on source replacement, generation changes, unmount or permission loss.
#[derive(Default)]
pub struct RasterCache(Vec<([u32; 6], Vec<u32>)>);
impl RasterCache {
	pub fn clear(&mut self) {
		self.0.clear()
	}
	fn packet(&mut self, header: [u32; 6], base: u32, mut pixels: Vec<u32>) -> Packet {
		let old = self.0.iter().position(|v| v.0[1..4] == header[1..4]).map(|i| self.0.swap_remove(i));
		if self.0.len() >= 4 {
			self.0.remove(0);
		}
		if pixels.is_empty() {
			return Packet::Raster(header, None, pixels);
		}
		for p in &mut pixels {
			*p &= 0xffffff
		}
		let stride = header[4] as usize;
		if let Some((prev, data)) = old
			&& prev[0] == base
			&& base != 0
			&& prev[1..] == header[1..]
		{
			let (mut x, mut y, mut r, mut b) = (stride, pixels.len() / stride, 0, 0);
			for (i, (a, z)) in pixels.iter().zip(data).enumerate() {
				if *a != z {
					x = x.min(i % stride);
					r = r.max(i % stride + 1);
					y = y.min(i / stride);
					b = i / stride + 1
				}
			}
			if b == 0 {
				x = 0;
				y = 0
			}
			if (r - x) * (b - y) + 5 < pixels.len() {
				let mut rect = Vec::with_capacity((r - x) * (b - y));
				for row in y..b {
					rect.extend_from_slice(&pixels[row * stride + x..row * stride + r])
				}
				self.0.push((header, pixels));
				return Packet::Raster(header, Some([base, x as u32, y as u32, (r - x) as u32, (b - y) as u32]), rect);
			}
		}
		self.0.push((header, pixels.clone()));
		Packet::Raster(header, None, pixels)
	}
}
/// One explicitly launched editor for all retained pages of a session.
pub struct ProjectLink {
	watch: std::cell::RefCell<Vec<Watch>>,
	pipe: WorkbenchLink,
	key: Arc<()>,
}
#[derive(Clone, Copy)]
struct Watch {
	site: Site,
	id: u32,
	seq: u32,
	revision: Option<u64>,
	notified: bool,
	due: std::time::Instant,
}
impl Watch {
	fn notify(&self, site: Site, id: u32, revision: u64, send: &SyncSender<Packet>) -> bool {
		self.site == site
			&& self.id == id
			&& !self.notified
			&& self.revision != Some(revision)
			&& send.try_send(Packet::Dirty(self.seq, self.due)).is_ok()
	}
}
pub(super) struct Batch {
	pub key: Arc<()>,
	pub docs: std::collections::BTreeMap<Site, String>,
	pub workspace: bool,
	pub placement: Option<(u32, bool)>,
	pub ack: SyncSender<Packet>,
}
impl Batch {
	pub fn finish(self, ok: bool) {
		let _ = self.ack.try_send(Packet::Code(if ok { 0 } else { u32::MAX }));
	}
}
fn documents(mut src: &str) -> Option<std::collections::BTreeMap<Site, String>> {
	let mut docs = std::collections::BTreeMap::new();
	while !src.is_empty() {
		let (header, rest) = src.split_once('\n')?;
		let mut parts = header.split(' ');
		let site = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
		let size = parts.next()?.parse::<usize>().ok()?;
		if size > 2_000_000 || parts.next().is_some() || docs.len() >= 128 || docs.insert(site, rest.get(..size)?.to_owned()).is_some() {
			return None;
		}
		src = rest.get(size..)?;
	}
	(!docs.is_empty()).then_some(docs)
}
#[derive(Clone, Copy, PartialEq)]
enum Access {
	Once,
	Page,
	Workspace,
}
fn interval(bytes: u64, streams: u64, cost: std::time::Duration) -> std::time::Duration {
	use std::time::Duration;
	// Share a 32 MiB/s comparison budget and ~10% of a core between armed views.
	let ms = (bytes * streams * 1000).div_ceil(32 * 1024 * 1024);
	Duration::from_millis(ms.max(100))
		.max(cost.saturating_mul(10 * streams as u32))
		.min(Duration::from_secs(5))
}
impl ProjectLink {
	/// Coalesced event probe. Never serialize product IDs, flags, names or field contents.
	#[cfg(feature = "repeat")]
	pub fn inspect_instance(&self, ui: &Ui<'_>, id: u32, outcome: &unuit_ui::Outcome<u32>) -> bool {
		if !ui.changes.project.as_ref().is_some_and(|k| Arc::ptr_eq(k, &self.key)) {
			return false;
		}
		let Some(target) = ui.instance(id) else { return false };
		let Some(f) = ui.item_form(target.group) else { return false };
		use unuit_ui::Outcome::*;
		let event = match outcome {
			Focus(Some(k)) if *k == id => 1,
			Toggled(k, _) if *k == id => 2,
			Changed(k) if *k == id => 3,
			Activate(k) if *k == id => 4,
			Submit(k) if *k == id => 5,
			Decided { list, .. } if *list == id => 7,
			_ => return false,
		};
		self.report_instance(ui, target, event, f.focus() == Some(id))
	}
	/// Report an impending cancellation immediately before a model change.
	#[cfg(feature = "repeat")]
	pub fn inspect_cancel(&self, ui: &Ui<'_>, group: u32) -> bool {
		if !ui.changes.project.as_ref().is_some_and(|k| Arc::ptr_eq(k, &self.key)) {
			return false;
		}
		let Some(target) = ui.pressed_instance(group) else { return false };
		self.report_instance(ui, target, 6, ui.item_form(group).and_then(|f| f.focus()) == Some(target.id))
	}
	#[cfg(feature = "repeat")]
	fn report_instance(&self, ui: &Ui<'_>, target: unuit_ui::Instance, event: u32, focused: bool) -> bool {
		let id = target.id;
		let mut words = [0; 19];
		words[..12].copy_from_slice(&[
			u32::MAX - 1,
			0,
			ui.site().0,
			ui.site().1,
			target.group,
			target.slot,
			id,
			target.generation as u32,
			(target.generation >> 32) as u32,
			target.depth as u32,
			event,
			u32::from(focused),
		]);
		self.pipe.report(words)
	}
	/// Launch the native component editor for the same project and library used at build time.
	pub fn open_parts(
		ui: &mut Ui<'_>,
		workbench: impl AsRef<Path>,
		manifest: impl AsRef<Path>,
		library: impl AsRef<Path>,
		wake: impl Fn() -> bool + Send + 'static,
	) -> io::Result<Self> {
		let pipe = WorkbenchLink::launch(
			ui,
			workbench.as_ref(),
			manifest.as_ref(),
			wake,
			"--live-parts",
			Some(library.as_ref()),
		)?;
		let key = Arc::new(());
		ui.changes.project = Some(key.clone());
		Ok(Self {
			pipe,
			key,
			watch: Default::default(),
		})
	}
	pub fn open(
		ui: &mut Ui<'_>,
		workbench: impl AsRef<Path>,
		manifest: impl AsRef<Path>,
		wake: impl Fn() -> bool + Send + 'static,
	) -> io::Result<Self> {
		let pipe = WorkbenchLink::launch(ui, workbench.as_ref(), manifest.as_ref(), wake, "--live-project", None)?;
		let key = Arc::new(());
		ui.changes.project = Some(key.clone());
		Ok(Self {
			pipe,
			key,
			watch: Default::default(),
		})
	}
	/// Stage on the originating page. The editor receives the final result after the event returns.
	pub fn stage_if(&self, ui: &mut Ui<'_>, allow: bool) -> Result<(), String> {
		self.stage_render(ui, allow, |_, _, _| false)
	}
	/// As stage_if, with one-shot, product-authorized offscreen rendering.
	/// Check the view key and use only data safe for the editor. No window capture.
	/// The supplied view has no model value. Return false to discard all pixels.
	pub fn stage_render(
		&self,
		ui: &mut Ui<'_>,
		allow: bool,
		render: impl FnOnce(&super::View, usize, &mut [u32]) -> bool,
	) -> Result<(), String> {
		self.stage_delta(ui, allow, None, render)
	}
	/// As stage_render, optionally sending only the changed rectangle. No periodic polling.
	pub fn stage_delta(
		&self,
		ui: &mut Ui<'_>,
		allow: bool,
		cache: Option<&mut RasterCache>,
		render: impl FnOnce(&super::View, usize, &mut [u32]) -> bool,
	) -> Result<(), String> {
		self.stage_frames(ui, allow, cache, Access::Once, |v, w, p| render(v, w, p).then_some(0))
	}
	/// One-shot Workbench drawing from a separate fixture. Return None to
	/// refuse a request, or Some(sample) after checking site, ID and key.
	/// Never forwards product input, clipboard data or actual window pixels.
	pub fn stage_fixture<A: super::Application>(
		&self,
		ui: &mut Ui<'_>,
		allow: bool,
		preview: &mut super::ViewPreview<A>,
		authorize: impl FnOnce(&super::View) -> Option<super::Value>,
	) -> Result<(), String> {
		let mut error = None;
		self.stage_render(ui, allow, |view, w, pixels| {
			let Some(value) = authorize(view) else { return false };
			let sample = super::View {
				value: Some(value),
				..*view
			};
			match preview.paint(&sample, w, pixels, 1.) {
				Ok(painted) => painted,
				Err(e) => {
					error = Some(e.to_string());
					false
				}
			}
		})?;
		error.map_or(Ok(()), Err)
	}
	/// Explicitly opt into change-driven pulls. Return the revision actually rendered.
	pub fn stage_watch(
		&self,
		ui: &mut Ui<'_>,
		allow: bool,
		cache: &mut RasterCache,
		render: impl FnOnce(&super::View, usize, &mut [u32]) -> Option<u64>,
	) -> Result<(), String> {
		self.stage_frames(ui, allow, Some(cache), Access::Page, render)
	}
	/// Development-only opt-in for other visible sites and auxiliary window transfers.
	/// Authorize by the complete (site, id, key) tuple on every pull.
	pub fn stage_workspace(
		&self,
		ui: &mut Ui<'_>,
		allow: bool,
		cache: &mut RasterCache,
		render: impl FnOnce(&super::View, usize, &mut [u32]) -> Option<u64>,
	) -> Result<(), String> {
		self.stage_frames(ui, allow, Some(cache), Access::Workspace, render)
	}
	/// Notify only after painting the visible view. The next pull reads its latest revision.
	pub fn view_changed(&self, site: Site, id: u32, revision: u64) -> bool {
		for w in self.watch.borrow_mut().iter_mut() {
			if w.notify(site, id, revision, &self.pipe.send) {
				w.notified = true;
				return true;
			}
		}
		false
	}
	pub fn stop_watch(&self, cache: &mut RasterCache) {
		self.watch.borrow_mut().clear();
		cache.clear()
	}
	fn stage_frames(
		&self,
		ui: &mut Ui<'_>,
		allow: bool,
		mut cache: Option<&mut RasterCache>,
		access: Access,
		render: impl FnOnce(&super::View, usize, &mut [u32]) -> Option<u64>,
	) -> Result<(), String> {
		if !allow {
			self.watch.borrow_mut().clear();
			if let Some(c) = cache.as_mut() {
				c.clear()
			}
		}
		let data = self
			.pipe
			.pending
			.try_recv()
			.map_err(|e| e.to_string())?
			.map_err(|e| e.to_string())?;
		if let Some(stop) = data.strip_prefix("UNWATCH ") {
			if let Ok(seq) = stop.parse::<u32>() {
				self.watch.borrow_mut().retain(|w| w.seq != seq);
				if let Some(c) = cache {
					c.0.retain(|v| v.0[0] != seq)
				}
			}
			return Ok(());
		}
		let authorized = allow && self.pipe.site == ui.site() && ui.changes.project.as_ref().is_some_and(|k| Arc::ptr_eq(k, &self.key));
		let watch = data.starts_with("WATCH ");
		if let Some(request) = data.strip_prefix("RASTER ").or_else(|| data.strip_prefix("WATCH ")) {
			let mut parts = request.split_whitespace();
			let [seq, w, p, id, width, height] =
				std::array::from_fn(|_| parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or_default());
			let base = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
			let mut pixels = Vec::new();
			self.watch.borrow_mut().retain(|v| v.site != (w, p) || v.id != id);
			let mut paused = false;
			let start = std::time::Instant::now();
			let mut rev = None;
			if authorized
				&& (!watch || (access != Access::Once && seq <= 0x3fffffff))
				&& ((w, p) == ui.site() || access == Access::Workspace)
				&& !ui.deck.busy()
				&& parts.next().is_none()
				&& seq != 0
				&& width > 0
				&& height > 0
				&& width <= 4096
				&& height <= 4096
				&& width * height <= 4_194_304
				&& self.watch.borrow().len() < 4
			{
				let key = if access == Access::Workspace {
					ui.changes.visible.iter().find(|v| v.0 == (w, p) && v.1 == id).map(|v| v.2)
				} else {
					ui.views.iter().find(|v| v.id == id).map(|v| v.binding.key)
				};
				if let Some(key) = key {
					let view = super::View {
						site: (w, p),
						id,
						key,
						value: None,
						bounds: unuit::area(0., 0., width as f32, height as f32),
					};
					pixels.resize((width * height) as usize, 0);
					rev = render(&view, width as usize, &mut pixels);
					if rev.is_none() {
						pixels.clear()
					}
				} else if watch && access == Access::Workspace {
					paused = true
				}
			}
			let header = if paused {
				[seq, w, p, id, 0, 1]
			} else if pixels.is_empty() {
				[seq, w, p, id, 0, 0]
			} else {
				[seq, w, p, id, width, height]
			};
			let packet = match cache {
				Some(c) => c.packet(header, base, pixels),
				None => Packet::Raster(header, None, pixels),
			};
			self.pipe
				.send
				.try_send(packet)
				.map_err(|_| "view pipe busy or closed".to_string())?;
			if watch && (paused || rev.is_some()) {
				let mut watches = self.watch.borrow_mut();
				let due = std::time::Instant::now() + interval(width as u64 * height as u64 * 4, watches.len() as u64 + 1, start.elapsed());
				watches.push(Watch {
					site: (w, p),
					id,
					seq,
					revision: rev,
					notified: false,
					due,
				});
			}
			return Ok(());
		}
		self.watch.borrow_mut().clear();
		if let Some(c) = cache {
			c.clear()
		}
		if data == "PICK" {
			if !allow
				|| self.pipe.site != ui.site()
				|| ui.deck.busy()
				|| !ui.changes.project.as_ref().is_some_and(|k| Arc::ptr_eq(k, &self.key))
			{
				let _ = self.pipe.send.try_send(Packet::Code(u32::MAX));
				return Ok(());
			}
			let pending = self.pipe.focus.clone();
			let send = self.pipe.send.clone();
			let (w, p) = ui.site();
			// Only connection kinds and design IDs. Never inspect a control value.
			let ports = ui
				.registry
				.bindings
				.iter()
				.map(|b| (b.id, 1, 0))
				.chain(ui.registry.routes.iter().map(|r| (r.id, 2, r.target.map_or(0, |b| b.id))))
				.chain(ui.views.iter().map(|v| (v.id, 3, v.binding.id)))
				.collect::<Vec<_>>();
			ui.deck.arm_pick(move |picked| {
				let mut words = [0; 19];
				words[..4].copy_from_slice(&[u32::MAX - 1, 0, w, p]);
				if let Some(super::panes::Selection::View(id, h, r)) = picked {
					let b = h.bounds;
					words[4..11].copy_from_slice(&[id, h.token, h.kind as u32, r as u32, (r >> 32) as u32, 0, 9]);
					words[12..16].copy_from_slice(&[b.x, b.y, b.w, b.h].map(f32::to_bits));
				} else if let Some(super::panes::Selection::Control([g, slot, id, lo, hi, depth, focus, enabled])) = picked {
					words[4..12].copy_from_slice(&[g, slot, id, lo, hi, depth, 7, focus]);
					words[16] = enabled + 1;
				} else {
					words[10] = 8
				}
				let source = if words[10] == 9 { words[4] } else { words[5] };
				if let Some(&(_, kind, target)) = ports.iter().find(|v| v.0 == source) {
					words[17] = kind;
					words[18] = target
				}
				let mut queue = pending.lock().unwrap();
				if queue.replace(words).is_none() && send.try_send(Packet::Code(1)).is_err() {
					*queue = None;
				}
			});
			return Ok(());
		}
		let (placement, source) = if let Some(rest) = data.strip_prefix("WINDOW ") {
			let parsed = rest.split_once('\n').and_then(|(line, doc)| {
				let (id, op) = line.split_once(' ')?;
				Some((
					(
						id.parse().ok()?,
						match op {
							"join" => true,
							"detach" => false,
							_ => return None,
						},
					),
					doc,
				))
			});
			match parsed {
				Some((op, doc)) if access == Access::Workspace => (Some(op), doc),
				_ => {
					let _ = self.pipe.send.try_send(Packet::Code(u32::MAX));
					return Ok(());
				}
			}
		} else {
			(None, data.as_str())
		};
		let docs = documents(source);
		if !allow
			|| self.pipe.site != ui.site()
			|| ui.changes.batch.is_some()
			|| !ui.changes.project.as_ref().is_some_and(|k| Arc::ptr_eq(k, &self.key))
			|| docs.is_none()
		{
			let _ = self.pipe.send.try_send(Packet::Code(u32::MAX));
			return Err("project transaction rejected".into());
		}
		ui.changes.batch = Some(Batch {
			key: self.key.clone(),
			docs: docs.unwrap(),
			workspace: access == Access::Workspace,
			placement,
			ack: self.pipe.send.clone(),
		});
		Ok(())
	}
}
use unuit_workbench::flow_codegen::{Document, Samples};
struct Revision {
	epoch: u64,
	doc: Document,
}
/// One flow per live screen. The host owns product state and commits layout atomically.
pub struct FlowLink(WorkbenchLink, std::cell::RefCell<Revision>, Arc<()>);
pub enum FlowEdit {
	Layout(Document),
	Inspect(u32),
}

impl FlowLink {
	pub fn open(
		ui: &Ui<'_>,
		workbench: impl AsRef<Path>,
		document: impl AsRef<Path>,
		wake: impl Fn() -> bool + Send + 'static,
	) -> io::Result<Self> {
		let doc = Document::parse(&std::fs::read_to_string(document.as_ref())?).map_err(io::Error::other)?;
		let link = WorkbenchLink::launch(ui, workbench.as_ref(), document.as_ref(), wake, "--live-flow", None)?;
		Ok(Self(link, std::cell::RefCell::new(Revision { epoch: 0, doc }), Arc::new(())))
	}
	/// Return false for rejected edits. Never invoke commit during captured input.
	pub fn receive(
		&self,
		ui: &Ui<'_>,
		allow: bool,
		commit: impl FnOnce(unuit_workbench::flow_codegen::Document) -> bool,
	) -> io::Result<bool> {
		self.receive_edit(ui, allow, |e| match e {
			FlowEdit::Layout(d) => commit(d),
			FlowEdit::Inspect(_) => false,
		})
	}
	/// Publish an authoritative design and optional inspector selection. Call on the
	/// UI thread before installing local changes. No model fields or pixels cross.
	pub fn publish(&self, ui: &Ui<'_>, doc: &Document, selection: Option<u32>, samples: &Samples) -> io::Result<()> {
		if !self.0.current(ui) || selection.is_some_and(|k| doc.kind(k).is_none()) {
			return Err(io::ErrorKind::InvalidInput.into());
		}
		// Bound snapshots independently of acknowledgements. The writer
		// holds this permit until it has consumed the complete frame.
		if Arc::strong_count(&self.2) > 1 {
			return Err(io::ErrorKind::WouldBlock.into());
		}
		let mut r = self.1.try_borrow_mut().map_err(|_| io::ErrorKind::WouldBlock)?;
		let epoch = r.epoch.checked_add(u64::from(doc != &r.doc)).ok_or(io::ErrorKind::InvalidData)?;
		let data = format!("{epoch} {}\n{}\n{}", selection.unwrap_or(0), samples.encode(), doc.encode());
		self.0.send.try_send(Packet::Sync(data, self.2.clone())).map_err(|e| match e {
			std::sync::mpsc::TrySendError::Full(_) => io::ErrorKind::WouldBlock,
			std::sync::mpsc::TrySendError::Disconnected(_) => io::ErrorKind::BrokenPipe,
		})?;
		if epoch != r.epoch {
			*r = Revision { epoch, doc: doc.clone() }
		}
		Ok(())
	}
	/// An inspector selection is a design ID, never a command or product selection.
	pub fn receive_edit(&self, ui: &Ui<'_>, allow: bool, commit: impl FnOnce(FlowEdit) -> bool) -> io::Result<bool> {
		let link = &self.0;
		let source = link.pending.try_recv().map_err(|e| match e {
			std::sync::mpsc::TryRecvError::Empty => io::ErrorKind::WouldBlock,
			std::sync::mpsc::TryRecvError::Disconnected => io::ErrorKind::BrokenPipe,
		})??;
		let accepted = allow && link.current(ui) && !ui.deck.busy() && self.1.borrow_mut().accept(&source, commit);
		link.send
			.try_send(Packet::Code(if accepted { 0 } else { u32::MAX }))
			.map_err(|_| io::ErrorKind::BrokenPipe)?;
		Ok(accepted)
	}
}
impl Revision {
	fn accept(&mut self, s: &str, commit: impl FnOnce(FlowEdit) -> bool) -> bool {
		let Some((epoch, body)) = s.split_once('\n') else { return false };
		if epoch.parse::<u64>().ok() != Some(self.epoch) {
			return false;
		}
		if let Some(k) = body.strip_prefix("INSPECT ") {
			return k
				.parse()
				.ok()
				.is_some_and(|k| self.doc.kind(k).is_some() && commit(FlowEdit::Inspect(k)));
		}
		let Ok(d) = Document::parse(body) else { return false };
		let Some(next) = self.epoch.checked_add(1) else { return false };
		if !commit(FlowEdit::Layout(d.clone())) {
			return false;
		}
		self.epoch = next;
		self.doc = d;
		true
	}
}
#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn stale_and_rejected_flow_do_not_commit() {
		let mut rev = Revision {
			epoch: 1,
			doc: Document::parse("UNFLOW|1\nview|2|0").unwrap(),
		};
		assert!(!rev.accept("0\nUNFLOW|1\nview|3|0", |_| panic!()));
		assert!(!rev.accept("1\nUNFLOW|1\nview|3|0", |_| false));
		assert!(rev.accept("1\nINSPECT 2", |e| matches!(e, FlowEdit::Inspect(2))));
		assert_eq!(rev.epoch, 1);
		assert!(rev.accept("1\nUNFLOW|1\nview|3|0", |_| true));
		assert_eq!(rev.epoch, 2);
		assert!(!rev.accept("2\nINSPECT 2", |_| panic!()));
	}
	#[test]
	fn bounded_frames() {
		assert!(frame(&mut &u32::MAX.to_le_bytes()[..]).is_err());
		assert!(frame(&mut &[3, 0, 0, 0, 1][..]).is_err());
		assert_eq!(frame(&mut &[1, 0, 0, 0, 65][..]).unwrap().as_deref(), Some("A"));
		assert!(frame(&mut &[][..]).unwrap().is_none());
	}
}

#[test]
fn independent_windows_and_adaptive_cost() {
	use std::time::Duration as D;
	let mut cache = RasterCache::default();
	for w in 1..=4 {
		assert!(matches!(
			cache.packet([w, w, 1, 7, 4, 4], 0, vec![w; 16]),
			Packet::Raster(_, None, _)
		));
	}
	for w in 1..=4 {
		assert!(
			matches!(cache.packet([w+4,w,1,7,4,4],w,vec![w;16]),Packet::Raster(_,Some([base,0,0,0,0]),data) if base==w && data.is_empty())
		);
	}
	assert_eq!(interval(1024, 1, D::ZERO), D::from_millis(100));
	assert_eq!(interval(1 << 23, 4, D::ZERO), D::from_secs(1));
	assert_eq!(interval(1024, 2, D::from_millis(30)), D::from_millis(600));
	assert_eq!(interval(1024, 4, D::from_secs(1)), D::from_secs(5));
}
#[test]
fn bounded_delta_and_base_identity() {
	let mut cache = RasterCache::default();
	let frame = |seq, id| [seq, 1, 1, id, 8, 4];
	let mut pixels = vec![0; 32];
	assert!(matches!(cache.packet(frame(1, 7), 0, pixels.clone()), Packet::Raster(_, None, _)));
	pixels[9] = 0xff0000ff;
	assert!(matches!(cache.packet(frame(2,7),1,pixels.clone()),Packet::Raster(_,Some([1,1,1,1,1]),data) if data==[255]));
	assert!(matches!(cache.packet(frame(3,7),2,pixels.clone()),Packet::Raster(_,Some([2,0,0,0,0]),data) if data.is_empty()));
	assert!(matches!(cache.packet(frame(4, 7), 2, pixels.clone()), Packet::Raster(_, None, _)));
	assert!(matches!(cache.packet(frame(5, 8), 4, pixels), Packet::Raster(_, None, _)));
	cache.clear();
	assert!(cache.0.is_empty())
}

#[test]
fn watch_matches_site_view_revision_and_capacity() {
	let (tx, rx) = sync_channel(1);
	let watch = Watch {
		site: (1, 2),
		id: 7,
		seq: 10,
		revision: Some(44),
		notified: false,
		due: std::time::Instant::now(),
	};
	assert!(!watch.notify((1, 1), 7, 45, &tx));
	assert!(!watch.notify((1, 2), 9, 45, &tx));
	assert!(!watch.notify((1, 2), 7, 44, &tx));
	assert!(watch.notify((1, 2), 7, 45, &tx));
	assert!(!watch.notify((1, 2), 7, 46, &tx));
	assert!(matches!(rx.try_recv(), Ok(Packet::Dirty(10, _))));
	assert!(rx.try_recv().is_err());
}
