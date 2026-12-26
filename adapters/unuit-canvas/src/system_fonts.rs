//! Bounded platform lookup for the software backend. No discovery at paint time.
use crate::{FontArc, Fonts};
use std::{io, path::PathBuf};

/// A kind of installed face, for [`Fonts::system_typeface`]. The default is regular sans serif.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Typeface {
	/// Mincho on Windows, for headings. Yu Mincho draws a backslash as a yen sign,
	/// so do not show file paths in a serif face.
	pub serif: bool,
	pub bold: bool,
}

fn read((path, index): (PathBuf, u32)) -> io::Result<FontArc> {
	let data = std::fs::read(&path)?;
	// Fontconfig names a preset of a variable font in the upper half of the index.
	FontArc::try_from_vec_and_index(data, index & 0xffff)
		.map_err(|_| io::Error::new(io::ErrorKind::InvalidData, format!("Unreadable font: {}", path.display())))
}
/// Variable fonts start at any weight, some at the thinnest, so the wanted one is always set.
#[cfg(target_os = "linux")]
fn weighted(font: FontArc, face: Typeface) -> FontArc {
	font.with_variations(&[("wght", if face.bold { 700. } else { 400. })])
}

/// The first installed face that `fits`.
#[cfg(target_os = "windows")]
fn choose(face: Typeface, japanese: bool, fits: impl Fn(&FontArc) -> io::Result<()>) -> io::Result<FontArc> {
	let dir = PathBuf::from(std::env::var_os("WINDIR").ok_or(io::ErrorKind::NotFound)?).join("Fonts");
	let names: &[&str] = match (face.serif, face.bold, japanese) {
		(false, false, false) => &["segoeui.ttf", "arial.ttf", "tahoma.ttf"],
		(false, false, true) => &["meiryo.ttc", "YuGothM.ttc", "msgothic.ttc"],
		(false, true, false) => &["segoeuib.ttf", "arialbd.ttf", "tahomabd.ttf"],
		(false, true, true) => &["meiryob.ttc", "YuGothB.ttc", "msgothic.ttc"],
		(true, false, false) => &["yumin.ttf", "BIZ-UDMinchoM.ttc", "georgia.ttf", "times.ttf"],
		(true, false, true) => &["yumin.ttf", "BIZ-UDMinchoM.ttc", "msmincho.ttc", "meiryo.ttc", "msgothic.ttc"],
		(true, true, false) => &["yumindb.ttf", "georgiab.ttf", "timesbd.ttf"],
		(true, true, true) => &["yumindb.ttf", "BIZ-UDMinchoM.ttc", "msmincho.ttc", "meiryob.ttc", "msgothic.ttc"],
	};
	let mut last = io::Error::from(io::ErrorKind::NotFound);
	for name in names {
		match read((dir.join(name), 0)).and_then(|font| fits(&font).map(|()| font)) {
			Ok(font) => return Ok(font),
			Err(e) => last = e,
		}
	}
	Err(last)
}
#[cfg(target_os = "linux")]
fn choose(face: Typeface, japanese: bool, fits: impl Fn(&FontArc) -> io::Result<()>) -> io::Result<FontArc> {
	let font = weighted(read(fc_match(&pattern(face, japanese))?)?, face);
	fits(&font).map(|()| font)
}
#[cfg(target_os = "linux")]
fn fc_match(pattern: &str) -> io::Result<(PathBuf, u32)> {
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
	Ok((PathBuf::from(OsStr::from_bytes(&bytes[sep + 1..])), index))
}
#[cfg(not(any(target_os = "linux", target_os = "windows")))]
fn choose(_: Typeface, _: bool, _: impl Fn(&FontArc) -> io::Result<()>) -> io::Result<FontArc> {
	Err(io::ErrorKind::Unsupported.into())
}

#[cfg(target_os = "linux")]
fn pattern(face: Typeface, japanese: bool) -> String {
	let family = if face.serif { "serif" } else { "sans-serif" };
	let weight = if face.bold { ":bold" } else { "" };
	let language = if japanese { ":lang=ja:charset=65e5" } else { ":lang=en" };
	format!("{family}{weight}{language}")
}
#[cfg(target_os = "linux")]
#[test]
fn patterns_name_family_weight_and_language() {
	let bold_serif = Typeface { serif: true, bold: true };
	assert_eq!(pattern(Typeface::default(), false), "sans-serif:lang=en");
	assert_eq!(pattern(Typeface::default(), true), "sans-serif:lang=ja:charset=65e5");
	assert_eq!(pattern(bold_serif, true), "serif:bold:lang=ja:charset=65e5");
}

