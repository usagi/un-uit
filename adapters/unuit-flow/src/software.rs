//! Software renderer for `unuit-flow` built on `unuit-canvas`'s `Canvas` primitives.

use crate::controller::{FlowController, WireRouting, node_header_buttons};
use crate::model::{
	EdgeStyle, FlowNode, FlowScene, NODE_PORT_ROW_H, NodeButtonKind, NodeKind, PortKind, PortSide, estimate_node_size,
	node_ports_top_offset, port_world_pos,
};
use std::collections::{HashMap, HashSet};
use unuit::{Bounds, area};
use unuit_canvas::{Canvas, Fonts, Mode, Prepared, Surface, mix_rgb};

/// Resolved theme tokens for the Flowgraph canvas.
#[derive(Clone, Copy, Debug)]
pub struct FlowPalette {
	pub is_dark: bool,
	pub canvas_bg: u32,
	pub grid_dot: u32,
	pub card_bg: u32,
	pub card_header: u32,
	pub card_border: u32,
	pub card_selected: u32,
	pub text: u32,
	pub text_secondary: u32,
	pub text_muted: u32,
	pub accent: u32,
	pub accent_bright: u32,
	pub exec_color: u32,
	pub data_color: u32,
	pub live_color: u32,
	pub error_color: u32,
	pub portal_color: u32,
	pub table_color: u32,
	pub quantity_color: u32,
	pub minimap_bg: u32,
	pub minimap_mask: u32,
}

impl FlowPalette {
	#[allow(clippy::too_many_arguments)]
	pub fn from_theme(
		is_dark: bool,
		canvas_bg: u32,
		card_bg: u32,
		card_border: u32,
		text: u32,
		text_muted: u32,
		accent: u32,
		accent_bright: u32,
	) -> Self {
		Self {
			is_dark,
			canvas_bg,
			grid_dot: mix_rgb(canvas_bg, text_muted, if is_dark { 0.34 } else { 0.42 }),
			card_bg,
			card_header: mix_rgb(card_bg, accent, if is_dark { 0.14 } else { 0.11 }),
			card_border,
			card_selected: accent_bright,
			text,
			text_secondary: mix_rgb(text, text_muted, 0.42),
			text_muted,
			accent,
			accent_bright,
			exec_color: if is_dark { 0xf8fafc } else { 0x1e293b },
			data_color: mix_rgb(accent, if is_dark { 0x38bdf8 } else { 0x0284c7 }, 0.35),
			live_color: if is_dark { 0x4ee2a8 } else { 0x0f8a5f },
			error_color: if is_dark { 0xff7582 } else { 0xbe2b41 },
			portal_color: if is_dark { 0x38bdf8 } else { 0x0284c7 },
			table_color: if is_dark { 0xc5acff } else { 0x6d28d9 },
			quantity_color: if is_dark { 0xfacc15 } else { 0xa16207 },
			minimap_bg: mix_rgb(card_bg, canvas_bg, 0.35),
			minimap_mask: accent,
		}
	}
}

