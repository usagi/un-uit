use std::collections::BTreeMap;
use std::time::Instant;
use unuit::area;
use unuit_canvas::Fonts;
use unuit_flow::layout::{
	LayoutEdge, LayoutGroup, LayoutNode, LayoutOptions, compute_group_bounds, find_open_position, layout_dag, layout_with_groups,
	resolve_overlaps,
};
use unuit_flow::software::{FlowPalette, render_flow};
use unuit_flow::{
	ConnectCheck, EdgeStyle, FlowCommand, FlowController, FlowEdge, FlowGroup, FlowNode, FlowPort, FlowScene, HudTool, PortKind, PortSide,
	Viewport, WireRouting, parse_hex_color, port_world_pos,
};

#[test]
fn viewport_zoom_at_keeps_anchor_fixed() {
	let rect = area(100.0, 50.0, 800.0, 600.0);
	let mut vp = Viewport::default();
	let cursor = [420.0, 310.0];
	let before = vp.screen_to_world(rect, cursor);
	vp.zoom_at(rect, cursor, 1.5);
	let after = vp.screen_to_world(rect, cursor);
	assert!((before[0] - after[0]).abs() < 1e-3);
	assert!((before[1] - after[1]).abs() < 1e-3);
}

#[test]
fn layout_dag_handles_cycles_and_prevents_overlap() {
	let nodes = vec![
		LayoutNode {
			id: "a".into(),
			width: 240.0,
			height: 100.0,
		},
		LayoutNode {
			id: "b".into(),
			width: 240.0,
			height: 120.0,
		},
		LayoutNode {
			id: "c".into(),
			width: 240.0,
			height: 90.0,
		},
	];
	let edges = vec![
		LayoutEdge {
			from: "a".into(),
			to: "b".into(),
		},
		LayoutEdge {
			from: "b".into(),
			to: "a".into(),
		}, // cycle
		LayoutEdge {
			from: "b".into(),
			to: "c".into(),
		},
	];
	let pos = layout_dag(&nodes, &edges, LayoutOptions::default());
	assert_eq!(pos.len(), 3);
	// a and b share an SCC column, so they stack vertically without overlapping.
	assert_eq!(pos["a"][0], pos["b"][0]);
	assert!(pos["b"][1] >= pos["a"][1] + 100.0);
	assert!(pos["c"][0] > pos["a"][0] + 240.0);
}

#[test]
fn layout_with_groups_and_open_position_work() {
	let nodes = vec![
		LayoutNode {
			id: "n1".into(),
			width: 240.0,
			height: 90.0,
		},
		LayoutNode {
			id: "n2".into(),
			width: 240.0,
			height: 90.0,
		},
		LayoutNode {
			id: "n3".into(),
			width: 240.0,
			height: 90.0,
		},
	];
	let edges = vec![LayoutEdge {
		from: "n1".into(),
		to: "n2".into(),
	}];
	let groups = vec![LayoutGroup {
		id: "g1".into(),
		node_ids: vec!["n1".into(), "n2".into()],
	}];
	let pos = layout_with_groups(&nodes, &edges, &groups, LayoutOptions::default());
	let bounds = compute_group_bounds(&nodes, &pos, &groups);
	assert_eq!(bounds.len(), 1);
	assert!(bounds[0].w > 240.0);

	let mut existing = BTreeMap::new();
	existing.insert("n1".into(), [100.0, 100.0]);
	let open = find_open_position(&nodes[..1], &existing, 240.0, 90.0, [100.0, 100.0], 24.0);
	assert_ne!(open, [100.0, 100.0]);
}