/// A path with a yen sign for each backslash would mislead. Serif faces are for headings.
fn latin(face: Typeface, font: &FontArc) -> io::Result<()> {
	let (slash, yen) = (font.glyph_id('\\'), font.glyph_id('¥'));
	if !face.serif && (slash == 0 || yen == 0 || slash == yen) {
		return Err(io::Error::other("UI font must distinguish backslash and yen"));
	}
	Ok(())
}

impl Fonts {
	/// Use a host-provided Fontconfig matcher, retaining face indices, validation
	/// and lazy Japanese fallback. Lookup errors propagate to the host.
	#[cfg(target_os = "linux")]
	pub fn with_fontconfig(resolve: impl FnMut(&str) -> io::Result<(PathBuf, u32)>) -> io::Result<Self> {
		Self::with_fontconfig_typeface(Typeface::default(), resolve)
	}
	/// Like [`Self::with_fontconfig`] for another kind of face.
	#[cfg(target_os = "linux")]
	pub fn with_fontconfig_typeface(face: Typeface, mut resolve: impl FnMut(&str) -> io::Result<(PathBuf, u32)>) -> io::Result<Self> {
		let mut find = |japanese| Ok::<_, io::Error>(weighted(read(resolve(&pattern(face, japanese))?)?, face));
		let primary = find(false)?;
		latin(face, &primary)?;
		let mut fonts = Self::new(primary);
		fonts.ensure_with(|| find(true))?;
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
				.filter_map(|name| read((dir.join(name), 0)).ok())
				.find(|font| font.glyph_id(ch) != 0 && font.outline(font.glyph_id(ch)).is_some())
		};
		#[cfg(target_os = "linux")]
		let font = {
			let face = weighted(
				read(fc_match(&format!("sans-serif:charset={:x}", ch as u32))?)?,
				Typeface::default(),
			);
			(face.glyph_id(ch) != 0 && face.outline(face.glyph_id(ch)).is_some()).then_some(face)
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
	/// Load an installed face of another kind with its Japanese fallback, usually for
	/// [`Fonts::set_role`]. Systems without such a face may give the closest one they have.
	///
	/// ```no_run
	/// use unuit_canvas::{FontRole, Fonts, Typeface};
	/// # fn main() -> std::io::Result<()> {
	/// let mut fonts = Fonts::system()?;
	/// let face = |serif, bold| Fonts::system_typeface(Typeface { serif, bold });
	/// fonts.set_role(FontRole::Strong, face(false, true)?);
	/// fonts.set_role(FontRole::Heading, face(true, true)?);
	/// # Ok(()) }
	/// ```
	pub fn system_typeface(face: Typeface) -> io::Result<Self> {
		let mut fonts = Self::new(choose(face, false, |font| latin(face, font))?);
		fonts.ensure_with(|| choose(face, true, |_| Ok(())))?;
		Ok(fonts)
	}
	pub fn system_latin() -> io::Result<Self> {
		let face = Typeface::default();
		Ok(Self::new(choose(face, false, |font| latin(face, font))?))
	}
	/// Keep the application's primary face. Missing Japanese coverage is explicit.
	pub fn ensure_japanese(&mut self) -> io::Result<()> {
		self.ensure_with(|| choose(Typeface::default(), true, |_| Ok(())))
	}
	fn ensure_with(&mut self, lookup: impl FnOnce() -> io::Result<FontArc>) -> io::Result<()> {
		let sample = "あカ日本語";
		if self.missing(sample).is_none() {
			return Ok(());
		}
		let fallback = lookup()?;
		if sample
			.chars()
			.any(|ch| self.missing(ch.encode_utf8(&mut [0; 4])).is_some() && fallback.glyph_id(ch) == 0)
		{
			return Err(io::Error::other("Install a Japanese font or provide a fallback"));
		}
		self.add_fallback(fallback);
		Ok(())
	}
}