/// Render the full interactive Flowgraph scene clipped inside `rect`.
#[allow(clippy::too_many_arguments)]
pub fn render_flow(
	pixels: &mut [u32],
	stride: usize,
	scale: f32,
	regular: &mut Fonts,
	bold: &mut Fonts,
	rect: Bounds,
	scene: &FlowScene,
	ctrl: &FlowController,
	pal: &FlowPalette,
) {
	if rect.w <= 4.0 || rect.h <= 4.0 {
		return;
	}
	let vp = ctrl.viewport;
	let eff_pos = ctrl.effective_positions_map(scene);
	let connected_ports = scene.connected_ports();
	let mut focus_nodes: HashSet<&str> = ctrl.selected_nodes.iter().map(String::as_str).collect();
	if let Some(h) = ctrl.hovered_node.as_deref() {
		focus_nodes.insert(h);
	}
	let has_focus = !focus_nodes.is_empty();
	let node_map: HashMap<&str, (&FlowNode, [f32; 2], [f32; 2])> = scene
		.nodes
		.iter()
		.map(|n| {
			let p = eff_pos.get(&n.id).copied().unwrap_or(n.pos);
			let sz = estimate_node_size(n);
			(n.id.as_str(), (n, p, sz))
		})
		.collect();

	// Layer 0: Blueprint orthogonal grid (minor 20px + major 100px) & Comment Box groups
	{
		let mut c = Canvas::new(pixels, stride, scale, regular).expect("valid buffer");
		let _ = c.clipped(rect, |c| {
			c.rect_alpha(rect, 0.0, pal.canvas_bg, 1.0, 0.0);

			let major_step = 100.0f32;
			let minor_step = 20.0f32;
			let start_wx = (vp.pan[0] / major_step).floor() * major_step;
			let start_wy = (vp.pan[1] / major_step).floor() * major_step;
			let end_wx = vp.pan[0] + rect.w / vp.zoom + major_step;
			let end_wy = vp.pan[1] + rect.h / vp.zoom + major_step;

			if vp.zoom >= 0.42 {
				let minor_col = mix_rgb(pal.canvas_bg, pal.grid_dot, if pal.is_dark { 0.42 } else { 0.34 });
				let m_sx0 = (vp.pan[0] / minor_step).floor() * minor_step;
				let m_sy0 = (vp.pan[1] / minor_step).floor() * minor_step;
				let mut wx = m_sx0;
				while wx <= end_wx {
					let sx = rect.x + (wx - vp.pan[0]) * vp.zoom;
					if sx >= rect.x && sx <= rect.right() {
						c.line(sx, rect.y, sx, rect.bottom(), 0.7, minor_col, if pal.is_dark { 0.38 } else { 0.32 });
					}
					wx += minor_step;
				}
				let mut wy = m_sy0;
				while wy <= end_wy {
					let sy = rect.y + (wy - vp.pan[1]) * vp.zoom;
					if sy >= rect.y && sy <= rect.bottom() {
						c.line(rect.x, sy, rect.right(), sy, 0.7, minor_col, if pal.is_dark { 0.38 } else { 0.32 });
					}
					wy += minor_step;
				}
			}

			if major_step * vp.zoom >= 14.0 {
				let major_col = mix_rgb(pal.canvas_bg, pal.grid_dot, if pal.is_dark { 0.85 } else { 0.72 });
				let mut wx = start_wx;
				while wx <= end_wx {
					let sx = rect.x + (wx - vp.pan[0]) * vp.zoom;
					if sx >= rect.x && sx <= rect.right() {
						c.line(sx, rect.y, sx, rect.bottom(), 1.0, major_col, if pal.is_dark { 0.48 } else { 0.42 });
					}
					wx += major_step;
				}
				let mut wy = start_wy;
				while wy <= end_wy {
					let sy = rect.y + (wy - vp.pan[1]) * vp.zoom;
					if sy >= rect.y && sy <= rect.bottom() {
						c.line(rect.x, sy, rect.right(), sy, 1.0, major_col, if pal.is_dark { 0.48 } else { 0.42 });
					}
					wy += major_step;
				}
			}

			// Comment Box group frames (z=0) with solid tinted header bar
			for g in &scene.groups {
				let mut min_x = f32::INFINITY;
				let mut min_y = f32::INFINITY;
				let mut max_x = f32::NEG_INFINITY;
				let mut max_y = f32::NEG_INFINITY;
				let mut any = false;
				for id in &g.node_ids {
					if let Some(&(_, p, sz)) = node_map.get(id.as_str()) {
						min_x = min_x.min(p[0]);
						min_y = min_y.min(p[1]);
						max_x = max_x.max(p[0] + sz[0]);
						max_y = max_y.max(p[1] + sz[1]);
						any = true;
					}
				}
				if !any {
					continue;
				}
				let wb = area(min_x - 22.0, min_y - 44.0, (max_x - min_x) + 44.0, (max_y - min_y) + 66.0);
				let mut sb = vp.world_bounds_to_screen(rect, wb);
				let hdr_h = (30.0 * vp.zoom).clamp(14.0, 32.0);
				let extra_top = (hdr_h - 30.0 * vp.zoom).max(0.0);
				sb.y -= extra_top;
				sb.h += extra_top;
				if !intersects(sb, rect) {
					continue;
				}
				let col = g.color.unwrap_or(pal.accent);
				let selected = ctrl.selected_group.as_deref() == Some(g.id.as_str());
				let r = (10.0 * vp.zoom).clamp(3.0, 12.0);
				let draw_hdr_h = hdr_h.min(sb.h);
				c.rect_alpha(sb, r, col, if selected { 0.13 } else { 0.07 }, 0.0);
				c.rect_alpha(
					area(sb.x, sb.y, sb.w, draw_hdr_h),
					r.min(draw_hdr_h * 0.45),
					col,
					if pal.is_dark { 0.28 } else { 0.22 },
					0.0,
				);
				c.line(sb.x + 1.0, sb.y + draw_hdr_h, sb.right() - 1.0, sb.y + draw_hdr_h, 0.9, col, 0.45);
				c.rect_alpha(sb, r, col, if selected { 0.95 } else { 0.56 }, if selected { 2.0 } else { 1.2 });
			}
		});
	}

	// Group header labels (bold font pass)
	{
		let mut c = Canvas::new(pixels, stride, scale, bold).expect("valid buffer");
		let _ = c.clipped(rect, |c| {
			for g in &scene.groups {
				let mut min_x = f32::INFINITY;
				let mut min_y = f32::INFINITY;
				let mut max_x = f32::NEG_INFINITY;
				let mut any = false;
				for id in &g.node_ids {
					if let Some(&(_, p, sz)) = node_map.get(id.as_str()) {
						min_x = min_x.min(p[0]);
						min_y = min_y.min(p[1]);
						max_x = max_x.max(p[0] + sz[0]);
						any = true;
					}
				}
				if !any {
					continue;
				}
				let wb = area(min_x - 22.0, min_y - 44.0, (max_x - min_x) + 44.0, 30.0);
				let mut sb = vp.world_bounds_to_screen(rect, wb);
				let hdr_h = (30.0 * vp.zoom).clamp(14.0, 32.0);
				let extra_top = (hdr_h - 30.0 * vp.zoom).max(0.0);
				sb.y -= extra_top;
				if !intersects(sb, rect) || sb.w < 28.0 {
					continue;
				}
				let col = g.color.unwrap_or(pal.accent);
				let label = format!("{}  ({})", g.label, g.node_ids.len());
				let fsize = (12.0 * vp.zoom).clamp(8.5, 13.5);
				let lbl_b = area(
					sb.x + 8.0 * vp.zoom.max(0.5),
					sb.y + (hdr_h - fsize * 1.15) * 0.42,
					(sb.w - 16.0 * vp.zoom.max(0.5)).max(10.0),
					hdr_h,
				);
				if let Ok(run) = c.prepare(&label, fsize, lbl_b.h, Mode::End(lbl_b.w)) {
					c.text(lbl_b, &run, mix_rgb(col, pal.text, if pal.is_dark { 0.45 } else { 0.55 }), 0.0);
				}
			}
		});
	}

	// Layer 1: Edges (cubic Bézier with frustum culling + adaptive segments)
	{
		let mut c = Canvas::new(pixels, stride, scale, regular).expect("valid buffer");
		let _ = c.clipped(rect, |c| {
			for edge in &scene.edges {
				let (Some(&(from_node, from_pos, _)), Some(&(to_node, to_pos, _))) =
					(node_map.get(edge.from_node.as_str()), node_map.get(edge.to_node.as_str()))
				else {
					continue;
				};
				let mut fn_tmp = from_node.clone();
				fn_tmp.pos = from_pos;
				let mut tn_tmp = to_node.clone();
				tn_tmp.pos = to_pos;
				let (Some(p0w), Some(p3w)) = (
					port_world_pos(&fn_tmp, PortSide::Output, &edge.from_port),
					port_world_pos(&tn_tmp, PortSide::Input, &edge.to_port),
				) else {
					continue;
				};
				let p0 = vp.world_to_screen(rect, p0w);
				let p3 = vp.world_to_screen(rect, p3w);
				let dx = ((p3[0] - p0[0]).abs() * 0.5).max(48.0 * vp.zoom);
				let backward = p3[0] < p0[0] + 16.0;
				let loop_dy = if backward {
					54.0 * vp.zoom * if p3[1] >= p0[1] { 1.0 } else { -1.0 }
				} else {
					0.0
				};
				let p1 = [p0[0] + dx, p0[1] + loop_dy];
				let p2 = [p3[0] - dx, p3[1] - loop_dy];

				// Frustum cull against rect with margin.
				let min_x = p0[0].min(p1[0]).min(p2[0]).min(p3[0]) - 10.0;
				let max_x = p0[0].max(p1[0]).max(p2[0]).max(p3[0]) + 10.0;
				let min_y = p0[1].min(p1[1]).min(p2[1]).min(p3[1]) - 10.0;
				let max_y = p0[1].max(p1[1]).max(p2[1]).max(p3[1]) + 10.0;
				if max_x < rect.x || min_x > rect.right() || max_y < rect.y || min_y > rect.bottom() {
					continue;
				}

				let selected = ctrl.is_edge_selected(&edge.id);
				let touched = focus_nodes.contains(edge.from_node.as_str()) || focus_nodes.contains(edge.to_node.as_str());
				let pulse_strength = from_node.live_pulse.max(if edge.style == EdgeStyle::Live { 1.0 } else { 0.0 });
				let is_pulsing = pulse_strength > 0.02;
				let src_port_col = from_node.outputs.iter().find(|p| p.name == edge.from_port).and_then(|p| p.color);
				let (color, width, dashed) = match edge.style {
					EdgeStyle::Live => (pal.live_color, 3.2, false),
					EdgeStyle::Exec => (pal.exec_color, 2.6, false),
					EdgeStyle::TypeMismatch => (pal.error_color, 2.2, true),
					EdgeStyle::Portal => (pal.portal_color, 2.0, true),
					EdgeStyle::Data => (src_port_col.unwrap_or(pal.data_color), 1.9, false),
				};
				let emphasize = selected || touched || is_pulsing;
				let stroke_w = (if emphasize { width + 1.1 } else { width } * vp.zoom.clamp(0.65, 1.25)).max(1.0);
				let alpha = if emphasize {
					1.0
				} else if has_focus {
					0.28
				} else {
					0.88
				};
				let approx_len = (p3[0] - p0[0]).hypot(p3[1] - p0[1]);
				let segs = ((approx_len / 16.0) as usize).clamp(14, 28);
				let use_ortho = ctrl.wire_routing == WireRouting::Orthogonal;

				if is_pulsing || (emphasize && matches!(edge.style, EdgeStyle::Exec | EdgeStyle::Live)) {
					let glow_col = if is_pulsing && edge.style == EdgeStyle::Live {
						pal.live_color
					} else {
						color
					};
					let glow_alpha = if is_pulsing { 0.28 * pulse_strength.clamp(0.35, 1.0) } else { 0.22 };
					if use_ortho {
						draw_orthogonal_wire(c, p0, p3, vp.zoom, stroke_w + 4.0, glow_col, glow_alpha, false);
					} else {
						draw_cubic_bezier(c, p0, p1, p2, p3, segs, stroke_w + 3.6, glow_col, glow_alpha);
					}
				}
				if use_ortho {
					draw_orthogonal_wire(c, p0, p3, vp.zoom, stroke_w, color, alpha, dashed);
				} else if dashed {
					draw_dashed_bezier(c, p0, p1, p2, p3, segs, stroke_w, color, alpha);
				} else {
					draw_cubic_bezier(c, p0, p1, p2, p3, segs, stroke_w, color, alpha);
				}
				if is_pulsing || (edge.animated && matches!(edge.style, EdgeStyle::Exec | EdgeStyle::Live)) {
					let packets = if is_pulsing { 2 } else { 1 };
					for k in 0..packets {
						let t = (ctrl.anim_phase * 0.55 + (k as f32) * 0.5).fract();
						let pt = if use_ortho {
							orthogonal_pt(p0, p3, vp.zoom, t)
						} else {
							cubic_pt(p0, p1, p2, p3, t)
						};
						let pkt_col = if is_pulsing { mix_rgb(color, 0xffffff, 0.45) } else { color };
						let pr = (stroke_w + if is_pulsing { 2.4 } else { 1.5 }).max(3.0);
						if is_pulsing {
							c.circle(pt[0], pt[1], pr * 1.9, pkt_col, 0.24 * pulse_strength.clamp(0.4, 1.0), 0.0);
						}
						c.circle(pt[0], pt[1], pr, pkt_col, alpha, 0.0);
					}
				}
			}

			// Active wire being dragged
			if let Some(wire) = ctrl.pending_wire()
				&& let Some(&(src, src_pos, _)) = node_map.get(wire.from_node.as_str())
			{
				let mut tmp = src.clone();
				tmp.pos = src_pos;
				if let Some(start_w) = port_world_pos(&tmp, wire.from_side, &wire.from_port) {
					let end_w = wire
						.hovered_target
						.as_ref()
						.and_then(|(tn, tp, _)| {
							let &(tnode, tpos, _) = node_map.get(tn.as_str())?;
							let mut tt = tnode.clone();
							tt.pos = tpos;
							port_world_pos(&tt, opposite(wire.from_side), tp)
						})
						.unwrap_or(wire.cursor_world);
					let p0 = vp.world_to_screen(rect, start_w);
					let p3 = vp.world_to_screen(rect, end_w);
					let sign = match wire.from_side {
						PortSide::Output => 1.0,
						PortSide::Input => -1.0,
					};
					let dx = ((p3[0] - p0[0]).abs() * 0.5).max(36.0 * vp.zoom);
					let col = match wire.hovered_target {
						Some((_, _, true)) => pal.live_color,
						Some((_, _, false)) => pal.error_color,
						None => pal.accent_bright,
					};
					draw_cubic_bezier(
						c,
						p0,
						[p0[0] + sign * dx, p0[1]],
						[p3[0] - sign * dx, p3[1]],
						p3,
						20,
						2.4,
						col,
						0.95,
					);
				}
			}
		});
	}

	// Layer 2: Nodes (regular first, selected on top)
	let mut ordered: Vec<&FlowNode> = scene.nodes.iter().collect();
	ordered.sort_by_key(|n| ctrl.is_node_selected(&n.id));

	let visible_nodes: Vec<(&FlowNode, [f32; 2], Bounds)> = ordered
		.into_iter()
		.filter_map(|n| {
			let pos = eff_pos.get(&n.id).copied().unwrap_or(n.pos);
			let sz = estimate_node_size(n);
			let sb = vp.world_bounds_to_screen(rect, area(pos[0], pos[1], sz[0], sz[1]));
			intersects(sb, rect).then_some((n, pos, sb))
		})
		.collect();

	// Node bodies, ports, and chrome
	{
		let mut c = Canvas::new(pixels, stride, scale, regular).expect("valid buffer");
		let _ = c.clipped(rect, |c| {
			for &(node, _pos, sb) in &visible_nodes {
				let selected = ctrl.is_node_selected(&node.id);
				let hovered = ctrl.hovered_node.as_deref() == Some(node.id.as_str());
				let r = (8.0 * vp.zoom).clamp(2.5, 9.0);
				let alpha = if node.active { 1.0 } else { 0.54 };

				if node.live_activity || node.live_pulse > 0.02 {
					let pulse = node.live_pulse.max(if node.live_activity { 0.8 } else { 0.0 }).clamp(0.0, 1.0);
					c.glow(sb, r, (10.0 + 6.0 * pulse) * vp.zoom.max(0.5), pal.live_color, 0.28 + 0.26 * pulse);
				} else if selected {
					c.glow(sb, r, 8.0 * vp.zoom.max(0.5), pal.accent_bright, 0.30);
				} else if pal.is_dark && vp.zoom >= 0.45 {
					c.glow(sb, r, 5.0 * vp.zoom, 0x000000, 0.24);
				}

				c.rect_alpha(sb, r, pal.card_bg, alpha, 0.0);

				// Category-tinted gradient header strip
				let hdr_h = (40.0 * vp.zoom).min(sb.h);
				let cat_col = node.header_color.unwrap_or(match node.kind {
					NodeKind::ModuleInstance => pal.table_color,
					NodeKind::Portal => pal.portal_color,
					NodeKind::Regular => pal.accent,
				});
				let hdr_start = mix_rgb(pal.card_bg, cat_col, if pal.is_dark { 0.46 } else { 0.30 });
				let hdr_end = mix_rgb(pal.card_bg, cat_col, if pal.is_dark { 0.18 } else { 0.12 });
				c.rect_gradient(area(sb.x, sb.y, sb.w, hdr_h), r.min(hdr_h * 0.45), hdr_start, hdr_end, 0.0, alpha);
				if sb.h > hdr_h + 6.0 {
					c.line(sb.x + 1.0, sb.y + hdr_h, sb.right() - 1.0, sb.y + hdr_h, 0.9, cat_col, alpha * 0.55);
				}

				let bc = if node.live_activity {
					pal.live_color
				} else if selected {
					pal.card_selected
				} else if hovered {
					mix_rgb(cat_col, pal.text, 0.25)
				} else if node.warning.is_some() {
					pal.error_color
				} else {
					pal.card_border
				};
				let bw = if selected || node.live_activity { 2.0 } else { 1.0 };
				c.rect_alpha(sb, r, bc, alpha, bw);

				// Accent top bevel bar
				if sb.w >= 26.0 && sb.h >= 12.0 {
					c.rect_alpha(
						area(sb.x + r * 0.5, sb.y + 1.0, (sb.w - r).max(2.0), (2.4 * vp.zoom).clamp(1.3, 2.8)),
						1.0,
						cat_col,
						alpha * 0.96,
						0.0,
					);
				}

				// Chips + capability/state badges (matched threshold with text pass)
				if vp.zoom >= 0.38 && (!node.chips.is_empty() || !node.badges.is_empty()) {
					let mut cx = sb.x + 8.0 * vp.zoom;
					let cy = sb.y + 44.0 * vp.zoom;
					let ch = (14.0 * vp.zoom).max(9.0);
					let max_r = sb.right() - 8.0 * vp.zoom;
					for (label, col) in node.chips.iter().take(2).chain(node.badges.iter().take(2)) {
						let cw = ((label.chars().count() as f32) * 6.0 + 12.0) * vp.zoom;
						if cx + 18.0 * vp.zoom > max_r {
							break;
						}
						let cb = area(cx, cy, cw.min((max_r - cx).max(14.0)), ch);
						c.rect_alpha(cb, ch * 0.5, mix_rgb(pal.card_bg, *col, 0.26), alpha, 0.0);
						c.rect_alpha(cb, ch * 0.5, *col, alpha * 0.72, 0.9);
						cx += cw + 4.0 * vp.zoom;
					}
				}

				// Port handles (distinct chevron for Exec, solid/hollow ring for Data)
				let pr = (5.0 * vp.zoom).clamp(2.4, 5.8);
				for p in node.inputs.iter().chain(node.outputs.iter()) {
					let mut tmp = node.clone();
					tmp.pos = _pos;
					let Some(pw) = port_world_pos(&tmp, p.side, &p.name) else {
						continue;
					};
					let sp = vp.world_to_screen(rect, pw);
					let pc = p.color.unwrap_or(match p.kind {
						PortKind::Exec => pal.exec_color,
						PortKind::Table => pal.table_color,
						PortKind::Quantity => pal.quantity_color,
						PortKind::Data => pal.data_color,
					});
					let is_connected = connected_ports.contains(&(node.id.clone(), p.name.clone(), p.side));
					let is_hot = ctrl
						.hovered_port
						.as_ref()
						.is_some_and(|(nid, pn, ps)| nid == &node.id && pn == &p.name && *ps == p.side);
					let hr = if is_hot { pr * 1.32 } else { pr };
					if p.kind == PortKind::Exec {
						draw_exec_pin(c, sp[0], sp[1], hr, pc, pal.card_bg, is_connected, alpha);
					} else {
						if is_connected {
							c.circle(sp[0], sp[1], hr, pc, alpha, 0.0);
						} else {
							c.circle(sp[0], sp[1], hr, pal.card_bg, alpha, 0.0);
							c.circle(sp[0], sp[1], hr, pc, alpha, (1.45 * vp.zoom).clamp(0.9, 1.8));
						}
						if vp.zoom >= 0.48 {
							c.line(
								sp[0] + hr * 0.72,
								sp[1] - hr * 0.42,
								sp[0] + hr * 1.35,
								sp[1],
								(1.1 * vp.zoom).clamp(0.8, 1.4),
								pc,
								alpha,
							);
							c.line(
								sp[0] + hr * 0.72,
								sp[1] + hr * 0.42,
								sp[0] + hr * 1.35,
								sp[1],
								(1.1 * vp.zoom).clamp(0.8, 1.4),
								pc,
								alpha,
							);
						}
					}
				}

				// Header action buttons
				if vp.zoom >= 0.58 {
					let wb = area(_pos[0], _pos[1], estimate_node_size(node)[0], estimate_node_size(node)[1]);
					for (bw, kind) in node_header_buttons(node, wb) {
						let bs = vp.world_bounds_to_screen(rect, bw);
						let col = match kind {
							NodeButtonKind::Delete => pal.error_color,
							NodeButtonKind::Trigger => pal.live_color,
							NodeButtonKind::OpenGraph => pal.portal_color,
						};
						c.rect_alpha(bs, 3.0 * vp.zoom, mix_rgb(pal.card_bg, col, 0.2), alpha, 0.0);
						c.rect_alpha(bs, 3.0 * vp.zoom, col, alpha * 0.7, 0.8);
					}
				}
			}
		});
	}

	// Node titles (bold pass) — stay legible even in wide Fit View.
	{
		let mut c = Canvas::new(pixels, stride, scale, bold).expect("valid buffer");
		let _ = c.clipped(rect, |c| {
			for &(node, _pos, sb) in &visible_nodes {
				if sb.w < 34.0 || sb.h < 12.0 {
					continue;
				}
				let title_size = (12.0 * vp.zoom).clamp(7.5, 13.5);
				let right_pad = if vp.zoom >= 0.58 { 44.0 * vp.zoom } else { 6.0 * vp.zoom.max(0.4) };
				let pad_x = 8.0 * vp.zoom.max(0.4);
				let tb = area(
					sb.x + pad_x,
					sb.y + (4.0 * vp.zoom).max(2.0),
					(sb.w - pad_x - right_pad).max(12.0),
					(18.0 * vp.zoom).max(10.0).min(sb.h - 2.0),
				);
				if let Ok(run) = c.prepare(&node.title, title_size, tb.h, Mode::End(tb.w)) {
					c.text(tb, &run, if node.active { pal.text } else { pal.text_muted }, 0.0);
				}
			}
		});
	}

	// Node subtitles, #id, body preview, chips, port labels, and button glyphs (regular pass)
	if vp.zoom >= 0.28 {
		let mut c = Canvas::new(pixels, stride, scale, regular).expect("valid buffer");
		let _ = c.clipped(rect, |c| {
			let sub_sz = (9.2 * vp.zoom).clamp(7.0, 10.5);
			let port_sz = (9.8 * vp.zoom).clamp(7.0, 11.0);
			for &(node, _pos, sb) in &visible_nodes {
				if sb.h < 24.0 || sb.w < 40.0 {
					continue;
				}
				let sub = format!("#{} · {}", node.id, node.subtitle);
				let sub_y = sb.y + (22.0 * vp.zoom).max(11.0);
				let sub_b = area(
					sb.x + 8.0 * vp.zoom.max(0.4),
					sub_y,
					(sb.w - 16.0 * vp.zoom.max(0.4)).max(12.0),
					(15.0 * vp.zoom).max(9.0),
				);
				if sub_b.bottom() <= sb.bottom() + 1.0
					&& let Ok(run) = c.prepare(&sub, sub_sz, sub_b.h, Mode::End(sub_b.w))
				{
					c.text(sub_b, &run, pal.text_muted, 0.0);
				}

				if vp.zoom >= 0.38 && (!node.chips.is_empty() || !node.badges.is_empty()) {
					let mut cx = sb.x + 8.0 * vp.zoom;
					let cy = sb.y + 44.0 * vp.zoom;
					let ch = (14.0 * vp.zoom).max(9.0);
					let chip_fs = (8.4 * vp.zoom).clamp(6.8, 10.0);
					let max_r = sb.right() - 8.0 * vp.zoom;
					for (label, col) in node.chips.iter().take(2).chain(node.badges.iter().take(2)) {
						let cw = ((label.chars().count() as f32) * 6.0 + 12.0) * vp.zoom;
						if cx + 18.0 * vp.zoom > max_r {
							break;
						}
						let cb = area(cx, cy, cw.min((max_r - cx).max(14.0)), ch);
						if let Ok(run) = c.prepare(label, chip_fs, cb.h, Mode::End(cb.w)) {
							let tw = run.plan().lines().next().map_or(0.0, |l| l.width());
							let fg = if pal.is_dark {
								mix_rgb(*col, 0xffffff, 0.24)
							} else {
								mix_rgb(*col, 0x0f172a, 0.48)
							};
							c.text(area(cb.x + (cb.w - tw) * 0.5, cb.y, cb.w, cb.h), &run, fg, 0.0);
						}
						cx += cw + 4.0 * vp.zoom;
					}
				}

				// Inline value pill inside free left area when node has no input ports.
				if let Some(preview) = &node.body_preview
					&& node.inputs.is_empty()
					&& sb.w >= 72.0
				{
					let top_off = node_ports_top_offset(node) * vp.zoom;
					let row_h = (NODE_PORT_ROW_H * vp.zoom).max(12.0);
					let reserved_out = if vp.zoom >= 0.36 && !node.outputs.is_empty() {
						48.0 * vp.zoom
					} else {
						10.0 * vp.zoom
					};
					let pb = area(
						sb.x + 8.0 * vp.zoom.max(0.4),
						sb.y + top_off + 1.0,
						(sb.w - 14.0 * vp.zoom.max(0.4) - reserved_out).max(20.0),
						(row_h - 2.0).max(10.0),
					);
					if pb.bottom() <= sb.bottom() + 1.0 {
						c.rect_alpha(
							pb,
							4.0 * vp.zoom.max(0.5),
							mix_rgb(pal.canvas_bg, pal.accent, if pal.is_dark { 0.14 } else { 0.10 }),
							0.92,
							0.0,
						);
						c.rect_alpha(pb, 4.0 * vp.zoom.max(0.5), pal.accent, 0.35, 0.7);
						let pv_fs = (9.4 * vp.zoom).clamp(7.0, 10.8);
						let tb = area(pb.x + 5.0 * vp.zoom.max(0.5), pb.y, (pb.w - 10.0 * vp.zoom.max(0.5)).max(8.0), pb.h);
						if let Ok(run) = c.prepare(preview, pv_fs, tb.h, Mode::End(tb.w)) {
							c.text(
								tb,
								&run,
								mix_rgb(pal.accent_bright, pal.text, if pal.is_dark { 0.25 } else { 0.15 }),
								0.0,
							);
						}
					}
				}

				let row_h = NODE_PORT_ROW_H * vp.zoom;
				if vp.zoom >= 0.36 && row_h >= 7.5 {
					let top_off = node_ports_top_offset(node) * vp.zoom;
					let half_w = (sb.w * 0.5 - 12.0 * vp.zoom).max(10.0);
					for (i, p) in node.inputs.iter().enumerate() {
						let pb = area(sb.x + 9.0 * vp.zoom, sb.y + top_off + i as f32 * row_h, half_w, row_h);
						if let Ok(run) = c.prepare(&p.label, port_sz, pb.h, Mode::End(pb.w)) {
							c.text(pb, &run, pal.text_secondary, 0.0);
						}
					}
					for (i, p) in node.outputs.iter().enumerate() {
						let pb = area(sb.x + sb.w * 0.5 + 3.0 * vp.zoom, sb.y + top_off + i as f32 * row_h, half_w, row_h);
						if let Ok(run) = c.prepare(&p.label, port_sz, pb.h, Mode::End(pb.w)) {
							let tw = run.plan().lines().next().map_or(0.0, |l| l.width());
							let rb = area(pb.x + (pb.w - tw).max(0.0), pb.y, pb.w, pb.h);
							c.text(rb, &run, pal.text_secondary, 0.0);
						}
					}
				}

				if vp.zoom >= 0.58 {
					let wb = area(_pos[0], _pos[1], estimate_node_size(node)[0], estimate_node_size(node)[1]);
					for (bw, kind) in node_header_buttons(node, wb) {
						let bs = vp.world_bounds_to_screen(rect, bw);
						let (glyph, col) = match kind {
							NodeButtonKind::Delete => ("×", pal.error_color),
							NodeButtonKind::Trigger => ("▶", pal.live_color),
							NodeButtonKind::OpenGraph => ("↗", pal.portal_color),
						};
						if let Ok(run) = c.prepare(glyph, (9.5 * vp.zoom).clamp(7.0, 11.0), bs.h, Mode::End(bs.w)) {
							let tw = run.plan().lines().next().map_or(0.0, |l| l.width());
							c.text(area(bs.x + (bs.w - tw) * 0.5, bs.y, bs.w, bs.h), &run, col, 0.0);
						}
					}
				}
			}
		});
	}

	// Layer 3: Marquee selection, HUD controls, and MiniMap
	{
		let mut c = Canvas::new(pixels, stride, scale, regular).expect("valid buffer");
		let _ = c.clipped(rect, |c| {
			if let Some(mq) = ctrl.marquee_rect() {
				c.rect_alpha(mq, 4.0, pal.accent, 0.14, 0.0);
				c.rect_alpha(mq, 4.0, pal.accent_bright, 0.85, 1.2);
			}

			for (b, label) in ctrl.hud_buttons(rect) {
				let is_snap_on = label == "Snap" && ctrl.grid_snap > 0.0;
				let is_route_on = label == "Route" && ctrl.wire_routing == WireRouting::Orthogonal;
				let is_map_on = label == "Map" && ctrl.minimap_visible;
				let active = is_snap_on || is_route_on || is_map_on;
				c.rect_alpha(
					b,
					7.0,
					if active {
						mix_rgb(pal.card_bg, pal.accent, 0.24)
					} else {
						pal.card_bg
					},
					0.94,
					0.0,
				);
				c.rect_alpha(
					b,
					7.0,
					if active { pal.accent } else { pal.card_border },
					if active { 0.95 } else { 0.78 },
					1.0,
				);
				if let Ok(run) = c.prepare(label, 10.5, b.h, Mode::End(b.w)) {
					let tw = run.plan().lines().next().map_or(0.0, |l| l.width());
					c.text(
						area(b.x + (b.w - tw) * 0.5, b.y, b.w, b.h),
						&run,
						if active { pal.accent_bright } else { pal.text },
						0.0,
					);
				}
			}
			// Zoom percentage badge right next to 7-button HUD strip
			let z_lbl = format!("{}%", (vp.zoom * 100.0).round() as i32);
			let zb = area(rect.x + 352.0, rect.bottom() - 42.0, 50.0, 28.0);
			c.rect_alpha(zb, 7.0, pal.card_bg, 0.86, 0.0);
			c.rect_alpha(zb, 7.0, pal.card_border, 0.65, 1.0);
			if let Ok(run) = c.prepare(&z_lbl, 10.5, zb.h, Mode::End(zb.w)) {
				let tw = run.plan().lines().next().map_or(0.0, |l| l.width());
				c.text(area(zb.x + (zb.w - tw) * 0.5, zb.y, zb.w, zb.h), &run, pal.text_secondary, 0.0);
			}

			// Floating diagnostic pill when dragging wire onto an incompatible port
			if let Some(wire) = ctrl.pending_wire() {
				if matches!(wire.hovered_target, Some((_, _, false))) {
					let msg = wire.deny_reason.as_deref().unwrap_or("incompatible port");
					let tip_w = ((msg.chars().count() as f32) * 6.4 + 22.0).clamp(110.0, 320.0);
					let tip_p = vp.world_to_screen(rect, wire.cursor_world);
					let tb = area(
						(tip_p[0] + 14.0).min(rect.right() - tip_w - 8.0),
						(tip_p[1] - 32.0).max(rect.y + 8.0),
						tip_w,
						24.0,
					);
					c.rect_alpha(tb, 6.0, mix_rgb(pal.card_bg, pal.error_color, 0.25), 0.96, 0.0);
					c.rect_alpha(tb, 6.0, pal.error_color, 0.95, 1.1);
					if let Ok(run) = c.prepare(msg, 10.5, tb.h, Mode::End(tb.w - 14.0)) {
						c.text(area(tb.x + 8.0, tb.y, tb.w - 16.0, tb.h), &run, pal.text, 0.0);
					}
				}
			} else if vp.zoom >= 0.40 {
				// Hovered port type tooltip badge
				if let Some((nid, pname, side)) = &ctrl.hovered_port
					&& let Some(&(node, npos, _)) = node_map.get(nid.as_str())
				{
					let mut tmp = node.clone();
					tmp.pos = npos;
					let ports = match side {
						PortSide::Input => &node.inputs,
						PortSide::Output => &node.outputs,
					};
					if let (Some(port), Some(pw)) = (ports.iter().find(|p| &p.name == pname), port_world_pos(&tmp, *side, pname)) {
						let ty_s = port.type_label.as_deref().unwrap_or(match port.kind {
							PortKind::Exec => "exec",
							PortKind::Table => "table",
							PortKind::Quantity => "quantity",
							PortKind::Data => "data",
						});
						let msg = format!("{} : {ty_s}", port.label);
						let pcol = port.color.unwrap_or(match port.kind {
							PortKind::Exec => pal.exec_color,
							PortKind::Table => pal.table_color,
							PortKind::Quantity => pal.quantity_color,
							PortKind::Data => pal.data_color,
						});
						let sp = vp.world_to_screen(rect, pw);
						let tip_w = ((msg.chars().count() as f32) * 6.4 + 20.0).clamp(80.0, 260.0);
						let tx = match side {
							PortSide::Output => (sp[0] + 12.0).min(rect.right() - tip_w - 8.0),
							PortSide::Input => (sp[0] - tip_w - 12.0).max(rect.x + 8.0),
						};
						let tb = area(tx, (sp[1] - 28.0).max(rect.y + 8.0), tip_w, 22.0);
						c.rect_alpha(tb, 6.0, pal.card_bg, 0.96, 0.0);
						c.rect_alpha(tb, 6.0, pcol, 0.92, 1.1);
						if let Ok(run) = c.prepare(&msg, 10.2, tb.h, Mode::End(tb.w - 12.0)) {
							c.text(
								area(tb.x + 7.0, tb.y, tb.w - 14.0, tb.h),
								&run,
								mix_rgb(pcol, pal.text, if pal.is_dark { 0.45 } else { 0.55 }),
								0.0,
							);
						}
					}
				}
			}

			if let (Some(mm), Some(content)) = (ctrl.minimap_rect(rect), scene.content_bounds()) {
				c.rect_alpha(mm, 9.0, pal.minimap_bg, 0.92, 0.0);
				c.rect_alpha(mm, 9.0, pal.card_border, 0.82, 1.0);
				let sc = ((mm.w - 12.0) / content.w).min((mm.h - 12.0) / content.h).max(0.0001);
				let ox = mm.x + 6.0;
				let oy = mm.y + 6.0;
				for n in &scene.nodes {
					let p = eff_pos.get(&n.id).copied().unwrap_or(n.pos);
					let sz = estimate_node_size(n);
					let nb = area(
						ox + (p[0] - content.x) * sc,
						oy + (p[1] - content.y) * sc,
						(sz[0] * sc).max(2.0),
						(sz[1] * sc).max(2.0),
					);
					let col = if ctrl.is_node_selected(&n.id) {
						pal.accent_bright
					} else {
						pal.accent
					};
					c.rect_alpha(nb, 1.0, col, if ctrl.is_node_selected(&n.id) { 0.95 } else { 0.65 }, 0.0);
				}
				// Viewport frame
				let vw = rect.w / vp.zoom.max(0.01);
				let vh = rect.h / vp.zoom.max(0.01);
				let vb = area(
					(ox + (vp.pan[0] - content.x) * sc).max(mm.x + 2.0),
					(oy + (vp.pan[1] - content.y) * sc).max(mm.y + 2.0),
					(vw * sc).min(mm.w - 4.0).max(6.0),
					(vh * sc).min(mm.h - 4.0).max(6.0),
				);
				c.rect_alpha(vb, 2.0, pal.minimap_mask, 0.14, 0.0);
				c.rect_alpha(vb, 2.0, pal.minimap_mask, 0.92, 1.1);
			}
		});
	}
}

