//! A satellite is a model-controlled secondary window. Transfer the actual
//! Form objects and rebuild OS input state at each ownership boundary.
use super::*;
use unuit::layout::docking::Floating;
use winit::dpi::PhysicalPosition;

pub(super) struct Satellite<S, K> {
	ids: Vec<K>,
	applied: Option<Floating>,
	read: fn(&S) -> Option<Floating>,
	write: fn(&mut S, Option<Floating>),
}

impl<S, K: Copy + Eq + std::fmt::Debug> WindowSpec<S, K> {
	/// Bind a child window to an optional saved rectangle. Some detaches,
	/// None rejoins. Call Changed after modifying the model. The setter receives
	/// native geometry changes and None on close. Use Keep to veto CloseRequested.
	/// IDs identify retained panes from the first page of the main window.
	/// Supply an empty list for model-driven custom graphics.
	pub fn satellite(
		mut self,
		ids: impl IntoIterator<Item = K>,
		read: fn(&S) -> Option<Floating>,
		write: fn(&mut S, Option<Floating>),
	) -> Self {
		self.satellite = Some(Satellite {
			applied: None,
			ids: ids.into_iter().collect(),
			read,
			write,
		});
		self.options.attributes.active = false;
		self
	}
	pub(super) fn remember(&mut self, model: &mut S) {
		let (Some(s), Some(out)) = (&mut self.satellite, &self.present.output) else {
			return;
		};
		let Some(mut g) = (s.read)(model) else { return };
		let w = &out.window;
		if w.is_minimized() == Some(true) || w.is_maximized() {
			return;
		}
		let size = w.inner_size().to_logical::<u32>(w.scale_factor());
		if size.width == 0 || size.height == 0 {
			return;
		}
		g.size = [size.width, size.height];
		if let Ok(pos) = w.outer_position() {
			g.origin = [pos.x, pos.y]
		}
		s.applied = Some(g);
		(s.write)(model, Some(g));
	}
	pub(super) fn forget(&self, model: &mut S) {
		if let Some(s) = &self.satellite {
			(s.write)(model, None)
		}
	}
	fn place(&mut self, events: &ActiveEventLoop, geometry: Floating) -> bool {
		let min = [
			self.options
				.width
				.saturating_add(self.options.margin.saturating_mul(2))
				.saturating_add(1),
			self.pages[0]
				.composition
				.as_ref()
				.map_or(0, |c| c.height.ceil() as u32)
				.saturating_add(self.options.margin.saturating_mul(2))
				.saturating_add(1),
		];
		let [x, y] = geometry.origin;
		let monitors = events.available_monitors().collect::<Vec<_>>();
		let selected = monitors
			.iter()
			.find(|m| {
				let p = m.position();
				let sz = m.size();
				(x as i64 - p.x as i64) >= 0
					&& (x as i64 - p.x as i64) < sz.width as i64
					&& (y as i64 - p.y as i64) >= 0
					&& (y as i64 - p.y as i64) < sz.height as i64
			})
			.cloned()
			.or_else(|| events.primary_monitor())
			.or_else(|| monitors.first().cloned());
		let mut attr = self.options.attributes.clone();
		attr.position = None;
		let mut size = geometry.size;
		if let Some(m) = selected {
			let p = m.position();
			let sz = m.size();
			// Allow space around decorations even on platforms lacking work-area APIs.
			let margin = ((32. * m.scale_factor()).ceil() as u32).min(u32::MAX / 2);
			let limits = [sz.width.saturating_sub(2 * margin), sz.height.saturating_sub(2 * margin)];
			let Some(f) = geometry.fit(
				[p.x.saturating_add_unsigned(margin), p.y.saturating_add_unsigned(margin)],
				limits,
				m.scale_factor(),
				min,
			) else {
				return false;
			};
			attr = attr.with_position(PhysicalPosition::new(f.origin[0], f.origin[1]));
			size = f.size;
		} else if size.contains(&0) || size.iter().any(|v| *v > 32768) {
			return false;
		}
		let inner = LogicalSize::new(size[0], size[1]);
		if let Some(out) = &self.present.output {
			// Both workspaces keep this window open. Keep its lifetime and input router.
			if let Some(position) = attr.position {
				out.window.set_outer_position(position);
			}
			let _ = out.window.request_inner_size(inner);
		}
		self.satellite.as_mut().unwrap().applied = Some(geometry);
		self.options.attributes = attr.with_inner_size(inner);
		true
	}
}
impl<S, K: Copy + Eq + std::fmt::Debug> Desktop<S, K> {
	/// Retain form state when the model moves a panel across registered windows.
	/// Register the pane once on the main page. Return its current window ID.
	pub fn movable_panes(mut self, panels: impl IntoIterator<Item = K>, owner: fn(&S, K) -> K) -> Self {
		self.movable.extend(panels.into_iter().map(|k| (k, owner)));
		self
	}
	fn sync_movable(&mut self) -> Result<()> {
		for &(id, owner) in &self.movable {
			let target = owner(&self.model, id);
			let to = self
				.windows
				.iter()
				.position(|w| w.id == target && w.visible && !w.passive && w.pages[0].composition.is_some())
				.ok_or_else(|| format!("unavailable pane window {target:?}"))?;
			let from = self
				.windows
				.iter()
				.position(|w| w.pages[0].panes.contains(id))
				.ok_or("missing movable pane")?;
			if from == to {
				continue;
			}
			let (left, right) = self.windows.split_at_mut(from.max(to));
			let (src, dst) = if from < to {
				(&mut left[from], &mut right[0])
			} else {
				(&mut right[0], &mut left[to])
			};
			let page = &mut src.pages[0];
			page.panes.transfer(
				&mut dst.pages[0].panes,
				&[id],
				dst.options.style,
				&mut page.form,
				src.present.output.as_ref().map(|o| o.window.as_ref()),
			);
			src.invalidate();
			dst.invalidate();
		}
		Ok(())
	}
	pub(super) fn check_satellites(&self) -> Result<()> {
		let main = &self.windows[0];
		for (i, (id, _)) in self.movable.iter().enumerate() {
			if !main.pages[0].panes.contains(*id)
				|| self.movable[..i].iter().any(|(k, _)| k == id)
				|| self
					.windows
					.iter()
					.any(|w| w.satellite.as_ref().is_some_and(|sat| sat.ids.contains(id)) || w.pages[0].scrubs.iter().any(|(k, _)| k == id))
				|| self.windows[1..].iter().any(|w| w.pages[0].panes.contains(*id))
			{
				return Err(format!("invalid movable pane {id:?}").into());
			}
		}
		if main.satellite.is_some() {
			return Err("main window cannot be a satellite".into());
		}
		for (i, w) in self.windows.iter().enumerate().skip(1) {
			let Some(s) = &w.satellite else { continue };
			if w.passive || w.pages.len() != 1 || !w.pages[0].panes.is_empty() || (!s.ids.is_empty() && w.pages[0].composition.is_none()) {
				return Err("a satellite requires one dedicated interactive page".into());
			}
			for (n, id) in s.ids.iter().enumerate() {
				if !main.pages[0].panes.contains(*id)
					|| s.ids[..n].contains(id)
					|| self.windows[..i]
						.iter()
						.any(|w| w.satellite.as_ref().is_some_and(|s| s.ids.contains(id)))
					|| w.pages[0].scrubs.iter().any(|(k, _)| k == id)
				{
					return Err(format!("invalid satellite pane {id:?}").into());
				}
			}
		}
		Ok(())
	}
	fn transfer(&mut self, i: usize, detach: bool) -> Result<()> {
		let (a, b) = self.windows.split_at_mut(i);
		let main = &mut a[0];
		let child = &mut b[0];
		let ids = &child.satellite.as_ref().unwrap().ids;
		if !ids.is_empty() {
			let (from, to, style, source) = if detach {
				(&mut main.pages[0], &mut child.pages[0], child.options.style, &main.present.output)
			} else {
				(&mut child.pages[0], &mut main.pages[0], main.options.style, &child.present.output)
			};
			from.panes.transfer(
				&mut to.panes,
				ids,
				style,
				&mut from.form,
				source.as_ref().map(|o| o.window.as_ref()),
			);
		}
		main.invalidate();
		child.invalidate();
		if detach {
			child.visible = true
		} else {
			child.retire(None)?
		}
		Ok(())
	}
}

