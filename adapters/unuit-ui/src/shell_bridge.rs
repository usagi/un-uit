//! Internal bridge used exclusively by `unuit-shell`.
//! Kept out of inherent `impl` blocks so IDE autocomplete stays clean for consumers.
#![allow(deprecated)]
use crate::Form;
#[cfg(all(feature = "data", feature = "routing"))]
use crate::dialog::DialogHost;
#[cfg(feature = "forms")]
use crate::form::NumberError;
#[cfg(feature = "repeat")]
use crate::form::{Instance, Item};
#[cfg(feature = "repeat")]
type Id = u32;
#[cfg(feature = "routing")]
use crate::routing::Router;
#[cfg(any(all(feature = "data", feature = "routing"), feature = "routing"))]
use crate::standard::Prepared;

#[cfg(all(feature = "data", feature = "routing"))]
pub fn scroll_drag<K: Copy + Eq, T: Prepared>(host: &mut DialogHost<K, T>, root: &mut Form<K>) -> bool {
	host.scroll_drag(root)
}

#[cfg(feature = "routing")]
pub fn cursor_at<K: Copy + Eq, T: Prepared>(router: &mut Router<K, T>, at: Option<(f32, f32)>) {
	router.cursor_at(at);
}

#[cfg(feature = "routing")]
pub fn wheel_at<K: Copy + Eq>(form: &mut Form<K>, x: f32, y: f32, dy: f32) -> bool {
	form.wheel_at(x, y, dy)
}

#[cfg(any(feature = "workspace", feature = "forms"))]
pub fn reveal_focus<K: Copy + Eq>(form: &mut Form<K>) {
	form.reveal_focus();
}

#[cfg(feature = "forms")]
pub fn screen_ids<K: Copy + Eq>(form: &Form<K>) -> impl Iterator<Item = K> + '_ {
	form.screen_ids()
}

pub fn index<K: Copy + Eq>(form: &Form<K>, id: K) -> Option<usize> {
	form.index(id)
}

#[cfg(feature = "forms")]
pub fn load_flag<K: Copy + Eq>(form: &mut Form<K>, id: K, on: bool) -> bool {
	form.load_flag(id, on)
}

#[cfg(feature = "forms")]
pub fn load_row<K: Copy + Eq>(form: &mut Form<K>, id: K, row: Option<K>) -> bool {
	form.load_row(id, row)
}

#[cfg(feature = "forms")]
pub fn tab_edge<K: Copy + Eq>(form: &Form<K>, reverse: bool) -> Option<K> {
	form.tab_edge(reverse)
}

#[cfg(feature = "forms")]
pub fn load_number<K: Copy + Eq>(form: &mut Form<K>, id: K, value: i64) -> Result<(), NumberError> {
	form.load_number(id, value)
}

#[cfg(feature = "forms")]
pub fn sliding<K: Copy + Eq>(form: &Form<K>) -> Option<K> {
	form.sliding()
}

#[cfg(feature = "live")]
pub fn movable<K: Copy + Eq>(form: &Form<K>) -> bool {
	form.movable()
}

#[cfg(feature = "live")]
pub fn transfer_control<K: Copy + Eq>(from: &mut Form<K>, id: K, to: &mut Form<K>) {
	from.transfer_control(id, to);
}

#[cfg(feature = "live")]
pub fn validate_order<K: Copy + Eq>(form: &Form<K>, order: &[K]) -> Result<(), String> {
	form.validate_order(order)
}

#[cfg(feature = "live")]
pub fn reorder_controls<K: Copy + Eq>(form: &mut Form<K>, order: &[K]) {
	form.reorder_controls(order);
}

#[cfg(feature = "live")]
pub fn adopt_columns<K: Copy + Eq>(form: &mut Form<K>, layout: Form<K>) {
	form.adopt_columns(layout);
}

#[cfg(feature = "live")]
pub fn has_spec<K: Copy + Eq>(form: &Form<K>, id: K) -> bool {
	form.has_spec(id)
}

#[cfg(feature = "live")]
pub fn live_caption<K: Copy + Eq>(form: &mut Form<K>, id: K, label: String) {
	form.live_caption(id, label);
}

#[cfg(feature = "live")]
pub fn live_label<K: Copy + Eq>(form: &mut Form<K>, id: K, label: String) {
	form.live_label(id, label);
}

#[cfg(feature = "live")]
pub fn live_span<K: Copy + Eq>(form: &mut Form<K>, id: K, span: u8) {
	form.live_span(id, span);
}

#[cfg(feature = "repeat")]
pub fn project_items(rows: &mut [Item], range: std::ops::Range<usize>) -> Result<usize, String> {
	Item::project(rows, range)
}

#[cfg(feature = "repeat")]
pub fn instance<K: Copy + Eq>(form: &Form<K>, id: Id) -> Option<Instance> {
	form.instance(id)
}

#[cfg(feature = "repeat")]
pub fn same_items(form: &Form<Id>, items: &[Item]) -> bool {
	form.same_items(items)
}

#[cfg(feature = "repeat")]
pub fn prototype(form: &Form<Id>) -> &Form<Id> {
	form.prototype()
}

#[cfg(feature = "repeat")]
pub fn repeat(form: &mut Form<Id>, group: Id, items: Vec<Item>, next: &mut Id) -> Result<(), String> {
	form.repeat(group, items, next)
}

#[cfg(feature = "live")]
pub fn check_shape(form: &Form<Id>, shape: &unuit_workbench::codegen::Shape, cursor: &mut Id) -> Result<(), String> {
	form.check_shape(shape, cursor)
}

#[cfg(feature = "live")]
pub fn migrate_slots(form: &mut Form<Id>, shape: unuit_workbench::codegen::Shape, next: &mut Id) {
	form.migrate_slots(shape, next);
}

#[cfg(feature = "live")]
pub fn apply_slot(form: &mut Form<Id>, edit: unuit_workbench::codegen::ControlEdit) {
	form.apply_slot(edit);
}

#[cfg(feature = "repeat")]
pub fn enable_slot(form: &mut Form<Id>, id: Id, on: bool) {
	form.enable_slot(id, on);
}

#[cfg(feature = "repeat")]
pub fn refresh_instances(form: &mut Form<Id>) {
	form.refresh_instances();
}
