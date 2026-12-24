//! Deterministic DAG layout, group clustering, group bounds, and collision-free placement.
//!
//! Uses Tarjan SCC cycle collapsing, longest-path ranking, barycenter ordering,
//! overlapping-group union-find, and deterministic AABB overlap resolution.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

#[derive(Clone, Debug, PartialEq)]
pub struct LayoutNode {
	pub id: String,
	pub width: f32,
	pub height: f32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayoutEdge {
	pub from: String,
	pub to: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayoutGroup {
	pub id: String,
	pub node_ids: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GroupBounds {
	pub id: String,
	pub x: f32,
	pub y: f32,
	pub w: f32,
	pub h: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayoutOptions {
	pub origin_x: f32,
	pub origin_y: f32,
	pub column_gap: f32,
	pub row_gap: f32,
}

impl Default for LayoutOptions {
	fn default() -> Self {
		Self {
			origin_x: 80.0,
			origin_y: 80.0,
			column_gap: 140.0,
			row_gap: 60.0,
		}
	}
}

/// Iteratively separate overlapping node rectangles while preserving relative reading order.
pub fn resolve_overlaps(nodes: &[LayoutNode], positions: &mut BTreeMap<String, [f32; 2]>, gap_x: f32, gap_y: f32) {
	if nodes.len() < 2 {
		return;
	}
	let mut ids: Vec<&str> = nodes.iter().map(|n| n.id.as_str()).collect();
	ids.sort_unstable();
	let size_of: HashMap<&str, [f32; 2]> = nodes.iter().map(|n| (n.id.as_str(), [n.width, n.height])).collect();

	for _ in 0..24 {
		let mut moved = false;
		for i in 0..ids.len() {
			for j in (i + 1)..ids.len() {
				let ida = ids[i];
				let idb = ids[j];
				let (Some(&pa), Some(&pb)) = (positions.get(ida), positions.get(idb)) else {
					continue;
				};
				let sa = size_of[ida];
				let sb = size_of[idb];
				let ox = (pa[0] + sa[0] + gap_x).min(pb[0] + sb[0] + gap_x) - pa[0].max(pb[0]);
				let oy = (pa[1] + sa[1] + gap_y).min(pb[1] + sb[1] + gap_y) - pa[1].max(pb[1]);
				if ox > 0.0 && oy > 0.0 {
					let ca = [pa[0] + sa[0] * 0.5, pa[1] + sa[1] * 0.5];
					let cb = [pb[0] + sb[0] * 0.5, pb[1] + sb[1] * 0.5];
					if oy <= ox {
						let shift = (oy * 0.5).ceil().max(1.0);
						let dir = if ca[1] < cb[1] || (ca[1] == cb[1] && ida < idb) {
							-1.0
						} else {
							1.0
						};
						positions.insert(ida.to_string(), [pa[0], (pa[1] + dir * shift).round()]);
						positions.insert(idb.to_string(), [pb[0], (pb[1] - dir * shift).round()]);
					} else {
						let shift = (ox * 0.5).ceil().max(1.0);
						let dir = if ca[0] < cb[0] || (ca[0] == cb[0] && ida < idb) {
							-1.0
						} else {
							1.0
						};
						positions.insert(ida.to_string(), [(pa[0] + dir * shift).round(), pa[1]]);
						positions.insert(idb.to_string(), [(pb[0] - dir * shift).round(), pb[1]]);
					}
					moved = true;
				}
			}
		}
		if !moved {
			break;
		}
	}
}

/// Find the closest collision-free position to `preferred` using expanding ring search.
pub fn find_open_position(
	nodes: &[LayoutNode],
	positions: &BTreeMap<String, [f32; 2]>,
	width: f32,
	height: f32,
	preferred: [f32; 2],
	clearance: f32,
) -> [f32; 2] {
	let collides = |x: f32, y: f32| -> bool {
		nodes.iter().any(|n| {
			let Some(p) = positions.get(&n.id) else {
				return false;
			};
			!(x + width + clearance <= p[0]
				|| p[0] + n.width + clearance <= x
				|| y + height + clearance <= p[1]
				|| p[1] + n.height + clearance <= y)
		})
	};
	if !collides(preferred[0], preferred[1]) {
		return preferred;
	}
	let step_x = width + clearance + 64.0;
	let step_y = height + clearance + 48.0;
	for ring in 1..=12 {
		let r = ring as f32;
		let candidates = [
			[preferred[0], preferred[1] - step_y * r],
			[preferred[0] + step_x * r, preferred[1] - step_y * r],
			[preferred[0] + step_x * r, preferred[1]],
			[preferred[0] + step_x * r, preferred[1] + step_y * r],
			[preferred[0], preferred[1] + step_y * r],
			[preferred[0] - step_x * r, preferred[1] + step_y * r],
			[preferred[0] - step_x * r, preferred[1]],
			[preferred[0] - step_x * r, preferred[1] - step_y * r],
		];
		if let Some(open) = candidates.into_iter().find(|&[x, y]| !collides(x, y)) {
			return open;
		}
	}
	[preferred[0] + step_x * 13.0, preferred[1]]
}

/// Deterministic left-to-right DAG layout with Tarjan SCC cycle handling and barycenter ordering.
pub fn layout_dag(nodes: &[LayoutNode], edges: &[LayoutEdge], options: LayoutOptions) -> BTreeMap<String, [f32; 2]> {
	let mut positions = BTreeMap::new();
	if nodes.is_empty() {
		return positions;
	}

	let node_index: HashMap<&str, usize> = nodes.iter().enumerate().map(|(i, n)| (n.id.as_str(), i)).collect();
	let mut adjacency: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); nodes.len()];
	let mut predecessors: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); nodes.len()];
	for e in edges {
		if let (Some(&u), Some(&v)) = (node_index.get(e.from.as_str()), node_index.get(e.to.as_str()))
			&& u != v
		{
			adjacency[u].insert(v);
			predecessors[v].insert(u);
		}
	}