fn opposite(side: PortSide) -> PortSide {
	match side {
		PortSide::Input => PortSide::Output,
		PortSide::Output => PortSide::Input,
	}
}

fn intersects(a: Bounds, b: Bounds) -> bool {
	a.right() >= b.x && a.x <= b.right() && a.bottom() >= b.y && a.y <= b.bottom()
}

fn cubic_pt(p0: [f32; 2], p1: [f32; 2], p2: [f32; 2], p3: [f32; 2], t: f32) -> [f32; 2] {
	let u = 1.0 - t;
	let uu = u * u;
	let tt = t * t;
	let w0 = uu * u;
	let w1 = 3.0 * uu * t;
	let w2 = 3.0 * u * tt;
	let w3 = tt * t;
	[
		w0 * p0[0] + w1 * p1[0] + w2 * p2[0] + w3 * p3[0],
		w0 * p0[1] + w1 * p1[1] + w2 * p2[1] + w3 * p3[1],
	]
}

#[allow(clippy::too_many_arguments)]
fn draw_exec_pin(c: &mut Canvas<'_>, cx: f32, cy: f32, r: f32, color: u32, bg: u32, filled: bool, alpha: f32) {
	let x0 = cx - r * 0.85;
	let x_mid = cx + r * 0.15;
	let x_tip = cx + r * 1.15;
	let y_top = cy - r * 0.85;
	let y_bot = cy + r * 0.85;
	let t = (r * 0.28).clamp(1.0, 1.8);
	if filled {
		c.rect_alpha(area(x0, y_top, x_mid - x0, y_bot - y_top), 1.0, color, alpha, 0.0);
		let steps = 5;
		for i in 0..=steps {
			let u = i as f32 / steps as f32;
			let px = x_mid + (x_tip - x_mid) * u;
			let h = (r * 0.85) * (1.0 - u);
			c.line(px, cy - h, px, cy + h, 1.4, color, alpha);
		}
	} else {
		c.rect_alpha(area(x0, y_top, x_mid - x0 + 0.5, y_bot - y_top), 1.0, bg, alpha, 0.0);
		c.line(x0, y_top, x_mid, y_top, t, color, alpha);
		c.line(x0, y_bot, x_mid, y_bot, t, color, alpha);
		c.line(x0, y_top, x0, y_bot, t, color, alpha);
		c.line(x_mid, y_top, x_tip, cy, t, color, alpha);
		c.line(x_mid, y_bot, x_tip, cy, t, color, alpha);
	}
}

