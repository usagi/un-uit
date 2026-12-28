//! Visual layout documents, geometry records, vector pictures, and Rust code
//! generation for UNUIT Workbench.
#![forbid(unsafe_code)]
pub use unuit::layout::SplitRule;
pub use unuit_line::{Editor, Error, Mode, Plan};

/// Startup presentation for a Workbench project and its native windows.
/// Font selection stays with the host. Symbols only extend its fallback chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Presentation<'a> {
	pub dark: bool,
	pub size: u8,
	pub tabular: bool,
	pub symbols: &'a str,
}
impl Presentation<'_> {
	pub fn background(self) -> u32 {
		if self.dark { 0x11151d } else { 0xf2f5fa }
	}
}

pub mod codegen;
pub mod flow_codegen;
#[cfg(any(feature = "live", feature = "tools"))]
pub mod observe;
#[cfg(feature = "canvas")]
pub mod picture;
#[cfg(feature = "tools")]
pub mod suite;
#[cfg(any(feature = "live", feature = "tools"))]
pub mod timeline;
#[cfg(feature = "canvas")]
pub use picture::PictureCanvas;
