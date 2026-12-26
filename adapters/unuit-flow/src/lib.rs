//! Reusable node-graph model, interaction controller, DAG layout, and software renderer.
#![forbid(unsafe_code)]

pub mod controller;
#[cfg(feature = "layout")]
pub mod layout;
pub mod model;
#[cfg(feature = "software")]
pub mod software;

pub use controller::{ConnectCheck, FlowCommand, FlowController, HudButton, HudTool, PendingWire, WireRouting};
pub use model::{
	EdgeStyle, FlowEdge, FlowGroup, FlowNode, FlowPort, FlowScene, NodeButtonKind, NodeKind, PortKind, PortSide, Viewport,
	estimate_node_size, parse_hex_color, port_world_pos,
};