fn orthogonal_points(p0: [f32; 2], p3: [f32; 2], zoom: f32) -> Vec<[f32; 2]> {
	if p3[0] >= p0[0] + 18.0 * zoom.max(0.5) {
		let mx = (p0[0] + p3[0]) * 0.5;
		vec![p0, [mx, p0[1]], [mx, p3[1]], p3]
	} else {
		let pad = 28.0 * zoom.max(0.5);
		let my = (p0[1] + p3[1]) * 0.5 + if p3[1] >= p0[1] { 36.0 } else { -36.0 } * zoom.max(0.5);
		vec![
			p0,
			[p0[0] + pad, p0[1]],
			[p0[0] + pad, my],
			[p3[0] - pad, my],
			[p3[0] - pad, p3[1]],
			p3,
		]
	}
}

fn orthogonal_pt(p0: [f32; 2], p3: [f32; 2], zoom: f32, t: f32) -> [f32; 2] {
	let pts = orthogonal_points(p0, p3, zoom);
	let mut total = 0.0f32;
	let mut lens = Vec::with_capacity(pts.len() - 1);
	for w in pts.windows(2) {
		let len = (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]);
		lens.push(len);
		total += len;
	}
	if total <= 1e-4 {
		return p0;
	}
	let mut target = t.clamp(0.0, 1.0) * total;
	for (i, &len) in lens.iter().enumerate() {
		if target <= len || i == lens.len() - 1 {
			let u = if len > 1e-4 { (target / len).clamp(0.0, 1.0) } else { 0.0 };
			return [
				pts[i][0] + (pts[i + 1][0] - pts[i][0]) * u,
				pts[i][1] + (pts[i + 1][1] - pts[i][1]) * u,
			];
		}
		target -= len;
	}
	p3
}

