//! Host-owned translation tables. No global locale, window or file watcher.
//! Pass the flattened dictionary from `UnI18nStore::messages_for_locale` to
//! [Catalog::merge]. The optional `i18n-toml` feature adds startup discovery.
//!
//! ```
//! use unuit_field::i18n::Catalog;
//! #[derive(Clone, Copy, Ord, PartialOrd, Eq, PartialEq)]
//! enum Msg { Open }
//! let mut c = Catalog::new("en-US", [(Msg::Open,"project.open","Open %{name}")])?;
//! c.merge("ja-JP", [("project.open", "%{name} を開く")])?;
//! let lang = c.resolve("system","ja_JP.UTF-8", |_| true).unwrap();
//! assert_eq!(c.format(lang, Msg::Open, &[("name","A")])?, "A を開く");
//! # Ok::<(),String>(())
//! ```
use std::collections::{BTreeMap, BTreeSet};

/// Accept portable language tags, including region and script subtags.
fn tag(s: &str) -> Result<String, String> {
	let mut parts = s.split('-');
	let a = parts.next().unwrap_or_default();
	if s.len() > 63
		|| !(2..=8).contains(&a.len())
		|| !a.bytes().all(|b| b.is_ascii_alphabetic())
		|| s.eq_ignore_ascii_case("system")
		|| parts.any(|p| p.is_empty() || p.len() > 8 || !p.bytes().all(|b| b.is_ascii_alphanumeric()))
	{
		return Err(format!("invalid language tag: {s}"));
	}
	Ok(s.to_ascii_lowercase())
}
fn names(mut text: &str) -> Result<BTreeSet<&str>, String> {
	let mut set = BTreeSet::new();
	while let Some((_, tail)) = text.split_once("%{") {
		let (name, next) = tail.split_once('}').ok_or("unterminated placeholder")?;
		if name.is_empty() || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
			return Err("invalid placeholder".into());
		}
		set.insert(name);
		text = next;
	}
	Ok(set)
}
/// Stable product keys map to dotted dictionary names and embedded defaults.
/// Languages are independent partial overlays. Missing messages use the
/// current default language, then its original embedded text.
pub struct Catalog<K> {
	base: String,
	keys: BTreeMap<String, K>,
	defaults: BTreeMap<K, String>,
	languages: BTreeMap<String, (String, BTreeMap<K, String>)>,
}
impl<K: Copy + Ord> Catalog<K> {
	pub fn new<'a>(fallback: &str, items: impl IntoIterator<Item = (K, &'a str, &'a str)>) -> Result<Self, String> {
		let base = tag(fallback)?;
		let mut c = Self {
			languages: BTreeMap::from([(base.clone(), (fallback.into(), BTreeMap::new()))]),
			base,
			keys: BTreeMap::new(),
			defaults: BTreeMap::new(),
		};
		for (key, path, value) in items {
			names(value).map_err(|e| format!("{path}: {e}"))?;
			if path.is_empty() || c.keys.insert(path.into(), key).is_some() || c.defaults.insert(key, value.into()).is_some() {
				return Err(format!("empty or duplicate key: {path}"));
			}
		}
		if c.keys.is_empty() {
			return Err("empty catalog".into());
		}
		Ok(c)
	}
	/// Reject the entire overlay on any unknown or duplicate key or invalid variable set.
	pub fn merge<I, P, V>(&mut self, locale: &str, items: I) -> Result<(), String>
	where
		I: IntoIterator<Item = (P, V)>,
		P: AsRef<str>,
		V: AsRef<str>,
	{
		let code = tag(locale)?;
		let mut changes = BTreeMap::new();
		for (path, value) in items {
			let (path, value) = (path.as_ref(), value.as_ref());
			let key = *self.keys.get(path).ok_or_else(|| format!("unknown key: {path}"))?;
			let vars = names(value).map_err(|e| format!("{path}: {e}"))?;
			if vars != names(&self.defaults[&key])? {
				return Err(format!("{path}: expected {:?}", names(&self.defaults[&key])?));
			}
			if changes.insert(key, value.to_owned()).is_some() {
				return Err(format!("duplicate key: {path}"));
			}
		}
		if changes.is_empty() {
			return Err("empty translation".into());
		}
		self.languages
			.entry(code)
			.or_insert_with(|| (locale.into(), BTreeMap::new()))
			.1
			.append(&mut changes);
		Ok(())
	}
	pub fn locales(&self) -> impl Iterator<Item = &str> {
		self.languages.values().map(|(id, _)| id.as_str())
	}
	/// Explicit choice, or OS tag for empty/system. Try exact, parent and
	/// language matches, then the default and remaining usable languages.
	/// The host retains the preference even when fonts are unavailable.
	pub fn resolve(&self, preference: &str, os: &str, usable: impl Fn(&str) -> bool) -> Option<&str> {
		let raw = if preference.is_empty() || preference.eq_ignore_ascii_case("system") {
			os
		} else {
			preference
		};
		let mut want = raw.split(['.', '@']).next()?.replace('_', "-").to_ascii_lowercase();
		if tag(&want).is_ok() {
			loop {
				if let Some((name, _)) = self.languages.get(&want)
					&& usable(name)
				{
					return Some(name);
				}
				let prefix = format!("{want}-");
				if let Some((name, _)) = self
					.languages
					.range(prefix.clone()..)
					.take_while(|(k, _)| k.starts_with(&prefix))
					.map(|(_, v)| v)
					.find(|(n, _)| usable(n))
				{
					return Some(name);
				}
				let Some(i) = want.rfind('-') else { break };
				want.truncate(i);
			}
		}
		let base = &self.languages[&self.base].0;
		if usable(base) {
			Some(base)
		} else {
			self.locales().find(|s| usable(s))
		}
	}
	/// Paths with no direct translation, ignoring fallback. Unknown languages
	/// report all paths. Embedded defaults count for the base locale.
	pub fn missing_keys(&self, locale: &str) -> impl Iterator<Item = &str> {
		let direct = self.languages.values().find(|(id, _)| id.eq_ignore_ascii_case(locale));
		let base = self.base.eq_ignore_ascii_case(locale);
		self.keys
			.iter()
			.filter(move |(_, k)| !base && !direct.is_some_and(|(_, m)| m.contains_key(k)))
			.map(|(path, _)| path.as_str())
	}
	/// Raw template. Pass the tag returned by resolve. No allocation on lookup.
	pub fn text(&self, locale: &str, key: K) -> Option<&str> {
		self.languages
			.values()
			.find(|(id, _)| id.eq_ignore_ascii_case(locale))
			.and_then(|(_, m)| m.get(&key))
			.or_else(|| self.languages[&self.base].1.get(&key))
			.or_else(|| self.defaults.get(&key))
			.map(String::as_str)
	}
	/// Named substitutions are made once. Values are never parsed as templates.
	pub fn format(&self, locale: &str, key: K, args: &[(&str, &str)]) -> Result<String, String> {
		let mut text = self.text(locale, key).ok_or("unregistered key")?;
		let values: BTreeMap<_, _> = args.iter().copied().collect();
		if values.len() != args.len() || !values.keys().copied().eq(names(text)?) {
			return Err(format!("expected variables {:?}", names(text)?));
		}
		let mut out = String::new();
		while let Some((head, tail)) = text.split_once("%{") {
			let (var, next) = tail.split_once('}').ok_or("invalid variable")?;
			out.push_str(head);
			out.push_str(values[var]);
			text = next;
		}
		out.push_str(text);
		Ok(out)
	}
}

