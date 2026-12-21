//! Linux-only optional resolver for Fonts::with_fontconfig.
#![cfg(target_os = "linux")]
use fontconfig_sys::*;
use std::{
	ffi::{CStr, CString, OsStr},
	io,
	os::unix::ffi::OsStrExt,
	path::PathBuf,
	ptr::null_mut,
};
struct Pattern<'a>(&'a Fc, *mut FcPattern);
impl Drop for Pattern<'_> {
	fn drop(&mut self) {
		// SAFETY: only non-null owned patterns are wrapped. The library outlives both.
		unsafe { (self.0.FcPatternDestroy)(self.1) }
	}
}
/// Consult the user's system configuration. Only a loader failure permits
/// the command-line fallback. Never silently replace a failed match.
pub fn resolve(pattern: &str) -> io::Result<(PathBuf, u32)> {
	match statics::LIB_RESULT.as_ref() {
		Ok(lib) => matched(lib, pattern),
		Err(e) => fallback(pattern, "fc-match", e),
	}
}
fn fallback(pattern: &str, program: &str, reason: impl std::fmt::Display) -> io::Result<(PathBuf, u32)> {
	let lookup = || {
		let result = std::process::Command::new(program)
			.args(["-f", "%{index}:%{file}", "--", pattern])
			.output()?;
		if !result.status.success() {
			return Err(io::Error::other(format!("exit {}", result.status)));
		}
		parse(&result.stdout)
	};
	lookup().map_err(|err| io::Error::new(err.kind(), format!("libfontconfig.so.1: {reason}; fc-match: {err}")))
}
fn parse(data: &[u8]) -> io::Result<(PathBuf, u32)> {
	let bad = || io::Error::from(io::ErrorKind::InvalidData);
	let n = data.iter().position(|v| *v == b':').ok_or_else(bad)?;
	let path = &data[n + 1..];
	if path.is_empty() || path.contains(&0) {
		return Err(bad());
	}
	let index = std::str::from_utf8(&data[..n]).ok().and_then(|v| v.parse().ok()).ok_or_else(bad)?;
	Ok((OsStr::from_bytes(path).into(), index))
}
fn matched(lib: &Fc, pattern: &str) -> io::Result<(PathBuf, u32)> {
	let pattern = CString::new(pattern)?;
	let own = |p: *mut FcPattern| {
		if p.is_null() {
			Err(io::Error::other("no font pattern"))
		} else {
			Ok(Pattern(lib, p))
		}
	};
	// SAFETY: default configuration, live C strings and patterns, typed out pointers.
	// The borrowed filename is copied into an owned path before the match drops.
	unsafe {
		let query = own((lib.FcNameParse)(pattern.as_ptr().cast()))?;
		if (lib.FcConfigSubstitute)(null_mut(), query.1, FcMatchPattern) == 0 {
			return Err(io::Error::other("font substitution failed"));
		}
		(lib.FcDefaultSubstitute)(query.1);
		let mut result = 0;
		let found = own((lib.FcFontMatch)(null_mut(), query.1, &mut result))?;
		let mut path = null_mut();
		let mut index = 0;
		if result != FcResultMatch
			|| (lib.FcPatternGetString)(found.1, c"file".as_ptr(), 0, &mut path) != FcResultMatch
			|| path.is_null()
			|| (lib.FcPatternGetInteger)(found.1, c"index".as_ptr(), 0, &mut index) != FcResultMatch
			|| index < 0
		{
			return Err(io::Error::other("invalid font match"));
		}
		Ok((
			PathBuf::from(OsStr::from_bytes(CStr::from_ptr(path.cast()).to_bytes())),
			index as u32,
		))
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn indices_and_unix_paths() {
		assert_eq!(
			parse(b"2:/fonts/a:b\xff").unwrap(),
			(OsStr::from_bytes(b"/fonts/a:b\xff").into(), 2)
		);
		for data in ["", "-1:a", "0:", "bad:a", "2:a\0"] {
			assert!(parse(data.as_bytes()).is_err());
		}
	}
	#[test]
	fn both_diagnostics() {
		let e = fallback("sans", "/dev/null/missing", "no symbols").unwrap_err().to_string();
		assert!(e.contains("no symbols") && e.contains("fc-match"));
	}
	#[test]
	#[ignore = "requires Fontconfig, fonts and fc-match"]
	fn compare() {
		for q in ["sans-serif:lang=en", "sans-serif:lang=ja:charset=65e5"] {
			let native = matched(statics::LIB_RESULT.as_ref().unwrap(), q).unwrap();
			assert_eq!(native, fallback(q, "fc-match", "no library").unwrap());
			assert_eq!(native, resolve(q).unwrap());
		}
	}
}
