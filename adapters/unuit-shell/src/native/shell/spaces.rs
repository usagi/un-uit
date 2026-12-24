//! Named layouts only. No filesystem access, command replay or product state.
use std::collections::{BTreeMap, BTreeSet};
use unuit::layout::{docking::Floating, tree::Tree};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SurfaceLayout<const N: usize> {
	pub tree: Tree<N>,
	/// None for the primary surface or a group embedded in its parent.
	pub floating: Option<Floating>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scene<const N: usize>(pub(super) BTreeMap<u32, SurfaceLayout<N>>);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
	InvalidName,
	Duplicate,
	Unknown,
	Invalid,
	Incompatible,
	Busy,
}
impl core::fmt::Display for Error {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		write!(f, "workspace: {self:?}")
	}
}
impl std::error::Error for Error {}
impl<const N: usize> Scene<N> {
	pub fn new(items: impl IntoIterator<Item = (u32, SurfaceLayout<N>)>) -> Result<Self, Error> {
		let mut map = BTreeMap::new();
		for (k, v) in items {
			if map.insert(k, v).is_some() {
				return Err(Error::Duplicate);
			}
		}
		let scene = Self(map);
		scene.schema()?;
		Ok(scene)
	}
	pub fn surface(&self, id: u32) -> Option<&SurfaceLayout<N>> {
		self.0.get(&id)
	}
	pub fn surface_mut(&mut self, id: u32) -> Option<&mut SurfaceLayout<N>> {
		self.0.get_mut(&id)
	}
	fn registered(&self, optional: &[u32]) -> Result<(BTreeSet<u32>, BTreeSet<u32>), Error> {
		let (mut surfaces, panels) = self.schema()?;
		for k in optional {
			if surfaces.remove(k) && self.0[k].floating.is_none() {
				return Err(Error::Invalid);
			}
		}
		if surfaces.is_empty() {
			return Err(Error::Invalid);
		}
		Ok((surfaces, panels))
	}
	fn schema(&self) -> Result<(BTreeSet<u32>, BTreeSet<u32>), Error> {
		if self.0.is_empty() || self.0.len() > 256 {
			return Err(Error::Invalid);
		}
		let mut all = BTreeSet::new();
		for v in self.0.values() {
			if v.floating.is_some_and(|g| g.size.iter().any(|n| !(1..=32768).contains(n))) {
				return Err(Error::Invalid);
			}
			if !v.tree.ids().all(|k| all.insert(k)) {
				return Err(Error::Duplicate);
			}
		}
		Ok((self.0.keys().copied().collect(), all))
	}
	pub fn owner(&self, panel: u32) -> Option<u32> {
		self.0.iter().find_map(|(&k, s)| s.tree.ids().any(|i| i == panel).then_some(k))
	}
}
/// Changes are retained per name. Use save_as before editing a preset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spaces<const N: usize> {
	active: String,
	optional: Vec<u32>,
	scenes: BTreeMap<String, Scene<N>>,
}
fn valid(name: &str) -> bool {
	!name.is_empty() && name.len() <= 255 && name.trim() == name && !name.chars().any(char::is_control)
}
impl<const N: usize> Spaces<N> {
	pub fn new(name: &str, scene: Scene<N>) -> Result<Self, Error> {
		if !valid(name) {
			return Err(Error::InvalidName);
		}
		scene.schema()?;
		Ok(Self {
			active: name.into(),
			optional: vec![],
			scenes: BTreeMap::from([(name.into(), scene)]),
		})
	}
	/// Register reserved native window IDs. Absent surfaces consume no windows.
	pub fn satellites(mut self, ids: &[u32]) -> Result<Self, Error> {
		for (i, id) in ids.iter().enumerate() {
			if ids[..i].contains(id) {
				return Err(Error::Duplicate);
			}
		}
		for s in self.scenes.values() {
			s.registered(ids)?;
		}
		self.optional = ids.to_vec();
		Ok(self)
	}
	pub(super) fn pool(&self) -> &[u32] {
		&self.optional
	}
	pub fn active(&self) -> &str {
		&self.active
	}
	pub fn names(&self) -> impl Iterator<Item = &str> {
		self.scenes.keys().map(String::as_str)
	}
	pub fn current(&self) -> &Scene<N> {
		&self.scenes[&self.active]
	}
	/// Mutate only the layout. encode checks panel ownership against all presets.
	pub fn current_mut(&mut self) -> &mut Scene<N> {
		self.scenes.get_mut(&self.active).unwrap()
	}
	pub fn rename(&mut self, old: &str, new: &str) -> Result<(), Error> {
		if !valid(new) {
			return Err(Error::InvalidName);
		}
		if self.scenes.contains_key(new) {
			return Err(Error::Duplicate);
		}
		let item = self.scenes.remove(old).ok_or(Error::Unknown)?;
		self.scenes.insert(new.to_owned(), item);
		if old == self.active {
			new.clone_into(&mut self.active)
		}
		Ok(())
	}
	pub fn delete(&mut self, name: &str) -> Result<(), Error> {
		if name == self.active {
			return Err(Error::Busy);
		}
		self.scenes.remove(name).ok_or(Error::Unknown)?;
		Ok(())
	}
	pub fn save_as(&mut self, name: &str) -> Result<(), Error> {
		if !valid(name) {
			return Err(Error::InvalidName);
		}
		if self.scenes.contains_key(name) {
			return Err(Error::Duplicate);
		}
		if self.scenes.len() >= 256 {
			return Err(Error::Invalid);
		}
		self.scenes.insert(name.into(), self.current().clone());
		self.active = name.into();
		Ok(())
	}
	/// Veto during composition, capture, or a non-interruptible operation.
	pub fn switch(&mut self, name: &str, allow: impl FnOnce(&Scene<N>, &Scene<N>) -> bool) -> Result<(), Error> {
		let dest = self.scenes.get(name).ok_or(Error::Unknown)?;
		if self.current().registered(&self.optional)? != dest.registered(&self.optional)? {
			return Err(Error::Incompatible);
		}
		if !allow(self.current(), dest) {
			return Err(Error::Busy);
		}
		name.clone_into(&mut self.active);
		Ok(())
	}
	pub fn encode(&self) -> Result<Vec<u8>, Error> {
		let mut out = b"UITS\x01".to_vec();
		let schema = self.current().registered(&self.optional)?;
		out.push(self.active.len() as u8);
		out.extend(self.active.as_bytes());
		out.extend((self.scenes.len() as u16).to_le_bytes());
		for (name, s) in &self.scenes {
			if s.registered(&self.optional)? != schema {
				return Err(Error::Incompatible);
			}
			out.push(name.len() as u8);
			out.extend(name.as_bytes());
			out.extend((s.0.len() as u16).to_le_bytes());
			for (id, v) in &s.0 {
				out.extend(id.to_le_bytes());
				out.push(v.floating.is_some() as u8);
				if let Some(g) = v.floating {
					for x in g.origin {
						out.extend(x.to_le_bytes())
					}
					for x in g.size {
						out.extend(x.to_le_bytes())
					}
				}
				let len = v.tree.encoded_len();
				out.extend(u32::try_from(len).map_err(|_| Error::Invalid)?.to_le_bytes());
				let start = out.len();
				out.resize(start + len, 0);
				v.tree.encode(&mut out[start..]).map_err(|_| Error::Invalid)?;
			}
		}
		Ok(out)
	}
	/// Check every window and panel against the live registry before replacing anything.
	pub fn restore(defaults: &Scene<N>, data: &[u8]) -> Result<Self, Error> {
		Self::restore_movable(defaults, data, |id, to| defaults.owner(id) == Some(to))
	}
	/// Opt in to cross-surface moves. Verify the destination of every panel,
	/// including panels in inactive spaces, before accepting the archive.
	pub fn restore_movable(defaults: &Scene<N>, data: &[u8], allowed: impl Fn(u32, u32) -> bool) -> Result<Self, Error> {
		Self::restore_satellites(defaults, data, &[], allowed)
	}
	pub fn restore_satellites(
		defaults: &Scene<N>,
		data: &[u8],
		optional: &[u32],
		allowed: impl Fn(u32, u32) -> bool,
	) -> Result<Self, Error> {
		fn take<'a>(p: &mut &'a [u8], n: usize) -> Result<&'a [u8], Error> {
			let (a, b) = p.split_at_checked(n).ok_or(Error::Invalid)?;
			*p = b;
			Ok(a)
		}
		fn bytes<const M: usize>(p: &mut &[u8]) -> Result<[u8; M], Error> {
			Ok(take(p, M)?.try_into().unwrap())
		}
		fn name(p: &mut &[u8]) -> Result<String, Error> {
			let n = bytes::<1>(p)?[0];
			let s = std::str::from_utf8(take(p, n as usize)?).map_err(|_| Error::InvalidName)?;
			if !valid(s) {
				return Err(Error::InvalidName);
			}
			Ok(s.into())
		}
		let mut p = data.strip_prefix(b"UITS\x01").ok_or(Error::Invalid)?;
		let active = name(&mut p)?;
		let count = u16::from_le_bytes(bytes(&mut p)?);
		if !(1..=256).contains(&count) {
			return Err(Error::Invalid);
		}
		let schema = defaults.registered(optional)?;
		let mut scenes = BTreeMap::new();
		for _ in 0..count {
			let key = name(&mut p)?;
			let n = u16::from_le_bytes(bytes(&mut p)?);
			if n > 256 || !(schema.0.len()..=schema.0.len() + optional.len()).contains(&(n as usize)) {
				return Err(Error::Incompatible);
			}
			let mut items = Vec::new();
			for _ in 0..n {
				let id = u32::from_le_bytes(bytes(&mut p)?);
				let floating = match bytes::<1>(&mut p)?[0] {
					0 => None,
					1 => Some(Floating {
						origin: [i32::from_le_bytes(bytes(&mut p)?), i32::from_le_bytes(bytes(&mut p)?)],
						size: [u32::from_le_bytes(bytes(&mut p)?), u32::from_le_bytes(bytes(&mut p)?)],
					}),
					_ => return Err(Error::Invalid),
				};
				let len = u32::from_le_bytes(bytes(&mut p)?) as usize;
				let tree = Tree::decode(take(&mut p, len)?).map_err(|_| Error::Invalid)?;
				items.push((id, SurfaceLayout { tree, floating }));
			}
			let scene = Scene::new(items)?;
			if scene.registered(optional)? != schema || scene.0.iter().any(|(&to, s)| s.tree.ids().any(|id| !allowed(id, to))) {
				return Err(Error::Incompatible);
			}
			if scenes.insert(key, scene).is_some() {
				return Err(Error::Duplicate);
			}
		}
		if !p.is_empty() || !scenes.contains_key(&active) {
			return Err(Error::Invalid);
		}
		Self {
			active,
			scenes,
			optional: vec![],
		}
		.satellites(optional)
	}
}
#[test]
fn isolated_presets_and_transactional_restore() {
	use unuit::layout::tree::DropAt;
	let mut t = Tree::<8>::new(1).unwrap();
	t.dock(2, 1, DropAt::Tab).unwrap();
	let defaults = Scene::new([
		(1, SurfaceLayout { tree: t, floating: None }),
		(
			2,
			SurfaceLayout {
				tree: Tree::new(3).unwrap(),
				floating: None,
			},
		),
	])
	.unwrap();
	let mut s = Spaces::new("運転", defaults.clone()).unwrap();
	s.save_as("診断").unwrap();
	assert_eq!(s.save_as("運転"), Err(Error::Duplicate));
	s.current_mut().surface_mut(1).unwrap().tree.select(1).unwrap();
	s.current_mut().surface_mut(2).unwrap().floating = Some(Floating {
		origin: [-1300, 0],
		size: [900, 600],
	});
	assert_eq!(s.switch("運転", |_, _| false), Err(Error::Busy));
	assert_eq!(s.active(), "診断");
	let data = s.encode().unwrap();
	for i in 0..data.len() {
		assert!(Spaces::restore(&defaults, &data[..i]).is_err())
	}
	let mut restored = Spaces::restore(&defaults, &data).unwrap();
	assert_eq!(restored, s);
	restored.switch("運転", |_, _| true).unwrap();
	assert_eq!(restored.current(), &defaults);
	let mut other = defaults.clone();
	other.surface_mut(2).unwrap().tree = Tree::new(4).unwrap();
	assert_eq!(Spaces::restore(&other, &data), Err(Error::Incompatible));
}
