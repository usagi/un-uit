//! Bounded platform lookup for the software backend. No discovery at paint time.
use crate::software::Fonts;
use ab_glyph::{Font, FontArc, FontVec};
use std::{io, path::PathBuf};

fn load((path, index): (PathBuf, u32)) -> io::Result<FontArc> {
	let data = std::fs::read(&path)?;
	FontVec::try_from_vec_and_index(data, index)
		.map(FontArc::from)
		.map_err(|_| io::Error::new(io::ErrorKind::InvalidData, format!("Unreadable font: {}", path.display())))
}

#[cfg(target_os = "windows")]
fn choose(japanese: bool) -> io::Result<FontArc> {
	let dir = PathBuf::from(std::env::var_os("WINDIR").ok_or(io::ErrorKind::NotFound)?).join("Fonts");
	let names: &[&str] = if japanese {
		&["meiryo.ttc", "YuGothM.ttc", "msgothic.ttc"]
	} else {
		&["segoeui.ttf", "arial.ttf", "tahoma.ttf"]
	};
	let mut last = io::Error::from(io::ErrorKind::NotFound);
	for name in names {
		match load((dir.join(name), 0)) {
			Ok(font) => return Ok(font),
			Err(e) => last = e,
		}
	}
	Err(last)
}
#[cfg(target_os = "linux")]
fn choose(japanese: bool) -> io::Result<FontArc> {
	cli(pattern(japanese))
}
#[cfg(target_os = "linux")]
fn cli(pattern: &str) -> io::Result<FontArc> {
	use std::{ffi::OsStr, os::unix::ffi::OsStrExt, process::Command};
	let out = Command::new("fc-match").args(["-f", "%{index}:%{file}", pattern]).output()?;
	if !out.status.success() {
		return Err(io::Error::other(format!("fc-match: {}", out.status)));
	}
	let bytes = out.stdout;
	let sep = bytes.iter().position(|v| *v == b':').ok_or(io::ErrorKind::InvalidData)?;
	let index = std::str::from_utf8(&bytes[..sep])
		.ok()
		.and_then(|v| v.parse::<u32>().ok())
		.ok_or(io::ErrorKind::InvalidData)?;
	load((PathBuf::from(OsStr::from_bytes(&bytes[sep + 1..])), index))
}
#[cfg(not(any(target_os = "linux", target_os = "windows")))]
fn choose(_: bool) -> io::Result<FontArc> {
	Err(io::ErrorKind::Unsupported.into())
}

#[cfg(target_os = "linux")]
fn pattern(japanese: bool) -> &'static str {
	if japanese {
		"sans-serif:lang=ja:charset=65e5"
	} else {
		"sans-serif:lang=en"
	}
}

impl Fonts {
	/// Use a host-provided Fontconfig matcher, retaining face indices, validation
	/// and lazy Japanese fallback. Lookup errors propagate to the host.
	#[cfg(target_os = "linux")]
	pub fn with_fontconfig(mut resolve: impl FnMut(&str) -> io::Result<(PathBuf, u32)>) -> io::Result<Self> {
		let mut fonts = Self::latin_face(load(resolve(pattern(false))?)?)?;
		fonts.ensure_with(|| load(resolve(pattern(true))?))?;
		Ok(fonts)
	}

