use unuit_ui::*;
#[derive(Default)]
struct Memory {
	value: String,
	calls: usize,
	fail: bool,
}
impl Clipboard for Memory {
	type Failure = ();
	fn read(&mut self) -> Result<String, ()> {
		self.calls += 1;
		if self.fail { Err(()) } else { Ok(self.value.clone()) }
	}
	fn write(&mut self, s: &str) -> Result<(), ()> {
		self.calls += 1;
		if self.fail {
			return Err(());
		}
		self.value = s.into();
		Ok(())
	}
}
fn field() -> Field {
	Field::new(Editor::new("a配信b".into()).unwrap(), 2)
}
fn backward() -> Selection {
	Selection { anchor: 7, caret: 1 }
}
#[test]
fn history_round_trip() {
	let mut f = field();
	f.select(backward()).unwrap();
	f.preedit("しせん", Some(Selection::at(9))).unwrap();
	f.preedit("視線", None).unwrap();
	assert_eq!(f.value(), "a配信b");
	assert!(!f.can_undo());
	f.preedit("", None).unwrap();
	assert_eq!(f.commit("視線"), Ok(Reply::Changed));
	assert_eq!(f.key(Key::Enter, false), Reply::Consumed);
	f.enter_released();
	assert_eq!(f.undo(), Reply::Changed);
	assert_eq!(f.value(), "a配信b");
	assert_eq!(f.selection(), backward());
	assert_eq!(f.redo(), Reply::Changed);
	assert_eq!(f.value(), "a視線b");
	assert_eq!(f.selection(), Selection::at(7));
	f.key(Key::Backspace, false);
	f.insert("👩‍💻").unwrap();
	f.undo();
	f.undo();
	assert_eq!(f.value(), "a視線b");
	assert!(!f.can_undo());
	f.insert("x").unwrap();
	assert!(!f.can_redo());
	f.clear_history();
	assert!(!f.can_undo());
	let mut off = Field::default();
	off.insert("x").unwrap();
	assert_eq!(off.undo(), Reply::Consumed);
}
#[test]
fn transfers_are_atomic() {
	let mut f = field();
	let mut c = Memory {
		fail: true,
		..Default::default()
	};
	f.select(backward()).unwrap();
	assert_eq!(f.transfer(Transfer::Cut, &mut c), Err(Failure::Clipboard(())));
	assert_eq!(f.transfer(Transfer::Paste, &mut c), Err(Failure::Clipboard(())));
	assert_eq!(f.selected(), "配信");
	assert!(!f.can_undo());
	c.fail = false;
	f.transfer(Transfer::Copy, &mut c).unwrap();
	assert_eq!(c.value, "配信");
	f.transfer(Transfer::Cut, &mut c).unwrap();
	assert_eq!(f.value(), "ab");
	f.undo();
	c.value = "a\r\nb".into();
	assert_eq!(f.transfer(Transfer::Paste, &mut c), Err(Failure::Input(Error::NotSingleLine)));
	assert!(f.can_redo());
	assert_eq!(f.selection(), backward());
	c.value = "入力".into();
	f.transfer(Transfer::Paste, &mut c).unwrap();
	assert_eq!(f.value(), "a入力b");
	assert!(!f.can_redo());
	f.preedit("仮", None).unwrap();
	let calls = c.calls;
	for action in [Transfer::Copy, Transfer::Cut, Transfer::Paste] {
		assert_eq!(f.transfer(action, &mut c), Ok(Reply::Consumed));
	}
	assert_eq!(c.calls, calls);
	assert_eq!(f.undo(), Reply::Consumed);
	f.blur();
	assert_eq!(f.display().text, "a入力b");
	f.clear();
	assert_eq!(f.value(), "");
	f.undo();
	assert_eq!(f.value(), "a入力b");
}
#[test]
fn viewport_and_hit_testing() {
	let mut f = field();
	let p = Plan::new(f.value(), Mode::Natural, |_| 10.).unwrap();
	f.point(&p, 21., 10., false).unwrap();
	f.point(&p, 0., 10., true).unwrap();
	assert_eq!(f.selection(), backward());
	let r = f.geometry(&p, 20., 10.).unwrap();
	assert_eq!(r.selection, Some(0.0..20.0));
	assert_eq!(r.caret, Some(0.));
	f.preedit("候補者", None).unwrap();
	assert!(f.geometry(&p, 20., 0.).is_err());
	assert!(f.point(&p, 0., 0., false).is_err());
	let p = Plan::new(&f.display().text, Mode::Natural, |_| 10.).unwrap();
	let g = f.geometry(&p, 20., 0.).unwrap();
	assert_eq!(g.caret, None);
	assert_eq!(g.anchor, 20.);
	assert_eq!(g.scroll, 20.);
	assert_eq!(g.underline, Some(0.0..20.0));
}
#[cfg(feature = "routing")]
#[test]
fn ime_which_owns_enter_does_not_swallow_the_next_submit() {
	use winit::event::Ime;
	let mut f = field();
	f.set_ime_enter(ImeEnter::ConsumedByIme);
	f.ime(&Ime::Preedit("にほん".into(), None)).unwrap();
	assert_eq!(f.key(Key::Enter, false), Reply::Consumed);
	f.ime(&Ime::Preedit(String::new(), None)).unwrap();
	f.ime(&Ime::Commit("日本".into())).unwrap();
	f.ime(&Ime::Preedit(String::new(), None)).unwrap();
	assert_eq!(f.key(Key::Enter, false), Reply::Submit);
}

#[cfg(feature = "routing")]
#[test]
fn window_dispatch_keeps_ime_and_history_local_but_forwards_pointer_events() {
	use winit::{
		event::{DeviceId, Ime, WindowEvent},
		keyboard::ModifiersState,
	};
	let mut f = Field::new(Editor::default(), 2);
	let mut clip = Memory::default();
	let mut send = |f: &mut Field, event, focused| f.window_event(&event, ModifiersState::empty(), focused, &mut clip).unwrap();
	let preedit = || WindowEvent::Ime(Ime::Preedit("にほん".into(), None));
	let commit = || WindowEvent::Ime(Ime::Commit("日本".into()));
	assert_eq!(send(&mut f, preedit(), true), Reply::Consumed);
	assert!(f.composing());
	assert_eq!(send(&mut f, commit(), false), Reply::Consumed);
	assert!(!f.composing() && !f.can_undo());
	assert_eq!(send(&mut f, preedit(), true), Reply::Consumed);
	assert_eq!(send(&mut f, commit(), true), Reply::Changed);
	assert_eq!(send(&mut f, WindowEvent::Ime(Ime::Disabled), true), Reply::Consumed);
	assert_eq!(f.key(Key::Enter, false), Reply::Consumed);
	f.enter_released();
	assert_eq!(f.key(Key::Enter, false), Reply::Submit);
	assert_eq!(send(&mut f, preedit(), true), Reply::Consumed);
	assert_eq!(send(&mut f, WindowEvent::Focused(false), false), Reply::Forward);
	assert!(!f.composing());
	let pointer = WindowEvent::CursorEntered {
		device_id: DeviceId::dummy(),
	};
	assert_eq!(send(&mut f, pointer, true), Reply::Forward);
	assert_eq!(f.undo(), Reply::Changed);
	assert_eq!(f.value(), "");
	assert_eq!(f.redo(), Reply::Changed);
	assert_eq!(f.value(), "日本");
}

#[cfg(feature = "routing")]
#[test]
fn ime_anchor_and_focus() {
	use winit::event::Ime;
	let mut f = field();
	f.ime(&Ime::Preedit("変換".into(), Some((0, 6)))).unwrap();
	f.ime(&Ime::Disabled).unwrap();
	assert!(!f.composing() && !f.can_undo());
	let mut a = ImeAnchor::default();
	let mut calls = vec![];
	for scale in [1., 1.25, 1.5, 1.75, 2.] {
		for _ in 0..1000 {
			a.update(10., 20., 23., scale, |pos, size| calls.push((pos, size)));
		}
	}
	assert_eq!(calls.len(), 5);
	assert_eq!(calls[1].0.x, 13);
	assert_eq!(calls[1].1.height, 29);
	a.reset();
	assert!(a.update(10., 20., 23., 2., |_, _| {}));
}

#[test]
fn ordered_paint() {
	let g = Geometry {
		scroll: 10.,
		anchor: 7.,
		selection: Some(2.0..7.),
		underline: Some(1.0..8.),
		caret: Some(7.),
	};
	let mut cmds = Vec::new();
	g.paint(true, true, |cmd| cmds.push(cmd));
	assert_eq!(
		cmds,
		[
			Part::Selection(2.0..7.),
			Part::Text { scroll: 10. },
			Part::Underline(1.0..8.),
			Part::Caret(7.)
		]
	);
	cmds.clear();
	g.paint(false, true, |cmd| cmds.push(cmd));
	assert_eq!(cmds, [Part::Text { scroll: 10. }]);
}

#[test]
fn navigation_and_actions() {
	use Outcome::*;
	let mut a = Form::new([
		Control::text(1, field()),
		Control::button(2).disabled(),
		Control::toggle(3, false),
		Control::button(4),
	])
	.unwrap();
	assert_eq!(a.push(Control::button(1)), Err(1));
	assert_eq!(a.tab(true), Focus(Some(4)));
	assert_eq!(a.tab(false), Focus(Some(1)));
	assert_eq!(a.key(Key::Enter, false, false), Submit(1));
	assert_eq!(a.tab(false), Focus(Some(3)));
	assert_eq!(a.key(Key::Space, false, false), Toggled(3, true));
	assert_eq!(a.key(Key::Space, false, true), Consumed);
	assert_eq!(a.checked(3), Some(true));
	assert_eq!(a.activate(2), Consumed);
	assert_eq!(a.focus(), Some(3));
	a.set_enabled(3, false);
	assert_eq!(a.active_focus(), None);
	a.tab(true);
	assert_eq!(a.key(Key::Enter, false, true), Consumed);
	assert_eq!(a.key(Key::Enter, false, false), Activate(4));
	a.remove(4);
	assert_eq!(a.active_focus(), None);
	a.set_enabled(1, false);
	assert_eq!(a.tab(true), Consumed);
}
#[test]
fn suspend_during_candidates() {
	let mut a = Form::new([Control::text(1, field()), Control::button(2)]).unwrap();
	a.focus_on(1);
	let f = a.field_mut(1).unwrap();
	f.select(backward()).unwrap();
	f.preedit("変換中", None).unwrap();
	for k in [Key::Up, Key::Down, Key::Escape, Key::Enter, Key::Space] {
		assert_eq!(a.key(k, false, false), Outcome::Consumed);
	}
	assert_eq!(a.tab(false), Outcome::Consumed);
	let target = a.target();
	a.set_active(false);
	assert_eq!(a.focus(), Some(1));
	assert_eq!(a.active_focus(), None);
	assert_eq!(a.activate(2), Outcome::Consumed);
	a.set_active(true);
	assert_ne!(target, a.target());
	let f = a.field(1).unwrap();
	assert_eq!(f.selection(), backward());
	assert!(!f.composing());
	assert_eq!(f.value(), "a配信b");
}
#[cfg(feature = "routing")]
#[test]
fn windows_commit_and_stale_events() {
	use winit::event::Ime;
	let mut a = Form::new([Control::text(1, field()), Control::text(2, field())]).unwrap();
	a.focus_on(1);
	let t = a.target().unwrap();
	for event in [
		Ime::Enabled,
		Ime::Preedit("はいしん".into(), Some((12, 12))),
		Ime::Preedit("配信".into(), Some((6, 6))),
		Ime::Preedit(String::new(), None),
		Ime::Commit("配信".into()),
		Ime::Disabled,
	] {
		a.ime(t, &event, true).unwrap();
	}
	assert_eq!(a.key(Key::Enter, false, false), Outcome::Consumed);
	a.field_mut(1).unwrap().enter_released();
	assert_eq!(a.key(Key::Enter, false, false), Outcome::Submit(1));
	a.tab(false);
	assert_eq!(a.ime(t, &Ime::Commit("古い".into()), true), Ok(Outcome::Consumed));
	assert_eq!(a.field(2).unwrap().value(), "a配信b");
	a.tab(true);
	assert_eq!(a.ime(t, &Ime::Commit("古い".into()), true), Ok(Outcome::Consumed));
}
#[test]
fn scroll_undo_paste() {
	let mut f = Field::new(Editor::new("abcdefghij".into()).unwrap(), 4);
	let view = |f: &mut Field| {
		let p = Plan::new(&f.display().text, Mode::Natural, |_| 10.).unwrap();
		f.layout(&p, 30.).unwrap().scroll
	};
	f.key(Key::Move(Motion::End), false);
	assert_eq!(view(&mut f), 70.);
	f.select(Selection { anchor: 9, caret: 8 }).unwrap();
	assert_eq!(view(&mut f), 70.);
	let mut c = Memory {
		value: "配信室".into(),
		..Default::default()
	};
	f.transfer(Transfer::Paste, &mut c).unwrap();
	assert_eq!(view(&mut f), 80.);
	f.undo();
	assert_eq!(view(&mut f), 70.);
	assert_eq!(f.selected(), "i");
	f.redo();
	assert_eq!(view(&mut f), 80.);
}

#[cfg(feature = "routing")]
#[test]
fn loss_commit_and_anchor_resume() {
	use winit::event::Ime;
	let mut a = Form::new([Control::text(1, field()), Control::text(2, field())]).unwrap();
	a.focus_on(1);
	a.field_mut(1).unwrap().select(backward()).unwrap();
	let mut bridge = FormIme::default();
	let mut calls = vec![];
	bridge.sync(&a, |v| calls.push(v));
	bridge.sync(&a, |v| calls.push(v));
	assert!(bridge.anchor.update(22., 11., 14., 1.5, |_, _| {}));
	let t = a.target().unwrap();
	a.ime(t, &Ime::Preedit("はいしん".into(), None), true).unwrap();
	assert_eq!(a.ime(t, &Ime::Commit("はいしん".into()), false), Ok(Outcome::Consumed));
	assert_eq!(a.active_focus(), None);
	assert_eq!(a.focus(), Some(1));
	assert_eq!(a.field(1).unwrap().selection(), backward());
	assert!(!a.field(1).unwrap().can_undo());
	bridge.sync(&a, |v| calls.push(v));
	a.set_active(true);
	bridge.sync(&a, |v| calls.push(v));
	assert!(bridge.anchor.update(22., 11., 14., 1.5, |_, _| {}));
	a.tab(false);
	bridge.sync(&a, |v| calls.push(v));
	assert_eq!(calls, [true, false, true, false, true]);
}

