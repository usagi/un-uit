use crate::{Error, Field, Key, Reply};
/// Implement in the host when it already owns a clipboard service.
pub trait Clipboard {
	type Failure;
	fn read(&mut self) -> Result<String, Self::Failure>;
	fn write(&mut self, s: &str) -> Result<(), Self::Failure>;
}
#[derive(Debug, PartialEq)]
pub enum Failure<E> {
	Clipboard(E),
	Input(Error),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Transfer {
	Copy,
	Cut,
	Paste,
}
impl Field {
	/// No clipboard access during composition. Cut only after a successful
	/// copy. Paste rejects multiline input atomically, preserving history.
	pub fn transfer<C: Clipboard>(&mut self, op: Transfer, c: &mut C) -> Result<Reply, Failure<C::Failure>> {
		if self.composing() {
			return Ok(Reply::Consumed);
		}
		#[cfg(feature = "secret")]
		if self.is_secret() {
			if op != Transfer::Paste {
				return Ok(Reply::Consumed);
			}
			let s = zeroize::Zeroizing::new(c.read().map_err(Failure::Clipboard)?);
			return self.insert(&s).map_err(Failure::Input);
		}
		if op == Transfer::Paste {
			let text = c.read().map_err(Failure::Clipboard)?;
			return self.insert(&text).map_err(Failure::Input);
		}
		if self.selected().is_empty() {
			return Ok(Reply::Consumed);
		}
		c.write(self.selected()).map_err(Failure::Clipboard)?;
		Ok(if op == Transfer::Cut {
			self.key(Key::Delete, false)
		} else {
			Reply::Consumed
		})
	}
}
/// Opaque clipboard failure returned by [`SystemClipboard`].
/// Hides the underlying clipboard crate error type so backend upgrades remain non-breaking.
#[cfg(feature = "clipboard")]
pub struct ClipboardError(arboard::Error);

#[cfg(feature = "clipboard")]
impl std::fmt::Debug for ClipboardError {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_tuple("ClipboardError").field(&self.0).finish()
	}
}

#[cfg(feature = "clipboard")]
impl std::fmt::Display for ClipboardError {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		std::fmt::Display::fmt(&self.0, f)
	}
}

#[cfg(feature = "clipboard")]
impl std::error::Error for ClipboardError {
	// Return None so callers cannot downcast to arboard::Error at runtime and
	// error chains do not repeat the same Display message.
	fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
		None
	}
}

#[cfg(all(test, feature = "clipboard"))]
#[test]
fn clipboard_error_hides_backend_source() {
	use std::error::Error;
	let err = ClipboardError(arboard::Error::ContentNotAvailable);
	assert!(err.source().is_none());
	assert!(!err.to_string().is_empty());
}

/// Lazy Unicode text clipboard for Windows and X11. Keep one per application
/// alive for X11 selection ownership. Native Wayland hosts can supply Clipboard.
#[cfg(feature = "clipboard")]
#[derive(Default)]
pub struct SystemClipboard(Option<arboard::Clipboard>);
#[cfg(feature = "clipboard")]
impl SystemClipboard {
	fn get(&mut self) -> Result<&mut arboard::Clipboard, ClipboardError> {
		if self.0.is_none() {
			self.0 = Some(arboard::Clipboard::new().map_err(ClipboardError)?);
		}
		Ok(self.0.as_mut().unwrap())
	}
}
#[cfg(feature = "clipboard")]
impl Clipboard for SystemClipboard {
	type Failure = ClipboardError;
	fn read(&mut self) -> Result<String, Self::Failure> {
		self.get()?.get_text().map_err(ClipboardError)
	}
	fn write(&mut self, s: &str) -> Result<(), Self::Failure> {
		self.get()?.set_text(s).map_err(ClipboardError)
	}
}
