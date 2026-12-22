//! Pure node-graph scene model, viewport transforms, and shared geometry.

use std::collections::HashSet;
use unuit::{Bounds, area};

/// Camera state mapping world-space coordinates to screen-space DIPs inside the canvas rect.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
	/// World coordinate shown at the canvas top-left (`canvas_rect.x, canvas_rect.y`).
	pub pan: [f32; 2],
	pub zoom: f32,
	pub min_zoom: f32,
	pub max_zoom: f32,
}

impl Default for Viewport {
	fn default() -> Self {
		Self {
			pan: [0.0, 0.0],
			zoom: 1.0,
			min_zoom: 0.12,
			max_zoom: 2.5,
		}
	}
}

impl Viewport {
	pub fn new(pan: [f32; 2], zoom: f32) -> Self {
		let mut vp = Self::default();
		vp.pan = pan;
		vp.zoom = zoom.clamp(vp.min_zoom, vp.max_zoom);
		vp
	}

	pub fn world_to_screen(&self, canvas_rect: Bounds, world: [f32; 2]) -> [f32; 2] {
		[
			canvas_rect.x + (world[0] - self.pan[0]) * self.zoom,
			canvas_rect.y + (world[1] - self.pan[1]) * self.zoom,
		]
	}

	pub fn screen_to_world(&self, canvas_rect: Bounds, screen: [f32; 2]) -> [f32; 2] {
		let z = self.zoom.max(0.01);
		[
			self.pan[0] + (screen[0] - canvas_rect.x) / z,
			self.pan[1] + (screen[1] - canvas_rect.y) / z,
		]
	}

	/// Zoom around `screen_pt` so the world point under the cursor remains stationary.
	pub fn zoom_at(&mut self, canvas_rect: Bounds, screen_pt: [f32; 2], factor: f32) {
		if !factor.is_finite() || factor <= 0.0 {
			return;
		}
		let anchor = self.screen_to_world(canvas_rect, screen_pt);
		let next_zoom = (self.zoom * factor).clamp(self.min_zoom, self.max_zoom);
		self.zoom = next_zoom;
		self.pan[0] = anchor[0] - (screen_pt[0] - canvas_rect.x) / next_zoom;
		self.pan[1] = anchor[1] - (screen_pt[1] - canvas_rect.y) / next_zoom;
	}

	/// Center and scale the viewport so `content` fits within `canvas_rect` minus `padding`.
	pub fn fit_bounds(&mut self, canvas_rect: Bounds, content: Bounds, padding: f32) {
		if canvas_rect.w <= 1.0 || canvas_rect.h <= 1.0 || content.w <= 0.0 || content.h <= 0.0 {
			return;
		}
		let avail_w = (canvas_rect.w - padding * 2.0).max(32.0);
		let avail_h = (canvas_rect.h - padding * 2.0).max(32.0);
		let zx = avail_w / content.w;
		let zy = avail_h / content.h;
		let zoom = zx.min(zy).clamp(self.min_zoom, self.max_zoom.min(1.15));
		self.zoom = zoom;
		let view_w = canvas_rect.w / zoom;
		let view_h = canvas_rect.h / zoom;
		let (cx, cy) = content.center();
		self.pan = [cx - view_w * 0.5, cy - view_h * 0.5];
	}