#[test]
fn validation_is_local_and_does_not_replace_history() {
	let mut a = Form::new([
		Control::text(1, Field::default()).disabled(),
		Control::text(2, field()),
		Control::button(3),
	])
	.unwrap();
	a.field_mut(1).unwrap().reject("required");
	a.focus_on(3);
	assert!(!a.field_mut(2).unwrap().validate(|_| Err("invalid")));
	assert_eq!(a.focus_invalid(), Some(2));
	assert_eq!(a.focus(), Some(2));
	let f = a.field_mut(2).unwrap();
	f.select(backward()).unwrap();
	f.preedit("編集", None).unwrap();
	assert!(!f.validate(|_| Ok::<_, String>(())));
	f.blur();
	assert!(f.insert("x\ny").is_err());
	assert_eq!(f.issue(), Some("invalid"));
	assert_eq!(f.selection(), backward());
	assert!(!f.can_undo());
	f.insert("入力").unwrap();
	assert_eq!(f.issue(), None);
	f.reject("rejected");
	f.undo();
	assert_eq!(f.issue(), None);
	assert_eq!(f.selected(), "配信");
	assert_eq!(a.focus_invalid(), None);
}

#[test]
fn repeated_paste_and_submission() {
	let mut a = Form::new([
		Control::text(1, field()),
		Control::text(2, Field::default()),
		Control::text(3, Field::default()).disabled(),
	])
	.unwrap();
	assert!(!a.validate(|id, _| {
		assert_ne!(id, 3);
		Err("invalid value")
	}));
	assert_eq!(a.focus(), Some(1));
	let f = a.field_mut(1).unwrap();
	f.select(backward()).unwrap();
	f.reject("invalid paste");
	assert_eq!(f.issue(), Some("invalid paste"));
	assert_eq!(f.insert("配信"), Ok(Reply::Consumed));
	assert_eq!(f.issue(), Some("invalid value"));
	assert!(!f.can_undo());
	assert!(!a.validate(|_, s| if s.is_empty() { Err("required") } else { Ok(()) }));
	assert_eq!(a.focus(), Some(2));
	a.field_mut(2).unwrap().insert("ok").unwrap();
	assert!(a.validate(|_, _| Ok::<_, String>(())));
	a.set_active(false);
	assert!(!a.validate(|_, _| Ok::<_, String>(())));
}

#[cfg(feature = "forms")]
mod declarations {
	use super::*;
	use unuit::{
		area,
		layout::{Feedback, LayoutError},
	};
	#[test]
	fn explicit_validation_and_cached_state() {
		use std::sync::{
			Arc,
			atomic::{AtomicUsize, Ordering::Relaxed},
		};
		let calls = Arc::new(AtomicUsize::new(0));
		let check = calls.clone();
		let mut form = Form::declare([
			Input::new(1, "Name")
				.description("Display name")
				.placeholder("Example")
				.required("Missing")
				.history(4),
			Input::new(2, "Tag").initial(Editor::new("x".to_owned()).unwrap()).rule(move |s| {
				check.fetch_add(1, Relaxed);
				if s.len() < 2 { Err("Too short") } else { Ok(()) }
			}),
		])
		.unwrap();
		let area = area(0., 0., 360., 200.);
		let mut frames = vec![];
		let used = form
			.rows(area, Rows::default(), |r| {
				frames.push(r.bounds);
				if r.id == 1 {
					assert_eq!(r.placeholder(), Some("Example"));
					assert_eq!(r.message(), Some("Display name"));
				}
			})
			.unwrap();
		assert_eq!(used, 182.);
		assert_eq!(frames[1].frame.y - frames[0].frame.y, 96.);
		assert!(!form.check());
		assert_eq!(form.focus(), Some(1));
		for _ in 0..1000 {
			form.rows(area, Rows::default(), |r| {
				assert_eq!(r.bounds, frames[r.id - 1]);
				assert_eq!(r.message(), Some(if r.id == 1 { "Missing" } else { "Too short" }));
			})
			.unwrap();
		}
		assert_eq!(calls.load(Relaxed), 1);
		form.field_mut(1).unwrap().preedit("変換", None).unwrap();
		assert!(!form.check());
		assert_eq!(calls.load(Relaxed), 1);
		form.field_mut(1).unwrap().commit("配信").unwrap();
		assert!(!form.check());
		assert_eq!(form.focus(), Some(2));
		form.set_enabled(2, false);
		assert!(form.check());
		assert_eq!(calls.load(Relaxed), 2);
		assert_eq!(form.field_mut(1).unwrap().undo(), Reply::Changed);
		assert!(!form.check());
		form.set_active(false);
		assert!(!form.check());
	}
	#[test]
	fn compact_and_transfer_errors() {
		let mut form = Form::new([
			Input::new(1, "Search")
				.description("Filter")
				.shortcut("Ctrl+F")
				.errors("One line", "No clipboard")
				.build(),
			Control::button(2),
		])
		.unwrap();
		assert!(form.check());
		let b = area(5., 8., 400., 36.);
		let style = Rows::compact(160.);
		let mut n = 0;
		form.rows(b, style, |r| {
			n += 1;
			assert!(r.label.is_none());
			assert!(r.message().is_none());
			assert_eq!(r.caption.label, "Search");
			assert_eq!(r.caption.shortcut, "Ctrl+F");
			assert_eq!(r.caption.description, "Filter");
			assert_eq!(r.bounds, style.place(b).unwrap().1);
		})
		.unwrap();
		assert_eq!(n, 1);
		assert!(form.report(1, &Failure::<()>::Input(Error::NotSingleLine)));
		assert_eq!(form.field(1).unwrap().issue(), Some("One line"));
		assert!(form.report(1, &Failure::Clipboard(())));
		assert!(!form.report(1, &Failure::<()>::Input(Error::InvalidBoundary)));
		assert!(!form.report(2, &Failure::Clipboard(())));
		form.rows(b, style, |r| assert_eq!(r.message(), Some("No clipboard"))).unwrap();
	}
	#[test]
	fn stack_fails_before_emission() {
		assert!(matches!(Form::declare([Input::new(1, "A"), Input::new(1, "B")]), Err(1)));
		let mut form = Form::declare([Input::new(1, "A"), Input::new(2, "B")]).unwrap();
		assert_eq!(
			form.rows(area(0., 0., 200., 181.), Rows::default(), |_| panic!()),
			Err(LayoutError::TooSmall { required: 182. })
		);
		for style in [
			Rows {
				gap: f32::NAN,
				..Rows::default()
			},
			Rows {
				feedback: Feedback::Below(-1.),
				..Rows::default()
			},
			Rows {
				input_height: -1.,
				..Rows::default()
			},
			Rows {
				row_gap: -1.,
				..Rows::default()
			},
		] {
			assert!(form.rows(area(0., 0., 200., 200.), style, |_| panic!()).is_err());
		}
	}
}

