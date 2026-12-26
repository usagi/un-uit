//! Interaction state machine for panning, zooming, selection, dragging, and wiring.

use crate::model::{FlowGroup, FlowNode, FlowScene, NodeButtonKind, PortSide, Viewport, estimate_node_size, port_world_pos};
use std::{borrow::Cow, collections::BTreeMap};
use unuit::{Bounds, area};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectCheck {
	pub allowed: bool,
	pub reason: Option<String>,
}

impl ConnectCheck {
	pub const fn allow() -> Self {
		Self {
			allowed: true,
			reason: None,
		}
	}

	pub fn deny(reason: impl Into<String>) -> Self {
		Self {
			allowed: false,
			reason: Some(reason.into()),
		}
	}
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WireRouting {
	#[default]
	Bezier,
	Orthogonal,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PendingWire {
	pub from_node: String,
	pub from_port: String,
	pub from_side: PortSide,
	pub start_screen: [f32; 2],
	pub cursor_world: [f32; 2],
	pub cursor_screen: [f32; 2],
	pub hovered_target: Option<(String, String, bool)>,
	pub deny_reason: Option<String>,
}

/// A tool of the strip at the bottom left.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum HudTool {
	ZoomOut,
	ZoomIn,
	Fit,
	AutoLayout,
	Snap,
	Route,
	Minimap,
}
impl HudTool {
	/// Every tool from left to right, with its width and its built-in label.
	const STRIP: [(Self, f32, &'static str); 7] = [
		(Self::ZoomOut, 28.0, "-"),
		(Self::ZoomIn, 28.0, "+"),
		(Self::Fit, 42.0, "Fit"),
		(Self::AutoLayout, 60.0, "Layout"),
		(Self::Snap, 48.0, "Snap"),
		(Self::Route, 52.0, "Route"),
		(Self::Minimap, 44.0, "Map"),
	];
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HudButton<'a> {
	pub tool: HudTool,
	pub bounds: Bounds,
	pub label: &'a str,
	/// Whether a switch, such as snapping, is on.
	pub on: bool,
}

/// What the user did. Apply the `Commit…` and editing commands to the document.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum FlowCommand {
	SelectNodes(Vec<String>),
	SelectGroup(Option<String>),
	SelectEdges(Vec<String>),
	CommitNodeMoves(Vec<(String, [f32; 2])>),
	/// A group was dragged. `moves` holds the new position of each of its nodes.
	CommitGroupMove {
		group_id: String,
		moves: Vec<(String, [f32; 2])>,
	},
	Connect {
		from_node: String,
		from_port: String,
		to_node: String,
		to_port: String,
	},
	DropWireOnCanvas {
		from_node: String,
		from_port: String,
		from_side: PortSide,
		world_pos: [f32; 2],
		screen_pos: [f32; 2],
	},
	DisconnectPort {
		node_id: String,
		port_name: String,
		side: PortSide,
	},
	Delete {
		node_ids: Vec<String>,
		edge_ids: Vec<String>,
	},
	NodeButton {
		node_id: String,
		kind: NodeButtonKind,
	},
	AutoLayout,
	FitView,
}

#[derive(Clone, Debug)]
enum DragState {
	None,
	PanCanvas {
		start_screen: [f32; 2],
		start_pan: [f32; 2],
	},
	MoveNodes {
		start_world: [f32; 2],
		origins: Vec<(String, [f32; 2])>,
		delta: [f32; 2],
	},
	MoveGroup {
		group_id: String,
		start_world: [f32; 2],
		delta: [f32; 2],
		member_ids: Vec<String>,
	},
	Marquee {
		start_screen: [f32; 2],
		current_screen: [f32; 2],
		additive: bool,
	},
	Wire(PendingWire),
	MinimapPan,
}

pub struct FlowController {
	pub viewport: Viewport,
	selected_nodes: Vec<String>,
	selected_group: Option<String>,
	selected_edges: Vec<String>,
	pub minimap_visible: bool,
	/// Draw the tool strip and let it take clicks. Turn it off to build your own from
	/// [`FlowController::use_tool`].
	pub hud_visible: bool,
	hud_labels: [Cow<'static, str>; 7],
	pub grid_snap: f32,
	pub wire_routing: WireRouting,
	pub anim_phase: f32,
	pub hovered_node: Option<String>,
	pub hovered_port: Option<(String, String, PortSide)>,
	drag: DragState,
}

impl Default for FlowController {
	fn default() -> Self {
		Self {
			viewport: Viewport::default(),
			selected_nodes: Vec::new(),
			selected_group: None,
			selected_edges: Vec::new(),
			minimap_visible: true,
			hud_visible: true,
			hud_labels: HudTool::STRIP.map(|(_, _, label)| label.into()),
			grid_snap: 20.0,
			wire_routing: WireRouting::Bezier,
			anim_phase: 0.0,
			hovered_node: None,
			hovered_port: None,
			drag: DragState::None,
		}
	}
}

impl FlowController {
	pub fn new() -> Self {
		Self::default()
	}

