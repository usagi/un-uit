//! Versioned, inert form documents. Only declarations and identity counters persist.
use super::*;
use std::{
	io::{self, Read},
	path::{Path, PathBuf},
};
impl Document {
	pub(super) fn current(&self) -> &Node {
		self.get(self.selected)
	}
	pub(super) fn current_mut(&mut self) -> &mut Node {
		self.nodes.iter_mut().find(|n| n.id == self.selected).unwrap()
	}
	pub(super) fn form(&self, g: Id, long: bool) -> Form<Id> {
		let mut f = Form::new(self.children(g).map(|n| n.control(long))).unwrap();
		let n = self.get(g);
		let [a, b, c] = n.tracks();
		match n.value {
			2 => f.columns(n.gap as f32, [a, b]).unwrap(),
			3 => f.columns(n.gap as f32, [a, b, c]).unwrap(),
			_ => {}
		}
		f
	}
	fn allowed(&self, id: Id, mut parent: Id) -> bool {
		if parent == 0 {
			return self.get(id).kind == Group;
		}
		while parent != 0 {
			if id == parent {
				return false;
			}
			parent = self.get(parent).group
		}
		true
	}
	pub(super) fn drop_at(&mut self, id: Id, target: Id) -> bool {
		let t = self.get(target);
		let parent = if t.kind == Group { target } else { t.group };
		if id == target || !self.allowed(id, parent) {
			return false;
		}
		let mut n = self.nodes.remove(self.nodes.iter().position(|n| n.id == id).unwrap());
		n.group = parent;
		let i = if parent == target {
			self.nodes.len()
		} else {
			self.nodes.iter().position(|n| n.id == target).unwrap()
		};
		self.nodes.insert(i, n);
		self.selected = id;
		true
	}
	pub(super) fn edit(&mut self, k: Id, next: &mut Id) -> Result<(), &'static str> {
		let pos = self.nodes.iter().position(|n| n.id == self.selected).unwrap();
		let cur = self.current();
		let is_group = cur.kind == Group;
		let parent = cur.group;
		let g = if is_group { cur.id } else { parent };
		match k {
			24 => {
				if self.nodes.len() + 3 > LIMIT || *next > MAX_ID - 3 {
					return Err("要素数の上限");
				}
				let mut bar = Node::new(*next, Group, "ツールバー", g);
				bar.value = 2;
				self.nodes.extend([
					bar,
					Node::new(*next + 1, Primary, "適用", *next),
					Node::new(*next + 2, Action, "取消", *next),
				]);
				self.selected = *next;
				*next += 3;
			}
			10..=23 if (k - 10) < ITEMS.len() as Id => {
				if self.nodes.len() >= LIMIT || *next >= MAX_ID {
					return Err("部品または ID の上限");
				}
				let (kind, _, label) = ITEMS[(k - 10) as usize];
				self.nodes
					.insert(if is_group { self.nodes.len() } else { pos + 1 }, Node::new(*next, kind, label, g));
				self.selected = *next;
				*next += 1;
			}
			40 | 41 => {
				let mut ids = self
					.nodes
					.iter()
					.enumerate()
					.filter(|(_, n)| n.group == parent && (n.kind == Group) == is_group)
					.map(|(i, _)| i);
				let dest = if k == 40 {
					ids.take_while(|i| *i < pos).last()
				} else {
					ids.find(|i| *i > pos)
				};
				if let Some(j) = dest {
					self.nodes.swap(pos, j)
				}
			}
			42 => {
				let targets: Vec<_> = self
					.tree()
					.into_iter()
					.map(|(id, _)| id)
					.filter(|&id| self.get(id).kind == Group && self.allowed(cur.id, id))
					.collect();
				let new = if is_group && parent != 0 {
					self.get(parent).group
				} else if let Some(i) = targets.iter().position(|&id| id == parent) {
					targets[(i + 1) % targets.len()]
				} else {
					*targets.first().ok_or("移動先なし")?
				};
				self.current_mut().group = new;
			}
			43 => {
				let n = self.nodes.iter_mut().find(|n| n.id == g).unwrap();
				n.value = n.value % 3 + 1
			}
			53..=55 => {
				let n = self.nodes.iter_mut().find(|n| n.id == g).unwrap();
				match k {
					53 => {
						n.value = n.value.max(2);
						n.preset = if n.preset >= 56 { 0 } else { (n.preset + 1) % 5 }
					}
					54 => n.gap = (n.gap + 4) % 20,
					_ => n.grow = (n.grow + 1) % 4,
				}
			}
			56 if !is_group => {
				let n = self.current_mut();
				n.span = (n.span + 1) % 4
			}
			44 if !is_group => self.current_mut().enabled = !cur.enabled,
			45 => {
				if self.nodes.len() == 1 || self.nodes.iter().any(|n| n.group == cur.id) {
					return Err("空のグループか部品を選択してください");
				}
				self.nodes.remove(pos);
				self.selected = if parent != 0 { parent } else { self.nodes[0].id };
			}
			46 | 47 => {
				let n = self.current_mut();
				n.value = match n.kind {
					Slider | Numeric => (n.value + if k == 46 { -5 } else { 5 }).clamp(0, n.maximum()),
					Check => i64::from(k - 46),
					Radio | List | PathList => i64::from(k - 45),
					_ => n.value,
				}
			}
			_ => {}
		}
		Ok(())
	}
}
pub(super) fn revisions(dir: &Path, ext: &str) -> io::Result<u32> {
	let mut last = 0;
	for entry in std::fs::read_dir(dir)? {
		let name = entry?.file_name();
		let Some(name) = name.to_str() else { continue };
		if let Some(num) = name
			.strip_prefix("workbench_form_")
			.and_then(|s| s.strip_suffix(ext))
			.and_then(|s| s.parse::<u32>().ok())
			&& name == format!("workbench_form_{num:06}{ext}")
		{
			last = last.max(num)
		}
	}
	Ok(last)
}
pub(super) fn save(dir: &Path, ext: &str, s: &str) -> io::Result<PathBuf> {
	let n = revisions(dir, ext)?.checked_add(1).ok_or(io::ErrorKind::InvalidData)?;
	let path = dir.join(format!("workbench_form_{n:06}{ext}"));
	let mut file = std::fs::File::create_new(&path)?;
	file.write_all(s.as_bytes())?;
	file.sync_all()?;
	Ok(path)
}
pub(super) fn read(dir: &Path) -> io::Result<(Document, Id)> {
	let n = revisions(dir, ".unui")?;
	let path = dir.join(format!("workbench_form_{n:06}.unui"));
	read_file(&path)
}
pub(super) fn read_file(path: &Path) -> io::Result<(Document, Id)> {
	if !path.symlink_metadata()?.is_file() {
		return Err(io::ErrorKind::InvalidInput.into());
	}
	let mut s = String::new();
	std::fs::File::open(path)?.take(2_000_001).read_to_string(&mut s)?;
	Document::parse(&s).ok_or(io::ErrorKind::InvalidData.into())
}
