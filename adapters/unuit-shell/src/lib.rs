//! Single native CPU windowing host for UN-UIT 4.0.
//!
//! Upgrading from `3.x`? See the [4.0 migration guide](https://github.com/usagi/un-uit/blob/main/MIGRATION-4.0.md).
//!
//! Provides event-driven single-window hosting (`run`, `run_system`,
//! `run_dialogs`, `Options`, `Wake` with `bring_to_front` and `set_hide_on_blur`,
//! `WindowPlacement`), shared-edge fractional DPI snapping ([`PixelGrid`]), and
//! — under the `desktop` feature — the multi-pane [`shell`] runtime (`Desktop`,
//! `Page`, `ReplyTo`, `WindowSpec::{dynamic_style, dynamic_hide_on_blur}`) and
//! declarative [`app::App`] settings shell.
//!
//! Applications that draw their own screens use [`run_screen`] and [`Screen`] (`stage`
//! feature). They need neither `Form` nor `desktop`.
//!
//! ## External type exposure policy (3.0)
//!
//! - Clipboard failures are exposed through the opaque [`ClipboardError`] type
//!   (no direct `arboard` error leakage).
//! - `Options::on_window_created` and `Options::try_on_window_created`
//!   intentionally expose `&winit::window::Window` so callers can apply OS
//!   styling safely via `HasWindowHandle` without adding `unsafe` to this crate.
//!
//! `unuit-shell` consolidates native desktop windowing into one crate.
//! For standalone CPU rendering without windows, use `unuit-canvas`.
//! For Japanese `kinsoku` / ellipsis text shaping, use `unuit-text`.
//! For widgets, forms, tables, and routing without a window host, use `unuit-ui`.
#![forbid(unsafe_code)]

pub use unuit_canvas as canvas;
pub use unuit_canvas::PixelGrid;
pub use unuit_ui as ui;
pub use unuit_ui::ClipboardError;

mod native;
#[cfg(feature = "live")]
pub use native::Observed;
#[cfg(feature = "system-fonts")]
pub use native::run_system;
#[cfg(feature = "desktop")]
pub use native::shell;
pub use native::{Event, Finished, Host, Options, Response, Result, Wake, WindowExtension, WindowPlacement, WindowSide, run, run_dialogs};

#[cfg(feature = "stage")]
pub use native::{Cx, Post, Screen, run_screen};
#[cfg(feature = "stage")]
pub use unuit_ui::stage::{Frame, Signal, Stage};

#[cfg(feature = "desktop")]
pub mod app;