#[allow(clippy::too_many_arguments)]
fn draw_orthogonal_wire(c: &mut Canvas<'_>, p0: [f32; 2], p3: [f32; 2], zoom: f32, width: f32, color: u32, alpha: f32, dashed: bool) {
	let pts = orthogonal_points(p0, p3, zoom);
	for (i, w) in pts.windows(2).enumerate() {
		if !dashed || i % 2 == 0 {
			c.line(w[0][0], w[0][1], w[1][0], w[1][1], width, color, alpha);
		}
	}
}

#[allow(clippy::too_many_arguments)]
fn draw_cubic_bezier(
	c: &mut Canvas<'_>,
	p0: [f32; 2],
	p1: [f32; 2],
	p2: [f32; 2],
	p3: [f32; 2],
	segs: usize,
	width: f32,
	color: u32,
	alpha: f32,
) {
	let mut prev = p0;
	for i in 1..=segs {
		let t = i as f32 / segs as f32;
		let cur = cubic_pt(p0, p1, p2, p3, t);
		c.line(prev[0], prev[1], cur[0], cur[1], width, color, alpha);
		prev = cur;
	}
}

#[allow(clippy::too_many_arguments)]
fn draw_dashed_bezier(
	c: &mut Canvas<'_>,
	p0: [f32; 2],
	p1: [f32; 2],
	p2: [f32; 2],
	p3: [f32; 2],
	segs: usize,
	width: f32,
	color: u32,
	alpha: f32,
) {
	let mut prev = p0;
	for i in 1..=segs {
		let t = i as f32 / segs as f32;
		let cur = cubic_pt(p0, p1, p2, p3, t);
		if i % 2 == 1 {
			c.line(prev[0], prev[1], cur[0], cur[1], width, color, alpha);
		}
		prev = cur;
	}
}