	pub fn selected_nodes(&self) -> &[String] {
		&self.selected_nodes
	}
	pub fn selected_edges(&self) -> &[String] {
		&self.selected_edges
	}
	pub fn selected_group(&self) -> Option<&str> {
		self.selected_group.as_deref()
	}
	/// Select exactly these nodes, and no edge or group.
	pub fn select_nodes<S: Into<String>>(&mut self, ids: impl IntoIterator<Item = S>) {
		self.clear_selection();
		self.selected_nodes.extend(ids.into_iter().map(Into::into));
	}
	/// Select exactly these edges, and no node or group.
	pub fn select_edges<S: Into<String>>(&mut self, ids: impl IntoIterator<Item = S>) {
		self.clear_selection();
		self.selected_edges.extend(ids.into_iter().map(Into::into));
	}
	/// Select this group alone.
	pub fn select_group(&mut self, id: impl Into<String>) {
		self.clear_selection();
		self.selected_group = Some(id.into());
	}
	pub fn clear_selection(&mut self) {
		self.selected_nodes.clear();
		self.selected_edges.clear();
		self.selected_group = None;
	}
	/// Drop selected items that `scene` no longer holds. Call after the document changed.
	pub fn prune_selection(&mut self, scene: &FlowScene) {
		self.selected_nodes.retain(|id| scene.node(id).is_some());
		self.selected_edges.retain(|id| scene.edges.iter().any(|e| &e.id == id));
		self.selected_group.take_if(|id| !scene.groups.iter().any(|g| &g.id == id));
	}

	/// Replace the label of a tool, for example with a translation. The widths stay.
	pub fn set_hud_label(&mut self, tool: HudTool, label: impl Into<Cow<'static, str>>) {
		if let Some(i) = HudTool::STRIP.iter().position(|(t, ..)| *t == tool) {
			self.hud_labels[i] = label.into();
		}
	}
	/// Do what a tool does. Also for menus, keys and buttons outside the graph.
	pub fn use_tool(&mut self, tool: HudTool, canvas_rect: Bounds, scene: &FlowScene) -> Option<FlowCommand> {
		let center = canvas_rect.center().into();
		match tool {
			HudTool::ZoomOut => self.viewport.zoom_at(canvas_rect, center, 1.0 / 1.2),
			HudTool::ZoomIn => self.viewport.zoom_at(canvas_rect, center, 1.2),
			HudTool::Fit => {
				self.fit_scene(canvas_rect, scene);
				return Some(FlowCommand::FitView);
			}
			HudTool::AutoLayout => return Some(FlowCommand::AutoLayout),
			HudTool::Snap => self.toggle_grid_snap(),
			HudTool::Route => self.toggle_wire_routing(),
			HudTool::Minimap => self.minimap_visible = !self.minimap_visible,
		}
		None
	}

	pub fn toggle_grid_snap(&mut self) {
		self.grid_snap = if self.grid_snap > 0.0 { 0.0 } else { 20.0 };
	}

	pub fn toggle_wire_routing(&mut self) {
		self.wire_routing = match self.wire_routing {
			WireRouting::Bezier => WireRouting::Orthogonal,
			WireRouting::Orthogonal => WireRouting::Bezier,
		};
	}

	/// Advance `anim_phase` for live pulse/execution animations. Returns `true` when changed.
	pub fn tick_animation(&mut self, dt_secs: f32) -> bool {
		if dt_secs <= 0.0 || !dt_secs.is_finite() {
			return false;
		}
		self.anim_phase = (self.anim_phase + dt_secs).rem_euclid(1000.0);
		true
	}