#[cfg(feature = "forms")]
mod standard_render {
	use super::*;
	use unuit::{Bounds, area};
	use unuit_ui::standard::*;
	#[derive(Default)]
	struct Trace(Vec<(String, u32, Bounds)>, usize);
	impl Surface for Trace {
		fn clipped<R>(&mut self, _: Bounds, draw: impl FnOnce(&mut Self) -> R) -> Result<R, Error> {
			Ok(draw(self))
		}
		type Text = Plan;
		fn prepare(&mut self, s: &str, _: f32, _: f32, m: Mode) -> Result<Plan, Error> {
			self.1 += 1;
			Plan::new(s, m, |_| 8.)
		}
		fn rect(&mut self, b: Bounds, _: f32, c: u32, _: f32) {
			self.0.push((String::new(), c, b));
		}
		fn text(&mut self, b: Bounds, t: &Plan, c: u32, _: f32) {
			self.0.push((t.display().into(), c, b));
		}
	}
	#[test]
	fn mounted_form_retains_edits_and_cancels_stale_hits() {
		let form = Form::new([Input::new(1, "Title").build(), Action::new(2, "Apply").build()]).unwrap();
		let mut region = MountedForm::new(form);
		let mut s = Trace::default();
		region.edit().field_mut(1).unwrap().insert("編集中").unwrap();
		let bounds = area(60., 80., 330., 240.);
		region.paint(bounds, PanelStyle::default(), &mut s).unwrap();
		let capture = unuit_ui::LayoutCapture::from_placements(bounds, region.placements(), |hit| Some(hit.id as u32))
			.unwrap()
			.encode()
			.unwrap();
		assert_eq!(capture.lines().count(), 3);
		assert!(!capture.contains("編集中"));
		let button = |region: &MountedForm<i32, Plan>| {
			region
				.placements()
				.iter()
				.find_map(|p| match p {
					Placed::Widget { bounds, .. } => Some((bounds.x + 4., bounds.y + 4.)),
					_ => None,
				})
				.unwrap()
		};
		assert!(!region.press(0., 0.));
		let (x, y) = button(&region);
		assert!(region.press(x, y));
		region.paint(area(61., 80., 330., 240.), PanelStyle::default(), &mut s).unwrap();
		assert_eq!(region.release(x, y).unwrap(), Some(Outcome::Consumed));
		assert_eq!(region.release(x, y).unwrap(), None);
		assert_eq!(region.form().field(1).unwrap().value(), "編集中");
		assert!(region.press(x, y));
		assert_eq!(region.release(0., 0.).unwrap(), Some(Outcome::Consumed));
		assert!(region.press(x, y));
		assert_eq!(region.release(x, y).unwrap(), Some(Outcome::Activate(2)));
		assert!(region.paint(area(60., 80., 330., 1.), PanelStyle::default(), &mut s).is_err());
		assert!(region.placements().is_empty());
		assert!(!region.press(x, y));
	}
	#[test]
	fn independent_reading_positions_survive_repeated_reflow() {
		use unuit_ui::flow_tree::{Layout, Node as N};
		let article = "日本語とEnglish、観測の記録。".repeat(256);
		let mut t = Trace::default();
		let mut build = |width| {
			Layout::measure(
				N::<()>::Text {
					key: 3,
					text: &article,
					size: 16.,
					leading: 20.,
				},
				width,
				&mut t,
				|_, _, _| Ok(1.),
			)
			.unwrap()
		};
		let before = build(480.);
		let a = before.anchor(99., 245., 200.).unwrap();
		let b = before.anchor(199., 845., 760.).unwrap();
		assert_ne!(a.byte, b.byte);
		for (width, anchor) in [(280., a), (610., b), (480., a), (480., b)] {
			let layout = build(width);
			let y = layout.restore(anchor, 180.).unwrap();
			assert_eq!(layout.position(3, anchor.byte).unwrap() - y, anchor.screen_y);
		}
	}
	#[test]
	fn nested_flow_remeasures_form_and_keeps_grapheme() {
		use unuit_ui::flow_tree::{Layout, Node as N};
		let mut t = Trace::default();
		let mut f = Form::new([Input::new(4, "名前").build(), Action::new(5, "実行").build()]).unwrap();
		let mut build = |w, head| {
			let doc = N::Stack {
				gap: 8.,
				children: vec![
					N::Row {
						gap: 8.,
						children: vec![N::View { key: 1, view: true }, N::View { key: 2, view: false }],
					},
					N::Text {
						key: 3,
						text: "日本語とEnglishの混在テキスト。旅行の予定と週末の記録をまとめる。",
						size: 16.,
						leading: 20.,
					},
					N::View { key: 4, view: false },
				],
			};
			Layout::measure(doc, w, &mut t, |surface, panel, width| {
				if *panel {
					f.measure_panel(width, Default::default(), surface)
						.map_err(|_| Error::InvalidMetric)
				} else {
					Ok(head)
				}
			})
			.unwrap()
		};
		let before = build(260., 200.);
		let anchor = before.anchor(83., 209., 150.).unwrap();
		assert_eq!(anchor.key, 3);
		let after = build(168., 350.);
		let scroll = after.restore(anchor, 80.).unwrap();
		assert_eq!(after.position(3, anchor.byte).unwrap() - scroll, anchor.screen_y);
		assert!(after.position(3, 1).is_none());
		assert!(after.visible(scroll, 80.).any(|c| c.key == 3));
		assert!(after.cell(1).unwrap().bounds.h > 0.);
		assert!(
			Layout::measure(
				N::Row {
					gap: 0.,
					children: vec![N::View { key: 1, view: () }, N::View { key: 1, view: () }]
				},
				100.,
				&mut t,
				|_, _, _| Ok(2.)
			)
			.is_err()
		);
	}
	#[cfg(feature = "routing")]
	#[test]
	fn embedded_dispatch() {
		use unuit_ui::routing::Router;
		use winit::event::{DeviceId, ElementState, Ime, MouseButton, WindowEvent as E};
		let [top, bottom] = Control::compound(Action::new(2, "Run"), Action::new(3, "Edit").height(28.));
		let mut form = Form::new([
			Input::new(1, "Name").initial(Editor::new("abcdef".into()).unwrap()).build(),
			top,
			bottom,
		])
		.unwrap();
		let mut router = Router::<_, Plan>::default();
		let mut clip = Memory::default();
		let mut frame = Trace::default();
		let b = area(20., 10., 300., 200.);
		assert_eq!(router.paint(&mut form, b, &mut frame).unwrap(), 160.);
		let device_id = DeviceId::dummy();
		let moved = |x: f64, y: f64| E::CursorMoved {
			device_id,
			position: winit::dpi::PhysicalPosition::new(x * 1.5, y * 1.5),
		};
		let mouse = |state| E::MouseInput {
			device_id,
			state,
			button: MouseButton::Left,
		};
		let down = || mouse(ElementState::Pressed);
		let up = || mouse(ElementState::Released);
		macro_rules! route {
			($event:expr) => {
				router.event(&mut form, &$event, 1.5, true, &mut clip).unwrap()
			};
		}
		assert_eq!(route!(moved(1., 1.)).outcome, Outcome::Forward);
		assert!(route!(moved(45., 120.)).redraw);
		assert!(!route!(moved(48., 121.)).redraw);
		route!(down());
		route!(moved(48., 150.));
		assert_eq!(route!(up()).outcome, Outcome::Consumed);
		route!(down());
		route!(E::Focused(false));
		route!(E::Focused(true));
		assert_ne!(route!(up()).outcome, Outcome::Activate(3));
		route!(moved(48., 150.));
		route!(down());
		assert_eq!(route!(up()).outcome, Outcome::Activate(3));
		route!(moved(38., 50.));
		route!(down());
		route!(moved(62., 50.));
		route!(up());
		assert_eq!(form.field(1).unwrap().selected(), "bcd");
		route!(E::Ime(Ime::Preedit("変換".into(), None)));
		router.paint(&mut form, b, &mut frame).unwrap();
		let a = router.anchor(&form).unwrap();
		assert_eq!(a.x, 54.);
		assert_eq!(route!(E::Ime(Ime::Commit("変換".into()))).outcome, Outcome::Changed(1));
		assert_eq!(form.key(Key::Enter, false, false), Outcome::Consumed);
		assert_eq!(form.field(1).unwrap().value(), "a変換ef");
		route!(E::Ime(Ime::Preedit("仮".into(), None)));
		router
			.event(&mut form, &E::Ime(Ime::Commit("仮".into())), 1.5, false, &mut clip)
			.unwrap();
		assert!(!form.is_active());
		assert_eq!(form.field(1).unwrap().value(), "a変換ef");
		route!(E::Resized(winit::dpi::PhysicalSize::new(0, 0)));
		assert!(router.placements().is_empty());
		route!(E::Focused(true));
		router.paint(&mut form, b, &mut frame).unwrap();
		assert_eq!(route!(down()).outcome, Outcome::Forward);
		route!(E::Focused(false));
		router
			.event(
				&mut form,
				&E::CursorMoved {
					device_id,
					position: winit::dpi::PhysicalPosition::new(90., 240.),
				},
				2.,
				false,
				&mut clip,
			)
			.unwrap();
		route!(E::Focused(true));
		route!(down());
		assert_eq!(route!(up()).outcome, Outcome::Activate(2));
	}
	#[test]
	fn responsive_compound_and_full_row() {
		use unuit::layout::Track;
		let [a, b] = Control::compound(Action::new(2, "Go"), Action::new(3, "Edit").height(28.));
		let mut f = Form::new([Action::new(1, "First").build(), a, b, Action::new(4, "Last").build().full_row()]).unwrap();
		f.columns(10., [Track::fixed(120.), Track::fill(1)]).unwrap();
		f.focus_on(3);
		let mut trace = Trace::default();
		let style = PanelStyle::default();
		let mut items = Vec::new();
		assert!(f.paint_all(area(0., 0., 185., 150.), style, &mut trace, |_| panic!()).is_err());
		assert!(trace.0.is_empty());
		assert_eq!(
			f.paint_all(area(0., 0., 186., 200.), style, &mut trace, |p| items.push(p)).unwrap(),
			110.
		);
		let hit = |x, y| items.iter().find_map(|p| p.hit(x, y)).map(|h| h.id);
		assert_eq!(hit(125., 1.), None);
		assert_eq!(hit(130., 35.), Some(2));
		assert_eq!(hit(130., 36.), Some(3));
		assert_eq!(hit(1., 74.), Some(4));
		assert_eq!(hit(185., 74.), Some(4));
		assert_eq!(f.panel_height(area(0., 0., 185., 200.), Style::default()).unwrap(), 156.);
		f.single_column();
		assert_eq!(f.panel_height(area(0., 0., 400., 200.), Style::default()).unwrap(), 156.);
		assert_eq!(f.focus(), Some(3));
	}
	#[cfg(feature = "routing")]
	#[test]
	fn semantic_scope_preserves_draft_list_and_modal_ownership() {
		use unuit_ui::dialog::{Dialog, DialogHost, Routed};
		use unuit_ui::{Command, Intent, RecordMode};
		let mut f = Form::new([
			Input::new(1u32, "Search").history(8).build(),
			Control::button(2),
			Control::list(3, (10..16).map(|i| Choice::new(i, "item")), Some(10), 2).unwrap(),
		])
		.unwrap();
		assert!(f.scroll_list(3, 4));
		f.focus_on(1);
		f.field_mut(1).unwrap().insert("A").unwrap();
		f.field_mut(1).unwrap().preedit("仮", None).unwrap();
		for op in [Intent::Undo, Intent::Escape, Intent::Invoke(2), Intent::Tab { reverse: false }] {
			assert_eq!(f.intent(op), Outcome::Consumed);
		}
		f.field_mut(1).unwrap().preedit("", None).unwrap();
		assert_eq!(f.intent(Intent::Undo), Outcome::Changed(1));
		assert_eq!(f.intent(Intent::Undo), Outcome::Consumed);
		assert_eq!(f.intent(Intent::Redo), Outcome::Changed(1));
		f.shortcut(2, None, Command::Activate, None).unwrap();
		f.record_key(2, RecordMode::Physical).unwrap();
		assert_eq!(f.intent(Intent::Escape), Outcome::Changed(2));
		assert_eq!(f.focus(), Some(1));
		let mut h = DialogHost::<u32, Plan>::default();
		let mut child = Form::new([Input::new(4, "Name").build()]).unwrap();
		child.focus_on(4);
		h.open(&mut f, Dialog::new(7, "Edit", child));
		assert_eq!(
			h.intent(&mut f, Intent::Escape),
			Routed::Modal {
				dialog: 7,
				outcome: Outcome::Focus(None)
			}
		);
		h.open(&mut f, Dialog::new(8, "Confirm", Form::new([Control::button(5)]).unwrap()));
		for op in [Intent::Invoke(2), Intent::Undo, Intent::Redo] {
			assert_eq!(
				h.intent(&mut f, op),
				Routed::Modal {
					dialog: 8,
					outcome: Outcome::Consumed
				}
			);
		}
		for id in [8, 7] {
			assert_eq!(h.intent(&mut f, Intent::Escape), Routed::Dismiss(id));
			assert_eq!(h.close(&mut f).unwrap().id, id);
		}
		assert_eq!(f.active_focus(), Some(1));
		assert_eq!(h.intent(&mut f, Intent::Escape), Routed::Root(Outcome::Focus(None)));
		assert_eq!(f.field(1).unwrap().value(), "A");
		assert_eq!(f.selected(3), Some(10));
		assert!(!f.scroll_list(3, 1));
		assert_eq!(h.intent(&mut f, Intent::Undo), Routed::Root(Outcome::Forward));
		f.focus_on(3);
		f.key(Key::Down, false, false);
		assert_eq!(f.candidate(3), Some(11));
		assert_eq!(f.intent(Intent::Escape), Outcome::Consumed);
		assert_eq!(f.candidate(3), Some(10));
		assert_eq!(f.intent(Intent::Escape), Outcome::Forward);
		assert_eq!(f.intent(Intent::Tab { reverse: true }), Outcome::Focus(Some(2)));
		f.set_enabled(2, false);
		assert_eq!(f.intent(Intent::Tab { reverse: false }), Outcome::Focus(Some(1)));
	}
	#[cfg(feature = "routing")]
	#[test]
	fn nested_modal_isolates_and_restores_focus() {
		use unuit_ui::dialog::{Dialog, DialogHost};
		use winit::event::{DeviceId, WindowEvent};
		let make = || {
			Form::new([
				Input::new(1, "Name").initial(Editor::new("abc".into()).unwrap()).build(),
				Action::new(2, "Back").build(),
			])
			.unwrap()
		};
		let mut root = make();
		root.focus_on(1);
		let mut host = DialogHost::<u8, Plan>::default();
		let mut child = Dialog::new(8, "Edit", make());
		child.form.focus_on(1);
		child.fallback = Some(2);
		host.open(&mut root, child);
		assert!(!root.is_active());
		host.paint(&mut root, area(0., 0., 500., 300.), &mut Trace::default()).unwrap();
		assert!(host.anchor(&root).is_some());
		let outside = WindowEvent::CursorMoved {
			device_id: DeviceId::dummy(),
			position: winit::dpi::PhysicalPosition::new(1., 1.),
		};
		assert_eq!(
			host.event(&mut root, &outside, 1., true, &mut Memory::default()).unwrap().outcome,
			Outcome::Consumed
		);
		let target = host.active(&root).target().unwrap();
		host.open(&mut root, Dialog::new(9, "Confirm", make()));
		assert!(host.anchor(&root).is_none());
		assert_eq!(host.depth(), 2);
		root.set_enabled(1, false);
		assert_eq!(host.close(&mut root).unwrap().id, 9);
		assert_eq!(host.active(&root).active_focus(), Some(1));
		assert_ne!(host.active(&root).target(), Some(target));
		assert_eq!(host.close(&mut root).unwrap().id, 8);
		assert_eq!(root.active_focus(), Some(2));
		assert!(host.close(&mut root).is_none());
	}
	#[cfg(all(feature = "system-fonts", feature = "routing"))]
	#[test]
	#[ignore = "requires installed Japanese and Latin UI fonts"]
	fn installed_fonts_and_candidate_position() {
		use unuit::layout::Track;
		use unuit_ui::{
			dialog::DialogHost,
			software::{Canvas, Fonts},
		};
		let mut fonts = Fonts::system().unwrap();
		fonts.tabular_digits(true);
		assert_eq!(fonts.missing("日本語変換プロファイル¥\\0123456789"), None);
		let path = r"C:\Library\日本語\Studio 2026.12.18-preview.1\".repeat(4);
		for scale in [1., 1.25, 1.5, 1.75, 2.] {
			for w in [360., 640.] {
				let width = (w * scale) as usize;
				let mut pixels = vec![0; width * (240. * scale) as usize];
				let mut canvas = Canvas::new(&mut pixels, width, scale, &mut fonts).unwrap();
				let run = canvas.prepare("0123456789", 15., 20., Mode::Natural).unwrap();
				let line = run.plan().lines().next().unwrap();
				for i in 1..=10 {
					assert!((line.x(i).unwrap() - line.x(1).unwrap() * i as f32).abs() < 0.001);
				}
				let mut f = Form::new([
					Input::new(1, "名前").initial(Editor::new(path.clone()).unwrap()).build(),
					Action::new(2, "OK").build(),
				])
				.unwrap();
				f.columns(12., [Track::fill(1), Track::fixed(160.)]).unwrap();
				f.focus_on(1);
				f.key(Key::Move(Motion::End), false, false);
				let mut host = DialogHost::default();
				let b = area(0., 0., w, 240.);
				host.paint(&mut f, b, &mut canvas).unwrap();
				let end = host.anchor(&f).unwrap();
				assert!(end.x > 100. && end.x < w);
				f.key(Key::Move(Motion::Home), false, false);
				f.field_mut(1).unwrap().preedit("変換", None).unwrap();
				host.paint(&mut f, b, &mut canvas).unwrap();
				let start = host.anchor(&f).unwrap();
				assert!(start.x < end.x && start.y == end.y);
				assert_eq!(f.field(1).unwrap().value(), path);
			}
		}
	}

	#[test]
	fn stable_variable_rows() {
		let options = || (0..1000).map(|i| Choice::new(i, format!("Studio {i}\nD:\\Projects\\{i}")));
		let list = Control::variable_list(9, options(), Some(2), ListSize::new(180., 36., 130.).unwrap())
			.unwrap()
			.middle_ellipsis();
		let mut f = Form::new([list]).unwrap();
		f.focus_on(9);
		let draw = |f: &mut Form<u32>, w| {
			let mut surface = Trace::default();
			let mut hits = vec![];
			f.paint_all(area(10., 15., w, 180.), PanelStyle::default(), &mut surface, |p| hits.push(p))
				.unwrap();
			assert!(hits.len() <= 6);
			assert!(surface.1 < 38, "prepared {} runs", surface.1);
			assert!(hits.iter().all(|p| p.hit(35., 14.).is_none() && p.hit(35., 195.).is_none()));
			hits[0].hit(35., 16.).unwrap()
		};
		draw(&mut f, 300.);
		f.key(Key::Down, false, false);
		draw(&mut f, 300.);
		assert!(f.scroll_pixels(9, 12345.));
		let old = draw(&mut f, 300.);
		let anchor = f.list_position(9).unwrap();
		assert_eq!(old.item, Some(anchor.0));
		f.set_choice_label(9, anchor.0 - 1, "new").unwrap();
		assert_eq!(draw(&mut f, 180.), old);
		assert_eq!(f.list_position(9), Some(anchor));
		f.replace_choices(9, std::iter::once(Choice::new(2000, "insert")).chain(options()))
			.unwrap();
		assert_eq!(draw(&mut f, 210.), old);
		assert_eq!(f.list_position(9), Some(anchor));
		assert_eq!((f.selected(9), f.candidate(9)), (Some(2), Some(3)));
		f.key(Key::Move(Motion::End), false, false);
		draw(&mut f, 210.);
		assert_eq!(f.key(Key::Enter, false, false), Outcome::Changed(9));
		assert_eq!(f.selected(9), Some(999));
		f.replace_choices(9, []).unwrap();
		f.paint_all(area(0., 0., 180., 180.), PanelStyle::default(), &mut Trace::default(), |_| panic!())
			.unwrap();
		assert_eq!((f.selected(9), f.focus(), f.list_position(9)), (None, None, None));
	}
	#[test]
	fn auto_message_and_clipped_panel() {
		let mut f = Form::new([
			Input::new(1, "Name").description("A short hint").build(),
			Action::new(2, "OK").build(),
		])
		.unwrap();
		f.auto_text(4);
		let mut t = Trace::default();
		let measure = |f: &mut Form<u8>, w| f.measure_panel(w, Style::default(), &mut Trace::default()).unwrap();
		let initial = measure(&mut f, 150.);
		f.field_mut(1)
			.unwrap()
			.reject("A longer validation error which wraps at narrow widths.");
		let tall = measure(&mut f, 150.);
		assert!(tall > initial && measure(&mut f, 600.) < tall);
		f.scrollable(80.).unwrap();
		assert_eq!(measure(&mut f, 162.), 80.);
		f.focus_on(2);
		let mut items = vec![];
		f.paint_all(area(0., 20., 162., 80.), PanelStyle::default(), &mut t, |p| items.push(p))
			.unwrap();
		assert_eq!(f.panel_offset(), Some(tall - 80.));
		assert_eq!(items.iter().find_map(|p| p.hit(25., 99.)).unwrap().id, 2);
		assert!(items.iter().all(|p| p.hit(25., 19.).is_none() && p.hit(25., 101.).is_none()));
		f.focus_on(1);
		f.paint_all(area(0., 20., 162., 80.), PanelStyle::default(), &mut t, |_| {})
			.unwrap();
		assert_eq!(f.panel_offset(), Some(0.));
	}
	#[cfg(feature = "routing")]
	#[test]
	fn drag_and_wheel_cancel_old_targets() {
		use unuit_ui::routing::Router;
		use winit::event::{DeviceId, ElementState, MouseButton, MouseScrollDelta, TouchPhase, WindowEvent as E};
		let mut f = Form::new([Control::variable_list(
			5,
			(0..100).map(|i| Choice::new(i, "Name")),
			Some(0),
			ListSize::new(160., 36., 100.).unwrap(),
		)
		.unwrap()])
		.unwrap();
		let mut router = Router::default();
		let draw = |r: &mut Router<u32, Plan>, f: &mut Form<u32>| {
			r.paint(f, area(0., 0., 300., 160.), &mut Trace::default()).unwrap();
		};
		let device_id = DeviceId::dummy();
		let moved = |x, y| E::CursorMoved {
			device_id,
			position: winit::dpi::PhysicalPosition::new(x, y),
		};
		let button = |state| E::MouseInput {
			device_id,
			state,
			button: MouseButton::Left,
		};
		macro_rules! event {
			($e:expr) => {
				router.event(&mut f, &$e, 1., true, &mut Memory::default()).unwrap()
			};
		}
		draw(&mut router, &mut f);
		event!(moved(293., 8.));
		event!(button(ElementState::Pressed));
		event!(moved(293., 95.));
		event!(button(ElementState::Released));
		draw(&mut router, &mut f);
		assert!(f.list_position(5).unwrap().0 > 40);
		event!(moved(50., 55.));
		event!(button(ElementState::Pressed));
		event!(E::MouseWheel {
			device_id,
			phase: TouchPhase::Moved,
			delta: MouseScrollDelta::LineDelta(0., -2.)
		});
		draw(&mut router, &mut f);
		event!(button(ElementState::Released));
		assert_eq!(f.selected(5), Some(0));
	}

