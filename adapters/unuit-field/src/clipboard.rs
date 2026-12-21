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
/// Lazy Unicode text clipboard for Windows and X11. Keep one per application
/// alive for X11 selection ownership. Native Wayland hosts can supply Clipboard.
#[cfg(feature = "clipboard")]
#[derive(Default)]
pub struct SystemClipboard(Option<arboard::Clipboard>);
#[cfg(feature = "clipboard")]
impl SystemClipboard {
	fn get(&mut self) -> Result<&mut arboard::Clipboard, arboard::Error> {
		if self.0.is_none() {
			self.0 = Some(arboard::Clipboard::new()?);
		}
		Ok(self.0.as_mut().unwrap())
	}
}
#[cfg(feature = "clipboard")]
impl Clipboard for SystemClipboard {
	type Failure = arboard::Error;
	fn read(&mut self) -> Result<String, Self::Failure> {
		self.get()?.get_text()
	}
	fn write(&mut self, s: &str) -> Result<(), Self::Failure> {
		self.get()?.set_text(s)
	}
}