#[test]
fn controller_drag_wire_and_group_move() {
	let mut n1 = FlowNode::new("a", "Source", "ingress.test", [100.0, 100.0]);
	n1.outputs.push(FlowPort::new("out", "out", PortSide::Output, PortKind::Exec));
	let mut n2 = FlowNode::new("b", "Sink", "util.log", [450.0, 100.0]);
	n2.inputs.push(FlowPort::new("in", "in", PortSide::Input, PortKind::Exec));
	let scene = FlowScene {
		nodes: vec![n1.clone(), n2.clone()],
		edges: Vec::new(),
		groups: vec![FlowGroup {
			id: "g".into(),
			label: "Group".into(),
			node_ids: vec!["a".into(), "b".into()],
			color: parse_hex_color("#8dd9cd"),
		}],
	};

	let rect = area(0.0, 0.0, 1000.0, 700.0);
	let mut ctrl = FlowController::new();
	let out_pos = port_world_pos(&n1, PortSide::Output, "out").unwrap();
	let in_pos = port_world_pos(&n2, PortSide::Input, "in").unwrap();

	let cmds = ctrl.on_pointer_down(rect, &scene, out_pos, false, false);
	assert!(cmds.is_empty());
	assert!(ctrl.pending_wire().is_some());
	let dirty = ctrl.on_pointer_move(rect, &scene, in_pos, |_, _, _, _| ConnectCheck::allow());
	assert!(dirty);
	let up = ctrl.on_pointer_up(rect, &scene);
	assert_eq!(
		up,
		vec![FlowCommand::Connect {
			from_node: "a".into(),
			from_port: "out".into(),
			to_node: "b".into(),
			to_port: "in".into(),
		}]
	);

	// Drag node body with default 20px grid snap -> CommitNodeMoves rounded to 20px
	let _ = ctrl.on_pointer_down(rect, &scene, [160.0, 120.0], false, false);
	let _ = ctrl.on_pointer_move(rect, &scene, [210.0, 150.0], |_, _, _, _| ConnectCheck::allow());
	let snapped = ctrl.on_pointer_up(rect, &scene);
	assert_eq!(snapped, vec![FlowCommand::CommitNodeMoves(vec![("a".into(), [160.0, 140.0])])]);

	// Disable grid snap -> exact integer coordinates preserved
	ctrl.toggle_grid_snap();
	assert_eq!(ctrl.grid_snap, 0.0);
	let _ = ctrl.on_pointer_down(rect, &scene, [160.0, 120.0], false, false);
	let _ = ctrl.on_pointer_move(rect, &scene, [210.0, 150.0], |_, _, _, _| ConnectCheck::allow());
	let exact = ctrl.on_pointer_up(rect, &scene);
	assert_eq!(exact, vec![FlowCommand::CommitNodeMoves(vec![("a".into(), [150.0, 130.0])])]);

	// Focus selection centers on selected node
	ctrl.select_nodes(["b"]);
	ctrl.focus_selection(rect, &scene);
	assert!(ctrl.viewport.zoom >= 0.7 && ctrl.viewport.zoom <= 1.05);
}

#[test]
fn alt_click_disconnects_port_and_wire_drop_emits_command() {
	let mut n1 = FlowNode::new("a", "Source", "ingress.test", [100.0, 100.0]);
	n1.outputs
		.push(FlowPort::new("out", "out", PortSide::Output, PortKind::Data).with_type_label("json"));
	let mut n2 = FlowNode::new("b", "Sink", "util.log", [450.0, 100.0]);
	n2.inputs
		.push(FlowPort::new("in", "in", PortSide::Input, PortKind::Data).with_type_label("int"));
	let scene = FlowScene {
		nodes: vec![n1.clone(), n2.clone()],
		edges: Vec::new(),
		groups: Vec::new(),
	};
	let rect = area(0.0, 0.0, 1000.0, 700.0);
	let mut ctrl = FlowController::new();
	let out_pos = port_world_pos(&n1, PortSide::Output, "out").unwrap();
	let in_pos = port_world_pos(&n2, PortSide::Input, "in").unwrap();

	// Alt+Click disconnects port immediately
	let disc = ctrl.on_pointer_down_with_mods(rect, &scene, out_pos, false, false, true);
	assert_eq!(
		disc,
		vec![FlowCommand::DisconnectPort {
			node_id: "a".into(),
			port_name: "out".into(),
			side: PortSide::Output,
		}]
	);

	// Drag to incompatible port populates deny_reason
	let _ = ctrl.on_pointer_down(rect, &scene, out_pos, false, false);
	let _ = ctrl.on_pointer_move(rect, &scene, in_pos, |_, _, _, _| ConnectCheck::deny("type mismatch: json -> int"));
	assert_eq!(
		ctrl.pending_wire().and_then(|w| w.deny_reason.as_deref()),
		Some("type mismatch: json -> int")
	);
	assert!(ctrl.on_pointer_up(rect, &scene).is_empty());

	// Drag to empty space emits DropWireOnCanvas
	let _ = ctrl.on_pointer_down(rect, &scene, out_pos, false, false);
	let _ = ctrl.on_pointer_move(rect, &scene, [out_pos[0] + 120.0, out_pos[1] + 60.0], |_, _, _, _| {
		ConnectCheck::allow()
	});
	let dropped = ctrl.on_pointer_up(rect, &scene);
	assert!(
		matches!(dropped.as_slice(), [FlowCommand::DropWireOnCanvas { from_node, from_port, from_side: PortSide::Output, .. }] if from_node == "a" && from_port == "out")
	);

	// Orthogonal routing toggle & smoke
	ctrl.toggle_wire_routing();
	assert_eq!(ctrl.wire_routing, WireRouting::Orthogonal);
	assert!(ctrl.tick_animation(0.25));
}

