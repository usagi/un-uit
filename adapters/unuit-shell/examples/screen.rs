//! A window that draws itself: a field, a slider, a scrolled list and a notice that fades.
//!
//! cargo run --manifest-path adapters/unuit-shell/Cargo.toml --example screen --features stage
use std::time::{Duration, Instant};
use unuit::area;
use unuit_shell::{self as native, Cx, Frame, Options, Screen, Signal};
use unuit_ui::{
	software::{Fonts, TextStyle, mix_rgb},
	stage::TextLook,
	standard::Surface,
};

const PAPER: u32 = 0xf6f7fa;
const INK: u32 = 0x20242c;
const QUIET: u32 = 0x697080;
const KEY: u32 = 0x3f6fd8;
const STAY: Duration = Duration::from_secs(2);
const FADE: Duration = Duration::from_millis(300);

/// Every part of the screen that can be used.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Act {
	Name,
	Size,
	List,
	Row(usize),
	Add,
}
struct Notes {
	name: String,
	size: f32,
	rows: Vec<String>,
	chosen: Option<usize>,
	notice: Option<(String, Instant)>,
}
impl Notes {
	fn say(&mut self, text: String) {
		self.notice = Some((text, Instant::now() + STAY));
	}
	fn notice(&mut self, f: &mut Frame<'_, Act>, w: f32, h: f32) {
		let Some((text, until)) = &self.notice else { return };
		let left = until.saturating_duration_since(Instant::now());
		if left.is_zero() {
			self.notice = None;
			return;
		}
		// Wait for the fade, then draw it frame by frame. Nothing runs after that.
		f.again_at(Instant::now() + left.saturating_sub(FADE).max(Duration::from_millis(16)));
		let shown = (left.as_secs_f32() / FADE.as_secs_f32()).min(1.);
		let b = area(20., h - 56., w - 40., 36.);
		f.canvas.rect(b, 8., mix_rgb(PAPER, INK, shown), 0.);
		let ink = mix_rgb(PAPER, 0xffffff, shown);
		let _ = f.canvas.styled_text(b, text, &TextStyle::new(14.).centered(), ink);
	}
}
impl Screen for Notes {
	type Act = Act;
	type Message = ();
	fn draw(&mut self, f: &mut Frame<'_, Act>) {
		let view = f.clip();
		let wide = view.w - 40.;
		let text = TextStyle::new(14.);

		let field = area(20., 20., wide - 90., 34.);
		f.canvas.rect(field, 6., 0xffffff, 0.);
		let edge = if f.editing(Act::Name) { KEY } else { 0xc4c9d4 };
		f.canvas.rect(field, 6., edge, 1.);
		let look = TextLook::new(text, INK, 0xc3d5fb).pad(10.);
		let _ = f.field(Act::Name, field, &self.name, &look);

		let add = area(field.right() + 10., 20., 80., 34.);
		let face = if f.hot(Act::Add) { mix_rgb(KEY, 0xffffff, 0.15) } else { KEY };
		f.canvas.rect(add, 6., face, 0.);
		let _ = f.canvas.styled_text(add, "Add", &text.centered(), 0xffffff);
		f.press(Act::Add, add);

		let track = area(20., 66., wide, 24.);
		let line = area(track.x, 76., track.w, 4.);
		f.canvas.rect(line, 2., 0xd9dde6, 0.);
		f.canvas.rect(area(line.x, line.y, line.w * self.size, 4.), 2., KEY, 0.);
		let knob = area(track.x + (track.w - 16.) * self.size, 70., 16., 16.);
		f.canvas.rect(knob, 8., KEY, 0.);
		f.slider(Act::Size, track);

		let row = 28. + 24. * self.size;
		f.scroll(Act::List, area(20., 104., wide, (view.h - 124.).max(40.)), |f, top| {
			for (i, name) in self.rows.iter().enumerate() {
				let b = area(20., top + i as f32 * row, wide, row - 4.);
				let act = Act::Row(i);
				if self.chosen == Some(i) {
					f.canvas.rect(b, 6., 0xdbe6fd, 0.);
				} else if f.hot(act) {
					f.canvas.rect(b, 6., 0xe9ecf2, 0.);
				}
				let style = TextStyle::new(13. + 6. * self.size).line_height(b.h);
				let _ = f.canvas.styled_text(area(30., b.y, wide - 20., b.h), name, &style, INK);
				f.press(act, b);
			}
			self.rows.len() as f32 * row
		});
		if self.rows.is_empty() {
			let _ = f
				.canvas
				.styled_text(area(20., 110., wide, 24.), "Type a name and press Enter.", &text, QUIET);
		}
		if let Some(b) = f.focus().and_then(|act| f.place(act)) {
			f.canvas.rect(area(b.x - 2., b.y - 2., b.w + 4., b.h + 4.), 8., KEY, 2.);
		}
		self.notice(f, view.w, view.h);
	}
	fn signal(&mut self, signal: Signal<Act>, cx: &mut Cx<'_, Act>) {
		match signal {
			// Leaving the field by any way keeps its text, so Add finds it here.
			Signal::Done { act: Act::Name, text, by } => {
				self.name = text;
				if by == unuit_ui::stage::Ending::Enter {
					self.signal(Signal::Press(Act::Add), cx);
				}
			}
			Signal::Press(Act::Add) if !self.name.trim().is_empty() => {
				let name = std::mem::take(&mut self.name);
				self.say(format!("Added {}", name.trim()));
				self.rows.insert(0, name.trim().to_owned());
				self.chosen = Some(0);
				cx.stage.scroll_to(Act::List, 0.);
			}
			Signal::Press(Act::Row(i)) => self.chosen = Some(i),
			Signal::Slide(Act::Size, at) => self.size = at,
			Signal::Nudge(Act::Size, way) => self.size = (self.size + way * 0.1).clamp(0., 1.),
			_ => {}
		}
	}
}
fn main() -> native::Result<()> {
	let mut options = Options::new("Notes", 320);
	options.background = PAPER;
	options.attributes = options.attributes.with_inner_size(winit::dpi::LogicalSize::new(420, 360));
	native::run_screen(options, &mut Fonts::system()?, |_| Notes {
		name: String::new(),
		size: 0.3,
		rows: (1..=12).map(|i| format!("Note {i}")).collect(),
		chosen: None,
		notice: None,
	})?;
	Ok(())
}