	#[cfg(feature = "system-fonts")]
	#[ignore = "requires installed Japanese and Latin UI fonts"]
	#[test]
	fn installed_fonts_scrolling() {
		use std::time::Instant;
		use unuit_ui::software::{Canvas, Fonts};
		let mut fonts = Fonts::system().unwrap();
		for n in [10u32, 100, 1000] {
			for z in [1., 1.25, 1.5, 1.75, 2.] {
				let width = (640. * z) as usize;
				let mut pixels = vec![0xdeadbeef; width * (400. * z) as usize];
				let mut canvas = Canvas::new(&mut pixels, width, z, &mut fonts).unwrap();
				let list = Control::variable_list(
					1,
					(0..n).map(|i| Choice::new(i, format!("Studio {i:04}\nD:\\Library\\制作環境\\Profiles\\Studio-{i:04}\\bin"))),
					Some(2),
					ListSize::new(358., 48., 154.).unwrap(),
				)
				.unwrap()
				.middle_ellipsis();
				let mut f = Form::new([list]).unwrap();
				let mut times = vec![];
				for j in 0..13 {
					if j > 0 {
						f.scroll_pixels(1, if j % 2 == 0 { 18. } else { -12. });
					}
					let start = Instant::now();
					let mut painted = 0;
					f.paint_all(area(20., 20., 600., 358.), PanelStyle::default(), &mut canvas, |_| painted += 1)
						.unwrap();
					assert!((1..=9).contains(&painted));
					if j > 0 {
						times.push(start.elapsed().as_micros());
					}
				}
				times.sort();
				println!("rows={n} scale={z} median_us={}", times[6]);
				assert!(pixels[..width * (20. * z) as usize].iter().all(|p| *p == 0xdeadbeef));
				assert!(pixels[width * (378. * z + 0.5) as usize..].iter().all(|p| *p == 0xdeadbeef));
			}
		}
	}

	#[test]
	fn split_sections_and_compound_minima() {
		let [top, bottom] = Control::compound(Action::new(1, "Run"), Action::new(2, "Assign").height(28.));
		let mut f = Form::new([top, bottom, Action::new(3, "Right").build(), Action::new(4, "Next").build()]).unwrap();
		assert!(f.split(Split::new(2, [120., 120.], Width::Pixels(160.)).unwrap()).is_err());
		f.split(Split::new(3, [120., 120.], Width::Ratio(0.5)).unwrap()).unwrap();
		let b = area(10., 10., 416., 320.);
		let mut hits = vec![];
		assert_eq!(
			f.paint_all(b, PanelStyle::default(), &mut Trace::default(), |p| hits.push(p))
				.unwrap(),
			82.
		);
		let at = |x, y| hits.iter().find_map(|p| p.hit(x, y)).map(|h| h.id);
		assert_eq!(at(209., 46.), Some(2));
		assert_eq!(at(212., 46.), None);
		assert_eq!(at(226., 10.), Some(3));
		assert_eq!(at(226., 56.), Some(4));
		assert!(f.divider().unwrap().move_to(b, 510.));
		assert_eq!(f.pane_bounds(b).unwrap()[2].w, 120.);
		assert_eq!(f.pane_bounds(area(0., 0., 216., 100.)), None);
		assert_eq!(f.panel_height(area(0., 0., 216., 200.), Style::default()).unwrap(), 156.);
		f.divider().unwrap().reset();
		assert_eq!(f.pane_bounds(b).unwrap()[0].w, 200.);
		assert!(Split::new(3, [120., 120.], Width::Ratio(f32::NAN)).is_err());
	}
	#[cfg(feature = "routing")]
	#[test]
	fn a_notice_band_stays_at_the_bottom_edge() {
		let form = || {
			let mut f = Form::new([Action::new(1, "Left").build(), Action::new(2, "Right").build()]).unwrap();
			f.split(Split::new(2, [120., 120.], Width::Ratio(0.5)).unwrap()).unwrap();
			f
		};
		let b = area(10., 10., 416., 320.);
		let mut f = form();
		let bare = f.panel_height(b, Style::default()).unwrap();
		f.notice(Severity::Info, "follows");
		assert_eq!(
			f.paint_all(b, PanelStyle::default(), &mut Trace::default(), |_| {}).unwrap(),
			bare + 38.
		);
		assert_eq!(f.pane_bounds(b).unwrap()[1].h, 320.);

		f.notice_band(true);
		for text in [Some("ok"), None] {
			match text {
				Some(t) => f.notice(Severity::Success, t),
				None => f.clear_notice(),
			}
			assert_eq!(f.reserved_height(), 42.);
			assert_eq!(f.panel_height(b, Style::default()).unwrap(), bare + 42., "place is kept");
			assert_eq!(f.paint_all(b, PanelStyle::default(), &mut Trace::default(), |_| {}).unwrap(), 320.);
			assert_eq!(f.pane_bounds(b).unwrap().map(|p| p.bottom()), [288.; 3]);
		}
		// Scrolling fills exactly what is left.
		f.scrollable(b.h - f.reserved_height()).unwrap();
		assert_eq!(f.paint_all(b, PanelStyle::default(), &mut Trace::default(), |_| {}).unwrap(), 320.);
		assert!(f.scrollable(b.h).is_ok());
		assert!(f.paint_all(b, PanelStyle::default(), &mut Trace::default(), |_| {}).is_err());
		// Turning it off, or never on, costs nothing.
		let mut plain = form();
		plain.notice_band(false);
		assert_eq!(plain.reserved_height(), 0.);
	}
	#[cfg(feature = "workspace")]
	#[test]
	fn menu_stops_pending_activation_and_shares_the_live_reason() {
		use commands::*;
		use winit::event::{DeviceId, ElementState as S, MouseButton, WindowEvent as E};
		use workspace::Workspace;
		let mut host = dialog::DialogHost::<u32, Plan>::default();
		let mut f = Form::new([Input::new(10, "draft").build()]).unwrap();
		let mut c = Catalog::new([Entry::new(1, "Run", ())]).unwrap();
		c.get(1).unwrap().bind(&mut f).unwrap();
		assert!(f.push(Control::button(1)).is_err());
		assert_eq!(f.tab(false), Outcome::Focus(Some(10)));
		let mut w = Workspace::default();
		w.toolbar([c.menu(&f, Action::new(2, "File"), 90., &[1]).unwrap()]).unwrap();
		host.install(w);
		let mut trace = Trace::default();
		let b = area(0., 0., 440., 360.);
		let device_id = DeviceId::dummy();
		let mouse = |state| E::MouseInput {
			device_id,
			button: MouseButton::Left,
			state,
		};
		let moved = |(x, y): (f32, f32)| E::CursorMoved {
			device_id,
			position: winit::dpi::PhysicalPosition::new(x as f64, y as f64),
		};
		macro_rules! send {
			($e:expr) => {
				host.event(&mut f, &$e, 1., true, &mut Memory::default()).unwrap().outcome
			};
		}
		host.paint(&mut f, b, &mut trace).unwrap();
		let pos = host.workspace().unwrap().tool_bounds(2).unwrap().center();
		send!(moved(pos));
		send!(mouse(S::Pressed));
		send!(mouse(S::Released));
		host.paint(&mut f, b, &mut trace).unwrap();
		let row = host.workspace().unwrap().menu_item_bounds(1).unwrap().center();
		send!(moved(row));
		send!(mouse(S::Pressed));
		c.set(1, State::Running("Busy".into()), None);
		c.sync(&mut f);
		host.workspace_mut().unwrap().sync_menu(&f, &c);
		host.paint(&mut f, b, &mut trace).unwrap();
		assert!(trace.0.iter().any(|(s, _, _)| s.contains("Busy")));
		assert_eq!(send!(mouse(S::Released)), Outcome::Consumed);
		c.set(1, State::Ready, None);
		c.sync(&mut f);
		host.workspace_mut().unwrap().sync_menu(&f, &c);
		send!(mouse(S::Pressed));
		assert_eq!(send!(mouse(S::Released)), Outcome::Activate(1));
		assert_eq!(f.focus(), Some(10));
		assert!(f.unbind_command(1));
		assert!(f.push(Control::button(1)).is_ok());
	}
	#[cfg(feature = "workspace")]
	#[test]
	fn tabs_keep_drafts_and_context_targets() {
		use unuit_ui::{
			dialog::DialogHost,
			workspace::{Command, Tool, Workspace},
		};
		use winit::event::{DeviceId, ElementState, MouseButton, WindowEvent as E};
		let mut host = DialogHost::<u32, Plan>::default();
		let mut f = Form::new([
			Control::list(1, [Choice::new(11, "A"), Choice::new(12, "B")], Some(11), 2).unwrap(),
			Input::new(2, "Draft").build(),
		])
		.unwrap();
		let mut w = Workspace::new(90, "A");
		w.add_tab(91, "B", Form::new([Action::new(7, "Alone").build()]).unwrap()).unwrap();
		w.toolbar([
			Tool::new(Action::new(5, "Stop"), 110., 0).unwrap().pinned(),
			Tool::new(Action::new(6, "More"), 120., 9).unwrap(),
		])
		.unwrap();
		w.context(1, [Action::new(8, "Do")]).unwrap();
		host.install(w);
		f.focus_on(2);
		f.field_mut(2).unwrap().insert("draft").unwrap();
		f.field_mut(2).unwrap().preedit("変換", None).unwrap();
		assert!(!host.select_tab(&mut f, 91));
		assert!(f.composing());
		f.field_mut(2).unwrap().preedit("", None).unwrap();
		assert!(host.select_tab(&mut f, 91));
		let mut trace = Trace::default();
		let b = area(0., 0., 200., 360.);
		host.paint(&mut f, b, &mut trace).unwrap();
		assert!(!trace.0.iter().any(|(s, _, _)| s == "draft"));
		assert!(host.select_tab(&mut f, 90));
		assert_eq!(f.focus(), Some(2));
		assert_eq!(f.field(2).unwrap().value(), "draft");
		let draw = |host: &mut DialogHost<u32, Plan>, f: &mut Form<u32>| host.paint(f, b, &mut Trace::default()).unwrap();
		draw(&mut host, &mut f);
		let w = host.workspace().unwrap();
		assert!(w.tool_bounds(5).is_some() && w.tool_bounds(6).is_none() && w.overflow_bounds().is_some());
		let device_id = DeviceId::dummy();
		let moved = |x: f64, y: f64| E::CursorMoved {
			device_id,
			position: winit::dpi::PhysicalPosition::new(x * 1.5, y * 1.5),
		};
		let button = |button, state| E::MouseInput { device_id, button, state };
		macro_rules! send {
			($e:expr) => {
				host.event(&mut f, &$e, 1.5, true, &mut Memory::default()).unwrap().outcome
			};
		}
		macro_rules! click {
			($x:expr,$y:expr,$b:expr) => {{
				send!(moved($x, $y));
				send!(button($b, ElementState::Pressed));
				send!(button($b, ElementState::Released))
			}};
		}
		click!(175., 150., MouseButton::Right);
		assert_eq!(host.workspace().unwrap().menu_target(), Some(Hit { id: 1, item: Some(12) }));
		f.replace_choices(1, [Choice::new(12, "B"), Choice::new(11, "A")]).unwrap();
		draw(&mut host, &mut f);
		assert_eq!(click!(24., 172., MouseButton::Left), Outcome::Activate(8));
		assert_eq!(
			host.workspace_mut().unwrap().take_command(),
			Some(Command {
				action: 8,
				target: Some(Hit { id: 1, item: Some(12) })
			})
		);
		assert_eq!(f.selected(1), Some(11));
		click!(175., 150., MouseButton::Right);
		draw(&mut host, &mut f);
		assert_eq!(click!(155., 20., MouseButton::Left), Outcome::Consumed);
		assert_eq!(host.workspace().unwrap().active_tab(), Some(90));
		assert_eq!(f.focus(), Some(2));
		click!(175., 150., MouseButton::Right);
		draw(&mut host, &mut f);
		f.replace_choices(1, [Choice::new(12, "B")]).unwrap();
		assert_eq!(click!(24., 172., MouseButton::Left), Outcome::Consumed);
		assert_eq!(host.workspace_mut().unwrap().take_command(), None);
	}
	#[cfg(feature = "forms")]
	#[test]
	fn precise_units_and_transactional_edits() {
		let bytes = Unit::new("B", 1, 0).unwrap();
		for ticks in [i64::MIN, i64::MAX, 0] {
			assert_eq!(bytes.parse(&bytes.format(ticks).unwrap()), Ok(ticks));
		}
		let mib = Unit::new("MiB", 1 << 20, 0).unwrap();
		let big = (1i64 << 60) + (1 << 20);
		assert_eq!(mib.parse(&mib.format(big).unwrap()), Ok(big));
		let sec = Unit::new("秒", 1000, 2).unwrap();
		for bad in [
			"",
			"-",
			"0.",
			"1.001",
			"1e1",
			"NaN",
			"1秒",
			"-+1",
			"2.0.0",
			"99999999999999999999999999.00",
		] {
			assert!(sec.parse(bad).is_err(), "{bad}");
		}
		assert_eq!(sec.parse("-0.25"), Ok(-250));
		assert!(Number::new(0, 1000, 1, 250, sec).is_err());
		let n = Number::new(0, 1000, 10, 250, sec).unwrap().slider();
		let mut f = Form::new([Control::number(1, "遅延", n)]).unwrap();
		assert_eq!(f.preview_number(1, 0.7), Ok(700));
		assert_eq!(f.number(1).unwrap().value(), 250);
		assert_eq!(f.number(1).unwrap().change(), NumberChange::Sliding(700));
		f.key(Key::Escape, false, false);
		assert_eq!(f.number(1).unwrap().change(), NumberChange::Cancelled(250));
		assert_eq!(f.field(1).unwrap().value(), "0.25");
		let ms = Unit::new("ms", 1, 0).unwrap();
		f.set_unit(1, ms).unwrap();
		assert_eq!(f.field(1).unwrap().value(), "250");
		assert_eq!(f.key(Key::Up, true, false), Outcome::Submit(1));
		assert_eq!(f.number(1).unwrap().value(), 350);
		f.key(Key::SelectAll, false, false);
		f.field_mut(1).unwrap().insert("351").unwrap();
		assert_eq!(f.commit_number(1), Err(NumberError::OffStep));
		assert_eq!(f.set_unit(1, sec), Err(NumberError::Busy));
		assert_eq!(f.preview_number(1, 1.), Err(NumberError::Busy));
		assert_eq!(f.field(1).unwrap().value(), "351");
		assert!(f.field(1).unwrap().issue().is_some());
		f.cancel_number(1).unwrap();
		f.set_unit(1, sec).unwrap();
		assert_eq!(f.field(1).unwrap().value(), "0.35");
		f.preview_number(1, 0.5).unwrap();
		f.set_active(false);
		assert_eq!(f.number(1).unwrap().change(), NumberChange::Cancelled(350));
		f.set_active(true);
		f.preview_number(1, 2.).unwrap();
		assert_eq!(f.commit_number(1), Ok(1000));
		f.reset_number(1).unwrap();
		assert_eq!(f.number(1).unwrap().value(), 250);
	}
	#[cfg(feature = "data")]
	#[test]
	fn reveal_inactive_table() {
		let mut f = Form::new([
			Action::new(2, "other").build(),
			Control::table(
				1,
				[Column::new("x", 100.)],
				(1..=10).map(|key| Record::new(key, [key.to_string()])),
				Some(9),
				4,
			)
			.unwrap(),
		])
		.unwrap();
		f.virtual_table(1, 1..=10, |key, _| key.to_string()).unwrap();
		f.row_heights(1, |key| if key == 9 { 2. } else { 1. }).unwrap();
		f.focus_on(2);
		f.set_active(false);
		f.scrollable(100.).unwrap();
		assert!(f.reveal_selected(1));
		f.paint_all(area(0., 0., 320., 100.), PanelStyle::default(), &mut Trace::default(), |_| {})
			.unwrap();
		let b = f.row_bounds(1, 9).unwrap();
		assert!(b.y >= 0. && b.y + b.h <= 100.01, "{b:?}");
		assert_eq!(f.focus(), Some(2));
	}