#[test]
fn resolve_overlaps_separates_stacked_nodes() {
	let nodes = vec![
		LayoutNode {
			id: "a".into(),
			width: 240.0,
			height: 100.0,
		},
		LayoutNode {
			id: "b".into(),
			width: 240.0,
			height: 100.0,
		},
	];
	let mut pos = BTreeMap::new();
	pos.insert("a".into(), [100.0, 100.0]);
	pos.insert("b".into(), [100.0, 100.0]);
	resolve_overlaps(&nodes, &mut pos, 24.0, 24.0);
	let pa = pos["a"];
	let pb = pos["b"];
	let sep_x = pa[0] + 240.0 <= pb[0] || pb[0] + 240.0 <= pa[0];
	let sep_y = pa[1] + 100.0 <= pb[1] || pb[1] + 100.0 <= pa[1];
	assert!(sep_x || sep_y, "nodes still overlap: {pa:?} vs {pb:?}");
}

#[test]
fn layout_with_groups_keeps_comment_boxes_separate() {
	let nodes = vec![
		LayoutNode {
			id: "a1".into(),
			width: 240.0,
			height: 100.0,
		},
		LayoutNode {
			id: "a2".into(),
			width: 240.0,
			height: 100.0,
		},
		LayoutNode {
			id: "b1".into(),
			width: 240.0,
			height: 100.0,
		},
		LayoutNode {
			id: "b2".into(),
			width: 240.0,
			height: 100.0,
		},
	];
	let edges = vec![
		LayoutEdge {
			from: "a1".into(),
			to: "a2".into(),
		},
		LayoutEdge {
			from: "a2".into(),
			to: "b1".into(),
		},
		LayoutEdge {
			from: "b1".into(),
			to: "b2".into(),
		},
	];
	let groups = vec![
		LayoutGroup {
			id: "g1".into(),
			node_ids: vec!["a1".into(), "a2".into()],
		},
		LayoutGroup {
			id: "g2".into(),
			node_ids: vec!["b1".into(), "b2".into()],
		},
	];
	let pos = layout_with_groups(&nodes, &edges, &groups, LayoutOptions::default());
	let gbs = compute_group_bounds(&nodes, &pos, &groups);
	assert_eq!(gbs.len(), 2);
	let a = &gbs[0];
	let b = &gbs[1];
	let non_overlap = a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y;
	assert!(non_overlap, "groups overlapped: {a:?} vs {b:?}");
}

#[test]
fn software_render_60_nodes_115_edges_smoke() {
	let mut nodes = Vec::new();
	for i in 0..60usize {
		let col = i % 10;
		let row = i / 10;
		let mut n = FlowNode::new(
			format!("n{i}"),
			format!("Node {i}"),
			"flowgraph.test",
			[col as f32 * 310.0, row as f32 * 165.0],
		);
		n.inputs.push(FlowPort::new("exec_in", "exec", PortSide::Input, PortKind::Exec));
		n.inputs.push(FlowPort::new("value", "value", PortSide::Input, PortKind::Data));
		n.outputs.push(FlowPort::new("exec_out", "exec", PortSide::Output, PortKind::Exec));
		n.outputs.push(FlowPort::new("result", "result", PortSide::Output, PortKind::Data));
		n.chips.push(("pure".into(), 0x8dd9cd));
		nodes.push(n);
	}
	let mut edges = Vec::new();
	for i in 0..59usize {
		edges.push(FlowEdge {
			id: format!("e_exec_{i}"),
			from_node: format!("n{i}"),
			from_port: "exec_out".into(),
			to_node: format!("n{}", i + 1),
			to_port: "exec_in".into(),
			style: EdgeStyle::Exec,
			animated: true,
			label: None,
		});
		if i < 56 {
			edges.push(FlowEdge {
				id: format!("e_data_{i}"),
				from_node: format!("n{i}"),
				from_port: "result".into(),
				to_node: format!("n{}", i + 2),
				to_port: "value".into(),
				style: EdgeStyle::Data,
				animated: false,
				label: None,
			});
		}
	}
	let groups: Vec<FlowGroup> = (0..6usize)
		.map(|g| FlowGroup {
			id: format!("g{g}"),
			label: format!("Stage {g}"),
			node_ids: (g * 10..g * 10 + 10).map(|i| format!("n{i}")).collect(),
			color: Some(0x8dd9cd),
		})
		.collect();
	let scene = FlowScene { nodes, edges, groups };
	let mut ctrl = FlowController::new();
	let rect = area(0.0, 0.0, 1280.0, 720.0);
	ctrl.fit_scene(rect, &scene);

	let pal = FlowPalette::from_theme(true, 0x0b1020, 0x151d33, 0x2e3c60, 0xfff6e7, 0x9aa4b8, 0x8dd9cd, 0x2fd4bf);
	let mut regular = Fonts::system().expect("system font");
	let mut bold = Fonts::system().expect("system bold font");
	let mut buf = vec![0u32; 1280 * 720];

	let start = Instant::now();
	render_flow(&mut buf, 1280, 1.0, &mut regular, &mut bold, rect, &scene, &ctrl, &pal);
	let elapsed = start.elapsed();
	eprintln!("unuit-flow 60n/115e/6g fit frame: {:.2} ms", elapsed.as_secs_f64() * 1000.0);
	assert!(buf.iter().any(|&px| px != pal.canvas_bg));
}

