//! Native route inspector. Outputs are new siblings of the input file.
use std::path::Path;
use unuit::layout::Track;
use unuit_shell::{self as native, Event, Options, Response};
use unuit_ui::{software::Fonts, *};
use unuit_workbench::timeline::{Edit, Timeline};
use unuit_workbench::{
	observe::{Gate, Snapshot},
	timeline::{Barrier, Signal},
};
use winit::dpi::LogicalSize;

fn rows(t: &Timeline) -> impl Iterator<Item = Choice<u32>> + '_ {
	t.steps().iter().enumerate().map(|(i, row)| {
		let point = if t.barriers()[i].pause { "●" } else { " " };
		let a = row.action.map_or_else(|| "·".into(), |a| format!("A{a}"));
		let f = row.state.focus.map_or_else(|| "—".into(), |(g, id)| format!("{g}.{id}"));
		Choice::new(
			i as u32 + 1,
			format!(
				"{point} {:03}     {a:<6}    W{} / P{}     →   {f}",
				i + 1,
				row.state.window,
				row.state.page
			),
		)
	})
}
fn changes(t: &Timeline, n: usize) -> impl Iterator<Item = Choice<u32>> {
	let mut items = t.delta(n).unwrap();
	let b = &t.barriers()[n - 1];
	if *b != Barrier::default() {
		items.insert(0, format!("{} ms    {}", b.timeout_ms, b.events()));
	}
	if items.is_empty() {
		items.push("No state change".into());
	}
	items.into_iter().enumerate().map(|(i, text)| Choice::new(i as u32 + 1, text))
}
fn button(id: u32, text: &str) -> Control<u32> {
	Action::new(id, text.to_owned()).build()
}
fn build(t: &Timeline) -> Form<u32> {
	let mut f = Form::new([
		Action::new(20, "01     /     STEP     ·     ACTION     ·     SITE     ·     FOCUS")
			.disabled()
			.build()
			.span(2),
		Action::new(21, "02     /     STATE CHANGES").disabled().build().span(2),
		Control::list(1, rows(t), Some(1), 10).unwrap().span(2),
		Control::list(2, changes(t, 1), None, 10).unwrap().span(2),
		Input::new(3, "Action ID").build(),
		button(4, "Replace"),
		button(5, "Duplicate"),
		button(6, "Delete"),
		button(7, "Move earlier"),
		button(8, "Move later"),
		button(9, "Mark start"),
		button(10, "Mark end"),
		button(11, "Reset edits"),
		button(12, "Save route"),
		button(13, "Save range"),
		Action::new(14, "Generate Rust test").primary().build(),
		button(16, "Expectations"),
		button(17, "Run"),
		button(18, "Step once"),
		button(19, "Stop"),
		Action::new(15, "Select an action to edit. Generation uses the marked range or the whole route.")
			.disabled()
			.build()
			.span(4),
	])
	.unwrap();
	f.columns(12., [Track::fill(1); 4]).unwrap();
	f.focus_on(1);
	f
}
#[derive(Default)]
struct Marks {
	start: Option<usize>,
	end: Option<usize>,
}
impl Marks {
	fn handle(&mut self, id: u32, f: &mut Form<u32>, t: &mut Timeline, file: &Path) -> native::Result<String> {
		let mut n = f.selected(1).ok_or("Select a step")? as usize;
		match id {
			1 => {}
			4..=8 => {
				let edit = match id {
					4 => Edit::Replace(f.field(3).unwrap().value().trim().parse()?),
					5 => Edit::Duplicate,
					6 => Edit::Delete,
					7 => Edit::Earlier,
					_ => Edit::Later,
				};
				n = t.edit(n, edit)?;
				*self = Self::default();
			}
			9 | 10 => {
				t.slice(n, n)?;
				if id == 9 { self.start = Some(n) } else { self.end = Some(n) }
			}
			11 => {
				*t = Timeline::load(file)?;
				n = 1;
				*self = Self::default();
			}
			12..=14 => {
				let output = file.with_extension(match id {
					12 => "edited.route",
					13 => "range.route",
					_ => "regression.rs",
				});
				let range;
				let export = match (id, self.start, self.end) {
					(12, _, _) | (14, None, None) => &*t,
					(_, Some(a), Some(b)) => {
						range = t.slice(a, b)?;
						&range
					}
					_ => return Err("Mark the first and last actions".into()),
				};
				if id == 14 {
					export.regression(&output)?;
				} else {
					export.save(&output)?;
				}
				return Ok(format!("Saved {}", output.display()));
			}
			_ => return Err("Unknown timeline operation".into()),
		}
		if matches!(id, 4..=8 | 11) {
			f.replace_choices(1, rows(t)).unwrap();
			f.focus_on(1);
			f.click(Hit {
				id: 1,
				item: Some(n as u32),
			});
		}
		f.replace_choices(2, changes(t, n)).unwrap();
		let range = match (self.start, self.end) {
			(None, None) => "Full route".to_owned(),
			(Some(a), Some(b)) => format!("Steps {a} – {b}"),
			(Some(a), None) => format!("From {a}   /   Mark end"),
			(None, Some(b)) => format!("Through {b}   /   Mark start"),
		};
		Ok(format!(
			"Step {n} / {}     ·     {range}     ·     Includes following passive updates",
			t.steps().len()
		))
	}
}