/// Per-file startup diagnostics. Other valid files still load.
#[cfg(feature = "i18n-toml")]
#[derive(Debug, Default)]
pub struct Report {
	pub loaded: Vec<String>,
	pub rejected: Vec<(std::path::PathBuf, String)>,
}
#[cfg(feature = "i18n-toml")]
impl<K: Copy + Ord> Catalog<K> {
	/// Parse a UTF-8 dictionary. Nested tables become dotted keys.
	/// Underscore-prefixed metadata is ignored, as in un-i18n.
	pub fn merge_toml(&mut self, locale: &str, raw: &str) -> Result<(), String> {
		fn flatten(table: toml::Table, prefix: &str, out: &mut Vec<(String, String)>) -> Result<(), String> {
			for (k, v) in table {
				if k.starts_with('_') {
					continue;
				}
				let path = format!("{prefix}{k}");
				match v {
					toml::Value::String(s) => out.push((path, s)),
					toml::Value::Table(t) => flatten(t, &format!("{path}."), out)?,
					_ => return Err(format!("{path}: expected text")),
				}
			}
			Ok(())
		}
		let table = raw
			.trim_start_matches('\u{feff}')
			.parse::<toml::Table>()
			.map_err(|e| e.to_string())?;
		let mut out = Vec::new();
		flatten(table, "", &mut out)?;
		self.merge(locale, out)
	}
	/// Once at startup, after embedded dictionaries. Use a host-selected
	/// per-user directory. Missing directory is normal. Direct regular files
	/// named `<language-tag>.toml` only, <= 2 MiB each, in sorted path order.
	/// Each valid file overlays a language or registers a new partial translation.
	/// For reload, start from a fresh embedded catalog to remove deleted keys.
	pub fn load_dir(&mut self, dir: &std::path::Path) -> std::io::Result<Report> {
		use std::{
			fs,
			io::{self, Read},
		};
		let entries = match fs::read_dir(dir) {
			Ok(e) => e,
			Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Report::default()),
			Err(e) => return Err(e),
		};
		let mut paths = Vec::new();
		for item in entries {
			let item = item?;
			let path = item.path();
			if path.extension().is_some_and(|e| e == "toml") && item.file_type()?.is_file() {
				paths.push(path)
			}
		}
		paths.sort();
		let mut report = Report::default();
		let mut seen = BTreeSet::new();
		for path in paths {
			let result = (|| -> Result<String, String> {
				let id = path.file_stem().and_then(|s| s.to_str()).ok_or("invalid filename")?;
				let code = tag(id)?;
				if seen.contains(&code) {
					return Err("duplicate locale file".into());
				}
				const LIMIT: u64 = 2 * 1024 * 1024;
				let mut raw = String::new();
				fs::File::open(&path)
					.and_then(|f| f.take(LIMIT + 1).read_to_string(&mut raw))
					.map_err(|e| e.to_string())?;
				if raw.len() as u64 > LIMIT {
					return Err("dictionary exceeds 2 MiB".into());
				}
				self.merge_toml(id, &raw)?;
				seen.insert(code);
				Ok(id.to_string())
			})();
			match result {
				Ok(id) => report.loaded.push(id),
				Err(e) => report.rejected.push((path, e)),
			}
		}
		Ok(report)
	}
}