fn two_grouped_nodes() -> FlowScene {
	let node = |id, x| FlowNode::new(id, id, "", [x, 103.0]);
	FlowScene {
		nodes: vec![node("a", 107.0), node("b", 520.0), node("alone", 1200.0)],
		groups: vec![FlowGroup {
			id: "g".into(),
			label: "G".into(),
			node_ids: vec!["a".into(), "b".into()],
			color: None,
		}],
		..FlowScene::default()
	}
}

#[test]
fn a_dragged_group_reports_every_new_position_and_keeps_its_shape() {
	let scene = two_grouped_nodes();
	let rect = area(0.0, 0.0, 1600.0, 900.0);
	let mut ctrl = FlowController::new();
	ctrl.hud_visible = false;
	let at = |ctrl: &FlowController, p| ctrl.viewport.world_to_screen(rect, p);
	// The frame reaches above its nodes.
	let from = at(&ctrl, [120.0, 80.0]);
	ctrl.on_pointer_down(rect, &scene, from, false, false);
	assert_eq!(ctrl.selected_group(), Some("g"));
	let to = at(&ctrl, [151.0, 69.0]);
	ctrl.on_pointer_move(rect, &scene, to, |_, _, _, _| ConnectCheck::allow());
	assert_eq!(
		ctrl.on_pointer_up(rect, &scene),
		[FlowCommand::CommitGroupMove {
			group_id: "g".into(),
			// 31 and -11 snap to 40 and -20.
			moves: vec![("a".into(), [147.0, 83.0]), ("b".into(), [560.0, 83.0])],
		}]
	);
}

#[test]
fn tools_take_labels_and_leave_when_hidden() {
	let scene = two_grouped_nodes();
	let rect = area(0.0, 0.0, 1600.0, 900.0);
	let mut ctrl = FlowController::new();
	ctrl.set_hud_label(HudTool::Snap, "吸着");
	let snap = ctrl.hud_buttons(rect).into_iter().find(|b| b.tool == HudTool::Snap).unwrap();
	assert_eq!((snap.label, snap.on, snap.bounds), ("吸着", true, area(192.0, 858.0, 48.0, 28.0)));
	let at = [snap.bounds.x + 4.0, snap.bounds.y + 4.0];
	assert!(ctrl.on_pointer_down(rect, &scene, at, false, false).is_empty());
	assert_eq!(ctrl.grid_snap, 0.0);
	assert_eq!(ctrl.use_tool(HudTool::AutoLayout, rect, &scene), Some(FlowCommand::AutoLayout));

	ctrl.hud_visible = false;
	assert!(ctrl.hud_buttons(rect).is_empty());
	ctrl.on_pointer_down(rect, &scene, at, false, false);
	assert_eq!(ctrl.grid_snap, 0.0, "a hidden tool must not react");
}

#[test]
fn selections_replace_each_other_and_forget_removed_items() {
	let mut scene = two_grouped_nodes();
	let mut ctrl = FlowController::new();
	ctrl.select_group("g");
	ctrl.select_nodes(["a", "alone"]);
	assert_eq!(ctrl.selected_group(), None);
	scene.nodes.pop();
	ctrl.prune_selection(&scene);
	assert_eq!(ctrl.selected_nodes(), ["a"]);
	ctrl.select_edges(["gone"]);
	assert!(ctrl.selected_nodes().is_empty());
	ctrl.prune_selection(&scene);
	assert!(ctrl.selected_edges().is_empty());
	ctrl.select_group("g");
	ctrl.clear_selection();
	assert_eq!(ctrl.selected_group(), None);
}