fn pick(f: &mut Form<u32>, n: usize) {
	f.focus_on(1);
	f.click(Hit {
		id: 1,
		item: Some(n as u32),
	});
	f.reveal_selected(1);
}
fn edit_form(t: &Timeline, n: usize) -> Form<u32> {
	let s = &t.steps()[n - 1].state;
	let b = &t.barriers()[n - 1];
	let mut f = Form::new([
		Action::new(50, format!("Step {n}   /   Expected state")).disabled().build().span(2),
		Input::new(51, "Window ID").build(),
		Input::new(52, "Page ID").build(),
		Input::new(53, "Focus scope (empty removes focus)").build(),
		Input::new(54, "Control ID").build(),
		Input::new(55, "Gates    ID=R  ready     ID=D1  disabled     ID=B1  running")
			.build()
			.span(2),
		Action::new(56, "Completion   /   matched before proceeding")
			.disabled()
			.build()
			.span(2),
		Input::new(57, "Timeout (ms)").build(),
		Control::checkbox(58, "Break before this step", b.pause),
		Input::new(
			59,
			"Signals in order    apply.request.generation   commit.scope.field.epoch   enter.scope.field.epoch",
		)
		.build()
		.span(2),
		button(60, "Cancel"),
		Action::new(61, "Apply changes").primary().build(),
		Action::new(62, "All listed gates must match. Leave signals empty to check state alone.")
			.disabled()
			.build()
			.span(2),
	])
	.unwrap();
	f.columns(12., [Track::fill(1); 2]).unwrap();
	let mut set = |id, v: String| {
		f.field_mut(id).unwrap().insert(&v).unwrap();
	};
	set(51, s.window.to_string());
	set(52, s.page.to_string());
	if let Some((a, c)) = s.focus {
		set(53, a.to_string());
		set(54, c.to_string());
	}
	set(
		55,
		s.gates
			.iter()
			.map(|(id, g)| match g {
				Gate::Ready => format!("{id}=R"),
				Gate::Disabled(v) => format!("{id}=D{v}"),
				Gate::Running(v) => format!("{id}=B{v}"),
			})
			.collect::<Vec<_>>()
			.join(" "),
	);
	set(57, b.timeout_ms.to_string());
	set(59, b.events());
	f.focus_on(51);
	f
}
fn apply(f: &Form<u32>, t: &mut Timeline, n: usize) -> native::Result<()> {
	let text = |id| f.field(id).unwrap().value().trim();
	let window = text(51).parse()?;
	let page = text(52).parse()?;
	let focus = match (text(53), text(54)) {
		("", "") => None,
		(a, b) => Some((a.parse()?, b.parse()?)),
	};
	let mut gates = vec![];
	for item in text(55).split_ascii_whitespace() {
		let (key, value) = item.split_once('=').ok_or("Expected ID=R, ID=D1 or ID=B1")?;
		let gate = if value == "R" {
			Gate::Ready
		} else if let Some(v) = value.strip_prefix('D') {
			Gate::Disabled(v.parse()?)
		} else if let Some(v) = value.strip_prefix('B') {
			Gate::Running(v.parse()?)
		} else {
			return Err("Invalid state".into());
		};
		gates.push((key.parse()?, gate))
	}
	let signals = text(59)
		.split_ascii_whitespace()
		.map(Signal::from_token)
		.collect::<std::io::Result<_>>()?;
	let rule = Barrier {
		pause: f.checked(58).unwrap(),
		timeout_ms: text(57).parse()?,
		signals,
	};
	t.expect(
		n,
		Snapshot {
			window,
			page,
			focus,
			gates,
		},
		rule,
	)?;
	Ok(())
}