/// A transactional label update. Supply already formatted text for dynamic messages.
#[cfg(feature = "declarative")]
#[derive(Debug, Clone, Copy)]
pub enum Label<'a, K> {
	Control(K, &'a str),
	Choice(K, K, &'a str),
}
#[cfg(feature = "declarative")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelabelError<K> {
	Composing(K),
	Unknown(K),
}

#[cfg(test)]
mod tests {
	use super::*;
	#[derive(Clone, Copy, PartialEq, Eq, Ord, PartialOrd)]
	enum Key {
		Open,
		Count,
	}
	fn example() -> Catalog<Key> {
		Catalog::new(
			"en-US",
			[(Key::Open, "ui.open", "Open"), (Key::Count, "ui.count", "%{n} in %{name}")],
		)
		.unwrap()
	}
	#[test]
	fn language_and_fonts() {
		let mut c = example();
		c.merge("ja-JP", [("ui.open", "開く")]).unwrap();
		assert_eq!(c.missing_keys("ja-JP").collect::<Vec<_>>(), ["ui.count"]);
		assert_eq!(c.resolve("system", "ja_JP.UTF-8", |_| true), Some("ja-JP"));
		assert_eq!(c.resolve("JA", "en", |_| true), Some("ja-JP"));
		assert_eq!(c.resolve("ja", "ja", |l| l != "ja-JP"), Some("en-US"));
		assert_eq!(c.resolve("", "C", |_| false), None);
		assert_eq!(c.resolve("fr", "ja", |_| true), Some("en-US"));
	}
	#[test]
	fn transaction_and_arguments() {
		let mut c = example();
		c.merge("ja", [("ui.count", "%{name} %{n}件")]).unwrap();
		assert!(c.merge("ja", [("ui.open", "bad"), ("ui.count", "%{n}")]).is_err());
		assert_eq!(c.text("ja", Key::Open), Some("Open"));
		assert_eq!(c.format("ja", Key::Count, &[("n", "2"), ("name", "%{n}")]).unwrap(), "%{n} 2件");
		assert!(c.format("ja", Key::Count, &[("n", "2"), ("n", "4")]).is_err());
		assert!(c.merge("ja", [("ui.count", "%{name} %{bad")]).is_err());
		assert!(c.merge("ja", [("ui.unknown", "X")]).is_err());
		assert!(c.merge("ja", [("ui.open", "x"), ("ui.open", "y")]).is_err());
	}
	#[cfg(feature = "i18n-toml")]
	#[test]
	fn startup() {
		use std::fs;
		let d = std::env::temp_dir().join(format!(
			"unuit-locale-{}-{}",
			std::process::id(),
			std::time::SystemTime::now()
				.duration_since(std::time::UNIX_EPOCH)
				.unwrap()
				.as_nanos()
		));
		let mut c = example();
		assert!(c.load_dir(&d).unwrap().loaded.is_empty());
		fs::create_dir(&d).unwrap();
		fs::write(d.join("fr-FR.toml"), "_version=1\n[ui]\nopen='Ouvrir'").unwrap();
		fs::write(d.join("en-US.toml"), "ui.open='Launch'").unwrap();
		fs::write(d.join("de.toml"), "ui.count='bad'").unwrap();
		fs::write(d.join("ja.toml"), "[").unwrap();
		let r = c.load_dir(&d).unwrap();
		for f in ["fr-FR", "en-US", "de", "ja"] {
			fs::remove_file(d.join(format!("{f}.toml"))).unwrap()
		}
		fs::remove_dir(d).unwrap();
		assert_eq!(r.loaded, ["en-US", "fr-FR"]);
		assert_eq!(r.rejected.len(), 2);
		assert_eq!(c.text("fr-FR", Key::Open), Some("Ouvrir"));
		assert_eq!(c.text("fr-FR", Key::Count), Some("%{n} in %{name}"));
		assert_eq!(c.text("en-US", Key::Open), Some("Launch"));
		assert_eq!(c.locales().count(), 2);
	}
	#[cfg(feature = "declarative")]
	#[test]
	fn draft_and_preedit() {
		use crate::{Action, Description, Form, Input};
		use Label::*;
		let mut f = Form::new([
			Input::new(1, "Name").history(4).build(),
			Action::new(2, "Open").build(),
			crate::Control::list(3, [crate::Choice::new(7, "One")], Some(7), 1).unwrap(),
		])
		.unwrap();
		assert!(f.focus_on(1));
		f.field_mut(1).unwrap().insert("draft").unwrap();
		let changes = [Control(1, "名前"), Control(2, "開く"), Choice(3, 7, "一")];
		f.field_mut(1).unwrap().preedit("未", None).unwrap();
		assert_eq!(f.relabel(&changes), Err(RelabelError::Composing(1)));
		f.field_mut(1).unwrap().preedit("", None).unwrap();
		assert!(f.relabel(&[Control(2, "bad"), Choice(3, 99, "bad")]).is_err());
		assert!(matches!(f.describe(2), Some(Description::Action { label: "Open", .. })));
		f.relabel(&changes).unwrap();
		assert_eq!(f.focus(), Some(1));
		assert_eq!(f.field(1).unwrap().value(), "draft");
		assert!(matches!(f.describe(2), Some(Description::Action { label: "開く", .. })));
		assert!(matches!(f.describe(3),Some(Description::Group{options,..}) if options[0].label=="一"));
	}
}