	let components = tarjan_scc(nodes.len(), &adjacency);
	let mut comp_of = vec![0usize; nodes.len()];
	for (ci, comp) in components.iter().enumerate() {
		for &u in comp {
			comp_of[u] = ci;
		}
	}

	let mut comp_edges: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); components.len()];
	let mut indegree = vec![0usize; components.len()];
	for (u, outs) in adjacency.iter().enumerate() {
		let cu = comp_of[u];
		for &v in outs {
			let cv = comp_of[v];
			if cu != cv && comp_edges[cu].insert(cv) {
				indegree[cv] += 1;
			}
		}
	}

	let comp_order: Vec<usize> = components.iter().map(|c| c.iter().copied().min().unwrap_or(0)).collect();

	let mut ready: Vec<usize> = (0..components.len()).filter(|&ci| indegree[ci] == 0).collect();
	ready.sort_by_key(|&ci| comp_order[ci]);

	let mut rank = vec![0usize; components.len()];
	while let Some(cur) = ready.first().copied() {
		ready.remove(0);
		for &next in &comp_edges[cur] {
			rank[next] = rank[next].max(rank[cur] + 1);
			indegree[next] -= 1;
			if indegree[next] == 0 {
				ready.push(next);
				ready.sort_by_key(|&ci| comp_order[ci]);
			}
		}
	}

	let max_rank = rank.iter().copied().max().unwrap_or(0);
	let mut columns: Vec<Vec<usize>> = vec![Vec::new(); max_rank + 1];
	for i in 0..nodes.len() {
		columns[rank[comp_of[i]]].push(i);
	}

	let mut placed_order: HashMap<usize, usize> = HashMap::new();
	for col in &mut columns {
		col.sort_by(|&a, &b| {
			let center = |u: usize| -> f32 {
				let mut sum = 0.0;
				let mut cnt = 0usize;
				for &p in &predecessors[u] {
					if let Some(&ord) = placed_order.get(&p) {
						sum += ord as f32;
						cnt += 1;
					}
				}
				if cnt > 0 { sum / cnt as f32 } else { f32::INFINITY }
			};
			let ca = center(a);
			let cb = center(b);
			ca.total_cmp(&cb).then_with(|| a.cmp(&b))
		});
		for (ord, &u) in col.iter().enumerate() {
			placed_order.insert(u, ord);
		}
	}

	let mut next_x = options.origin_x;
	for col in &columns {
		let mut y = options.origin_y;
		let col_w = col.iter().map(|&u| nodes[u].width).fold(0.0f32, f32::max);
		for &u in col {
			positions.insert(nodes[u].id.clone(), [next_x.round(), y.round()]);
			y += nodes[u].height + options.row_gap;
		}
		next_x += col_w + options.column_gap;
	}
	resolve_overlaps(
		nodes,
		&mut positions,
		(options.column_gap * 0.3).max(24.0),
		(options.row_gap * 0.4).max(20.0),
	);
	positions
}