enum Update {
	Paused(usize),
	Observed(usize, String),
	Done(String),
}
struct Session {
	commands: Option<std::sync::mpsc::SyncSender<bool>>,
	events: std::sync::mpsc::Receiver<Update>,
	paused: bool,
}
impl Session {
	fn start(t: Timeline, wake: native::Wake) -> Self {
		let (commands, rx) = std::sync::mpsc::sync_channel(1);
		let (tx, events) = std::sync::mpsc::sync_channel(16);
		std::thread::spawn(move || {
			let post = |u| {
				let _ = tx.send(u);
				wake.wake();
			};
			let mut single = false;
			let result = unuit_workbench::suite::play(
				&t,
				None,
				|n, stop| {
					if single || stop {
						post(Update::Paused(n));
						single = rx.recv().map_err(|_| std::io::Error::other("closed"))?;
					}
					if matches!(rx.try_recv(), Err(std::sync::mpsc::TryRecvError::Disconnected)) {
						return Err(std::io::Error::other("closed"));
					}
					Ok(())
				},
				|n, s| {
					let status = if t.steps()[n - 1].state == *s { "Matched" } else { "Mismatch" };
					post(Update::Observed(
						n,
						format!(
							"{status}  {n}     W{} / P{}   Focus {:?}   {:?}",
							s.window, s.page, s.focus, s.gates
						),
					));
				},
			);
			post(Update::Done(match result {
				Ok(()) => "Passed".into(),
				Err(e) => format!("Stopped   {e}"),
			}));
		});
		Self {
			commands: Some(commands),
			events,
			paused: false,
		}
	}
}
pub fn run(file: &Path) -> native::Result<()> {
	let mut timeline = Timeline::load(file)?;
	let mut form = build(&timeline);
	let mut fonts = Fonts::system()?;
	fonts.tabular_digits(true);
	let mut marks = Marks::default();
	let mut opts = Options::new("UNUIT Workbench   /   Operation timeline", 840);
	opts.attributes = opts.attributes.with_inner_size(LogicalSize::new(1020., 800.));
	let mut wake = None;
	let mut session: Option<Session> = None;
	let mut editing = None;
	native::run(opts, &mut form, &mut fonts, |f, event| {
		let id = match event {
			Event::CloseRequested => return Response::Exit(()),
			Event::Ready(w) => {
				wake = Some(w);
				return Response::Keep;
			}
			Event::Refresh => {
				let mut done = false;
				if let Some(run) = &mut session {
					while let Ok(update) = run.events.try_recv() {
						let (n, status) = match update {
							Update::Paused(n) => {
								run.paused = true;
								(Some(n), format!("Paused before step {n}    /    Resume or step once"))
							}
							Update::Observed(n, status) => (Some(n), status),
							Update::Done(status) => {
								done = true;
								(None, status)
							}
						};
						if let Some(n) = n {
							pick(f, n);
							f.replace_choices(2, changes(&timeline, n)).unwrap();
						}
						f.set_action_label(15, status);
					}
				}
				if done {
					session = None;
					f.set_action_label(17, "Run");
				}
				return Response::Redraw;
			}
			Event::Input(Outcome::Changed(1)) => 1,
			Event::Input(Outcome::Activate(id)) => id,
			_ => return Response::Keep,
		};
		if let Some(n) = editing {
			if id == 61
				&& let Err(e) = apply(f, &mut timeline, n)
			{
				f.set_action_label(62, e.to_string());
				return Response::Redraw;
			}
			if matches!(id, 60 | 61) {
				editing = None;
				*f = build(&timeline);
				pick(f, n);
				f.replace_choices(2, changes(&timeline, n)).unwrap();
			}
			return Response::Redraw;
		}
		if let Some(s) = &mut session {
			if matches!(id, 17 | 18) && s.paused && s.commands.as_ref().is_some_and(|c| c.try_send(id == 18).is_ok()) {
				s.paused = false;
				f.set_action_label(15, "Running");
			} else if id == 19 {
				s.commands.take();
				f.set_action_label(15, "Stopping after current response");
			} else if id == 1
				&& let Some(n) = f.selected(1)
			{
				f.replace_choices(2, changes(&timeline, n as usize)).unwrap();
			}
			return Response::Redraw;
		}
		match id {
			16 => {
				if let Some(n) = f.selected(1) {
					editing = Some(n as usize);
					*f = edit_form(&timeline, n as usize);
				}
			}
			17 => {
				session = Some(Session::start(timeline.clone(), wake.clone().unwrap()));
				f.set_action_label(17, "Resume");
				f.set_action_label(15, "Running");
			}
			18 | 19 => {
				f.set_action_label(15, "Use Run first. Set breakpoints in Expectations.");
			}
			_ => {
				let status = marks.handle(id, f, &mut timeline, file).unwrap_or_else(|e| e.to_string());
				f.set_action_label(15, status);
			}
		}
		Response::Redraw
	})?;
	Ok(())
}

