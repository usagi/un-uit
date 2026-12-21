//! This view uses the public reference colors only. No assets or external services.
use unuit::{
	layout::Track,
	theme::builtin,
	widgets::{Paint, TextRole},
};
use unuit_desktop::{Ui, View};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Key {
	Dark,
	Light,
	Reset,
}

#[derive(Default)]
struct Settings {
	light: bool,
}
impl View for Settings {
	type Id = Key;
	fn view(&self, ui: &mut Ui<Key>) {
		let s = if self.light { builtin::LIGHT } else { builtin::DARK };
		ui.paint(Paint::Fill(ui.bounds, 0., s.surface));
		ui.bounds = ui.bounds.inset(24., 18.);
		let _ = ui.column(16., [Track::fixed(40.), Track::fixed(44.), Track::fixed(40.)], |ui, i| match i {
			0 => ui.paint(Paint::Text(ui.bounds, TextRole::Value, "表示設定", s.text)),
			1 => {
				let _ = ui.row(16., [Track::content(100.); 2], |ui, i| {
					let (id, label, chosen) = [(Key::Dark, "ダーク", !self.light), (Key::Light, "ライト", self.light)][i];
					ui.button(ui.bounds, Some(id), label, chosen, s);
				});
			}
			_ => ui.button(ui.bounds, self.light.then_some(Key::Reset), "初期値に戻す", false, s),
		});
	}
	fn activate(&mut self, key: Key) {
		self.light = key == Key::Light;
	}
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
	unuit_desktop::run("UNUIT", (360, 202), Settings::default())
}
#[test]
fn embedded() {
	use unuit::area;
	let mut model = Settings::default();
	let mut screen = unuit_desktop::Screen::default();
	let mut commands = 0;
	screen.draw(&model, area(0., 0., 360., 202.), |_| commands += 1);
	assert!(commands > 0);
	screen.tab(true);
	model.activate(screen.focus().unwrap());
	assert!(model.light);
	screen.draw(&model, area(0., 0., 360., 202.), |_| {});
	screen.tab(false);
	assert!(screen.focus() == Some(Key::Reset));
}

#[test]
fn resize_keeps_focus_and_retargets_pointer() {
	use unuit::area;
	let model = Settings::default();
	let mut screen = unuit_desktop::Screen::default();
	screen.layout(&model, area(0., 0., 360., 202.));
	screen.tab(true);
	assert!(screen.focus() == Some(Key::Light));
	screen.layout(&model, area(0., 0., 740., 280.));
	assert!(screen.focus() == Some(Key::Light));
	for (x, key) in [(242., Some(Key::Dark)), (370., None), (600., Some(Key::Light))] {
		screen.pointer(Some((x, 92.)));
		screen.press();
		let actual = screen.release();
		assert!(actual == key);
	}
}

#[test]
fn shared_physical_edges() {
	use unuit::{area, input::Regions};
	for scale in [1f32, 1.25, 1.5, 1.75, 2.] {
		let [a, b, c] = area(0., 0., 401., 44.).row(0., [Track::fill(1); 3]).unwrap();
		let items = [(0, a), (1, b), (2, c)];
		let grid = unuit_desktop::PixelGrid::new(scale).unwrap();
		let snapped = items.map(|(id, b)| (id, grid.snap(b)));
		let regions = Regions(&snapped);
		for (id, rect) in items {
			let left = (rect.x * scale).round() as i32;
			let right = (rect.right() * scale).round() as i32;
			for pixel in left..right {
				assert_eq!(regions.hit((pixel as f32 + 0.5) / scale, 12.), Some(id));
			}
		}
	}
}

#[test]
fn measured_actions_reflow_without_changing_identity() {
	use unuit::area;
	use unuit_desktop::{ActionError, Raster, Screen, TextMode};
	struct Review;
	impl View for Review {
		type Id = u8;
		fn view(&self, ui: &mut Ui<u8>) {
			let surface = builtin::DARK;
			let note = ui
				.prepare(
					TextRole::Label,
					"Keep your settings when installing the preview.",
					TextMode::Wrap(ui.bounds.w),
				)
				.unwrap();
			let h = note.size().height.ceil();
			let parent = ui.bounds;
			ui.column(12., [Track::fixed(h), Track::fill(1)], |ui, i| {
				if i == 0 {
					ui.paint_plan(ui.bounds, &note, surface.text).unwrap();
				} else {
					let result = ui.actions(
						12.,
						[(Some(1), "Back to selection", false), (Some(2), "Update and restart", true)],
						surface,
					);
					if parent.h < 170. {
						assert!(matches!(result, Err(ActionError::Height { .. })))
					} else {
						assert_eq!(result.unwrap(), if parent.w < 300. { 92. } else { 40. });
					}
				}
			})
			.unwrap();
			assert_eq!(parent, ui.bounds);
		}
		fn activate(&mut self, _: u8) {}
	}
	let mut r = Raster::new(640, 400, 1.25).unwrap();
	let mut screen = Screen::default();
	for (width, x) in [(500., 380.), (224., 112.), (500., 380.)] {
		let b = area(0., 0., width, 220.);
		r.begin();
		let before = r.rgba().to_vec();
		screen.layout_on(&Review, b, &mut r);
		assert_eq!(before, r.rgba());
		if screen.focus().is_none() {
			screen.tab(true);
		}
		assert_eq!(screen.focus(), Some(2));
		screen.draw_on(&Review, b, &mut r);
		assert_ne!(before, r.rgba());
		assert_eq!(r.overflows, 0);
		let h = r
			.measure(TextRole::Label, "Keep your settings when installing the preview.", Some(width))
			.height
			.ceil();
		screen.pointer(Some((x, h + 12. + if width < 300. { 72. } else { 20. })));
		screen.press();
		assert_eq!(screen.release(), Some(2));
	}
	screen.layout_on(&Review, area(0., 0., 224., 120.), &mut r);
	assert_eq!(screen.focus(), None);
	screen.tab(false);
	assert_eq!(screen.focus(), None);
}