	/// Resolve one missing standalone symbol on demand, before layout.
	/// Returns true only if a new outline font was installed in this instance.
	#[cfg(any(target_os = "linux", target_os = "windows"))]
	pub fn ensure_symbol(&mut self, ch: char) -> io::Result<bool> {
		if self.missing(ch.encode_utf8(&mut [0; 4])).is_none() {
			return Ok(false);
		}
		#[cfg(target_os = "windows")]
		let font = {
			let dir = PathBuf::from(std::env::var_os("WINDIR").ok_or(io::ErrorKind::NotFound)?).join("Fonts");
			["seguiemj.ttf", "seguisym.ttf"]
				.into_iter()
				.filter_map(|name| load((dir.join(name), 0)).ok())
				.find(|font| font.glyph_id(ch).0 != 0 && font.outline(font.glyph_id(ch)).is_some())
		};
		#[cfg(target_os = "linux")]
		let font = {
			let face = cli(&format!("sans-serif:charset={:x}", ch as u32))?;
			(face.glyph_id(ch).0 != 0 && face.outline(face.glyph_id(ch)).is_some()).then_some(face)
		};
		self.add_fallback(font.ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("no outline for U+{:04X}", ch as u32)))?);
		Ok(true)
	}
	/// Load the platform's color emoji fallback font once (`COLR` v0 + `CPAL` on Windows,
	/// `CBDT`/`CBLC` PNG or `COLR` v0 via `fc-match` on Linux, `sbix` PNG on macOS).
	/// Returns `Ok(false)` if a color emoji font is already installed.
	#[cfg(feature = "color-emoji")]
	pub fn ensure_color_emoji(&mut self) -> io::Result<bool> {
		if self.has_color_emoji() {
			return Ok(false);
		}
		#[cfg(target_os = "windows")]
		let loaded = {
			let path = PathBuf::from(std::env::var_os("WINDIR").ok_or(io::ErrorKind::NotFound)?)
				.join("Fonts")
				.join("seguiemj.ttf");
			let data = std::fs::read(&path)?;
			if !Self::has_color_emoji_bytes(&data, 0) {
				return Err(io::Error::new(io::ErrorKind::InvalidData, "missing color emoji table"));
			}
			self.add_color_fallback(data, 0)?;
			true
		};
		#[cfg(target_os = "linux")]
		let loaded = {
			use std::{ffi::OsStr, os::unix::ffi::OsStrExt, process::Command};
			let mut found = false;
			for pat in ["emoji", "Noto Color Emoji", "Twemoji", "Noto Emoji"] {
				let Ok(out) = Command::new("fc-match").args(["-f", "%{index}:%{file}", pat]).output() else {
					continue;
				};
				if !out.status.success() {
					continue;
				}
				let bytes = out.stdout;
				let Some(sep) = bytes.iter().position(|v| *v == b':') else {
					continue;
				};
				let Some(index) = std::str::from_utf8(&bytes[..sep]).ok().and_then(|v| v.parse::<u32>().ok()) else {
					continue;
				};
				let path = PathBuf::from(OsStr::from_bytes(&bytes[sep + 1..]));
				let Ok(data) = std::fs::read(&path) else {
					continue;
				};
				if Self::has_color_emoji_bytes(&data, index) && self.add_color_fallback(data, index).is_ok() {
					found = true;
					break;
				}
			}
			if !found {
				return Err(io::Error::new(io::ErrorKind::NotFound, "no color emoji font found"));
			}
			true
		};
		#[cfg(target_os = "macos")]
		let loaded = {
			let data = std::fs::read("/System/Library/Fonts/Apple Color Emoji.ttc")?;
			if !Self::has_color_emoji_bytes(&data, 0) {
				return Err(io::Error::new(io::ErrorKind::InvalidData, "missing color emoji table"));
			}
			self.add_color_fallback(data, 0)?;
			true
		};
		#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
		let loaded: bool = return Err(io::Error::from(io::ErrorKind::Unsupported));
		Ok(loaded)
	}
	/// Select a Latin UI face and a Japanese fallback once. Linux uses fc-match.
	/// When the optional `color-emoji` feature is enabled, also attempts to load
	/// a platform color emoji fallback (`COLR` v0, `CBDT`/`CBLC` PNG, or `sbix` PNG;
	/// non-fatal if absent).
	/// Use system_latin() for Latin-only installations. Explicit Fonts::new and
	/// add_fallback bypass platform discovery entirely.
	pub fn system() -> io::Result<Self> {
		let mut fonts = Self::system_latin()?;
		fonts.ensure_japanese()?;
		#[cfg(feature = "color-emoji")]
		let _ = fonts.ensure_color_emoji();
		Ok(fonts)
	}
	pub fn system_latin() -> io::Result<Self> {
		Self::latin_face(choose(false)?)
	}
	fn latin_face(font: FontArc) -> io::Result<Self> {
		let slash = font.glyph_id('\\');
		let yen = font.glyph_id('¥');
		if slash.0 == 0 || yen.0 == 0 || slash == yen {
			return Err(io::Error::other("UI font must distinguish backslash and yen"));
		}
		Ok(Self::new(font))
	}
	/// Keep the application's primary face. Missing Japanese coverage is explicit.
	pub fn ensure_japanese(&mut self) -> io::Result<()> {
		self.ensure_with(|| choose(true))
	}
	fn ensure_with(&mut self, lookup: impl FnOnce() -> io::Result<FontArc>) -> io::Result<()> {
		let sample = "あカ日本語";
		if self.missing(sample).is_none() {
			return Ok(());
		}
		let fallback = lookup()?;
		if sample
			.chars()
			.any(|ch| self.missing(ch.encode_utf8(&mut [0; 4])).is_some() && fallback.glyph_id(ch).0 == 0)
		{
			return Err(io::Error::other("Install a Japanese font or provide a fallback"));
		}
		self.add_fallback(fallback);
		Ok(())
	}
}