	pub fn fit_scene(&mut self, canvas_rect: Bounds, scene: &FlowScene) {
		if let Some(bounds) = scene.content_bounds() {
			self.viewport.fit_bounds(canvas_rect, bounds, 48.0);
		}
	}

	/// Frame the currently selected nodes (or selected group) at comfortable editing zoom.
	pub fn focus_selection(&mut self, canvas_rect: Bounds, scene: &FlowScene) {
		let ids: Vec<&str> = if !self.selected_nodes.is_empty() {
			self.selected_nodes.iter().map(String::as_str).collect()
		} else if let Some(gid) = &self.selected_group {
			scene
				.groups
				.iter()
				.find(|g| &g.id == gid)
				.map(|g| g.node_ids.iter().map(String::as_str).collect())
				.unwrap_or_default()
		} else {
			Vec::new()
		};
		if ids.is_empty() {
			self.fit_scene(canvas_rect, scene);
			return;
		}
		let mut min_x = f32::INFINITY;
		let mut min_y = f32::INFINITY;
		let mut max_x = f32::NEG_INFINITY;
		let mut max_y = f32::NEG_INFINITY;
		let mut any = false;
		for id in ids {
			if let Some(n) = scene.node(id) {
				let sz = estimate_node_size(n);
				min_x = min_x.min(n.pos[0]);
				min_y = min_y.min(n.pos[1]);
				max_x = max_x.max(n.pos[0] + sz[0]);
				max_y = max_y.max(n.pos[1] + sz[1]);
				any = true;
			}
		}
		if !any {
			self.fit_scene(canvas_rect, scene);
			return;
		}
		let bounds = area(min_x, min_y, (max_x - min_x).max(1.0), (max_y - min_y).max(1.0));
		self.viewport.fit_bounds(canvas_rect, bounds, 96.0);
		if self.viewport.zoom > 1.05 {
			let (cx, cy) = bounds.center();
			self.viewport.zoom = 0.95;
			self.viewport.pan = [cx - (canvas_rect.w / 0.95) * 0.5, cy - (canvas_rect.h / 0.95) * 0.5];
		}
	}

	pub fn pending_wire(&self) -> Option<&PendingWire> {
		match &self.drag {
			DragState::Wire(w) => Some(w),
			_ => None,
		}
	}

	pub fn marquee_rect(&self) -> Option<Bounds> {
		match &self.drag {
			DragState::Marquee {
				start_screen,
				current_screen,
				..
			} => {
				let x = start_screen[0].min(current_screen[0]);
				let y = start_screen[1].min(current_screen[1]);
				let w = (start_screen[0] - current_screen[0]).abs();
				let h = (start_screen[1] - current_screen[1]).abs();
				Some(area(x, y, w, h))
			}
			_ => None,
		}
	}

	/// Effective world position of a node including any active node/group drag delta.
	pub fn effective_node_pos(&self, node: &FlowNode) -> [f32; 2] {
		match &self.drag {
			DragState::MoveNodes { origins, delta, .. } => {
				if origins.iter().any(|(id, _)| id == &node.id) {
					return [node.pos[0] + delta[0], node.pos[1] + delta[1]];
				}
			}
			DragState::MoveGroup { member_ids, delta, .. } if member_ids.iter().any(|id| id == &node.id) => {
				return [node.pos[0] + delta[0], node.pos[1] + delta[1]];
			}
			_ => {}
		}
		node.pos
	}

	pub fn effective_positions_map(&self, scene: &FlowScene) -> BTreeMap<String, [f32; 2]> {
		scene.nodes.iter().map(|n| (n.id.clone(), self.effective_node_pos(n))).collect()
	}

	pub fn is_node_selected(&self, id: &str) -> bool {
		self.selected_nodes.iter().any(|x| x == id)
	}

	pub fn is_edge_selected(&self, id: &str) -> bool {
		self.selected_edges.iter().any(|x| x == id)
	}

	pub fn minimap_rect(&self, canvas_rect: Bounds) -> Option<Bounds> {
		if !self.minimap_visible || canvas_rect.w < 340.0 || canvas_rect.h < 220.0 {
			return None;
		}
		let w = 168.0f32.min(canvas_rect.w * 0.24);
		let h = 112.0f32.min(canvas_rect.h * 0.24);
		Some(area(canvas_rect.right() - w - 14.0, canvas_rect.bottom() - h - 14.0, w, h))
	}