/// Group-aware DAG layout clustering grouped nodes via union-find.
pub fn layout_with_groups(
	nodes: &[LayoutNode],
	edges: &[LayoutEdge],
	groups: &[LayoutGroup],
	options: LayoutOptions,
) -> BTreeMap<String, [f32; 2]> {
	if nodes.is_empty() || groups.is_empty() {
		return layout_dag(nodes, edges, options);
	}
	let node_index: HashMap<&str, usize> = nodes.iter().enumerate().map(|(i, n)| (n.id.as_str(), i)).collect();
	let mut parent: Vec<usize> = (0..nodes.len()).collect();
	let find = |parent: &mut [usize], mut x: usize| -> usize {
		while parent[x] != x {
			parent[x] = parent[parent[x]];
			x = parent[x];
		}
		x
	};
	let mut grouped = HashSet::new();
	for g in groups {
		let members: Vec<usize> = g.node_ids.iter().filter_map(|id| node_index.get(id.as_str()).copied()).collect();
		for &m in &members {
			grouped.insert(m);
		}
		if let Some(&first) = members.first() {
			for &m in &members[1..] {
				let ra = find(&mut parent, first);
				let rb = find(&mut parent, m);
				if ra != rb {
					parent[rb] = ra;
				}
			}
		}
	}

	let mut cluster_members: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
	for i in 0..nodes.len() {
		let root = find(&mut parent, i);
		cluster_members.entry(root).or_default().push(i);
	}

	struct Cluster {
		id: String,
		members: Vec<usize>,
		local_pos: BTreeMap<String, [f32; 2]>,
		width: f32,
		height: f32,
	}

	let mut clusters = Vec::with_capacity(cluster_members.len());
	let mut cluster_of_node = vec![String::new(); nodes.len()];
	let group_pad_x = 34.0;
	let group_pad_top = 54.0;
	let group_pad_bottom = 28.0;
	for (root, members) in cluster_members {
		let is_grouped = grouped.contains(&root);
		let cid = if is_grouped { format!("g:{root}") } else { format!("n:{root}") };
		let member_ids: HashSet<&str> = members.iter().map(|&u| nodes[u].id.as_str()).collect();
		for &u in &members {
			cluster_of_node[u] = cid.clone();
		}
		let sub_nodes: Vec<LayoutNode> = members.iter().map(|&u| nodes[u].clone()).collect();
		let sub_edges: Vec<LayoutEdge> = edges
			.iter()
			.filter(|e| member_ids.contains(e.from.as_str()) && member_ids.contains(e.to.as_str()))
			.cloned()
			.collect();
		let local_pos = if is_grouped {
			layout_dag(
				&sub_nodes,
				&sub_edges,
				LayoutOptions {
					origin_x: group_pad_x,
					origin_y: group_pad_top,
					column_gap: 112.0,
					row_gap: 52.0,
				},
			)
		} else {
			let mut m = BTreeMap::new();
			m.insert(nodes[members[0]].id.clone(), [0.0, 0.0]);
			m
		};
		let mut w = 0.0f32;
		let mut h = 0.0f32;
		for &u in &members {
			let p = local_pos[&nodes[u].id];
			w = w.max(p[0] + nodes[u].width);
			h = h.max(p[1] + nodes[u].height);
		}
		if is_grouped {
			w += group_pad_x;
			h += group_pad_bottom;
		}
		clusters.push(Cluster {
			id: cid,
			members,
			local_pos,
			width: w,
			height: h,
		});
	}

	let c_nodes: Vec<LayoutNode> = clusters
		.iter()
		.map(|c| LayoutNode {
			id: c.id.clone(),
			width: c.width,
			height: c.height,
		})
		.collect();
	let mut seen_ce = HashSet::new();
	let mut c_edges = Vec::new();
	for e in edges {
		if let (Some(&u), Some(&v)) = (node_index.get(e.from.as_str()), node_index.get(e.to.as_str())) {
			let cu = &cluster_of_node[u];
			let cv = &cluster_of_node[v];
			if cu != cv && seen_ce.insert((cu.clone(), cv.clone())) {
				c_edges.push(LayoutEdge {
					from: cu.clone(),
					to: cv.clone(),
				});
			}
		}
	}
	let c_pos = layout_dag(
		&c_nodes,
		&c_edges,
		LayoutOptions {
			origin_x: options.origin_x,
			origin_y: options.origin_y,
			column_gap: options.column_gap.max(148.0),
			row_gap: options.row_gap.max(92.0),
		},
	);

	let mut out = BTreeMap::new();
	for c in clusters {
		let base = c_pos.get(&c.id).copied().unwrap_or([options.origin_x, options.origin_y]);
		for u in c.members {
			let id = &nodes[u].id;
			let lp = c.local_pos[id];
			out.insert(id.clone(), [(base[0] + lp[0]).round(), (base[1] + lp[1]).round()]);
		}
	}
	out
}