	#[cfg(feature = "data")]
	#[test]
	fn stable_data_and_visible_cells() {
		let rows = || (0..1000).map(|i| Record::new(i, [if i % 2 == 0 { "1.10.0" } else { "1.9.0" }.to_string(), format!("{i:04}")]));
		let v = Column::new("Version", 100.).compare(|a, b| {
			a.split('.')
				.map(|x| x.parse::<u32>().unwrap())
				.cmp(b.split('.').map(|x| x.parse::<u32>().unwrap()))
		});
		let mut f = Form::new([Control::table(1, [v, Column::new("ID", 110.)], rows(), Some(0), 5).unwrap()]).unwrap();
		f.focus_on(1);
		f.key(Key::Down, false, false);
		let keys = [
			Sort {
				column: 0,
				descending: false,
			},
			Sort {
				column: 1,
				descending: true,
			},
		];
		f.sort_table(1, &keys).unwrap();
		assert_eq!(f.records(1).unwrap()[0].id, 999);
		f.replace_records(1, rows().rev()).unwrap();
		assert_eq!((f.selected(1), f.candidate(1)), (Some(0), Some(1)));
		assert_eq!(f.row_text(1, 0).unwrap(), "1.10.0\t0000");
		assert_eq!(
			f.replace_records(1, [Record::new(2, ["a", "b"]), Record::new(2, ["a", "c"])]),
			Err(DataError::Duplicate(2))
		);
		assert_eq!(f.sort_table(1, &[keys[0], keys[0]]), Err(DataError::InvalidColumn));
		assert_eq!(f.records(1).unwrap().len(), 1000);
		let mut s = Trace::default();
		f.paint_all(area(0., 0., 410., 270.), PanelStyle::default(), &mut s, |_| {})
			.unwrap();
		assert_eq!(s.1, 14);
		f.paint_all(area(0., 0., 56., 270.), PanelStyle::default(), &mut s, |_| {}).unwrap();
		f.set_cell(1, 0, 0, "1.8.0").unwrap();
		assert_eq!(f.records(1).unwrap()[0].id, 0);
		f.replace_records(1, []).unwrap();
		assert_eq!(f.focus(), None);
	}
	#[cfg(feature = "data")]
	#[test]
	fn collapse_is_not_selection() {
		let nodes = || {
			[
				Node::new(7, 0, "root").expanded(),
				Node::new(8, 1, "sub").expanded(),
				Node::new(9, 2, "leaf"),
			]
		};
		let mut f = Form::new([Control::tree(1, nodes(), Some(9), 3).unwrap()]).unwrap();
		f.focus_on(1);
		f.expand(1, 8, false).unwrap();
		assert_eq!(f.candidate(1), Some(8));
		assert_eq!(f.selected(1), Some(9));
		f.replace_nodes(1, nodes()).unwrap();
		assert!(!f.nodes(1).unwrap()[1].open);
		f.key(Key::Move(Motion::Right), false, false);
		f.key(Key::Move(Motion::Right), false, false);
		assert_eq!(f.candidate(1), Some(9));
		f.key(Key::Move(Motion::Left), false, false);
		f.key(Key::Enter, false, false);
		assert_eq!(f.selected(1), Some(8));
		assert_eq!(f.replace_nodes(1, [Node::new(0, 1, "invalid")]), Err(DataError::BadDepth(0)));
		assert_eq!(f.nodes(1).unwrap().len(), 3);
	}
	#[cfg(feature = "forms")]
	#[test]
	fn batch_numbers_validate_before_commit() {
		let make = |id| Control::number(id, "%", Number::new(0, 100, 1, 50, Unit::new("%", 1, 0).unwrap()).unwrap());
		let mut f = Form::new([make(1), make(2)]).unwrap();
		for (id, draft) in [(1, "78"), (2, "-")] {
			let field = f.field_mut(id).unwrap();
			field.key(Key::SelectAll, false);
			field.insert(draft).unwrap();
		}
		assert!(!f.commit_numbers());
		assert_eq!(f.focus(), Some(2));
		assert_eq!(f.number(1).unwrap().value(), 50);
		f.cancel_number(2).unwrap();
		assert!(f.commit_numbers());
		assert_eq!(f.number(1).unwrap().value(), 78);
	}
	#[cfg(feature = "data")]
	#[test]
	fn application_version_order_and_progress() {
		// The application owns version precedence, including prereleases.
		const ORDER: [&str; 4] = ["1.9.0", "1.10.0", "2.0.0-rc.2", "2.0.0-rc.10"];
		let col = Column::new("Version", 128.).compare(|a, b| {
			let rank = |s: &str| ORDER.iter().position(|&v| v == s).unwrap();
			rank(a).cmp(&rank(b))
		});
		let rows = (0..1000).map(|i| Record::new(i, [ORDER[3 - i % 4], "pending"]));
		let mut f = Form::new([Control::table(1, [col, Column::new("State", 90.)], rows, Some(5), 6).unwrap()]).unwrap();
		f.focus_on(1);
		f.key(Key::Down, false, false);
		f.sort_table(
			1,
			&[Sort {
				column: 0,
				descending: false,
			}],
		)
		.unwrap();
		for i in (0..1000).rev() {
			f.set_cell(1, i, 1, "ready").unwrap();
		}
		for (block, version) in f.records(1).unwrap().chunks(250).zip(ORDER) {
			assert!(block.iter().all(|r| r.cells == [version, "ready"]));
		}
		assert_eq!((f.selected(1), f.candidate(1)), (Some(5), Some(6)));
	}
	#[cfg(all(feature = "forms", feature = "routing"))]
	#[test]
	fn slider_cancel_on_exit_ignores_late_release() {
		use unuit_ui::routing::Router;
		use winit::event::{DeviceId, ElementState, MouseButton, WindowEvent as E};
		let n = Number::new(0, 900, 1, 240, Unit::new("°", 10, 1).unwrap()).unwrap().slider();
		let mut f = Form::new([Control::number(1, "Angle", n)]).unwrap();
		let mut router = Router::<_, Plan>::default();
		let mut clip = Memory::default();
		router.paint(&mut f, area(0., 0., 500., 120.), &mut Trace::default()).unwrap();
		let b = f.number(1).unwrap().track().unwrap();
		let device_id = DeviceId::dummy();
		let mouse = |state| E::MouseInput {
			device_id,
			state,
			button: MouseButton::Left,
		};
		let mut dispatch = |f: &mut Form<_>, e: E| router.event(f, &e, 1., true, &mut clip).unwrap();
		dispatch(
			&mut f,
			E::CursorMoved {
				device_id,
				position: winit::dpi::PhysicalPosition::new((b.x + b.w / 2.) as f64, (b.y + 4.) as f64),
			},
		);
		dispatch(&mut f, mouse(ElementState::Pressed));
		assert_eq!(f.number(1).unwrap().change(), NumberChange::Sliding(450));
		let exit = dispatch(&mut f, E::CursorLeft { device_id });
		assert!(exit.redraw);
		assert_eq!(exit.outcome, Outcome::Changed(1));
		dispatch(&mut f, mouse(ElementState::Released));
		assert_eq!(f.number(1).unwrap().change(), NumberChange::Cancelled(240));
	}
	#[cfg(feature = "data")]
	fn sample_grid() -> Form<u32> {
		Form::new([Control::grid(
			1,
			[
				Column::new("Name", 180.).editable(|v| if v.trim().is_empty() { Err("required") } else { Ok(()) }),
				Column::new("Open", 100.).button(),
			],
			(0..1000).map(|i| Record::new(i, ["same", "run"])),
			Some(0),
			4,
			GridOptions {
				multiple: true,
				reorder: true,
				files: true,
			},
		)
		.unwrap()])
		.unwrap()
	}
	#[cfg(feature = "data")]
	#[test]
	fn grid_stable_ids_and_reorder() {
		let mut f = sample_grid();
		f.select_row(1, 2, false, false);
		f.select_row(1, 4, true, false);
		assert_eq!(f.marked(1).unwrap(), [2, 4]);
		f.key(Key::Down, true, false);
		assert_eq!(f.marked(1).unwrap(), [4, 5]);
		f.key(Key::Down, false, false);
		assert_eq!(f.candidate(1), Some(6));
		assert_eq!(f.selection_anchor(1), Some(4));
		assert_eq!(f.move_rows(1, 4, 8, true), Ok(true));
		assert_eq!(
			f.take_grid_event(1),
			Some(GridEvent::Moved {
				rows: vec![4, 5],
				target: 8,
				after: true
			})
		);
		assert_eq!(f.records(1).unwrap()[7].id, 4);
		f.sort_table(
			1,
			&[Sort {
				column: 0,
				descending: false,
			}],
		)
		.unwrap();
		assert_eq!(f.move_rows(1, 5, 2, true), Err(DataError::Unavailable));
		f.key(Key::SelectAll, false, false);
		assert_eq!(f.marked(1).unwrap().len(), 1000);
		f.replace_records(1, [Record::new(7, ["same", "run"])]).unwrap();
		assert_eq!(f.marked(1).unwrap(), [7]);
		f.replace_records(1, [Record::new(7, ["same", "run"]), Record::new(8, ["same", "run"])])
			.unwrap();
		assert_eq!(f.marked(1).unwrap(), [7]);
	}
	#[test]
	fn a_list_tells_choosing_from_deciding() {
		let mut f = Form::new([
			Control::list(
				1,
				[(10, "A"), (11, "B"), (12, "C")].map(|(id, label)| Choice::new(id, label)),
				Some(10),
				3,
			)
			.unwrap(),
			Control::text(2, Field::default()),
		])
		.unwrap();
		let hit = |row| Hit { id: 1, item: Some(row) };
		let decided = |row| Outcome::Decided { list: 1, row };
		assert_eq!(f.click(hit(11)), Outcome::Changed(1));
		assert_eq!(f.click(hit(11)), decided(11));
		assert_eq!(f.click(hit(11)), Outcome::Consumed, "a third click starts over");
		// Two clicks on different rows, or with another control between, decide nothing.
		assert_eq!(f.click(hit(12)), Outcome::Changed(1));
		f.focus_on(2);
		assert_eq!(f.click(hit(12)), Outcome::Consumed);

		assert_eq!(f.key(Key::Enter, false, false), decided(12));
		assert_eq!(f.key(Key::Enter, false, true), Outcome::Consumed, "a held key must not repeat it");
		assert_eq!(f.key(Key::Space, false, false), Outcome::Consumed);
		f.key(Key::Up, false, false);
		assert_eq!(f.key(Key::Enter, false, false), Outcome::Changed(1));
		assert_eq!(f.key(Key::Enter, false, false), decided(11));
	}
	#[cfg(feature = "data")]
	#[test]
	fn deciding_in_a_grid_keeps_the_marked_rows_and_leaves_cells_alone() {
		let mut f = Form::new([Control::grid(
			1,
			[Column::new("Name", 180.), Column::new("Open", 100.).button()],
			(0..4).map(|i| Record::new(i, ["same", "run"])),
			Some(0),
			4,
			GridOptions {
				multiple: true,
				..GridOptions::default()
			},
		)
		.unwrap()])
		.unwrap();
		f.focus_on(1);
		assert_eq!(f.key(Key::Enter, false, false), Outcome::Decided { list: 1, row: 0 });
		f.select_row(1, 2, true, false);
		assert_eq!(f.key(Key::Enter, false, false), Outcome::Decided { list: 1, row: 2 });
		assert_eq!(f.marked(1).unwrap(), [0, 2]);
		f.key(Key::Move(Motion::Right), false, false);
		assert_eq!(f.key(Key::Enter, false, false), Outcome::Activate(1));
		let hit = Hit { id: 1, item: Some(3) };
		assert_eq!(f.click(hit), Outcome::Changed(1));
		assert_eq!(f.click(hit), Outcome::Decided { list: 1, row: 3 });
	}
	#[cfg(feature = "data")]
	#[test]
	fn hidden_grid_action_and_manual_list() {
		let mut f = sample_grid();
		f.focus_on(1);
		f.key(Key::Move(Motion::Right), false, false);
		f.scroll_list(1, 12);
		assert_eq!(f.activate(1), Outcome::Consumed);
		assert_eq!(f.take_grid_event(1), None);
		assert_eq!(f.activate(1), Outcome::Activate(1));
		assert_eq!(f.take_grid_event(1), Some(GridEvent::Action(Cell { row: 0, column: 1 })));
		let mut f =
			Form::new([Control::reorder_list(7, [(21, "A".into()), (13, "B".into()), (42, "C".into())], Some(21), 3).unwrap()]).unwrap();
		f.select_row(7, 42, true, false);
		assert!(f.move_rows(7, 42, 13, false).unwrap());
		assert_eq!(f.records(7).unwrap().iter().map(|r| r.id).collect::<Vec<_>>(), [21, 42, 13]);
		assert_eq!(
			f.take_grid_event(7),
			Some(GridEvent::Moved {
				rows: vec![21, 42],
				target: 13,
				after: false
			})
		);
	}
	#[cfg(feature = "data")]
	#[test]
	fn cell_validation_and_races() {
		let mut f = sample_grid();
		let c = Cell { row: 10, column: 0 };
		f.begin_cell(1, c).unwrap();
		f.key(Key::Backspace, false, false);
		assert_eq!(f.commit_cell(1), Err(DataError::InvalidValue(10)));
		assert_eq!(f.cell_value(1, c), Ok("same"));
		f.field_mut(1).unwrap().insert("draft").unwrap();
		f.replace_records(1, (0..1000).rev().map(|i| Record::new(i, ["same", "run"])))
			.unwrap();
		assert_eq!(f.candidate(1), Some(10));
		assert_eq!(f.field(1).unwrap().value(), "draft");
		f.set_cell(1, 10, 0, "external").unwrap();
		assert_eq!(f.commit_cell(1), Err(DataError::Conflict(10)));
		f.key(Key::Escape, false, false);
		assert_eq!(f.cell_value(1, c), Ok("external"));
		f.begin_cell(1, c).unwrap();
		f.field_mut(1).unwrap().insert("new").unwrap();
		assert_eq!(f.key(Key::Enter, false, false), Outcome::Changed(1));
		assert_eq!(f.take_grid_event(1), Some(GridEvent::Edited(c)));
		assert_eq!(f.cell_value(1, c), Ok("new"));
		f.begin_cell(1, c).unwrap();
		f.replace_records(1, []).unwrap();
		assert_eq!(f.editing(1), None);
	}
	#[cfg(all(feature = "data", feature = "routing"))]
	#[test]
	fn grid_ime_drag_and_drops() {
		use unuit_ui::routing::Router;
		use winit::event::{DeviceId, ElementState, Ime, MouseButton, WindowEvent as E};
		let mut f = sample_grid();
		let mut r = Router::<_, Plan>::default();
		let mut clip = Memory::default();
		let b = area(0., 0., 340., 180.);
		let device_id = DeviceId::dummy();
		let mouse = |state| E::MouseInput {
			device_id,
			state,
			button: MouseButton::Left,
		};
		let pos = |x: f64, y: f64| E::CursorMoved {
			device_id,
			position: winit::dpi::PhysicalPosition::new(x * 1.5, y * 1.5),
		};
		let down = || mouse(ElementState::Pressed);
		let up = || mouse(ElementState::Released);
		macro_rules! route {
			($e:expr) => {
				r.event(&mut f, &$e, 1.5, true, &mut clip).unwrap().outcome
			};
		}
		macro_rules! paint_grid {
			() => {
				r.paint(&mut f, b, &mut Trace::default()).unwrap()
			};
		}
		paint_grid!();
		route!(pos(278., 87.));
		route!(down());
		f.replace_records(1, (0..1000).rev().map(|i| Record::new(i, ["same", "run"])))
			.unwrap();
		paint_grid!();
		assert_eq!(route!(up()), Outcome::Consumed);
		assert_eq!(f.take_grid_event(1), None);
		route!(down());
		assert_eq!(route!(up()), Outcome::Activate(1));
		let row = f.records(1).unwrap()[997].id;
		assert_eq!(f.take_grid_event(1), Some(GridEvent::Action(Cell { row, column: 1 })));
		assert_eq!(f.marked(1).unwrap(), [0]);
		f.disable_cell(1, Cell { row, column: 1 }, Some("offline".into())).unwrap();
		route!(down());
		assert_eq!(route!(up()), Outcome::Consumed);
		f.scroll_list(1, -1000);
		paint_grid!();
		route!(pos(13., 53.));
		route!(down());
		route!(pos(13., 178.));
		assert!(r.scroll_deadline().is_some());
		assert!(r.scroll_drag(&mut f, r.scroll_deadline().unwrap()));
		f.replace_records(1, (0..10).map(|i| Record::new(i, ["same", "run"]))).unwrap();
		paint_grid!();
		route!(up());
		assert!(f.take_grid_event(1).is_none());
		assert_eq!(r.scroll_deadline(), None);
		let p = std::path::PathBuf::from("candidate.exe");
		assert_eq!(route!(E::DroppedFile(p.clone())), Outcome::Changed(1));
		assert_eq!(f.take_grid_event(1), Some(GridEvent::File(p)));
		let c = Cell { row: 1, column: 0 };
		f.begin_cell(1, c).unwrap();
		paint_grid!();
		assert!(r.anchor(&f).is_some());
		route!(E::Ime(Ime::Preedit("試".into(), None)));
		assert_eq!(f.key(Key::Enter, false, false), Outcome::Consumed);
		route!(E::Ime(Ime::Commit("試".into())));
		assert_eq!(f.key(Key::Enter, false, false), Outcome::Consumed);
		assert_eq!(f.editing(1), Some(c));
		f.field_mut(1).unwrap().enter_released();
		f.key(Key::Enter, false, false);
		assert_eq!(f.cell_value(1, c), Ok("試"));
	}
	#[cfg(feature = "routing")]
	#[test]
	fn scoped_shortcuts_and_failed_registration() {
		use winit::{
			event::Modifiers,
			keyboard::{Key as W, KeyCode as C, ModifiersState as M, PhysicalKey},
		};
		let mut f = Form::new([Control::button(1), Control::button(2), Control::button(3)]).unwrap();
		let k = Chord::physical(C::KeyF, M::CONTROL);
		f.shortcut(1, None, Command::Focus, Some(k.clone())).unwrap();
		f.shortcut(2, Some(1), Command::Activate, None).unwrap();
		assert_eq!(
			f.assign(2, Some(k.clone()), |_, _| Ok::<_, ()>(())),
			Err(AssignError::Local(ShortcutError::Duplicate(1)))
		);
		let fresh = Chord::physical(C::Numpad2, M::SHIFT);
		assert_eq!(
			f.assign(1, Some(fresh.clone()), |old, new| {
				assert_eq!(old, Some(&k));
				assert_eq!(new, Some(&fresh));
				Err("busy")
			}),
			Err(AssignError::Host("busy"))
		);
		assert_eq!(f.binding(1), Some(&k));
		f.assign(1, None, |_, _| Ok::<_, ()>(())).unwrap();
		assert!(f.binding(1).is_none());
		f.assign(1, f.default_binding(1).cloned(), |_, _| Ok::<_, ()>(())).unwrap();
		let logical = W::Character("F".into());
		let physical = PhysicalKey::Code(C::KeyF);
		let mods = Modifiers::from(M::CONTROL);
		assert_eq!(f.lookup_shortcut(&logical, physical, mods), Ok(Some((1, Command::Focus))));
		f.shortcut(3, Some(2), Command::Activate, Some(Chord::logical(logical.clone(), M::CONTROL)))
			.unwrap();
		f.focus_on(2);
		assert_eq!(f.lookup_shortcut(&logical, physical, mods), Err(ShortcutError::Ambiguous));
		f.record_key(2, RecordMode::Physical).unwrap();
		assert_eq!(f.lookup_shortcut(&logical, physical, mods), Err(ShortcutError::Busy));
		f.set_active(false);
		assert_eq!(f.recording(), None);
		let sides = [true, false, false, true, false, false, false, false];
		let sided = Chord::physical_sided(C::Numpad2, sides);
		assert_eq!(sided.modifier_sides(), Some(sides));
		assert_eq!(sided.modifiers(), M::CONTROL | M::SHIFT);
		assert_ne!(sided.without_modifiers(), Chord::physical(C::Digit2, M::empty()));
	}
	#[cfg(feature = "routing")]
	#[test]
	fn help_does_not_steal_focus_or_erase_drafts() {
		use unuit_ui::routing::Router;
		use winit::event::{DeviceId, ElementState, MouseButton, WindowEvent as E};
		let mut f = Form::new([
			Input::new(1, "ID")
				.description("copy")
				.rule(|v| if v == "123" { Ok(()) } else { Err("digits") })
				.build(),
			Input::new(2, "name").build(),
		])
		.unwrap();
		f.help(1, "hint", "detail");
		f.help(2, "other", "second detail");
		f.field_mut(2).unwrap().insert("draft").unwrap();
		f.field_mut(1).unwrap().insert("bad").unwrap();
		assert!(!f.check());
		f.notice(Severity::Error, "fix");
		assert_eq!(f.focus(), Some(1));
		let before = f.target();
		let mut r = Router::<_, Plan>::default();
		let mut clip = Memory::default();
		let mut trace = Trace::default();
		let b = area(0., 0., 420., 400.);
		let h = r.paint(&mut f, b, &mut trace).unwrap();
		let device_id = DeviceId::dummy();
		let mouse = |state| E::MouseInput {
			device_id,
			state,
			button: MouseButton::Left,
		};
		let btn = f.help_button().unwrap();
		for e in [
			E::CursorMoved {
				device_id,
				position: winit::dpi::PhysicalPosition::new(btn.x as f64 + 4., btn.y as f64 + 3.),
			},
			mouse(ElementState::Pressed),
			mouse(ElementState::Released),
		] {
			r.event(&mut f, &e, 1., true, &mut clip).unwrap();
		}
		assert!(f.help_open());
		assert_eq!(f.target(), before);
		assert_eq!(r.paint(&mut f, b, &mut trace).unwrap(), h);
		for word in ["digits", "detail", "fix"] {
			assert!(trace.0.iter().any(|(s, _, _)| s == word), "{word}")
		}
		f.key(Key::SelectAll, false, false);
		f.field_mut(1).unwrap().insert("123").unwrap();
		assert!(f.check());
		assert_eq!(f.field(2).unwrap().value(), "draft");
		f.notice(Severity::Success, "ok");
		assert_eq!(f.current_notice(), Some((Severity::Success, "ok")));
		f.remove(1);
		assert!(!f.help_open());
	}
	#[cfg(all(feature = "data", feature = "forms", feature = "routing"))]
	#[test]
	fn grid_controls_do_not_act_on_replacement() {
		use unuit_ui::routing::Router;
		use winit::event::{DeviceId, ElementState, MouseButton, WindowEvent as E};
		let n = Number::new(0, 100, 1, 10, Unit::new("%", 1, 0).unwrap()).unwrap();
		let mut f = Form::new([Control::table(
			1,
			[
				Column::new("enable", 100.).checkbox(),
				Column::new("level", 250.).slider(n),
				Column::new("do", 150.).split_button(),
			],
			[Record::new(10, ["false", "10", "open"]), Record::new(20, ["true", "20", "open"])],
			Some(20),
			2,
		)
		.unwrap()])
		.unwrap();
		let mut r = Router::<_, Plan>::default();
		let mut clip = Memory::default();
		let mut trace = Trace::default();
		let b = area(0., 0., 508., 200.);
		r.paint(&mut f, b, &mut trace).unwrap();
		let device_id = DeviceId::dummy();
		let mouse = |state| E::MouseInput {
			device_id,
			state,
			button: MouseButton::Left,
		};
		let pos = |x: f64| E::CursorMoved {
			device_id,
			position: winit::dpi::PhysicalPosition::new(x * 1.5, 81.),
		};
		macro_rules! send {
			($e:expr) => {
				r.event(&mut f, &$e, 1.5, true, &mut clip).unwrap().outcome
			};
		}
		let down = || mouse(ElementState::Pressed);
		let up = || mouse(ElementState::Released);
		send!(pos(45.));
		send!(down());
		assert_eq!(send!(up()), Outcome::Changed(1));
		assert_eq!(f.selected(1), Some(20));
		assert_eq!(f.records(1).unwrap()[0].cells[0], "true");
		send!(pos(376.));
		send!(down());
		send!(pos(480.));
		send!(up());
		assert!(!matches!(f.take_grid_event(1), Some(GridEvent::Action(_) | GridEvent::Menu(_))));
		send!(down());
		send!(up());
		assert_eq!(f.take_grid_event(1), Some(GridEvent::Menu(Cell { row: 10, column: 2 })));
		send!(pos(140.));
		send!(down());
		send!(pos(187.));
		r.paint(&mut f, b, &mut trace).unwrap();
		assert_eq!(f.records(1).unwrap()[0].cells[1], "10");
		send!(up());
		assert_eq!(f.records(1).unwrap()[0].cells[1], "50");
		send!(down());
		f.set_cell(1, 10, 1, "88").unwrap();
		send!(up());
		assert_eq!(f.records(1).unwrap()[0].cells[1], "88");
		send!(down());
		send!(pos(200.));
		send!(E::CursorLeft { device_id });
		send!(up());
		assert_eq!(f.records(1).unwrap()[0].cells[1], "88");
		f.begin_cell(1, Cell { row: 10, column: 1 }).unwrap();
		f.field_mut(1).unwrap().insert("101").unwrap();
		assert_eq!(f.commit_cell(1), Err(DataError::InvalidValue(10)));
	}
	fn paint(form: &mut Form<u8>, style: Style) -> (Trace, Placement<u8, Plan>) {
		let mut frame = Trace::default();
		let mut place = None;
		form.paint(area(10., 10., 280., 100.), style, &mut frame, |p| place = Some(p))
			.unwrap();
		(frame, place.unwrap())
	}
	#[test]
	fn captions_errors_and_stale_hits() {
		let mut form = Form::declare([Input::new(7, "Name")
			.description("Description")
			.required("Missing")
			.placeholder("Example")])
		.unwrap();
		let s = Style::default();
		let (before, p) = paint(&mut form, s);
		for text in ["Name", "Description", "Example"] {
			assert!(before.0.iter().any(|v| v.0 == text));
		}
		assert!(!form.check());
		let (after, q) = paint(&mut form, s);
		assert_eq!(p.bounds, q.bounds);
		assert!(after.0.iter().any(|v| v.0 == "Missing" && v.1 == s.colors.error));
		assert!(!after.0.iter().any(|v| v.0 == "Description"));
		form.field_mut(7).unwrap().commit("abc").unwrap();
		assert_eq!(p.point(&mut form, p.viewport.x, false), Err(Error::InvalidBoundary));
		let (_, p) = paint(&mut form, s);
		p.point(&mut form, p.viewport.x + 8., false).unwrap();
		p.point(&mut form, p.viewport.x + 24., true).unwrap();
		assert_eq!(form.field(7).unwrap().selected(), "bc");
		let (selected, _) = paint(&mut form, s);
		assert!(selected.0.windows(2).any(|w| w[0].1 == s.colors.selection && w[1].0 == "abc"));
		form.set_enabled(7, false);
		assert!(p.point(&mut form, 0., false).is_err());
		let (_, disabled) = paint(&mut form, s);
		assert!(!disabled.hit(disabled.viewport.x, disabled.viewport.y));
	}
	#[test]
	fn compound_hits_and_mixed_layout() {
		let [a, b] = Control::compound(Action::new(1, "Run").height(35.).primary(), Action::new(2, "Assign").height(28.));
		let mut f = Form::new([
			a,
			b,
			Input::new(3, "Name").required("Missing").build(),
			Control::radio(4, [Choice::new(6, "A"), Choice::new(7, "B")], Some(6)).unwrap(),
			Control::checkbox(5, "Start", true),
		])
		.unwrap();
		let mut style = PanelStyle::default();
		let mut items = Vec::new();
		let mut trace = Trace::default();
		assert!(f.paint_all(area(0., 0., 230., 150.), style, &mut trace, |_| panic!()).is_err());
		assert!(trace.0.is_empty());
		let h = f.paint_all(area(0., 0., 230., 300.), style, &mut trace, |p| items.push(p)).unwrap();
		assert_eq!(h, 287.);
		assert_eq!(items.len(), 6);
		let hit = |y| items.iter().find_map(|p| p.hit(20., y));
		assert_eq!(hit(35.).unwrap().id, 2);
		assert!(hit(63.).is_none());
		style.press(hit(34.));
		assert_eq!(style.release(&mut f, hit(35.)), Outcome::Consumed);
		style.press(hit(35.));
		style.cancel();
		assert_eq!(style.release(&mut f, hit(35.)), Outcome::Consumed);
		f.set_enabled(1, false);
		style.press(hit(10.));
		assert_eq!(style.release(&mut f, hit(10.)), Outcome::Consumed);
		assert_eq!(f.tab(false), Outcome::Focus(Some(2)));
		assert_eq!(f.key(Key::Space, false, false), Outcome::Activate(2));
		assert!(!f.check());
		assert_eq!(f.focus(), Some(3));
		assert_eq!(f.tab(false), Outcome::Focus(Some(4)));
		f.key(Key::Down, false, false);
		assert_eq!(f.key(Key::Space, false, false), Outcome::Changed(4));
		assert_eq!(f.selected(4), Some(7));
		assert_eq!(f.tab(false), Outcome::Focus(Some(5)));
		assert_eq!(f.click(hit(172.).unwrap()), Outcome::Changed(4));
		assert_eq!(f.selected(4), Some(6));
	}
	#[test]
	fn feedback_never_draws_a_partial_line() {
		let mut f =
			Form::declare([Input::new(1, "Name").description("a very long sentence with more words than fit on the first line")]).unwrap();
		let (trace, _) = paint(&mut f, Style::default());
		assert!(trace.0.iter().any(|v| v.0.ends_with('…')));
	}
	#[test]
	fn compact_composition_and_scroll() {
		let mut f = Form::declare([Input::new(1, "Find").description("Hint")]).unwrap();
		let s = Style {
			rows: Rows {
				trailing: 32.,
				..Rows::compact(0.)
			},
			show_caret: false,
			..Default::default()
		};
		f.focus_on(1);
		f.field_mut(1).unwrap().commit(&"x".repeat(60)).unwrap();
		let (_, p) = paint(&mut f, s);
		assert!(p.scroll > 0.);
		p.point(&mut f, p.anchor, false).unwrap();
		assert_eq!(f.field(1).unwrap().selection(), Selection::at(60));
		assert!(!p.hit(p.bounds.action.x + 1., p.viewport.y));
		f.field_mut(1).unwrap().preedit("漢字", None).unwrap();
		let (frame, q) = paint(&mut f, s);
		assert!(q.anchor > q.viewport.x && q.anchor <= q.viewport.right());
		assert!(frame.0.iter().all(|v| v.0 != "Hint" && v.0 != "Find"));
		let last = frame.0.last().unwrap();
		assert_eq!((last.1, last.2.h), (s.colors.focus, 1.));
		assert_eq!(q.point(&mut f, q.anchor, false), Err(Error::Composing));
		assert!(
			f.paint(
				area(0., 0., 280., 100.),
				Style {
					inset_right: f32::NAN,
					..s
				},
				&mut Trace::default(),
				|_| panic!()
			)
			.is_err()
		);
	}
}