	/// The tool strip at the bottom left, or nothing while [`Self::hud_visible`] is off.
	pub fn hud_buttons(&self, canvas_rect: Bounds) -> Vec<HudButton<'_>> {
		if !self.hud_visible {
			return Vec::new();
		}
		let mut x = canvas_rect.x + 14.0;
		HudTool::STRIP
			.iter()
			.zip(&self.hud_labels)
			.map(|(&(tool, w, _), label)| {
				let bounds = area(x, canvas_rect.bottom() - 42.0, w, 28.0);
				// Zooming stands apart from the rest.
				x += w + if tool == HudTool::ZoomIn { 8.0 } else { 4.0 };
				HudButton {
					tool,
					bounds,
					label,
					on: match tool {
						HudTool::Snap => self.grid_snap > 0.0,
						HudTool::Route => self.wire_routing == WireRouting::Orthogonal,
						HudTool::Minimap => self.minimap_visible,
						_ => false,
					},
				}
			})
			.collect()
	}

	pub fn on_wheel(&mut self, canvas_rect: Bounds, screen_pt: [f32; 2], delta_y: f32) -> bool {
		if !canvas_rect.contains(screen_pt[0], screen_pt[1]) {
			return false;
		}
		let factor = if delta_y > 0.0 { 1.12 } else { 1.0 / 1.12 };
		self.viewport.zoom_at(canvas_rect, screen_pt, factor);
		true
	}

	pub fn on_delete_key(&mut self) -> Option<FlowCommand> {
		if self.selected_nodes.is_empty() && self.selected_edges.is_empty() {
			return None;
		}
		Some(FlowCommand::Delete {
			node_ids: self.selected_nodes.clone(),
			edge_ids: self.selected_edges.clone(),
		})
	}

	pub fn on_pointer_down(
		&mut self,
		canvas_rect: Bounds,
		scene: &FlowScene,
		screen_pt: [f32; 2],
		pan_button: bool,
		additive: bool,
	) -> Vec<FlowCommand> {
		self.on_pointer_down_with_mods(canvas_rect, scene, screen_pt, pan_button, additive, false)
	}

