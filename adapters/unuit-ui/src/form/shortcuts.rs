//! Form-local shortcuts. Global registration and persistence belong to the host.
use super::{Form, Outcome};
#[cfg(feature = "routing")]
pub mod keymap;
use winit::{
	event::{KeyEvent, Modifiers},
	keyboard::{Key, KeyCode, ModifiersKeyState, ModifiersState as Mods, NamedKey as N, PhysicalKey},
};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordMode {
	Logical,
	Physical,
	PhysicalSided,
}
#[derive(Debug, Clone, PartialEq, Eq)]
enum Trigger {
	Logical(Key),
	Physical(KeyCode),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chord {
	trigger: Trigger,
	modifiers: Mods,
	sides: Option<u8>,
}
fn normalize(k: &Key) -> Key {
	match k {
		Key::Character(s) => Key::Character(s.to_ascii_lowercase().into()),
		_ => k.clone(),
	}
}
fn sides(m: Modifiers) -> u8 {
	[
		m.lcontrol_state(),
		m.rcontrol_state(),
		m.lshift_state(),
		m.rshift_state(),
		m.lalt_state(),
		m.ralt_state(),
		m.lsuper_state(),
		m.rsuper_state(),
	]
	.into_iter()
	.enumerate()
	.fold(0, |bits, (i, state)| bits | (u8::from(state == ModifiersKeyState::Pressed) << i))
}
impl Chord {
	pub fn physical(code: KeyCode, modifiers: Mods) -> Self {
		Self {
			trigger: Trigger::Physical(code),
			modifiers,
			sides: None,
		}
	}
	pub fn logical(key: Key, modifiers: Mods) -> Self {
		Self {
			trigger: Trigger::Logical(normalize(&key)),
			modifiers,
			sides: None,
		}
	}
	/// Left and right modifiers in Ctrl, Shift, Alt, Super order. None accepts either side.
	pub fn modifier_sides(&self) -> Option<[bool; 8]> {
		self.sides.map(|bits| std::array::from_fn(|i| bits & (1 << i) != 0))
	}
	/// Restore a side-specific physical binding from its side flags.
	pub fn physical_sided(code: KeyCode, sides: [bool; 8]) -> Self {
		let mut bits = 0;
		let mut modifiers = Mods::empty();
		for (i, held) in sides.into_iter().enumerate() {
			if held {
				bits |= 1 << i;
				modifiers |= [Mods::CONTROL, Mods::SHIFT, Mods::ALT, Mods::SUPER][i / 2];
			}
		}
		Self {
			trigger: Trigger::Physical(code),
			modifiers,
			sides: Some(bits),
		}
	}
	pub fn modifiers(&self) -> Mods {
		self.modifiers
	}
	pub fn code(&self) -> Option<KeyCode> {
		match self.trigger {
			Trigger::Physical(k) => Some(k),
			_ => None,
		}
	}
	pub fn logical_key(&self) -> Option<&Key> {
		match &self.trigger {
			Trigger::Logical(k) => Some(k),
			_ => None,
		}
	}
	pub fn without_modifiers(&self) -> Self {
		Self {
			trigger: self.trigger.clone(),
			modifiers: Mods::empty(),
			sides: None,
		}
	}
	fn reserved(&self) -> bool {
		matches!(
			self.trigger,
			Trigger::Logical(Key::Named(
				N::Shift | N::Control | N::Alt | N::AltGraph | N::Meta | N::Super | N::Escape
			)) | Trigger::Logical(Key::Unidentified(_) | Key::Dead(_))
				| Trigger::Physical(
					KeyCode::ControlLeft
						| KeyCode::ControlRight
						| KeyCode::ShiftLeft
						| KeyCode::ShiftRight
						| KeyCode::AltLeft
						| KeyCode::AltRight
						| KeyCode::SuperLeft
						| KeyCode::SuperRight
						| KeyCode::Escape,
				)
		)
	}
	fn overlaps(&self, other: &Self) -> bool {
		self.modifiers == other.modifiers
			&& self.trigger == other.trigger
			&& (self.sides.is_none() || other.sides.is_none() || self.sides == other.sides)
	}
	fn matches(&self, key: &Key, physical: PhysicalKey, mods: Modifiers) -> bool {
		self.modifiers == mods.state()
			&& self.sides.is_none_or(|mask| mask == sides(mods))
			&& match &self.trigger {
				Trigger::Physical(code) => physical == PhysicalKey::Code(*code),
				Trigger::Logical(logical) => normalize(key) == *logical,
			}
	}
}
impl std::fmt::Display for Chord {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		for (i, (key, label)) in [
			(Mods::CONTROL, "Ctrl"),
			(Mods::SHIFT, "Shift"),
			(Mods::ALT, "Alt"),
			(Mods::SUPER, "Super"),
		]
		.into_iter()
		.enumerate()
		{
			if self.modifiers.contains(key) {
				match self.sides.map(|s| (s >> (2 * i)) & 3) {
					Some(1) => write!(f, "L{label}+")?,
					Some(2) => write!(f, "R{label}+")?,
					Some(3) => write!(f, "L{label}+R{label}+")?,
					_ => write!(f, "{label}+")?,
				}
			}
		}
		match &self.trigger {
			Trigger::Physical(code) => {
				let name = format!("{code:?}");
				f.write_str(name.strip_prefix("Key").or_else(|| name.strip_prefix("Digit")).unwrap_or(&name))
			}
			Trigger::Logical(Key::Named(k)) => write!(f, "{k:?}"),
			Trigger::Logical(Key::Character(s)) => f.write_str(&s.to_ascii_uppercase()),
			Trigger::Logical(k) => write!(f, "{k:?}"),
		}
	}
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutError<K> {
	Missing,
	Duplicate(K),
	Reserved,
	Busy,
	Ambiguous,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
	Activate,
	Focus,
}
/// Operations shared by buttons, menus, palettes and keyboard adapters.
/// Send only the initial press for Escape and commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Intent<K> {
	Escape,
	Undo,
	Redo,
	Tab { reverse: bool },
	Invoke(K),
}
struct Entry<K> {
	#[cfg(feature = "routing")]
	standalone: Option<bool>,
	id: K,
	scope: Option<K>,
	command: Command,
	default: Option<Chord>,
	current: Option<Chord>,
}
pub(super) struct Bindings<K> {
	entries: Vec<Entry<K>>,
	capture: Option<(K, RecordMode)>,
	candidate: Option<(K, Chord)>,
}
impl<K: Copy + Eq> Bindings<K> {
	fn allowed(chord: &Chord) -> Result<(), ShortcutError<K>> {
		if chord.reserved()
			|| (chord.modifiers == Mods::empty()
				&& matches!(
					chord.trigger,
					Trigger::Physical(KeyCode::Tab | KeyCode::Enter | KeyCode::Space | KeyCode::NumpadEnter)
						| Trigger::Logical(Key::Named(N::Tab | N::Enter | N::Space))
				)) {
			return Err(ShortcutError::Reserved);
		}
		Ok(())
	}
	fn check(&self, id: K, scope: Option<K>, chord: &Chord) -> Result<(), ShortcutError<K>> {
		Self::allowed(chord)?;
		if let Some(e) = self.entries.iter().find(|e| {
			e.id != id
				&& (scope.is_none() || e.scope.is_none() || scope == e.scope)
				&& e.current.as_ref().is_some_and(|c| c.overlaps(chord))
		}) {
			return Err(ShortcutError::Duplicate(e.id));
		}
		Ok(())
	}
}
impl<K: Copy + Eq> Form<K> {
	/// Resolve one action in this focus scope. Only Forward can reach the
	/// product. An empty local history still owns Undo and Redo. Escape leaves
	/// a text field without discarding its draft or submitting it.
	pub fn intent(&mut self, intent: Intent<K>) -> Outcome<K> {
		if !self.is_active() || self.composing() {
			return Outcome::Consumed;
		}
		if let Some(id) = self.recording() {
			if intent == Intent::Escape {
				self.cancel_recording();
				return Outcome::Changed(id);
			}
			return Outcome::Consumed;
		}
		match intent {
			Intent::Escape => {
				if self.help_open() {
					self.close_help();
					return Outcome::Consumed;
				}
				// A settled list has no provisional selection to cancel.
				if let Some(id) = self.focus()
					&& self.target().is_none()
					&& let Some(g) = self.group(id)
					&& !g.palette
					&& g.cursor == g.reset_cursor()
				{
					return Outcome::Forward;
				}
				let out = self.key(crate::Key::Escape, false, false);
				if out == Outcome::Forward && self.target().is_some() {
					self.clear_focus();
					return Outcome::Focus(None);
				}
				out
			}
			Intent::Tab { reverse } => self.tab(reverse),
			Intent::Undo | Intent::Redo => {
				let Some(t) = self.target() else { return Outcome::Forward };
				let field = self.field_mut(t.id).unwrap();
				#[cfg(feature = "secret")]
				if field.is_secret() {
					return Outcome::Consumed;
				}
				let reply = if intent == Intent::Undo { field.undo() } else { field.redo() };
				self.edit_result(t.id, reply)
			}
			Intent::Invoke(id) => {
				#[cfg(feature = "secret")]
				if self.secret_focus() {
					return Outcome::Consumed;
				}
				if let Some(enabled) = self.standalone(id) {
					if !enabled {
						self.explain_command(id);
					}
					return if enabled { Outcome::Activate(id) } else { Outcome::Consumed };
				}
				self.activate(id)
			}
		}
	}
	/// Register a local command. Scope is the required focus ID, or the entire form.
	pub fn shortcut(&mut self, id: K, scope: Option<K>, command: Command, default: Option<Chord>) -> Result<(), ShortcutError<K>> {
		if self.index(id).is_none() || scope.is_some_and(|k| self.index(k).is_none()) {
			return Err(ShortcutError::Missing);
		}
		self.register(id, scope, command, default)?;
		Ok(())
	}
	#[cfg(feature = "routing")]
	pub(crate) fn bind_command(&mut self, id: K, default: Option<Chord>, enabled: bool) -> Result<(), ShortcutError<K>> {
		if self.index(id).is_some() {
			return Err(ShortcutError::Duplicate(id));
		}
		self.register(id, None, Command::Activate, default)?.standalone = Some(enabled);
		Ok(())
	}
	#[cfg(feature = "routing")]
	pub(super) fn standalone(&self, id: K) -> Option<bool> {
		self.bindings.as_ref()?.entries.iter().find(|e| e.id == id)?.standalone
	}
	#[cfg(feature = "routing")]
	pub(crate) fn sync_command(&mut self, id: K, enabled: bool) -> bool {
		let Some(e) = self
			.bindings
			.as_mut()
			.and_then(|b| b.entries.iter_mut().find(|e| e.id == id && e.standalone.is_some()))
		else {
			return false;
		};
		e.standalone = Some(enabled);
		true
	}
	#[cfg(feature = "routing")]
	pub fn unbind_command(&mut self, id: K) -> bool {
		if self.standalone(id).is_none() {
			return false;
		}
		self.remove_binding(id);
		true
	}
	fn register(&mut self, id: K, scope: Option<K>, command: Command, default: Option<Chord>) -> Result<&mut Entry<K>, ShortcutError<K>> {
		let b = self.bindings.get_or_insert_with(|| {
			Box::new(Bindings {
				entries: vec![],
				capture: None,
				candidate: None,
			})
		});
		if b.entries.iter().any(|e| e.id == id) {
			return Err(ShortcutError::Duplicate(id));
		}
		if let Some(c) = &default {
			b.check(id, scope, c)?
		}
		b.entries.push(Entry {
			#[cfg(feature = "routing")]
			standalone: None,
			id,
			scope,
			command,
			current: default.clone(),
			default,
		});
		Ok(b.entries.last_mut().unwrap())
	}
	pub fn binding(&self, id: K) -> Option<&Chord> {
		self.bindings.as_ref()?.entries.iter().find(|e| e.id == id)?.current.as_ref()
	}
	pub fn default_binding(&self, id: K) -> Option<&Chord> {
		self.bindings.as_ref()?.entries.iter().find(|e| e.id == id)?.default.as_ref()
	}
	/// Check without applying. Layout-dependent physical/logical overlaps are
	/// also checked at dispatch using the actual event.
	pub fn check_binding(&self, id: K, chord: &Chord) -> Result<(), ShortcutError<K>> {
		let b = self.bindings.as_ref().ok_or(ShortcutError::Missing)?;
		let entry = b.entries.iter().find(|e| e.id == id).ok_or(ShortcutError::Missing)?;
		b.check(id, entry.scope, chord)
	}
	/// Validate locally first. A failed host registration leaves the old binding intact.
	pub fn assign<E>(
		&mut self,
		id: K,
		next: Option<Chord>,
		apply: impl FnOnce(Option<&Chord>, Option<&Chord>) -> Result<(), E>,
	) -> Result<(), AssignError<K, E>> {
		let b = self.bindings.as_mut().ok_or(AssignError::Local(ShortcutError::Missing))?;
		if b.capture.is_some() {
			return Err(AssignError::Local(ShortcutError::Busy));
		}
		let i = b
			.entries
			.iter()
			.position(|e| e.id == id)
			.ok_or(AssignError::Local(ShortcutError::Missing))?;
		if let Some(c) = &next {
			b.check(id, b.entries[i].scope, c).map_err(AssignError::Local)?
		}
		apply(b.entries[i].current.as_ref(), next.as_ref()).map_err(AssignError::Host)?;
		b.entries[i].current = next;
		b.candidate = None;
		Ok(())
	}
	pub fn record_key(&mut self, id: K, mode: RecordMode) -> Result<(), ShortcutError<K>> {
		#[cfg(feature = "secret")]
		if self.secret_focus() {
			return Err(ShortcutError::Busy);
		}
		if !self.active || self.composing() || self.recording().is_some() {
			return Err(ShortcutError::Busy);
		}
		let b = self.bindings.as_mut().ok_or(ShortcutError::Missing)?;
		if !b.entries.iter().any(|e| e.id == id) {
			return Err(ShortcutError::Missing);
		}
		b.candidate = None;
		b.capture = Some((id, mode));
		Ok(())
	}
	pub fn recording(&self) -> Option<K> {
		Some(self.bindings.as_ref()?.capture?.0)
	}
	pub fn key_candidate(&self) -> Option<(K, &Chord)> {
		self.bindings.as_ref()?.candidate.as_ref().map(|(k, c)| (*k, c))
	}
	pub fn cancel_recording(&mut self) {
		if let Some(b) = &mut self.bindings {
			b.capture = None;
			b.candidate = None
		}
	}
	pub(super) fn remove_binding(&mut self, id: K) {
		self.clear_reason(id);
		if let Some(b) = &mut self.bindings {
			b.entries.retain(|e| e.id != id && e.scope != Some(id));
			self.cancel_recording()
		}
	}
	pub(crate) fn capture_key(&mut self, logical: &Key, physical: PhysicalKey, mods: Modifiers, repeat: bool) -> Outcome<K> {
		let Some(b) = &mut self.bindings else { return Outcome::Consumed };
		let Some((id, mode)) = b.capture else { return Outcome::Consumed };
		if repeat {
			return Outcome::Consumed;
		}
		if *logical == Key::Named(N::Escape) {
			b.capture = None;
			return Outcome::Changed(id);
		}
		let chord = match mode {
			RecordMode::Logical => Chord::logical(logical.clone(), mods.state()),
			RecordMode::Physical | RecordMode::PhysicalSided => {
				let PhysicalKey::Code(code) = physical else {
					return Outcome::Consumed;
				};
				let mut c = Chord::physical(code, mods.state());
				if mode == RecordMode::PhysicalSided {
					let bits = sides(mods);
					if [Mods::CONTROL, Mods::SHIFT, Mods::ALT, Mods::SUPER]
						.into_iter()
						.enumerate()
						.any(|(i, m)| mods.state().contains(m) && (bits >> (2 * i)) & 3 == 0)
					{
						return Outcome::Consumed;
					}
					c.sides = Some(bits)
				}
				c
			}
		};
		if chord.reserved() {
			return Outcome::Consumed;
		}
		b.capture = None;
		b.candidate = Some((id, chord));
		Outcome::Changed(id)
	}
	/// Resolve only within the live focus scope. A physical and a logical match
	/// can overlap on one layout but not another, so fail closed at dispatch.
	pub fn lookup_shortcut(&self, logical: &Key, physical: PhysicalKey, mods: Modifiers) -> Result<Option<(K, Command)>, ShortcutError<K>> {
		if !self.active || self.composing() || self.recording().is_some() {
			return Err(ShortcutError::Busy);
		}
		#[cfg(feature = "secret")]
		if self.secret_focus() {
			return Err(ShortcutError::Busy);
		}
		let Some(b) = &self.bindings else { return Ok(None) };
		let mut found = b.entries.iter().filter(|e| {
			e.scope.is_none_or(|s| self.focus == Some(s)) && e.current.as_ref().is_some_and(|c| c.matches(logical, physical, mods))
		});
		let first = found.next();
		if found.next().is_some() {
			return Err(ShortcutError::Ambiguous);
		}
		Ok(first.map(|e| (e.id, e.command)))
	}
	pub(crate) fn shortcut_key(&mut self, event: &KeyEvent, mods: Modifiers) -> Outcome<K> {
		if !event.state.is_pressed() {
			return Outcome::Consumed;
		}
		self.dispatch_shortcut(&event.logical_key, event.physical_key, mods, event.repeat)
	}
	/// Resolve a shortcut press after text input and navigation had first refusal.
	pub fn dispatch_shortcut(&mut self, logical: &Key, physical: PhysicalKey, mods: Modifiers, repeat: bool) -> Outcome<K> {
		let (id, command) = match self.lookup_shortcut(logical, physical, mods) {
			Ok(Some(pair)) => pair,
			Ok(None) => return Outcome::Forward,
			Err(_) => return Outcome::Consumed,
		};
		if repeat {
			return Outcome::Consumed;
		}
		match command {
			Command::Activate => self.intent(Intent::Invoke(id)),
			Command::Focus if self.focus_on(id) => Outcome::Focus(Some(id)),
			Command::Focus => Outcome::Consumed,
		}
	}
}
#[derive(Debug, PartialEq, Eq)]
pub enum AssignError<K, E> {
	Local(ShortcutError<K>),
	Host(E),
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::Control;
	#[test]
	fn capture_is_a_proposal_and_never_activates_a_command() {
		let mut f = Form::new([Control::button(1), Control::button(2)]).unwrap();
		let old = Chord::physical(KeyCode::F5, Mods::empty());
		f.shortcut(1, None, Command::Activate, Some(old.clone())).unwrap();
		f.shortcut(2, None, Command::Activate, None).unwrap();
		f.record_key(2, RecordMode::Physical).unwrap();
		let physical = PhysicalKey::Code(KeyCode::F5);
		let key = Key::Named(N::F5);
		assert_eq!(
			f.capture_key(
				&Key::Named(N::Control),
				PhysicalKey::Code(KeyCode::ControlLeft),
				Modifiers::default(),
				false
			),
			Outcome::Consumed
		);
		assert_eq!(f.capture_key(&key, physical, Modifiers::default(), true), Outcome::Consumed);
		assert_eq!(f.recording(), Some(2));
		assert_eq!(f.capture_key(&key, physical, Modifiers::default(), false), Outcome::Changed(2));
		assert_eq!(f.key_candidate(), Some((2, &old)));
		assert_eq!(f.check_binding(2, &old), Err(ShortcutError::Duplicate(1)));
		assert!(f.binding(2).is_none());
		f.record_key(1, RecordMode::Logical).unwrap();
		f.capture_key(
			&Key::Named(N::Escape),
			PhysicalKey::Code(KeyCode::Escape),
			Modifiers::default(),
			false,
		);
		assert!(f.key_candidate().is_none());
		assert_eq!(f.binding(1), Some(&old));
	}
}