#[cfg(feature = "forms")]
#[test]
fn candidate_selection_and_action_are_distinct() {
	let a = || Choice::new(1, "A");
	let b = || Choice::new(2, "B");
	let c = || Choice::new(3, "C");
	let mut f = Form::new([
		Control::list(10, [a(), b().disabled(), c()], Some(1), 2).unwrap(),
		Control::checkbox(11, "Restart", false),
		Action::new(12, "Apply").build(),
	])
	.unwrap();
	assert_eq!(f.tab(false), Outcome::Focus(Some(10)));
	f.key(Key::Down, false, true);
	assert_eq!(f.candidate(10), Some(3));
	assert_eq!(f.selected(10), Some(1));
	f.set_active(false);
	assert_eq!(f.key(Key::Enter, false, false), Outcome::Consumed);
	f.set_active(true);
	assert_eq!(f.candidate(10), Some(3));
	f.replace_choices(10, [c(), b(), a()]).unwrap();
	assert_eq!(f.candidate(10), Some(3));
	assert_eq!(f.key(Key::Enter, false, true), Outcome::Consumed);
	f.key(Key::Escape, false, false);
	assert_eq!(f.candidate(10), Some(1));
	f.key(Key::Move(Motion::Home), false, false);
	assert_eq!(f.key(Key::Enter, false, false), Outcome::Changed(10));
	assert_eq!(f.selected(10), Some(3));
	assert_eq!(f.replace_choices(10, [a(), a()]), Err(ChoiceError::Duplicate(1)));
	assert_eq!(f.selected(10), Some(3));
	f.replace_choices(10, [a(), b()]).unwrap();
	assert_eq!(f.selected(10), None);
	assert_eq!(f.click(Hit { id: 10, item: Some(3) }), Outcome::Consumed);
	f.replace_choices(10, [a().disabled()]).unwrap();
	assert_eq!(f.focus(), None);
	assert_eq!(f.tab(false), Outcome::Focus(Some(11)));
	assert_eq!(f.key(Key::Space, false, false), Outcome::Toggled(11, true));
	assert_eq!(f.key(Key::Space, false, true), Outcome::Consumed);
	assert_eq!(f.checked(11), Some(true));
	f.tab(false);
	assert_eq!(f.key(Key::Enter, false, false), Outcome::Activate(12));
	assert_eq!(f.key(Key::Enter, false, true), Outcome::Consumed);
}
#[cfg(feature = "forms")]
#[test]
fn hidden_candidate_cannot_commit() {
	let mut f = Form::new([Control::list(0, (1..=20).map(|i| Choice::new(i, i.to_string())), None, 3).unwrap()]).unwrap();
	f.focus_on(0);
	assert!(f.scroll_list(0, isize::MAX));
	assert_eq!(f.key(Key::Space, false, false), Outcome::Consumed);
	assert_eq!(f.selected(0), None);
	assert!(matches!(f.describe(0),Some(Description::Group{visible,..}) if visible==(0..3)));
	assert_eq!(f.key(Key::Space, false, false), Outcome::Changed(0));
	assert_eq!(f.selected(0), Some(1));
}

