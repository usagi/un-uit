//! Persistent, edge-docked workspaces. No window handles, form values or IO.
use super::{Bounds, Dock, Edge, LayoutError, Slot};

/// Outer origin in desktop pixels, inner size in logical units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Floating {
	pub origin: [i32; 2],
	pub size: [u32; 2],
}
impl Floating {
	/// Keep the frame on the chosen display. Use work-area pixels when available.
	/// If the minimum cannot fit, return None so the host can rejoin the panel.
	pub fn fit(self, origin: [i32; 2], pixels: [u32; 2], scale: f64, minimum: [u32; 2]) -> Option<Self> {
		if !scale.is_finite() || scale <= 0. || self.size.contains(&0) {
			return None;
		}
		let mut result = self;
		for i in 0..2 {
			let limit = (pixels[i] as f64 / scale) as u32;
			if limit < minimum[i].max(1) {
				return None;
			}
			result.size[i] = self.size[i].clamp(minimum[i].max(1), limit);
			let occupied = (result.size[i] as f64 * scale) as u32;
			let start = i64::from(origin[i]);
			let end = start + i64::from(pixels[i].saturating_sub(occupied));
			result.origin[i] = i64::from(self.origin[i]).clamp(start, end) as i32;
		}
		Some(result)
	}
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Panel {
	id: u32,
	dock: Dock,
	float: Option<Floating>,
}
impl Panel {
	pub const fn new(id: u32, dock: Dock) -> Self {
		Self { id, dock, float: None }
	}
	pub fn id(self) -> u32 {
		self.id
	}
	pub fn edge(self) -> Edge {
		self.dock.edge
	}
	pub fn preferred(self) -> f32 {
		self.dock.preferred
	}
	pub fn floating(self) -> Option<Floating> {
		self.float
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceError {
	DuplicateId,
	UnknownPanel,
	InvalidPanel,
	InvalidIndex,
	InvalidSize,
	InvalidData,
	UnsupportedVersion,
	BufferTooSmall,
}
use WorkspaceError::*;
impl core::fmt::Display for WorkspaceError {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		write!(f, "workspace: {self:?}")
	}
}
impl core::error::Error for WorkspaceError {}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Workspace<const N: usize> {
	panels: [Panel; N],
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Arrangement<const N: usize> {
	pub center: Bounds,
	/// Outer to inner. A floating panel has no slot in the main surface.
	pub slots: [(u32, Option<Slot>); N],
}
impl<const N: usize> Arrangement<N> {
	pub fn slot(&self, id: u32) -> Option<Slot> {
		self.slots.iter().find(|p| p.0 == id)?.1
	}
}

/// Each record stores ID, edge, detached flag, preferred size and a window rectangle.
const RECORD: usize = 28;
const HEADER: usize = 8;
const LIMIT: usize = 256;
impl<const N: usize> Workspace<N> {
	pub fn new(panels: [Panel; N]) -> Result<Self, WorkspaceError> {
		if N > LIMIT {
			return Err(InvalidSize);
		}
		for (i, p) in panels.iter().enumerate() {
			if panels[..i].iter().any(|x| x.id == p.id) {
				return Err(DuplicateId);
			}
			if !p.dock.valid() {
				return Err(InvalidPanel);
			}
		}
		Ok(Self { panels })
	}
	pub fn panels(&self) -> &[Panel; N] {
		&self.panels
	}
	pub fn panel(&self, id: u32) -> Option<Panel> {
		self.panels.iter().find(|p| p.id == id).copied()
	}
	fn find(&mut self, id: u32) -> Result<&mut Panel, WorkspaceError> {
		self.panels.iter_mut().find(|p| p.id == id).ok_or(UnknownPanel)
	}
	/// A move to an edge also docks a floating panel. Index is the final order.
	pub fn move_to(&mut self, id: u32, edge: Edge, index: usize) -> Result<(), WorkspaceError> {
		if index >= N {
			return Err(InvalidIndex);
		}
		let old = self.panels.iter().position(|p| p.id == id).ok_or(UnknownPanel)?;
		if old < index {
			self.panels[old..=index].rotate_left(1)
		} else {
			self.panels[index..=old].rotate_right(1)
		}
		self.panels[index].dock.edge = edge;
		self.panels[index].float = None;
		Ok(())
	}
	pub fn resize(&mut self, id: u32, size: f32) -> Result<(), WorkspaceError> {
		let p = self.find(id)?;
		if !size.is_finite() || size < p.dock.min {
			return Err(InvalidSize);
		}
		p.dock.preferred = size;
		Ok(())
	}
	pub fn detach(&mut self, id: u32, geometry: Floating) -> Result<(), WorkspaceError> {
		if geometry.size.contains(&0) {
			return Err(InvalidSize);
		}
		self.find(id)?.float = Some(geometry);
		Ok(())
	}
	pub fn rejoin(&mut self, id: u32) -> Result<(), WorkspaceError> {
		self.find(id)?.float = None;
		Ok(())
	}
	pub fn arrange(&self, b: Bounds, min: [f32; 2]) -> Result<Arrangement<N>, LayoutError> {
		let stage = b.stage(
			min,
			self.panels
				.map(|p| if p.float.is_some() { Dock::fixed(p.edge(), 0.) } else { p.dock }),
		)?;
		Ok(Arrangement {
			center: stage.center,
			slots: core::array::from_fn(|i| {
				let p = self.panels[i];
				(p.id, p.float.is_none().then_some(stage.panels[i]))
			}),
		})
	}
	/// Preview a drop without modifying the live workspace. Commit by assigning
	/// the returned workspace after checking the resulting slots.
	pub fn preview(&self, id: u32, edge: Edge, index: usize) -> Result<Self, WorkspaceError> {
		let mut copy = *self;
		copy.move_to(id, edge, index)?;
		Ok(copy)
	}
	pub const fn encoded_len(&self) -> usize {
		HEADER + N * RECORD
	}
	pub fn encode<'a>(&self, out: &'a mut [u8]) -> Result<&'a [u8], WorkspaceError> {
		let out = out.get_mut(..self.encoded_len()).ok_or(BufferTooSmall)?;
		out[..4].copy_from_slice(b"UITW");
		out[4..6].copy_from_slice(&1_u16.to_le_bytes());
		out[6..8].copy_from_slice(&(N as u16).to_le_bytes());
		for (p, r) in self.panels.iter().zip(out[HEADER..].as_chunks_mut::<RECORD>().0) {
			r.fill(0);
			r[..4].copy_from_slice(&p.id.to_le_bytes());
			r[4] = match p.edge() {
				Edge::Left => 0,
				Edge::Right => 1,
				Edge::Top => 2,
				Edge::Bottom => 3,
			};
			r[8..12].copy_from_slice(&p.preferred().to_le_bytes());
			if let Some(f) = p.float {
				r[5] = 1;
				for i in 0..2 {
					r[12 + i * 4..16 + i * 4].copy_from_slice(&f.origin[i].to_le_bytes());
					r[20 + i * 4..24 + i * 4].copy_from_slice(&f.size[i].to_le_bytes());
				}
			}
		}
		Ok(out)
	}
	/// Decode into a copy of current defaults. Unknown IDs are skipped; new
	/// IDs follow in declaration order. Reject duplicate IDs and malformed records.
	pub fn restored(&self, data: &[u8]) -> Result<Self, WorkspaceError> {
		if data.len() < HEADER || &data[..4] != b"UITW" {
			return Err(InvalidData);
		}
		if data[4..6] != 1_u16.to_le_bytes() {
			return Err(UnsupportedVersion);
		}
		let count = u16::from_le_bytes([data[6], data[7]]) as usize;
		if count > LIMIT || data.len() != HEADER + count * RECORD {
			return Err(InvalidData);
		}
		let mut next = *self;
		let mut index = 0;
		let records = &data[HEADER..];
		for (j, r) in records.as_chunks::<RECORD>().0.iter().enumerate() {
			let word = |at: usize| u32::from_le_bytes(r[at..at + 4].try_into().unwrap());
			let id = word(0);
			if records[..j * RECORD].as_chunks::<RECORD>().0.iter().any(|p| p[..4] == r[..4]) {
				return Err(DuplicateId);
			}
			let edge = match r[4] {
				0 => Edge::Left,
				1 => Edge::Right,
				2 => Edge::Top,
				3 => Edge::Bottom,
				_ => return Err(InvalidData),
			};
			let preferred = f32::from_bits(word(8));
			if !preferred.is_finite() || preferred < 0. || r[6..8] != [0; 2] {
				return Err(InvalidData);
			}
			let float = match r[5] {
				0 if r[12..].iter().all(|&b| b == 0) => None,
				1 if word(20) > 0 && word(24) > 0 => Some(Floating {
					origin: [word(12) as i32, word(16) as i32],
					size: [word(20), word(24)],
				}),
				_ => return Err(InvalidData),
			};
			let Some(default) = self.panel(id) else { continue };
			next.move_to(id, edge, index)?;
			next.panels[index].dock.preferred = preferred.max(default.dock.min);
			next.panels[index].float = float;
			index += 1;
		}
		Ok(next)
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::area;
	fn defaults() -> Workspace<2> {
		Workspace::new([
			Panel::new(41, Dock::new(Edge::Left, 120., 200.)),
			Panel::new(42, Dock::new(Edge::Right, 200., 350.).collapse(1, 30.)),
		])
		.unwrap()
	}
	const WINDOW: Floating = Floating {
		origin: [-1700, 340],
		size: [820, 550],
	};
	#[test]
	fn preview_float_restore_and_rejoin() {
		let old = defaults();
		let mut live = old.preview(42, Edge::Left, 0).unwrap();
		assert_eq!(old, defaults());
		assert_eq!(live.panels()[0].id(), 42);
		live.resize(42, 290.).unwrap();
		let frame = area(0., 0., 1240., 740.);
		let expected = live.arrange(frame, [410., 320.]).unwrap();
		live.detach(42, WINDOW).unwrap();
		assert_eq!(live.arrange(frame, [410., 320.]).unwrap().slot(42), None);
		let mut buf = [0; 64];
		let mut restored = old.restored(live.encode(&mut buf).unwrap()).unwrap();
		assert_eq!(restored, live);
		restored.rejoin(42).unwrap();
		let small = restored.arrange(area(0., 0., 600., 700.), [410., 320.]).unwrap();
		assert!(small.slot(42).unwrap().folded);
		assert_eq!(restored.arrange(frame, [410., 320.]).unwrap(), expected);
	}
	#[test]
	fn decode_is_transactional_and_migrates_only_known_ids() {
		let mut old = defaults();
		old.detach(42, WINDOW).unwrap();
		let mut buf = [0; 64];
		old.encode(&mut buf).unwrap();
		let new = Workspace::new([
			Panel::new(17, Dock::fixed(Edge::Top, 44.)),
			Panel::new(42, Dock::new(Edge::Right, 400., 520.)),
		])
		.unwrap();
		let r = new.restored(&buf).unwrap();
		assert_eq!(r.panels()[0].id(), 42);
		assert_eq!(r.panel(42).unwrap().preferred(), 400.);
		assert_eq!(r.panel(42).unwrap().floating(), Some(WINDOW));
		assert_eq!(r.panels()[1], new.panels()[0]);
		for n in 0..buf.len() {
			assert!(new.restored(&buf[..n]).is_err())
		}
		let mut bad = buf;
		bad[4] = 2;
		assert_eq!(new.restored(&bad), Err(UnsupportedVersion));
		bad = buf;
		bad[36] = 41;
		assert_eq!(new.restored(&bad), Err(DuplicateId));
		bad = buf;
		bad[16..20].copy_from_slice(&f32::NAN.to_le_bytes());
		assert_eq!(new.restored(&bad), Err(InvalidData));
		bad = buf;
		bad[56..60].fill(0);
		assert_eq!(new.restored(&bad), Err(InvalidData));
		assert_eq!(new.panels()[0].id(), 17);
		assert_eq!(old.encode(&mut [0; 40]), Err(BufferTooSmall));
	}
	#[test]
	fn removed_display_and_mixed_density() {
		assert_eq!(WINDOW.fit([-1920, 0], [1920, 1080], 1., [400, 300]), Some(WINDOW));
		assert_eq!(
			WINDOW.fit([0, 0], [1200, 900], 1.5, [400, 300]),
			Some(Floating {
				origin: [0, 75],
				size: [800, 550]
			})
		);
		assert_eq!(WINDOW.fit([0, 0], [720, 480], 2., [400, 300]), None);
		assert_eq!(WINDOW.fit([0, 0], [720, 480], 0., [400, 300]), None)
	}
	#[test]
	fn detached_track_never_rounds_center_below_minimum() {
		let mut board = Workspace::new([
			Panel::new(1, Dock::new(Edge::Left, 220., 286.).collapse(3, 32.)),
			Panel::new(2, Dock::new(Edge::Right, 250., 346.).collapse(2, 32.)),
			Panel::new(3, Dock::new(Edge::Right, 260., 360.).collapse(1, 32.)),
		])
		.unwrap();
		board.detach(3, WINDOW).unwrap();
		for width in 516..=1920 {
			let view = board.arrange(area(0., 50., width as f32, 622.), [420., 350.]).unwrap();
			assert!(view.center.w >= 420., "width {width}: {:?}", view.center);
			assert_eq!(view.slot(1).unwrap().bounds.right(), view.center.x);
			assert_eq!(view.center.right(), view.slot(2).unwrap().bounds.x);
		}
	}
	#[test]
	fn rejected_operations_leave_order_and_size_alone() {
		let mut w = defaults();
		assert_eq!(w.move_to(41, Edge::Bottom, 2), Err(InvalidIndex));
		assert_eq!(w.resize(42, 1.), Err(InvalidSize));
		assert_eq!(w.rejoin(0), Err(UnknownPanel));
		assert_eq!(w, defaults());
		assert_eq!(Workspace::new([w.panels()[0]; 2]), Err(DuplicateId));
	}
}
