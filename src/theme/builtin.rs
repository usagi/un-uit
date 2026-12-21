//! Public reference surfaces. Hosts can provide their own without enabling this feature.
use super::Surface;

pub const DARK: Surface = Surface {
	surface: 0x151c24,
	text: 0xf2f6fa,
	secondary: 0xacc0ce,
	boundary: 0x70899e,
	primary: 0x79e2bd,
	on_primary: 0x0b2824,
	focus: 0xffc68a,
};
pub const LIGHT: Surface = Surface {
	surface: 0xf4f7fa,
	text: 0x172739,
	secondary: 0x435c72,
	boundary: 0x738698,
	primary: 0x006653,
	on_primary: 0xffffff,
	focus: 0x933c10,
};
