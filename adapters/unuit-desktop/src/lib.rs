//! Optional desktop host. Keep view() pure. Layout can run several times between presentations.
#![forbid(unsafe_code)]
//! Disable default features for a standalone TextEngine. Enable ellipsis for
//! grapheme-safe end and middle elision. Enable kinsoku for TextMode::Japanese.
//! TextCache is caller-owned and optional. Use TextEngine::from_font_data to
//! avoid scanning system fonts when a host already knows its font inventory.
mod text;
pub use text::{Glyph, TextCache, TextEngine, TextError, TextLine, TextMode, TextPlan, TextRows, TextSize, TextStyle};
pub use unuit::widgets::TextRole;

#[cfg(feature = "desktop")]
mod raster;
#[cfg(feature = "desktop")]
mod ui;
#[cfg(feature = "desktop")]
mod window;
#[cfg(feature = "desktop")]
pub use raster::Raster;
#[cfg(feature = "desktop")]
pub use ui::{ActionError, PixelGrid, Screen, Ui, View};
#[cfg(feature = "desktop")]
pub use window::{Options, Wake, run, run_with};