#[cfg(feature = "forms")]
#[test]
fn command_identity_and_revalidation() {
	use commands::*;
	let open = || Entry::new(1, "開く", ("studio", 22)).aliases("Live 配信");
	assert!(matches!(Catalog::new([open(), open()]), Err(1)));
	let mut c = Catalog::new([open(), Entry::new(2, "開く", ("studio", 23))]).unwrap();
	assert_eq!(c.search("配信 LIVE 開").map(|e| e.id).collect::<Vec<_>>(), [1]);
	assert_eq!(c.resolve(1, |a| a.1 == 23), Err(Blocked::Stale));
	assert_eq!(c.resolve(2, |a| a.1 == 23), Ok(&("studio", 23)));
	c.set(2, State::Running("busy".into()), None);
	assert_eq!(c.resolve(2, |_| true), Err(Blocked::Unavailable("busy")));
}
#[cfg(feature = "routing")]
#[test]
fn command_binding_conflict_rolls_back_and_running_disables() {
	use commands::*;
	use winit::keyboard::{KeyCode, ModifiersState};
	let key = Chord::physical(KeyCode::F7, ModifiersState::empty());
	let mut c = Catalog::new([
		Entry::new(1, "mute", ()).shortcut(key.clone()),
		Entry::new(2, "play", ()).shortcut(key),
	])
	.unwrap();
	let mut f = Form::new([]).unwrap();
	c.get(1).unwrap().install(&mut f).unwrap();
	assert_eq!(c.get(2).unwrap().install(&mut f), Err(ShortcutError::Duplicate(1)));
	assert!(f.describe(2).is_none());
	assert_eq!(f.activate(1), Outcome::Activate(1));
	c.set(1, State::Running("busy".into()), None);
	c.sync(&mut f);
	assert_eq!(f.activate(1), Outcome::Consumed);
	assert_eq!(f.help_for(1).unwrap().summary, "busy");
	c.set(1, State::Ready, Some(true));
	c.sync(&mut f);
	assert_eq!(f.help_for(1).unwrap().summary, "mute");
	assert!(matches!(f.describe(1),Some(Description::Action{label,..}) if label.contains("F7")&&label.contains('✓')));
}
#[cfg(feature = "routing")]
#[test]
fn palette_keeps_target_or_disarms_after_live_refresh() {
	use commands::*;
	use winit::keyboard::NamedKey;
	let root = Form::new([]).unwrap();
	let create = |id| Entry::new(id, "Open", id);
	let mut c = Catalog::new([create(1), create(2)]).unwrap();
	let (mut p, mut d) = palette::Palette::open(&c, &root, "Search", Input::new(10, "Query"), 11, Action::new(12, "Run")).unwrap();
	let f = &mut d.form;
	assert!(p.navigate(f, NamedKey::ArrowDown));
	c = Catalog::new([create(2), create(1)]).unwrap();
	p.refresh(&c, &root, f);
	assert_eq!(p.input(&c, &root, f, Outcome::Submit(10)), Ok(Some(2)));
	c = Catalog::new([Entry::new(2, "Open", 3), create(1)]).unwrap();
	assert_eq!(p.input(&c, &root, f, Outcome::Submit(10)), Err(Blocked::Stale));
	for _ in 0..2 {
		p.refresh(&c, &root, f);
		assert_eq!(p.input(&c, &root, f, Outcome::Submit(10)), Ok(None));
	}
	assert!(p.navigate(f, NamedKey::ArrowDown));
	c = Catalog::new([create(1)]).unwrap();
	p.refresh(&c, &root, f);
	assert!(!f.enabled(12));
	let out = f.click(Hit { id: 11, item: Some(1) });
	assert_eq!(p.input(&c, &root, f, out), Ok(None));
	assert_eq!(p.input(&c, &root, f, Outcome::Activate(12)), Ok(Some(1)));
	f.focus_on(10);
	f.field_mut(10).unwrap().preedit("変換", None).unwrap();
	assert_eq!(p.input(&c, &root, f, Outcome::Submit(10)), Ok(None));
	f.field_mut(10).unwrap().commit("対象なし").unwrap();
	assert_eq!(f.key(Key::Enter, false, false), Outcome::Consumed);
	p.input(&c, &root, f, Outcome::Changed(10)).unwrap();
	assert!(!f.enabled(12));
}
#[cfg(feature = "routing")]
#[test]
fn settings_keep_failed_drafts_and_skip_inherited_values() {
	use settings::*;
	let (s, mut d) = Settings::dialog(
		0,
		"Options",
		[
			Setting::new(Control::checkbox(1, "override", true), Apply::Live),
			Setting::new(Input::new(2, "Name").required("required").build(), Apply::Restart).when(1, true),
		],
		Action::new(3, "Save"),
		Action::new(4, "Back"),
	)
	.unwrap();
	let f = &mut d.form;
	assert_eq!(s.input(f, Outcome::Activate(3)), Change::Invalid);
	assert_eq!(f.focus(), Some(2));
	f.field_mut(2).unwrap().insert("draft").unwrap();
	assert_eq!(s.input(f, Outcome::Activate(3)), Change::Save);
	s.failed(f, Some(2), "offline");
	assert_eq!(f.field(2).unwrap().issue(), Some("offline"));
	let change = f.activate(1);
	assert_eq!(s.input(f, change), Change::Edited(1, Apply::Live));
	assert!(!f.enabled(2));
	assert_eq!(s.input(f, Outcome::Activate(3)), Change::Save);
	let change = f.activate(1);
	s.input(f, change);
	assert_eq!(f.field(2).unwrap().value(), "draft");
	assert_eq!(s.input(f, Outcome::Activate(4)), Change::Cancel);
}