	pub fn on_pointer_down_with_mods(
		&mut self,
		canvas_rect: Bounds,
		scene: &FlowScene,
		screen_pt: [f32; 2],
		pan_button: bool,
		additive: bool,
		alt: bool,
	) -> Vec<FlowCommand> {
		if !canvas_rect.contains(screen_pt[0], screen_pt[1]) {
			return Vec::new();
		}
		let mut cmds = Vec::new();

		if pan_button {
			self.drag = DragState::PanCanvas {
				start_screen: screen_pt,
				start_pan: self.viewport.pan,
			};
			return cmds;
		}

		// 1. HUD buttons
		let hit = |b: &HudButton<'_>| b.bounds.contains(screen_pt[0], screen_pt[1]);
		if let Some(tool) = self.hud_buttons(canvas_rect).into_iter().find(hit).map(|b| b.tool) {
			cmds.extend(self.use_tool(tool, canvas_rect, scene));
			return cmds;
		}

		// 2. Minimap pan
		if let Some(mm) = self.minimap_rect(canvas_rect)
			&& mm.contains(screen_pt[0], screen_pt[1])
		{
			self.pan_from_minimap(canvas_rect, mm, scene, screen_pt);
			self.drag = DragState::MinimapPan;
			return cmds;
		}

		let world_pt = self.viewport.screen_to_world(canvas_rect, screen_pt);

		// 3. Port handles (highest hit priority for wiring; Alt+Click disconnects)
		let port_hit_r = (11.0 / self.viewport.zoom.max(0.25)).max(8.0);
		for node in scene.nodes.iter().rev() {
			for p in node.outputs.iter().chain(node.inputs.iter()) {
				if let Some(pos) = port_world_pos(node, p.side, &p.name) {
					let dx = world_pt[0] - pos[0];
					let dy = world_pt[1] - pos[1];
					if dx * dx + dy * dy <= port_hit_r * port_hit_r {
						if alt {
							cmds.push(FlowCommand::DisconnectPort {
								node_id: node.id.clone(),
								port_name: p.name.clone(),
								side: p.side,
							});
							return cmds;
						}
						self.drag = DragState::Wire(PendingWire {
							from_node: node.id.clone(),
							from_port: p.name.clone(),
							from_side: p.side,
							start_screen: screen_pt,
							cursor_world: world_pt,
							cursor_screen: screen_pt,
							hovered_target: None,
							deny_reason: None,
						});
						return cmds;
					}
				}
			}
		}

		// 4. Nodes (buttons then body)
		for node in scene.nodes.iter().rev() {
			let sz = estimate_node_size(node);
			let nb = area(node.pos[0], node.pos[1], sz[0], sz[1]);
			if !nb.contains(world_pt[0], world_pt[1]) {
				continue;
			}
			// Check quick action buttons in top-right header strip.
			let btns = node_header_buttons(node, nb);
			for (btn_rect, kind) in btns {
				if btn_rect.contains(world_pt[0], world_pt[1]) {
					cmds.push(FlowCommand::NodeButton {
						node_id: node.id.clone(),
						kind,
					});
					return cmds;
				}
			}

			self.selected_group = None;
			self.selected_edges.clear();
			if additive {
				if self.is_node_selected(&node.id) {
					self.selected_nodes.retain(|x| x != &node.id);
				} else {
					self.selected_nodes.push(node.id.clone());
				}
			} else if !self.is_node_selected(&node.id) {
				self.selected_nodes = vec![node.id.clone()];
			}
			cmds.push(FlowCommand::SelectNodes(self.selected_nodes.clone()));
			cmds.push(FlowCommand::SelectGroup(None));

			if node.draggable {
				let origins: Vec<(String, [f32; 2])> = scene
					.nodes
					.iter()
					.filter(|n| n.draggable && self.is_node_selected(&n.id))
					.map(|n| (n.id.clone(), n.pos))
					.collect();
				if !origins.is_empty() {
					self.drag = DragState::MoveNodes {
						start_world: world_pt,
						origins,
						delta: [0.0, 0.0],
					};
				}
			}
			return cmds;
		}

		// 5. Group frames (drag moves all members together)
		if let Some(group) = hit_group(scene, world_pt) {
			self.selected_nodes.clear();
			self.selected_edges.clear();
			self.selected_group = Some(group.id.clone());
			cmds.push(FlowCommand::SelectNodes(Vec::new()));
			cmds.push(FlowCommand::SelectGroup(Some(group.id.clone())));
			self.drag = DragState::MoveGroup {
				group_id: group.id.clone(),
				start_world: world_pt,
				delta: [0.0, 0.0],
				member_ids: group.node_ids.clone(),
			};
			return cmds;
		}

		// 6. Empty canvas: Shift = marquee select, otherwise pan
		if additive {
			self.drag = DragState::Marquee {
				start_screen: screen_pt,
				current_screen: screen_pt,
				additive: true,
			};
		} else {
			self.selected_nodes.clear();
			self.selected_group = None;
			self.selected_edges.clear();
			cmds.push(FlowCommand::SelectNodes(Vec::new()));
			cmds.push(FlowCommand::SelectGroup(None));
			self.drag = DragState::PanCanvas {
				start_screen: screen_pt,
				start_pan: self.viewport.pan,
			};
		}
		cmds
	}