pub fn watch(file: &Path) -> native::Result<()> {
	let mut opts = Options::new("UNUIT Workbench   /   Live observations", 720);
	opts.attributes = opts.attributes.with_active(false).with_inner_size(LogicalSize::new(930., 590.));
	let mut fonts = Fonts::system()?;
	fonts.tabular_digits(true);
	let mut f = Form::new([
		Action::new(
			2,
			"LIVE    /    STEP     ·     WINDOW / PAGE     ·     ACTION     ·     FOCUS     ·     GATES",
		)
		.disabled()
		.build(),
		Control::list(1, [Choice::new(0, "Waiting for product")], None, 12).unwrap(),
		button(3, "Freeze display"),
	])
	.unwrap();
	let mut path = Some(file.to_owned());
	let (send, rx) = std::sync::mpsc::sync_channel::<std::io::Result<Option<(u32, String)>>>(32);
	let mut history = std::collections::VecDeque::new();
	let mut frozen = false;
	let mut result = Err(std::io::Error::other("observation interrupted"));
	native::run(opts, &mut f, &mut fonts, |f, event| {
		match event {
			Event::Ready(wake) => {
				if let Some(file) = path.take() {
					let tx = send.clone();
					std::thread::spawn(move || {
						let end = unuit_workbench::observe::follow(std::io::stdin().lock(), &file, |n, s, a| {
							let label = format!(
								"{n:04}     W{} / P{}     {a:?}     {:?}     {:?}",
								s.window, s.page, s.focus, s.gates
							);
							tx.send(Ok(Some((n as u32, label))))
								.map_err(|_| std::io::Error::other("viewer closed"))?;
							wake.wake();
							Ok(())
						});
						let _ = tx.send(end.map(|_| None));
						wake.wake();
					});
				}
				return Response::Keep;
			}
			Event::CloseRequested => return Response::Exit(()),
			Event::Input(Outcome::Activate(3)) => {
				frozen = !frozen;
				f.set_action_label(3, if frozen { "Follow latest" } else { "Freeze display" });
			}
			Event::Refresh => {
				while let Ok(row) = rx.try_recv() {
					match row {
						Ok(Some(row)) => {
							if history.len() == 256 {
								history.pop_front();
							}
							history.push_back(row);
						}
						end => {
							result = end.map(|_| ());
							return Response::Exit(());
						}
					}
				}
			}
			_ => return Response::Keep,
		}
		if !frozen && let Some((id, _)) = history.back() {
			f.replace_choices(1, history.iter().map(|(id, s)| Choice::new(*id, s.clone())))
				.unwrap();
			pick(f, *id as usize);
		}
		Response::Redraw
	})?;
	result?;
	Ok(())
}