#[cfg(feature = "secret")]
#[test]
fn replacement_only_never_enters_public_editor_or_clipboard() {
	let mut f = Form::new([Control::secret(1, "Credential", "")]).unwrap();
	f.focus_on(1);
	#[cfg(feature = "routing")]
	for op in [Intent::Undo, Intent::Redo, Intent::Invoke(1)] {
		assert_eq!(f.intent(op), Outcome::Consumed);
	}
	let mut clip = Memory {
		value: "a仮🌙".into(),
		..Default::default()
	};
	let s = f.field_mut(1).unwrap();
	assert_eq!(s.secret_edit(), Some(SecretEdit::Keep));
	assert_eq!(s.transfer(Transfer::Paste, &mut clip), Ok(Reply::Changed));
	assert_eq!(s.value(), "***");
	assert_eq!(s.display().text, "***");
	s.key(Key::SelectAll, false);
	for op in [Transfer::Copy, Transfer::Cut] {
		assert_eq!(s.transfer(op, &mut clip), Ok(Reply::Consumed))
	}
	assert_eq!(clip.calls, 1);
	assert_eq!(s.insert("x\ny"), Err(Error::NotSingleLine));
	assert_eq!(s.insert("xyz"), Ok(Reply::Changed));
	assert_eq!(s.value(), "***");
	s.select(Selection::at(2)).unwrap();
	s.key(Key::Backspace, false);
	s.insert("青").unwrap();
	assert_eq!(s.with_replacement(|v| v == "x青z"), Some(true));
	assert_eq!(s.undo(), Reply::Consumed);
	assert!(!s.can_redo());
	s.preedit("no", None).unwrap();
	s.commit("no").unwrap();
	assert_eq!(s.with_replacement(|v| v == "x青z"), Some(true));
	s.clear();
	assert_eq!(s.secret_edit(), Some(SecretEdit::Keep));
	s.delete_secret();
	assert_eq!(s.secret_edit(), Some(SecretEdit::Delete));
	assert!(s.with_replacement(|_| ()).is_none());
	s.discard_secret();
	assert_eq!(s.secret_edit(), Some(SecretEdit::Keep));
}
#[cfg(all(feature = "secret", feature = "routing"))]
#[test]
fn credential_focus_blocks_ime_and_key_capture() {
	use winit::keyboard::{Key as W, KeyCode, NamedKey, PhysicalKey};
	let mut f = Form::new([
		Control::secret(1, "Token", ""),
		Input::new(2, "Name").build(),
		Action::new(3, "Go").build(),
	])
	.unwrap();
	f.shortcut(3, None, Command::Activate, Some(Chord::physical(KeyCode::F7, Default::default())))
		.unwrap();
	let mut ime = FormIme::default();
	let mut calls = Vec::new();
	for id in [2, 1] {
		f.focus_on(id);
		ime.sync(&f, |v| calls.push(v))
	}
	assert_eq!(calls, [true, false]);
	assert_eq!(f.record_key(3, RecordMode::Physical), Err(ShortcutError::Busy));
	assert_eq!(
		f.lookup_shortcut(&W::Named(NamedKey::F7), PhysicalKey::Code(KeyCode::F7), Default::default()),
		Err(ShortcutError::Busy)
	);
}
#[cfg(feature = "routing")]
#[test]
fn batched_binding_replacement_does_not_lose_old_registration() {
	use commands::{Catalog, Entry};
	use keymap::{Collision, Failure as MapFailure, Keymap};
	use winit::keyboard::{KeyCode, ModifiersState as M};
	let key = Chord::physical(KeyCode::F7, M::empty());
	let mut f = Form::new([Control::button(1), Control::button(2), Control::button(3)]).unwrap();
	for id in [1, 2] {
		f.shortcut(id, Some(id), Command::Activate, Some(key.clone())).unwrap();
	}
	f.shortcut(3, None, Command::Activate, None).unwrap();
	let c = Catalog::new([Entry::new(3, "Global", ())]).unwrap();
	let mut map = Keymap::new(&f, &c, |id| id.to_string());
	assert_eq!(map.choices().count(), 3);
	assert_eq!(
		map.conflicts(3, &Chord::physical(KeyCode::F7, M::CONTROL)).unwrap(),
		[(1, Collision::SameKey), (2, Collision::SameKey)]
	);
	assert_eq!(map.stage(3, Some(key.clone()), &[1]), Err(ShortcutError::Duplicate(2)));
	map.load(3, Some(key.clone())).unwrap();
	assert!(matches!(
		map.apply(&mut f, |_| Ok::<_, ()>(())),
		Err(MapFailure::Local(ShortcutError::Duplicate(_)))
	));
	map.cancel();
	assert_eq!(map.rows()[2].draft, None);
	map.stage(3, Some(key.clone()), &[1, 2]).unwrap();
	assert_eq!(map.apply(&mut f, |_| Err("busy")), Err(MapFailure::Host("busy")));
	assert_eq!(f.binding(1), Some(&key));
	assert_eq!(f.binding(3), None);
	map.apply(&mut f, |_| Ok::<_, ()>(())).unwrap();
	assert_eq!(f.binding(1), None);
	assert_eq!(f.binding(2), None);
	assert_eq!(f.binding(3), Some(&key));
	f.assign(3, None, |_, _| Ok::<_, ()>(())).unwrap();
	assert_eq!(map.apply(&mut f, |_| Ok::<_, ()>(())), Err(MapFailure::Stale));
}
#[cfg(feature = "workspace")]
#[test]
fn pages_keep_drafts_and_distinguish_equal_overrides() {
	use settings::{Apply, Setting};
	use studio::*;
	let item = |c, name| Item::new(Setting::new(c, Apply::Save), name);
	let Screen {
		mut studio,
		mut root,
		workspace,
	} = Studio::generate(
		[
			(
				10,
				"Global",
				"Audio",
				item(Control::checkbox(1, "Sound", false), "Sound").layers(Value::Toggle(false), Some(Value::Toggle(true)), true),
			),
			(
				20,
				"Devices",
				"Source",
				item(Input::new(2, "Name").description("Channel").required("required").build(), "Name").aliases("監視対象 VC"),
			),
			(
				10,
				"Global",
				"Audio",
				Item::new(Setting::new(Input::new(3, "Child").build(), Apply::Save).when(1, true), "Child"),
			),
		],
		Action::new(98, "Save"),
		Action::new(99, "Cancel"),
	)
	.unwrap();
	let mut h = dialog::DialogHost::<u32, Plan>::default();
	h.install(workspace);
	assert_eq!(studio.catalog().search("vc CHANNEL").next().unwrap().id, 2);
	let w = h.workspace_mut().unwrap();
	assert_eq!(root.checked(1), Some(true));
	studio.pin(1).unwrap();
	let diffs = studio.changes(&root, w).unwrap();
	assert_eq!(diffs[0].saved, None);
	assert_eq!(diffs[0].source, Source::Explicit);
	studio.parent(&mut root, w, 1, Some(Value::Toggle(false))).unwrap();
	assert_eq!(root.checked(1), Some(true));
	studio.reset(&mut root, w, 1, Reset::Inherit).unwrap();
	assert_eq!(root.checked(1), Some(false));
	assert!(studio.changes(&root, w).unwrap().is_empty());
	studio.reset(&mut root, w, 1, Reset::Default).unwrap();
	assert_eq!(studio.changes(&root, w).unwrap().len(), 1);
	assert_eq!(studio.validate(&mut root, &mut h), Err(Problem::Invalid(2)));
	root.field_mut(2).unwrap().insert("draft").unwrap();
	assert_eq!(studio.jump(&mut root, &mut h, 3), Ok(Some(1)));
	assert_eq!(root.focus(), Some(1));
	assert_eq!(studio.jump(&mut root, &mut h, 2), Ok(None));
	assert_eq!(root.field(2).unwrap().value(), "draft");
	let w = h.workspace_mut().unwrap();
	studio.cancel(&mut root, w).unwrap();
	assert_eq!(root.field(2).unwrap().value(), "");
	assert!(studio.changes(&root, w).unwrap().is_empty());
}
#[cfg(all(feature = "workspace", feature = "secret"))]
#[test]
fn credentials_are_redacted_and_stale_ack_cannot_erase_a_new_replacement() {
	use settings::{Apply, Setting};
	use studio::*;
	let Screen {
		mut studio,
		mut root,
		mut workspace,
	} = Studio::build(
		[Page::new(
			10,
			"Provider",
			"Bot",
			[Item::new(Setting::new(Control::secret(1, "Token", ""), Apply::Save), "Token")],
		)],
		Action::new(98, "save"),
		Action::new(99, "cancel"),
	)
	.unwrap();
	root.field_mut(1).unwrap().insert("fiction").unwrap();
	let snapshot = studio.changes(&root, &workspace).unwrap();
	assert!(!format!("{snapshot:?}").contains("fiction"));
	assert_eq!(studio.catalog().search("fiction").count(), 0);
	let f = root.field_mut(1).unwrap();
	f.key(Key::SelectAll, false);
	f.insert("another").unwrap();
	assert_eq!(studio.accept(&mut root, &mut workspace, &snapshot), Err(Problem::Busy));
	let snapshot = studio.changes(&root, &workspace).unwrap();
	studio.accept(&mut root, &mut workspace, &snapshot).unwrap();
	assert_eq!(root.field(1).unwrap().secret_edit(), Some(SecretEdit::Keep));
	assert!(studio.changes(&root, &workspace).unwrap().is_empty());
}

#[cfg(feature = "workspace")]
#[test]
fn cancel_does_not_partially_revert_after_choice_disappears() {
	use settings::{Apply, Setting};
	use studio::*;
	let Screen {
		mut studio,
		mut root,
		mut workspace,
	} = Studio::build(
		[Page::new(
			10,
			"A",
			"B",
			[
				Item::new(Setting::new(Input::new(1, "Name").build(), Apply::Save), "Name"),
				Item::new(
					Setting::new(Control::list(2, [Choice::new(3, "Old")], Some(3), 2).unwrap(), Apply::Save),
					"Target",
				),
			],
		)],
		Action::new(98, "Save"),
		Action::new(99, "Back"),
	)
	.unwrap();
	root.field_mut(1).unwrap().insert("unsaved").unwrap();
	root.replace_choices(2, [Choice::new(4, "New")]).unwrap();
	assert_eq!(studio.cancel(&mut root, &mut workspace), Err(Problem::Invalid(2)));
	assert_eq!(root.field(1).unwrap().value(), "unsaved");
}

#[cfg(feature = "forms")]
#[test]
fn validation_preserves_pane_and_ime() -> Result<(), unuit_ui::BuildError<u32>> {
	use unuit_ui::{BuildError, Choice, Control, Form, Input, Validation::*};
	let mut f = Form::build([
		Input::new(1, "Name").build(),
		Input::new(2, "Title").required("Required").build(),
		Control::radio(3, [Choice::new(4, "A")], Some(4))?,
	])?;
	assert!(matches!(
		Form::build([Control::button(1), Control::button(1)]),
		Err(BuildError::DuplicateControl(1))
	));
	assert!(f.focus_on(1));
	f.set_active(false);
	assert_eq!(f.check_values(), Invalid(2));
	assert_eq!(f.active_focus(), None);
	assert_eq!(f.focus(), Some(1));
	f.field_mut(2).unwrap().commit("名").unwrap();
	assert_eq!(f.check_values(), Valid);
	assert!(!f.check());
	f.set_active(true);
	f.field_mut(1).unwrap().preedit("変換", None).unwrap();
	assert_eq!(f.validate_values::<&str>(|_, _| panic!()), Composing(1));
	assert_eq!(f.check_values(), Composing(1));
	assert!(f.composing());
	f.field_mut(1).unwrap().commit("確定").unwrap();
	assert_eq!(f.validate_values(|id, _| if id == 2 { Err("Invalid") } else { Ok(()) }), Invalid(2));
	assert_eq!(f.focus(), Some(1));
	assert_eq!(f.focus_invalid(), Some(2));
	assert_eq!(f.focus(), Some(2));
	Ok(())
}