	pub fn on_pointer_move(
		&mut self,
		canvas_rect: Bounds,
		scene: &FlowScene,
		screen_pt: [f32; 2],
		can_connect: impl Fn(&str, &str, &str, &str) -> ConnectCheck,
	) -> bool {
		let world_pt = self.viewport.screen_to_world(canvas_rect, screen_pt);
		let mut dirty = false;

		match &mut self.drag {
			DragState::None => {
				let prev_node = self.hovered_node.clone();
				let prev_port = self.hovered_port.clone();
				self.hovered_port = find_hovered_port(scene, world_pt, self.viewport.zoom);
				self.hovered_node = scene
					.nodes
					.iter()
					.rev()
					.find(|n| {
						let sz = estimate_node_size(n);
						area(n.pos[0], n.pos[1], sz[0], sz[1]).contains(world_pt[0], world_pt[1])
					})
					.map(|n| n.id.clone());
				dirty = prev_node != self.hovered_node || prev_port != self.hovered_port;
			}
			DragState::PanCanvas { start_screen, start_pan } => {
				let z = self.viewport.zoom.max(0.01);
				self.viewport.pan = [
					start_pan[0] - (screen_pt[0] - start_screen[0]) / z,
					start_pan[1] - (screen_pt[1] - start_screen[1]) / z,
				];
				dirty = true;
			}
			DragState::MoveNodes { start_world, delta, .. } => {
				*delta = [world_pt[0] - start_world[0], world_pt[1] - start_world[1]];
				dirty = true;
			}
			DragState::MoveGroup { start_world, delta, .. } => {
				*delta = [world_pt[0] - start_world[0], world_pt[1] - start_world[1]];
				dirty = true;
			}
			DragState::Marquee { current_screen, .. } => {
				*current_screen = screen_pt;
				dirty = true;
			}
			DragState::Wire(wire) => {
				wire.cursor_world = world_pt;
				wire.cursor_screen = screen_pt;
				let mut deny_reason = None;
				wire.hovered_target = find_hovered_port(scene, world_pt, self.viewport.zoom).and_then(|(nid, pname, side)| {
					if side == wire.from_side || nid == wire.from_node {
						return None;
					}
					let check = match wire.from_side {
						PortSide::Output => can_connect(&wire.from_node, &wire.from_port, &nid, &pname),
						PortSide::Input => can_connect(&nid, &pname, &wire.from_node, &wire.from_port),
					};
					if !check.allowed {
						deny_reason = check.reason;
					}
					Some((nid, pname, check.allowed))
				});
				wire.deny_reason = deny_reason;
				dirty = true;
			}
			DragState::MinimapPan => {
				if let Some(mm) = self.minimap_rect(canvas_rect) {
					self.pan_from_minimap(canvas_rect, mm, scene, screen_pt);
					dirty = true;
				}
			}
		}
		dirty
	}

	pub fn on_pointer_up(&mut self, canvas_rect: Bounds, scene: &FlowScene) -> Vec<FlowCommand> {
		let drag = std::mem::replace(&mut self.drag, DragState::None);
		let mut cmds = Vec::new();
		match drag {
			DragState::MoveNodes { origins, delta, .. } => {
				if delta[0].abs() >= 1.0 || delta[1].abs() >= 1.0 {
					let snap = self.grid_snap;
					let moves = origins
						.into_iter()
						.map(|(id, p)| (id, [snap_val(p[0] + delta[0], snap), snap_val(p[1] + delta[1], snap)]))
						.collect();
					cmds.push(FlowCommand::CommitNodeMoves(moves));
				}
			}
			DragState::MoveGroup {
				group_id,
				delta,
				member_ids,
				..
			} => {
				if delta[0].abs() >= 1.0 || delta[1].abs() >= 1.0 {
					// Snap the distance, not each node, so that the group keeps its shape.
					let [dx, dy] = delta.map(|v| snap_val(v, self.grid_snap));
					let moves = scene
						.nodes
						.iter()
						.filter(|n| member_ids.contains(&n.id))
						.map(|n| (n.id.clone(), [n.pos[0] + dx, n.pos[1] + dy]))
						.collect();
					cmds.push(FlowCommand::CommitGroupMove { group_id, moves });
				}
			}
			DragState::Marquee {
				start_screen,
				current_screen,
				additive,
			} => {
				let x0 = start_screen[0].min(current_screen[0]);
				let y0 = start_screen[1].min(current_screen[1]);
				let x1 = start_screen[0].max(current_screen[0]);
				let y1 = start_screen[1].max(current_screen[1]);
				let w0 = self.viewport.screen_to_world(canvas_rect, [x0, y0]);
				let w1 = self.viewport.screen_to_world(canvas_rect, [x1, y1]);
				if !additive {
					self.selected_nodes.clear();
				}
				for n in &scene.nodes {
					let sz = estimate_node_size(n);
					let hit = n.pos[0] + sz[0] >= w0[0] && n.pos[0] <= w1[0] && n.pos[1] + sz[1] >= w0[1] && n.pos[1] <= w1[1];
					if hit && !self.is_node_selected(&n.id) {
						self.selected_nodes.push(n.id.clone());
					}
				}
				cmds.push(FlowCommand::SelectNodes(self.selected_nodes.clone()));
			}
			DragState::Wire(wire) => {
				if let Some((to_node, to_port, allowed)) = wire.hovered_target {
					if allowed {
						let (fn_, fp, tn, tp) = match wire.from_side {
							PortSide::Output => (wire.from_node, wire.from_port, to_node, to_port),
							PortSide::Input => (to_node, to_port, wire.from_node, wire.from_port),
						};
						cmds.push(FlowCommand::Connect {
							from_node: fn_,
							from_port: fp,
							to_node: tn,
							to_port: tp,
						});
					}
				} else {
					let dist = (wire.cursor_screen[0] - wire.start_screen[0]).hypot(wire.cursor_screen[1] - wire.start_screen[1]);
					if dist >= 14.0 {
						cmds.push(FlowCommand::DropWireOnCanvas {
							from_node: wire.from_node,
							from_port: wire.from_port,
							from_side: wire.from_side,
							world_pos: wire.cursor_world,
							screen_pos: wire.cursor_screen,
						});
					}
				}
			}
			_ => {}
		}
		cmds
	}