	pub fn world_bounds_to_screen(&self, canvas_rect: Bounds, world: Bounds) -> Bounds {
		let p = self.world_to_screen(canvas_rect, [world.x, world.y]);
		area(p[0], p[1], world.w * self.zoom, world.h * self.zoom)
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PortSide {
	Input,
	Output,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PortKind {
	Exec,
	Data,
	Table,
	Quantity,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NodeKind {
	Regular,
	ModuleInstance,
	Portal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EdgeStyle {
	Data,
	Exec,
	Live,
	TypeMismatch,
	Portal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NodeButtonKind {
	Delete,
	Trigger,
	OpenGraph,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FlowPort {
	pub name: String,
	pub label: String,
	pub side: PortSide,
	pub kind: PortKind,
	pub color: Option<u32>,
	pub type_label: Option<String>,
	pub badge: Option<String>,
	pub multi: bool,
}

impl FlowPort {
	pub fn new(name: impl Into<String>, label: impl Into<String>, side: PortSide, kind: PortKind) -> Self {
		Self {
			name: name.into(),
			label: label.into(),
			side,
			kind,
			color: None,
			type_label: None,
			badge: None,
			multi: false,
		}
	}

	pub fn with_color(mut self, color: u32) -> Self {
		self.color = Some(color);
		self
	}

	pub fn with_type_label(mut self, ty: impl Into<String>) -> Self {
		self.type_label = Some(ty.into());
		self
	}
}

#[derive(Clone, Debug, PartialEq)]
pub struct FlowNode {
	pub id: String,
	pub title: String,
	pub subtitle: String,
	pub kind: NodeKind,
	pub pos: [f32; 2],
	pub size: Option<[f32; 2]>,
	pub inputs: Vec<FlowPort>,
	pub outputs: Vec<FlowPort>,
	pub chips: Vec<(String, u32)>,
	pub badges: Vec<(String, u32)>,
	pub header_color: Option<u32>,
	pub active: bool,
	pub live_activity: bool,
	pub live_pulse: f32,
	pub draggable: bool,
	pub deletable: bool,
	pub can_trigger: bool,
	pub can_open_graph: bool,
	pub body_preview: Option<String>,
	pub warning: Option<String>,
}

impl FlowNode {
	pub fn new(id: impl Into<String>, title: impl Into<String>, subtitle: impl Into<String>, pos: [f32; 2]) -> Self {
		Self {
			id: id.into(),
			title: title.into(),
			subtitle: subtitle.into(),
			kind: NodeKind::Regular,
			pos,
			size: None,
			inputs: Vec::new(),
			outputs: Vec::new(),
			chips: Vec::new(),
			badges: Vec::new(),
			header_color: None,
			active: true,
			live_activity: false,
			live_pulse: 0.0,
			draggable: true,
			deletable: true,
			can_trigger: false,
			can_open_graph: false,
			body_preview: None,
			warning: None,
		}
	}
}

#[derive(Clone, Debug, PartialEq)]
pub struct FlowEdge {
	pub id: String,
	pub from_node: String,
	pub from_port: String,
	pub to_node: String,
	pub to_port: String,
	pub style: EdgeStyle,
	pub animated: bool,
	pub label: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FlowGroup {
	pub id: String,
	pub label: String,
	pub node_ids: Vec<String>,
	pub color: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FlowScene {
	pub nodes: Vec<FlowNode>,
	pub edges: Vec<FlowEdge>,
	pub groups: Vec<FlowGroup>,
}

impl FlowScene {
	pub fn node(&self, id: &str) -> Option<&FlowNode> {
		self.nodes.iter().find(|n| n.id == id)
	}

	/// Return all `(node_id, port_name, side)` tuples participating in at least one edge.
	pub fn connected_ports(&self) -> HashSet<(String, String, PortSide)> {
		let mut out = HashSet::with_capacity(self.edges.len() * 2);
		for e in &self.edges {
			out.insert((e.from_node.clone(), e.from_port.clone(), PortSide::Output));
			out.insert((e.to_node.clone(), e.to_port.clone(), PortSide::Input));
		}
		out
	}

	pub fn content_bounds(&self) -> Option<Bounds> {
		if self.nodes.is_empty() {
			return None;
		}
		let mut min_x = f32::INFINITY;
		let mut min_y = f32::INFINITY;
		let mut max_x = f32::NEG_INFINITY;
		let mut max_y = f32::NEG_INFINITY;
		for n in &self.nodes {
			let sz = estimate_node_size(n);
			min_x = min_x.min(n.pos[0]);
			min_y = min_y.min(n.pos[1]);
			max_x = max_x.max(n.pos[0] + sz[0]);
			max_y = max_y.max(n.pos[1] + sz[1]);
		}
		// Include generous space for comment-box headers above top nodes.
		let top_pad = if self.groups.is_empty() { 0.0 } else { 44.0 };
		let side_pad = if self.groups.is_empty() { 0.0 } else { 22.0 };
		Some(area(
			min_x - side_pad,
			min_y - top_pad,
			(max_x - min_x + side_pad * 2.0).max(1.0),
			(max_y - min_y + top_pad + side_pad).max(1.0),
		))
	}
}

pub const NODE_HEADER_H: f32 = 42.0;
pub const NODE_CHIPS_H: f32 = 18.0;
pub const NODE_PORT_ROW_H: f32 = 21.0;
pub const NODE_PORT_TOP_PAD: f32 = 6.0;
pub const NODE_BOTTOM_PAD: f32 = 8.0;
pub const NODE_WARN_H: f32 = 18.0;

/// Compute the deterministic header height before the first port row (shared by hit-testing and rendering).
pub fn node_ports_top_offset(node: &FlowNode) -> f32 {
	let mut y = NODE_HEADER_H;
	if !node.chips.is_empty() {
		y += NODE_CHIPS_H;
	}
	y + NODE_PORT_TOP_PAD
}

/// Deterministic node dimensions shared across layout, hit-testing, and rendering.
pub fn estimate_node_size(node: &FlowNode) -> [f32; 2] {
	if let Some(sz) = node.size {
		return sz;
	}
	let max_in = node.inputs.iter().map(|p| p.label.chars().count()).max().unwrap_or(0);
	let max_out = node.outputs.iter().map(|p| p.label.chars().count()).max().unwrap_or(0);
	let title_chars = node.title.chars().count();
	let port_need = ((max_in + max_out) as f32) * 7.2 + 56.0;
	let title_need = (title_chars as f32) * 8.2 + 64.0;
	let w = port_need.max(title_need).clamp(232.0, 276.0);

	let rows = node.inputs.len().max(node.outputs.len());
	let mut h = node_ports_top_offset(node) + (rows as f32) * NODE_PORT_ROW_H + NODE_BOTTOM_PAD;
	if node.warning.is_some() {
		h += NODE_WARN_H;
	}
	if rows == 0 {
		h = h.max(NODE_HEADER_H + if node.chips.is_empty() { 10.0 } else { NODE_CHIPS_H + 10.0 });
	}
	[w, h]
}

/// Exact world-space anchor coordinate of a port handle center.
pub fn port_world_pos(node: &FlowNode, side: PortSide, port_name: &str) -> Option<[f32; 2]> {
	let sz = estimate_node_size(node);
	let ports = match side {
		PortSide::Input => &node.inputs,
		PortSide::Output => &node.outputs,
	};
	let idx = ports.iter().position(|p| p.name == port_name)?;
	let x = match side {
		PortSide::Input => node.pos[0],
		PortSide::Output => node.pos[0] + sz[0],
	};
	let y = node.pos[1] + node_ports_top_offset(node) + (idx as f32 + 0.5) * NODE_PORT_ROW_H;
	Some([x, y])
}

/// Parse `#rgb` or `#rrggbb` (with or without leading `#`) into `0x00RRGGBB`.
pub fn parse_hex_color(raw: &str) -> Option<u32> {
	let hex = raw.trim().strip_prefix('#').unwrap_or(raw.trim());
	match hex.len() {
		3 => {
			let r = u8::from_str_radix(&hex[0..1], 16).ok()?;
			let g = u8::from_str_radix(&hex[1..2], 16).ok()?;
			let b = u8::from_str_radix(&hex[2..3], 16).ok()?;
			Some((u32::from(r * 17) << 16) | (u32::from(g * 17) << 8) | u32::from(b * 17))
		}
		6 => u32::from_str_radix(hex, 16).ok(),
		8 => u32::from_str_radix(&hex[0..6], 16).ok(),
		_ => None,
	}
}
