//! Keyed small collections. The product retains domain state. Controls own
//! local edits, caret, selection and undo until their key leaves the snapshot.
use super::{Action, Control, Form, Input, Kind, controls::Visual};
use std::collections::{BTreeMap, BTreeSet};
type Id = u32;
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
	key: u128,
	label: String,
	visible: bool,
	depth: usize,
	expanded: bool,
	hidden: BTreeSet<Id>,
	disabled: BTreeSet<Id>,
}
impl Item {
	pub fn new(key: u128, label: impl Into<String>) -> Self {
		Self {
			key,
			label: label.into(),
			visible: true,
			depth: 0,
			expanded: true,
			hidden: BTreeSet::new(),
			disabled: BTreeSet::new(),
		}
	}
	/// Preorder depth. Siblings may have different controls via show().
	pub fn at_depth(mut self, depth: usize) -> Self {
		self.depth = depth;
		self
	}
	pub fn expanded(mut self, on: bool) -> Self {
		self.expanded = on;
		self
	}
	pub fn depth(&self) -> usize {
		self.depth
	}
	pub fn key(&self) -> u128 {
		self.key
	}
	#[doc(hidden)]
	#[deprecated(since = "2.2.0", note = "internal unuit-shell bridge; removed in 3.0")]
	pub fn project(rows: &mut [Item], range: std::ops::Range<usize>) -> Result<usize, String> {
		if range.start > range.end {
			return Err("reversed window".into());
		}
		let mut ancestors = Vec::new();
		let mut count = 0;
		for row in rows {
			if row.depth > ancestors.len() {
				return Err("missing parent item".into());
			}
			ancestors.truncate(row.depth);
			let shown = row.visible && ancestors.last().copied().unwrap_or(true);
			ancestors.push(shown && row.expanded);
			row.visible = shown && range.contains(&count);
			count += usize::from(shown);
		}
		Ok(count)
	}
	pub fn when(mut self, on: bool) -> Self {
		self.visible = on;
		self
	}
	pub fn show(mut self, slot: Id, on: bool) -> Self {
		if on {
			self.hidden.remove(&slot);
		} else {
			self.hidden.insert(slot);
		}
		self
	}
	pub fn enable(mut self, slot: Id, on: bool) -> Self {
		if on {
			self.disabled.remove(&slot);
		} else {
			self.disabled.insert(slot);
		}
		self
	}
}
/// Snapshot of one visible event target. Runtime IDs are never recycled in a session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Instance {
	pub group: Id,
	pub generation: u64,
	pub key: u128,
	pub slot: Id,
	pub depth: usize,
	pub id: Id,
}
pub(super) struct State {
	generation: u64,
	group: Id,
	template: Form<Id>,
	items: Vec<Item>,
	ids: BTreeMap<(u128, Id), Id>,
	visible: BTreeMap<Id, Instance>,
	parked: BTreeMap<Id, Control<Id>>,
}
impl<K: Copy + Eq> Form<K> {
	#[doc(hidden)]
	#[deprecated(since = "2.2.0", note = "internal unuit-shell bridge; removed in 3.0")]
	pub fn instance(&self, id: Id) -> Option<Instance> {
		self.repeated.as_ref()?.visible.get(&id).copied()
	}
}
impl Form<Id> {
	/// Includes controls parked outside the viewport.
	pub fn local_checked(&self, key: u128, slot: Id) -> Option<bool> {
		let s = self.repeated.as_ref()?;
		let id = *s.ids.get(&(key, slot))?;
		if let Some(c) = s.parked.get(&id) {
			return match c.kind {
				Kind::Toggle(b) => Some(b),
				_ => None,
			};
		}
		if s.visible.contains_key(&id) {
			self.checked(id)
		} else {
			s.template.checked(slot)
		}
	}
	pub fn item_control(&self, key: u128, slot: Id) -> Option<Id> {
		let state = self.repeated.as_ref()?;
		let id = *state.ids.get(&(key, slot))?;
		state.visible.contains_key(&id).then_some(id)
	}
	#[doc(hidden)]
	#[deprecated(since = "2.2.0", note = "internal unuit-shell bridge; removed in 3.0")]
	pub fn same_items(&self, items: &[Item]) -> bool {
		self.repeated.as_ref().is_some_and(|s| s.items == items)
	}
	#[doc(hidden)]
	#[deprecated(since = "2.2.0", note = "internal unuit-shell bridge; removed in 3.0")]
	pub fn prototype(&self) -> &Self {
		self.repeated.as_ref().map_or(self, |r| &r.template)
	}
	#[doc(hidden)]
	#[deprecated(since = "2.2.0", note = "internal unuit-shell bridge; removed in 3.0")]
	pub fn repeat(&mut self, group: Id, items: Vec<Item>, next: &mut Id) -> Result<(), String> {
		let template = self.prototype();
		if items.len() > 4096 || template.controls.is_empty() || items.len().saturating_mul(template.controls.len()) > 16384 {
			return Err("invalid repeat size".into());
		}
		for c in &template.controls {
			match (&c.kind, c.visual.as_deref()) {
				(Kind::Button, Some(Visual::Action { join: None, .. })) | (Kind::Toggle(_), Some(Visual::Check(_))) => {}
				(Kind::Text(f), _) if c.spec.is_some() && template.number(c.id).is_none() => {
					#[cfg(feature = "secret")]
					if f.is_secret() {
						return Err("cannot repeat secrets".into());
					}
					let _ = f;
				}
				_ => return Err(format!("unsupported prototype #{}", c.id)),
			}
		}
		let mut keys = BTreeSet::new();
		let mut ids = BTreeMap::new();
		let mut cursor = (*next).max(3_000_000_000);
		for item in &items {
			if !keys.insert(item.key) || item.label.len() > 4096 || item.label.chars().any(char::is_control) {
				return Err("duplicate key or invalid item label".into());
			}
			if item.hidden.iter().chain(&item.disabled).any(|&id| template.index(id).is_none()) {
				return Err("unknown conditional slot".into());
			}
			for c in &template.controls {
				let k = (item.key, c.id);
				let id = match self.repeated.as_ref().and_then(|s| s.ids.get(&k)) {
					Some(&id) => id,
					None => {
						cursor = cursor.checked_add(1).ok_or("instance IDs exhausted")?;
						cursor
					}
				};
				ids.insert(k, id);
			}
		}
		let mut state = self.repeated.take().unwrap_or_else(|| {
			self.clear_focus();
			let mut template = Form::new([]).unwrap();
			template.controls = std::mem::take(&mut self.controls);
			Box::new(State {
				generation: 0,
				group,
				template,
				items: vec![],
				visible: BTreeMap::new(),
				ids: BTreeMap::new(),
				parked: BTreeMap::new(),
			})
		});
		*next = cursor;
		state.items = items;
		state.ids = ids;
		state.layout(self);
		self.repeated = Some(state);
		Ok(())
	}
	#[cfg(feature = "live")]
	#[doc(hidden)]
	#[deprecated(since = "2.2.0", note = "internal unuit-shell bridge; removed in 3.0")]
	pub fn check_shape(&self, shape: &unuit_workbench::codegen::Shape, cursor: &mut Id) -> Result<(), String> {
		let Some(s) = self.repeated.as_ref() else {
			return self.validate_order(&shape.order);
		};
		if shape.order.is_empty()
			|| shape.order.len() * s.items.len() > 16384
			|| shape
				.order
				.iter()
				.any(|&slot| s.template.index(slot).is_none() && !shape.added.iter().any(|c| c.0 == slot))
		{
			return Err("invalid repeat structure".into());
		}
		*cursor = (*cursor)
			.max(3_000_000_000)
			.checked_add((shape.added.len() * s.items.len()) as u32)
			.ok_or("instance IDs exhausted")?;
		Ok(())
	}
	#[cfg(feature = "live")]
	#[doc(hidden)]
	#[deprecated(since = "2.2.0", note = "internal unuit-shell bridge; removed in 3.0")]
	pub fn migrate_slots(&mut self, shape: unuit_workbench::codegen::Shape, next: &mut Id) {
		let Some(s) = self.repeated.as_mut() else {
			return self.reorder_controls(&shape.order);
		};
		let additions = shape.added.into_iter().map(|(id, text, label, span)| {
			let mut control = if text {
				let mut c = Input::new(id, "").build();
				c.spec.as_mut().unwrap().owned_label = Some(label.into());
				c
			} else {
				Control::checkbox(id, label, false)
			};
			control.span = if span == 0 { usize::MAX } else { span.into() };
			control
		});
		let mut slots: BTreeMap<_, _> = s.template.controls.drain(..).chain(additions).map(|c| (c.id, c)).collect();
		s.ids.retain(|(_, id), _| shape.order.contains(id));
		for item in &mut s.items {
			item.hidden.retain(|id| shape.order.contains(id));
			item.disabled.retain(|id| shape.order.contains(id));
			for &id in &shape.order {
				s.ids.entry((item.key, id)).or_insert_with(|| {
					*next = (*next).max(3_000_000_000) + 1;
					*next
				});
			}
		}
		s.template.controls = shape.order.into_iter().map(|id| slots.remove(&id).unwrap()).collect();
	}
	#[cfg(feature = "live")]
	#[doc(hidden)]
	#[deprecated(since = "2.2.0", note = "internal unuit-shell bridge; removed in 3.0")]
	pub fn apply_slot(&mut self, edit: unuit_workbench::codegen::ControlEdit) {
		let f = match self.repeated.as_mut() {
			Some(s) => &mut s.template,
			None => self,
		};
		if let Some(label) = edit.input_label {
			f.live_label(edit.id, label)
		}
		if let Some(label) = edit.action {
			f.live_caption(edit.id, label)
		}
		f.live_span(edit.id, edit.span);
	}
	#[doc(hidden)]
	#[deprecated(since = "2.2.0", note = "internal unuit-shell bridge; removed in 3.0")]
	pub fn enable_slot(&mut self, id: Id, on: bool) {
		if let Some(s) = self.repeated.as_mut() {
			s.template.set_enabled(id, on);
			self.refresh_instances();
		} else {
			self.set_enabled(id, on);
		}
	}
	#[doc(hidden)]
	#[deprecated(since = "2.2.0", note = "internal unuit-shell bridge; removed in 3.0")]
	pub fn refresh_instances(&mut self) {
		if let Some(mut state) = self.repeated.take() {
			state.layout(self);
			self.repeated = Some(state);
		}
	}
}
impl State {
	fn layout(&mut self, form: &mut Form<Id>) {
		self.generation += 1;
		let mut previous = std::mem::take(&mut self.parked);
		previous.extend(form.controls.drain(..).map(|c| (c.id, c)));
		self.visible.clear();
		for item in &self.items {
			let mut first = true;
			for src in &self.template.controls {
				let id = self.ids[&(item.key, src.id)];
				if !item.visible || item.hidden.contains(&src.id) {
					if let Some(c) = previous.remove(&id) {
						let dirty = match (&c.kind, &src.kind) {
							(Kind::Toggle(a), Kind::Toggle(b)) => a != b,
							(Kind::Text(a), Kind::Text(b)) => {
								a.value() != b.value() || a.selection() != b.selection() || a.can_undo() || a.can_redo()
							}
							_ => false,
						};
						if dirty {
							self.parked.insert(id, c);
						}
					}
					continue;
				}
				let mut c = previous.remove(&id).unwrap_or_else(|| match src.visual.as_deref() {
					Some(Visual::Check(_)) => Control::checkbox(id, "", matches!(src.kind, Kind::Toggle(true))),
					Some(Visual::Action { primary, height, .. }) => {
						let action = Action::new(id, "").height(*height);
						if *primary { action.primary().build() } else { action.build() }
					}
					_ => Input::new(id, "")
						.initial(crate::Editor::new(self.template.field(src.id).unwrap().value().into()).unwrap())
						.history(32)
						.build(),
				});
				let render = |s: &str| {
					let label = s.replacen("{item}", &item.label, 1);
					if first && item.depth > 0 {
						format!("{}↳ {label}", "  ".repeat(item.depth.min(16)))
					} else {
						label
					}
				};
				match (src.visual.as_deref(), c.visual.as_deref_mut()) {
					(Some(Visual::Check(s)), Some(Visual::Check(d)))
					| (Some(Visual::Action { label: s, .. }), Some(Visual::Action { label: d, .. })) => *d = render(s).into(),
					_ => {
						let spec = src.spec.as_ref().unwrap();
						c.spec.as_mut().unwrap().owned_label =
							Some(render(spec.owned_label.as_deref().unwrap_or(spec.caption.label)).into())
					}
				}
				c.enabled = src.enabled && !item.disabled.contains(&src.id);
				c.span = src.span;
				c.row_start = first;
				first = false;
				self.visible.insert(
					id,
					Instance {
						group: self.group,
						generation: self.generation,
						key: item.key,
						slot: src.id,
						depth: item.depth,
						id,
					},
				);
				form.controls.push(c);
			}
		}
		if form.focus.is_some_and(|id| !form.enabled(id)) {
			form.clear_focus()
		}
		form.reveal_focus();
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn virtual_depth_and_eviction() {
		let mut f = Form::new([Input::new(3, "draft").history(8).build()]).unwrap();
		let mut next = 0;
		let update = |f: &mut Form<u32>, next: &mut u32, start: usize, expanded: bool| {
			let mut rows = (0..1024)
				.map(|i| Item::new(i, "nested").at_depth(i as usize).expanded(i != 40 || expanded))
				.collect::<Vec<_>>();
			let count = Item::project(&mut rows, start..start + 5).unwrap();
			f.repeat(1, rows, next).unwrap();
			assert_eq!(f.controls.len(), count.saturating_sub(start).min(5));
			count
		};
		assert_eq!(update(&mut f, &mut next, 39, true), 1024);
		let id = f.item_control(42, 3).unwrap();
		let field = f.field_mut(id).unwrap();
		field.insert("local").unwrap();
		let selection = crate::Selection { anchor: 4, caret: 1 };
		field.select(selection).unwrap();
		assert_eq!(update(&mut f, &mut next, 39, false), 41);
		assert!(f.instance(id).is_none());
		update(&mut f, &mut next, 978, true);
		assert_eq!(f.repeated.as_ref().unwrap().parked.len(), 1);
		update(&mut f, &mut next, 41, true);
		assert_eq!(f.field(id).unwrap().selection(), selection);
		assert_eq!(f.field(id).unwrap().value(), "local");
		assert!(Item::project(&mut [Item::new(1, "").at_depth(1)], 0..1).is_err());
	}
	#[cfg(feature = "live")]
	#[test]
	fn migration_preserves_slots() {
		let mut f = Form::new([Input::new(3, "draft").build(), Control::checkbox(4, "open", false)]).unwrap();
		let mut next = 0;
		f.repeat(1, vec![Item::new(5, "a")], &mut next).unwrap();
		let id = f.item_control(5, 3).unwrap();
		f.field_mut(id).unwrap().insert("draft").unwrap();
		let shape = unuit_workbench::codegen::Shape {
			parent: 1,
			order: vec![4, 6, 3],
			added: vec![(6, false, "extra".into(), 1)],
		};
		let mut cursor = next;
		f.check_shape(&shape, &mut cursor).unwrap();
		f.migrate_slots(shape, &mut next);
		f.refresh_instances();
		assert_eq!(cursor, next);
		assert_eq!(f.field(id).unwrap().value(), "draft");
		let extra = f.item_control(5, 6).unwrap();
		f.focus_on(extra);
		let shape = unuit_workbench::codegen::Shape {
			parent: 1,
			order: vec![3, 4],
			added: vec![],
		};
		f.migrate_slots(shape, &mut next);
		f.refresh_instances();
		assert!(f.instance(extra).is_none());
		assert_eq!(f.focus(), None);
		assert_eq!(f.field(id).unwrap().value(), "draft");
	}
	#[test]
	fn repeat_identity_and_state() {
		let mut f = Form::new([
			Control::checkbox(2, "{item}", false),
			Input::new(3, "名前").build(),
			Action::new(4, "確認").build(),
		])
		.unwrap();
		let mut next = 0;
		let a = Item::new((1u128 << 64) | 7, "同名");
		let b = Item::new(7, "同名");
		f.repeat(1, vec![a.clone(), b.clone()], &mut next).unwrap();
		let id = f.item_control(a.key, 3).unwrap();
		let check = f.item_control(a.key, 2).unwrap();
		let old = f.instance(id).unwrap();
		f.activate(check);
		assert!(f.focus_on(id));
		f.field_mut(id).unwrap().insert("draft").unwrap();
		assert!(f.repeat(1, vec![a.clone(), a.clone()], &mut next).is_err());
		assert_eq!(f.instance(id), Some(old));
		f.repeat(1, vec![b.clone(), a.clone()], &mut next).unwrap();
		assert_eq!(f.focus(), Some(id));
		assert_ne!(f.instance(id), Some(old));
		assert_eq!(f.checked(check), Some(true));
		f.enable_slot(4, false);
		assert!(!f.enabled(f.item_control(a.key, 4).unwrap()));
		assert!(!f.enabled(f.item_control(b.key, 4).unwrap()));
		f.enable_slot(4, true);
		assert!(f.enabled(f.item_control(a.key, 4).unwrap()));
		assert_eq!(f.checked(f.item_control(b.key, 2).unwrap()), Some(false));
		f.repeat(1, vec![a.clone().when(false), b.clone().show(3, false)], &mut next)
			.unwrap();
		assert_eq!(f.focus(), None);
		assert_eq!(f.instance(id), None);
		assert_eq!(f.item_control(b.key, 3), None);
		#[cfg(feature = "live")]
		{
			f.apply_slot(unuit_workbench::codegen::ControlEdit {
				id: 2,
				parent: 1,
				action: Some("対象 {item}".into()),
				input_label: None,
				span: 1,
			});
			f.refresh_instances();
			assert!(matches!(
				f.describe(f.item_control(b.key, 2).unwrap()),
				Some(crate::Description::Checkbox("対象 同名"))
			));
		}
		f.repeat(1, vec![a.clone().enable(4, false)], &mut next).unwrap();
		#[cfg(feature = "live")]
		assert!(matches!(f.describe(check), Some(crate::Description::Checkbox("対象 同名"))));
		assert!(!f.enabled(f.item_control(a.key, 4).unwrap()));
		assert_eq!(f.field(id).unwrap().value(), "draft");
		f.field_mut(id).unwrap().undo();
		assert_eq!(f.field(id).unwrap().value(), "");
		f.repeat(1, vec![], &mut next).unwrap();
		f.repeat(1, vec![a.clone()], &mut next).unwrap();
		assert_ne!(f.item_control(a.key, 3), Some(id));
		assert_eq!(f.instance(id), None);
	}
}
