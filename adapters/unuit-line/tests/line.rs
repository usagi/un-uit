use unuit_line::*;

#[test]
fn stops_and_scroll() {
	for z in [1., 1.25, 1.5, 1.75, 2.] {
		let s = "aか\u{3099}👩‍💻🇯🇵!";
		let plan = Plan::new(s, Mode::Natural, |g| if g.is_ascii() { z } else { 2. * z }).unwrap();
		let l = plan.lines().next().unwrap();
		assert_eq!(l.cells().count(), 5);
		for (range, x) in l.cells() {
			assert_eq!(l.hit(x), range.start);
			assert_eq!(l.x(range.start), Some(x))
		}
		assert_eq!(l.hit(-1.), 0);
		assert_eq!(l.hit(999.), s.len());
		assert_eq!(l.x(4), None);
		assert_eq!(l.reveal(s.len(), 0., 3. * z), Ok(5. * z));
		assert_eq!(l.reveal(0, 5. * z, 3. * z), Ok(0.));
		assert!(l.reveal(4, 0., 2.).is_err());
	}
	let empty = Plan::new("", Mode::Natural, |_| unreachable!()).unwrap();
	assert_eq!(empty.lines().next().unwrap().hit(15.), 0);
}
#[test]
fn truncation() {
	let s = "A👩‍💻xyz🇯🇵!";
	for (mode, display) in [(Mode::End(3.), "A👩‍💻…"), (Mode::Middle(5.), "A👩‍💻…🇯🇵!")] {
		let p = Plan::new(s, mode, |_| 1.).unwrap();
		assert_eq!(p.display(), display);
		assert_eq!(p.original(), s);
		assert!(p.elided());
	}
	assert!(matches!(Plan::new(s, Mode::Middle(0.5), |_| 1.), Err(Error::TooNarrow)));
	for w in [-1., f32::NAN, f32::INFINITY] {
		assert!(Plan::new(s, Mode::Natural, |_| w).is_err());
		assert!(Plan::new(s, Mode::End(w), |_| 1.).is_err());
	}
}
#[cfg(feature = "wrap")]
#[test]
fn wrap_preserves_source() {
	for s in [
		"A:/日本語/Preview-02/TOOLS",
		"詳細「試験版」を選択。",
		"a  bb ccccccccccccccc",
		"a👩‍💻🇯🇵",
	] {
		for w in 2..=24 {
			let p = Plan::new(s, Mode::Wrap(w as f32), |g| if g.is_ascii() { 1. } else { 2. }).unwrap();
			let mut offset = 0;
			for l in p.lines() {
				assert!(l.width() <= w as f32);
				assert_eq!(l.bytes().start, offset);
				offset = l.bytes().end;
				assert!(s.is_char_boundary(offset));
			}
			assert_eq!(offset, s.len());
		}
	}
}
#[cfg(feature = "wrap")]
#[test]
fn wrapped_text_ends_in_an_ellipsis_only_when_lines_are_missing() {
	let text = "one two three four five";
	let plan = |lines| Plan::wrapped(text, 9., lines, |_| 1.).unwrap();
	let shown = |p: &Plan| p.lines().map(|l| p.display()[l.bytes()].to_string()).collect::<Vec<_>>();
	let all = shown(&plan(9));
	assert_eq!(all.concat(), text);
	assert!(!plan(all.len()).elided());
	let two = plan(2);
	assert_eq!(shown(&two), [all[0].clone(), "three fo…".into()]);
	assert!(two.elided() && two.original() == text);
	assert_eq!(shown(&plan(1)), ["one two …"]);
	assert!(Plan::wrapped(text, 9., 0, |_| 1.).is_err());
}

#[cfg(feature = "edit")]
mod editing {
	use super::*;
	use Key::*;
	use Reply::*;
	#[test]
	fn composition() {
		let mut e = Editor::new("ABC".into()).unwrap();
		e.select(Selection { anchor: 2, caret: 1 }).unwrap();
		e.preedit("はいしん", Some(Selection::at(12))).unwrap();
		assert_eq!(e.display().text, "AはいしんC");
		assert_eq!(e.display().selection, Some(Selection::at(13)));
		assert_eq!(e.display().composing, Some(1..13));
		for k in [Up, Down, Escape, Space, Enter, Backspace, Delete, SelectAll, Move(Motion::Left)] {
			assert_eq!(e.key(k, false), Consumed);
		}
		assert_eq!(e.insert("X"), Err(Error::Composing));
		assert_eq!(e.preedit("配", Some(Selection::at(1))), Err(Error::InvalidBoundary));
		e.preedit("配信", None).unwrap();
		assert_eq!(e.display().selection, None);
		e.cancel();
		assert_eq!(e.value(), "ABC");
		assert_eq!(e.selected(), "B");
		e.preedit("配信", None).unwrap();
		e.preedit("", None).unwrap();
		assert_eq!(e.commit("配信"), Ok(Changed));
		assert_eq!(e.value(), "A配信C");
		assert_eq!(e.key(Enter, false), Consumed);
		assert_eq!(e.key(Enter, false), Consumed);
		e.enter_released();
		assert_eq!(e.key(Enter, false), Submit);
		assert_eq!(e.key(Up, false), Forward);
	}
	#[test]
	fn selection_paste_and_boundaries() {
		let mut e = Editor::default();
		let path = r"D:\配信環境\My Apps\TOOLS";
		assert_eq!(e.insert(path), Ok(Changed));
		e.select(Selection { anchor: 15, caret: 3 }).unwrap();
		assert_eq!(e.selected(), "配信環境");
		assert_eq!(e.insert("bad\ninput"), Err(Error::NotSingleLine));
		assert_eq!(e.value(), path);
		e.commit("視線入力").unwrap();
		assert_eq!(e.value(), r"D:\視線入力\My Apps\TOOLS");
		e.key(SelectAll, false);
		e.insert("か\u{3099}👩‍💻🇯🇵e\u{301}").unwrap();
		assert!(e.select(Selection::at(3)).is_err());
		e.key(Backspace, false);
		e.key(Move(Motion::Left), true);
		assert_eq!(e.selected(), "🇯🇵");
		e.key(Delete, false);
		e.key(Move(Motion::Home), false);
		e.key(Delete, false);
		assert_eq!(e.value(), "👩‍💻");
		e.key(Move(Motion::End), true);
		assert_eq!(e.selected(), "👩‍💻");
		e.key(Backspace, false);
		assert_eq!(e.value(), "");
		e.insert("👩💻").unwrap();
		e.select(Selection::at(4)).unwrap();
		e.insert("\u{200d}").unwrap();
		assert_eq!(e.selection(), Selection::at(e.value().len()));
	}
}
