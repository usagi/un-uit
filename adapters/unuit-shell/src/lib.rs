//! Single native CPU windowing host for UN-UIT 2.0.
//!
//! Provides event-driven single-window hosting (`run`, `run_system`,
//! `run_dialogs`, `Options`, `Wake` with `bring_to_front`, `WindowPlacement`),
//! shared-edge fractional DPI snapping ([`PixelGrid`]), and — under the
//! `desktop` feature — the multi-pane [`shell`] runtime (`Desktop`, `Page`,
//! `ReplyTo`) and declarative [`app::App`] settings shell.
//!
//! `unuit-shell` consolidates native desktop windowing into one crate.
//! For standalone CPU rendering without windows, use `unuit-canvas`.
//! For Japanese `kinsoku` / ellipsis text shaping, use `unuit-text`.
//! For widgets, forms, tables, and routing without a window host, use `unuit-ui`.
#![forbid(unsafe_code)]

pub use unuit_canvas as canvas;
pub use unuit_canvas::PixelGrid;
pub use unuit_ui as ui;

mod native;
#[cfg(feature = "system-fonts")]
pub use native::run_system;
#[cfg(feature = "desktop")]
pub use native::shell;
pub use native::{Event, Finished, Host, Options, Response, Result, Wake, WindowPlacement, run, run_dialogs};

#[cfg(feature = "desktop")]
pub mod app;