	fn pan_from_minimap(&mut self, canvas_rect: Bounds, mm: Bounds, scene: &FlowScene, screen_pt: [f32; 2]) {
		let Some(content) = scene.content_bounds() else {
			return;
		};
		let scale = ((mm.w - 12.0) / content.w).min((mm.h - 12.0) / content.h).max(0.001);
		let cx = content.x + (screen_pt[0] - (mm.x + 6.0)) / scale;
		let cy = content.y + (screen_pt[1] - (mm.y + 6.0)) / scale;
		let view_w = canvas_rect.w / self.viewport.zoom.max(0.01);
		let view_h = canvas_rect.h / self.viewport.zoom.max(0.01);
		self.viewport.pan = [cx - view_w * 0.5, cy - view_h * 0.5];
	}
}

pub fn node_header_buttons(node: &FlowNode, node_world_rect: Bounds) -> Vec<(Bounds, NodeButtonKind)> {
	let mut out = Vec::new();
	let mut rx = node_world_rect.right() - 22.0;
	let by = node_world_rect.y + 6.0;
	if node.deletable {
		out.push((area(rx, by, 16.0, 16.0), NodeButtonKind::Delete));
		rx -= 20.0;
	}
	if node.can_open_graph {
		out.push((area(rx, by, 16.0, 16.0), NodeButtonKind::OpenGraph));
		rx -= 20.0;
	}
	if node.can_trigger {
		out.push((area(rx, by, 16.0, 16.0), NodeButtonKind::Trigger));
	}
	out
}

fn find_hovered_port(scene: &FlowScene, world_pt: [f32; 2], zoom: f32) -> Option<(String, String, PortSide)> {
	let r = (12.0 / zoom.max(0.25)).max(9.0);
	for node in scene.nodes.iter().rev() {
		for p in node.outputs.iter().chain(node.inputs.iter()) {
			if let Some(pos) = port_world_pos(node, p.side, &p.name) {
				let dx = world_pt[0] - pos[0];
				let dy = world_pt[1] - pos[1];
				if dx * dx + dy * dy <= r * r {
					return Some((node.id.clone(), p.name.clone(), p.side));
				}
			}
		}
	}
	None
}

fn hit_group(scene: &FlowScene, world_pt: [f32; 2]) -> Option<&FlowGroup> {
	for g in scene.groups.iter().rev() {
		let mut min_x = f32::INFINITY;
		let mut min_y = f32::INFINITY;
		let mut max_x = f32::NEG_INFINITY;
		let mut max_y = f32::NEG_INFINITY;
		let mut any = false;
		for id in &g.node_ids {
			if let Some(n) = scene.node(id) {
				let sz = estimate_node_size(n);
				min_x = min_x.min(n.pos[0]);
				min_y = min_y.min(n.pos[1]);
				max_x = max_x.max(n.pos[0] + sz[0]);
				max_y = max_y.max(n.pos[1] + sz[1]);
				any = true;
			}
		}
		if any && area(min_x - 22.0, min_y - 44.0, (max_x - min_x) + 44.0, (max_y - min_y) + 66.0).contains(world_pt[0], world_pt[1]) {
			return Some(g);
		}
	}
	None
}

fn snap_val(v: f32, snap: f32) -> f32 {
	if snap > 0.0 { (v / snap).round() * snap } else { v.round() }
}