/// Compute tight visual bounding frames around each non-empty group.
pub fn compute_group_bounds(nodes: &[LayoutNode], positions: &BTreeMap<String, [f32; 2]>, groups: &[LayoutGroup]) -> Vec<GroupBounds> {
	let node_map: HashMap<&str, &LayoutNode> = nodes.iter().map(|n| (n.id.as_str(), n)).collect();
	let pad_x = 22.0;
	let pad_top = 44.0;
	let pad_bottom = 22.0;
	let mut out = Vec::new();
	for g in groups {
		let mut min_x = f32::INFINITY;
		let mut min_y = f32::INFINITY;
		let mut max_x = f32::NEG_INFINITY;
		let mut max_y = f32::NEG_INFINITY;
		let mut any = false;
		for id in &g.node_ids {
			if let (Some(n), Some(p)) = (node_map.get(id.as_str()), positions.get(id)) {
				min_x = min_x.min(p[0]);
				min_y = min_y.min(p[1]);
				max_x = max_x.max(p[0] + n.width);
				max_y = max_y.max(p[1] + n.height);
				any = true;
			}
		}
		if any {
			out.push(GroupBounds {
				id: g.id.clone(),
				x: min_x - pad_x,
				y: min_y - pad_top,
				w: (max_x - min_x) + pad_x * 2.0,
				h: (max_y - min_y) + pad_top + pad_bottom,
			});
		}
	}
	out
}

fn tarjan_scc(n: usize, adj: &[BTreeSet<usize>]) -> Vec<Vec<usize>> {
	struct State<'a> {
		adj: &'a [BTreeSet<usize>],
		index: usize,
		indices: Vec<Option<usize>>,
		low: Vec<usize>,
		stack: Vec<usize>,
		on_stack: Vec<bool>,
		out: Vec<Vec<usize>>,
	}
	impl State<'_> {
		fn visit(&mut self, v: usize) {
			let idx = self.index;
			self.index += 1;
			self.indices[v] = Some(idx);
			self.low[v] = idx;
			self.stack.push(v);
			self.on_stack[v] = true;

			for &w in &self.adj[v] {
				if self.indices[w].is_none() {
					self.visit(w);
					self.low[v] = self.low[v].min(self.low[w]);
				} else if self.on_stack[w]
					&& let Some(wi) = self.indices[w]
				{
					self.low[v] = self.low[v].min(wi);
				}
			}

			if self.low[v] == idx {
				let mut comp = Vec::new();
				while let Some(w) = self.stack.pop() {
					self.on_stack[w] = false;
					comp.push(w);
					if w == v {
						break;
					}
				}
				self.out.push(comp);
			}
		}
	}

	let mut st = State {
		adj,
		index: 0,
		indices: vec![None; n],
		low: vec![0; n],
		stack: Vec::new(),
		on_stack: vec![false; n],
		out: Vec::new(),
	};
	for v in 0..n {
		if st.indices[v].is_none() {
			st.visit(v);
		}
	}
	st.out
}