impl<S, K: Copy + Eq + std::fmt::Debug, M, F: FnMut(&mut Desktop<S, K>, usize, Signal<K, M>, ReplyTo<K, M>) -> Result<Effect<K>>>
	Runner<S, K, M, F>
{
	pub(super) fn reconcile(&mut self, e: &ActiveEventLoop) -> Result<()> {
		if !self.resumed {
			return Ok(());
		}
		for i in 1..self.desktop.windows.len() {
			let w = &mut self.desktop.windows[i];
			let Some(s) = &w.satellite else { continue };
			let geometry = (s.read)(&self.desktop.model);
			if w.visible
				&& (w.present.output.is_none() || geometry != s.applied)
				&& let Some(g) = geometry
				&& !w.place(e, g)
			{
				w.forget(&mut self.desktop.model);
				self.desktop.transfer(i, false)?;
				continue;
			}
			if geometry.is_some() == w.visible {
				continue;
			}
			if let Some(g) = geometry {
				if !w.place(e, g) {
					w.forget(&mut self.desktop.model);
					continue;
				}
				self.desktop.transfer(i, true)?;
				if let Err(err) = self.drive(e, i, None) {
					let is_hook_err = err.downcast_ref::<WindowCreatedError>().is_some();
					let child = &mut self.desktop.windows[i];
					if child.present.output.is_some() {
						return Err(err);
					}
					child.forget(&mut self.desktop.model);
					self.desktop.transfer(i, false)?;
					if is_hook_err {
						return Err(err);
					}
					eprintln!("satellite unavailable, panel rejoined: {err}");
				}
			}
		}
		// An Opened hook may commit a replacement after the source was visited.
		// Move controls first, then retire windows which lost their last tab.
		self.desktop.sync_movable()?;
		for i in 1..self.desktop.windows.len() {
			let w = &self.desktop.windows[i];
			if w.visible && w.satellite.as_ref().is_some_and(|s| (s.read)(&self.desktop.model).is_none()) {
				self.desktop.transfer(i, false)?
			}
		}
		Ok(())
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use unuit_ui::Input;
	fn host(id: u32) -> WindowSpec<u32, u32> {
		let page =
			Page::new(1, Form::new([unuit_ui::Control::button(1)]).unwrap()).compose(200., |_, b| Layout::new(b, 0, []), |_, _, _| Ok(()));
		WindowSpec::new(id, Options::new("workspace", 320), page)
	}
	fn app() -> Desktop<u32, u32> {
		let mut main = host(1);
		main.pages[0]
			.panes
			.push(42, Form::new([Input::new(9, "Draft").history(8).build()]).unwrap());
		Desktop::new(0, main).window(host(2).satellite([42], |_| None, |_, _| {}))
	}
	#[test]
	fn transfer_changes_ownership_and_expires_old_replies() {
		let mut d = app();
		d.prepare().unwrap();
		for _ in 0..3 {
			d.transfer(1, true).unwrap();
			let address = d.windows[1].address();
			assert_eq!(d.target(address), Some(1));
			assert!(!d.windows[0].pages[0].panes.contains(42));
			assert!(d.windows[1].pages[0].panes.contains(42));
			d.transfer(1, false).unwrap();
			assert_eq!(d.target(address), None);
			assert!(d.windows[0].pages[0].panes.contains(42));
			assert!(d.windows[1].pages[0].panes.is_empty());
		}
	}
	#[test]
	fn malformed_satellites_do_not_move_a_pane() {
		for mut d in [
			app().window(host(3).satellite([42], |_| None, |_, _| {})),
			app().window(host(3).satellite([17], |_| None, |_, _| {})),
			app().window(host(3).passive().satellite([], |_| None, |_, _| {})),
		] {
			assert!(d.prepare().is_err());
			assert!(d.windows[0].pages[0].panes.contains(42));
		}
	}
}
