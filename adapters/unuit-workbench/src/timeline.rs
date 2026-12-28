//! Editable semantic routes. Step numbers are one-based, as in the monitor.
//! Passive changes remain attached to the action which produced them.
use crate::observe::{self, Gate, Snapshot};
use std::{
	fs::File,
	io::{self, BufReader, Write},
	path::Path,
	time::Duration,
};

/// Reserved by the standard form collector. Running means preedit is active.
pub const IME: u32 = u32::MAX;

/// The model must publish only applied results, not worker completion messages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
	Applied { request: u64, generation: u64 },
	Committed { scope: u32, field: u32, epoch: u64 },
	EnterConsumed { scope: u32, field: u32, epoch: u64 },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Condition {
	Signal(Signal),
	Gate(u32, Gate),
	Page(u32),
	Focus(Option<(u32, u32)>),
}
/// One wait per operation. Start before dispatch. Only fresh signals on
/// this window count. Level conditions must hold together on the last frame.
/// Supply elapsed time from a monotonic clock, including a deadline wakeup
/// when no events arrive. Use a fresh generation after cancellation.
pub struct Completion {
	window: u32,
	timeout: Duration,
	pending: Vec<Condition>,
}
impl Completion {
	pub fn all(window: u32, timeout: Duration, conditions: impl IntoIterator<Item = Condition>) -> Self {
		Self {
			window,
			timeout,
			pending: conditions.into_iter().collect(),
		}
	}
	pub fn poll(&mut self, elapsed: Duration, frame: &Snapshot, signal: Option<Signal>) -> io::Result<bool> {
		if elapsed >= self.timeout {
			return Err(io::Error::new(
				io::ErrorKind::TimedOut,
				format!("window {} waiting for {:?}", self.window, self.pending),
			));
		}
		if self.window != frame.window {
			return Ok(false);
		}
		if let Some(signal) = signal {
			// A release from an earlier key press cannot acknowledge a future commit.
			if let Signal::EnterConsumed { scope, field, epoch } = signal
				&& self.pending.contains(&Condition::Signal(Signal::Committed { scope, field, epoch }))
			{
				return Ok(false);
			}
			self.pending.retain(|c| *c != Condition::Signal(signal));
		}
		Ok(self.pending.iter().all(|c| match *c {
			Condition::Signal(_) => false,
			Condition::Gate(k, v) => frame.gates.contains(&(k, v)),
			Condition::Page(p) => p == frame.page,
			Condition::Focus(f) => f == frame.focus,
		}))
	}
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
	pub action: Option<u32>,
	pub state: Snapshot,
}
#[derive(Clone, Debug)]
pub struct Timeline(Vec<Step>, Vec<Barrier>);
/// Replay barrier for a step. Signals are ordered. The exact snapshot is
/// checked after the driver has reported the requested completion events.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Barrier {
	pub pause: bool,
	pub timeout_ms: u32,
	pub signals: Vec<Signal>,
}
impl Default for Barrier {
	fn default() -> Self {
		Self {
			pause: false,
			timeout_ms: 5000,
			signals: vec![],
		}
	}
}
impl Signal {
	pub fn token(self) -> String {
		match self {
			Self::Applied { request, generation } => format!("apply.{request}.{generation}"),
			Self::Committed { scope, field, epoch } => format!("commit.{scope}.{field}.{epoch}"),
			Self::EnterConsumed { scope, field, epoch } => format!("enter.{scope}.{field}.{epoch}"),
		}
	}
	pub fn from_token(token: &str) -> io::Result<Self> {
		let args = token.split('.').collect::<Vec<_>>();
		let n = |v: &str| v.parse::<u64>().map_err(|_| bad());
		let key = |v: &str| v.parse::<u32>().map_err(|_| bad());
		match args.as_slice() {
			["apply", r, g] => Ok(Self::Applied {
				request: n(r)?,
				generation: n(g)?,
			}),
			["commit", s, f, e] => Ok(Self::Committed {
				scope: key(s)?,
				field: key(f)?,
				epoch: n(e)?,
			}),
			["enter", s, f, e] => Ok(Self::EnterConsumed {
				scope: key(s)?,
				field: key(f)?,
				epoch: n(e)?,
			}),
			_ => Err(io::Error::other(
				"expected apply.request.generation, commit.scope.field.epoch or enter.scope.field.epoch",
			)),
		}
	}
}
impl Barrier {
	pub fn events(&self) -> String {
		self.signals.iter().map(|s| s.token()).collect::<Vec<_>>().join(" ")
	}
	fn validate(&self) -> io::Result<()> {
		if !(1..=300000).contains(&self.timeout_ms) || self.signals.len() > 32 {
			return Err(io::Error::other("expected 1–300000 ms and up to 32 signals"));
		}
		Ok(())
	}
}

#[derive(Clone, Copy, Debug)]
pub enum Edit {
	Replace(u32),
	Duplicate,
	Delete,
	Earlier,
	Later,
}
fn bad() -> io::Error {
	io::Error::new(io::ErrorKind::InvalidInput, "select an action and a valid range")
}
impl Step {
	/// A fixture calls this only after its completion conditions hold. The
	/// generated test dispatches the next action only on an exact match.
	pub fn respond(&self, number: usize, mut out: impl Write) -> io::Result<()> {
		let mut frame = self.state.clone();
		frame.normalize()?;
		out.write_all(frame.line(number, self.action).as_bytes())?;
		out.flush()
	}
}
impl Timeline {
	pub fn load(file: &Path) -> io::Result<Self> {
		use std::io::Read;
		let mut data = String::new();
		BufReader::new(File::open(file)?)
			.take(12 * 1024 * 1024 + 1)
			.read_to_string(&mut data)?;
		if data.len() > 12 * 1024 * 1024 {
			return Err(bad());
		}
		Self::decode(&data)
	}
	pub fn parse(input: impl io::BufRead) -> io::Result<Self> {
		let mut rows = vec![];
		observe::read(input, |_, _, s, action| {
			rows.push(Step { action, state: s.clone() });
			Ok(())
		})?;
		let len = rows.len();
		Ok(Self(rows, vec![Barrier::default(); len]))
	}
	pub fn decode(data: &str) -> io::Result<Self> {
		let pos = data.find("UNUIT-OBS 1\n").ok_or_else(bad)?;
		let mut t = Self::parse(&data.as_bytes()[pos..])?;
		let mut previous = 0;
		for line in data[..pos].lines() {
			let mut a = line.split_ascii_whitespace();
			if a.next() != Some("@") {
				return Err(bad());
			}
			let n = a.next().and_then(|s| s.parse::<usize>().ok()).ok_or_else(bad)?;
			if n <= previous || n > t.0.len() {
				return Err(bad());
			}
			previous = n;
			let pause = match a.next() {
				Some("pause") => true,
				Some("go") => false,
				_ => return Err(bad()),
			};
			let timeout_ms = a.next().and_then(|v| v.parse().ok()).ok_or_else(bad)?;
			let signals = a.take(33).map(Signal::from_token).collect::<io::Result<_>>()?;
			let b = Barrier {
				pause,
				timeout_ms,
				signals,
			};
			b.validate()?;
			t.1[n - 1] = b;
		}
		Ok(t)
	}
	pub fn barriers(&self) -> &[Barrier] {
		&self.1
	}
	pub fn expect(&mut self, n: usize, mut state: Snapshot, barrier: Barrier) -> io::Result<()> {
		let i = n.checked_sub(1).filter(|i| *i < self.0.len()).ok_or_else(bad)?;
		state.normalize()?;
		barrier.validate()?;
		self.0[i].state = state;
		self.1[i] = barrier;
		Ok(())
	}
	pub fn steps(&self) -> &[Step] {
		&self.0
	}
	pub fn delta(&self, step: usize) -> io::Result<Vec<String>> {
		let i = step.checked_sub(1).ok_or_else(bad)?;
		let s = &self.0.get(i).ok_or_else(bad)?.state;
		let mut changes = vec![];
		let old = self.0[..i].iter().rev().find(|r| r.state.window == s.window).map(|r| &r.state);
		if old.is_none_or(|b| b.window != s.window || b.page != s.page) {
			let site = |v: &Snapshot| format!("W{} / P{}", v.window, v.page);
			changes.push(format!("{} → {}", old.map(site).unwrap_or_default(), site(s)));
		}
		if old.is_none_or(|b| b.focus != s.focus) {
			let focus = |v: &Snapshot| v.focus.map_or_else(|| "—".into(), |(a, b)| format!("{a}.{b}"));
			changes.push(format!("Focus   {} → {}", old.map(focus).unwrap_or_default(), focus(s)));
		}
		let before = old.map_or(&[][..], |v| &v.gates);
		let label = |g: Option<Gate>| g.map_or_else(|| "—".into(), |v| format!("{v:?}"));
		let lookup = |g: &[(u32, Gate)], id| g.binary_search_by_key(&id, |e| e.0).ok().map(|i| g[i].1);
		for id in before
			.iter()
			.chain(&s.gates)
			.map(|v| v.0)
			.collect::<std::collections::BTreeSet<_>>()
		{
			let (a, b) = (lookup(before, id), lookup(&s.gates, id));
			if a != b {
				let name = if id == IME { "IME".into() } else { format!("#{id}") };
				changes.push(format!("{name}   {} → {}", label(a), label(b)));
			}
		}
		Ok(changes)
	}
	fn group_end(&self, i: usize) -> usize {
		(i + 1..self.0.len()).find(|j| self.0[*j].action.is_some()).unwrap_or(self.0.len())
	}
	/// Include the immediately preceding state as a non-executable precondition.
	/// The host must provide the matching fixture. No setup actions are replayed.
	pub fn slice(&self, first: usize, last: usize) -> io::Result<Self> {
		if first == 0 || first > last || last > self.0.len() || self.0[first - 1].action.is_none() || self.0[last - 1].action.is_none() {
			return Err(bad());
		}
		let range = first - 1..self.group_end(last - 1);
		let mut needed: std::collections::BTreeSet<_> = self.0[range.clone()].iter().map(|s| s.state.window).collect();
		let mut cut: Vec<_> = self.0[..range.start]
			.iter()
			.rev()
			.filter(|s| needed.remove(&s.state.window))
			.cloned()
			.collect();
		cut.reverse();
		for row in &mut cut {
			row.action = None;
		}
		let mut rules = vec![Barrier::default(); cut.len()];
		cut.extend_from_slice(&self.0[range.clone()]);
		rules.extend_from_slice(&self.1[range]);
		Ok(Self(cut, rules))
	}
	/// Return the new one-based cursor. Edits preserve the original expectations;
	/// check the revised sequence against a disposable product before adoption.
	pub fn edit(&mut self, step: usize, edit: Edit) -> io::Result<usize> {
		let i = step.checked_sub(1).ok_or_else(bad)?;
		self.0.get(i).and_then(|r| r.action).ok_or_else(bad)?;
		let end = self.group_end(i);
		match edit {
			Edit::Replace(id) => self.0[i].action = Some(id),
			Edit::Duplicate => {
				let block = self.0[i..end].to_vec();
				self.0.splice(end..end, block);
				self.1.splice(end..end, self.1[i..end].to_vec());
				return Ok(end + 1);
			}
			Edit::Delete => {
				if end - i == self.0.len() {
					return Err(bad());
				}
				self.0.drain(i..end);
				self.1.drain(i..end);
				return Ok(step.min(self.0.len()));
			}
			Edit::Earlier => {
				let j = self.0[..i].iter().rposition(|r| r.action.is_some()).ok_or_else(bad)?;
				self.0[j..end].rotate_left(i - j);
				self.1[j..end].rotate_left(i - j);
				return Ok(j + 1);
			}
			Edit::Later => {
				if end == self.0.len() {
					return Err(bad());
				}
				let j = self.group_end(end);
				self.0[i..j].rotate_left(end - i);
				self.1[i..j].rotate_left(end - i);
				return Ok(step + j - end);
			}
		}
		Ok(step)
	}
	fn observation(&self) -> io::Result<String> {
		let mut out = String::from("UNUIT-OBS 1\n");
		for (i, s) in self.0.iter().enumerate() {
			out.push_str(&s.state.line(i + 1, s.action));
		}
		out.push_str(&format!("END {}\n", self.0.len()));
		observe::read(out.as_bytes(), |_, _, _, _| Ok(()))?;
		Ok(out)
	}
	pub fn encode(&self) -> io::Result<String> {
		let mut data = String::new();
		for (i, b) in self.1.iter().enumerate() {
			if *b != Barrier::default() {
				data.push_str(&format!(
					"@ {} {} {} {}\n",
					i + 1,
					if b.pause { "pause" } else { "go" },
					b.timeout_ms,
					b.events()
				));
			}
		}
		data.push_str(&self.observation()?);
		if data.len() > 12 * 1024 * 1024 {
			return Err(bad());
		}
		Ok(data)
	}
	pub fn save(&self, file: &Path) -> io::Result<()> {
		let data = self.encode()?;
		File::create_new(file)?.write_all(data.as_bytes())
	}
	/// Standalone rustc --test source. The trusted fixture driver receives only
	/// one step/action pair per line on stdin ("-" means wait without dispatch).
	/// Return one corresponding fresh snapshot line, no header. On EOF exit
	/// successfully only if no unexpected transitions occurred. The next
	/// action is withheld until the preceding state matches the oracle.
	/// Set a deadline in the fixture for each pending observation.
	/// Pass an optional script path via UNUIT_FIXTURE for an interpreter driver.
	pub fn regression(&self, file: &Path) -> io::Result<()> {
		if self.1.iter().any(|b| *b != Barrier::default()) || self.0.iter().any(|s| s.state.window != self.0[0].state.window) {
			return Err(io::Error::other(
				"Save the plan and use --batch to retain barriers and window routing",
			));
		}
		let expected = self.encode()?;
		if !self.0.iter().any(|s| s.action.is_some()) {
			return Err(bad());
		}
		let mut out = File::create_new(file)?;
		writeln!(out, "#[test]\nfn workbench_route() {{\n    const EXPECTED: &str = {expected:?};")?;
		out.write_all(
			br#"    use std::{io::{BufRead, BufReader, Read, Write}, process::{Command, Stdio}};
    let mut driver = Command::new(std::env::var_os("UNUIT_DRIVER").expect("set trusted UNUIT_DRIVER"));
    if let Some(path) = std::env::var_os("UNUIT_FIXTURE") { driver.arg(path); }
    let mut child = driver.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut pipe = child.stdin.take().unwrap();
    let mut rows = BufReader::new(child.stdout.take().unwrap());
    let result = (|| -> std::io::Result<()> {
        for expected in EXPECTED.lines().skip(1).take_while(|l| !l.starts_with("END ")) {
            let mut fields = expected.split_whitespace();
            let step = fields.next().unwrap();
            let action = fields.nth(3).unwrap();
            writeln!(pipe, "{step} {action}")?;
            pipe.flush()?;
            let mut got = String::new();
            rows.by_ref().take(32768).read_line(&mut got)?;
            if !got.ends_with('\n') || got.trim_end_matches(['\r','\n']) != expected {
                return Err(std::io::Error::other(format!("step {step} expected {expected}, got {got}")));
            }
        }
        drop(pipe);
        if !rows.fill_buf()?.is_empty() { return Err(std::io::Error::other("extra transition")); }
        Ok(())
    })();
    drop(rows);
    let status = child.wait().unwrap();
    result.unwrap();
    assert!(status.success());
}
"#,
		)
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	const DATA: &str = "UNUIT-OBS 1\n1 1 1 - - 1=D1\n2 1 2 1.7 5 1=B2\n3 1 2 1.7 - 1=R\n4 1 1 - 8 1=D1\nEND 4\n";
	#[test]
	fn routed_ranges_keep_preconditions_and_completion_rules() {
		let data = "@ 3 pause 900 apply.5.2 commit.1.7.2 enter.1.7.2\nUNUIT-OBS 1\n1 1 1 - - 1=R\n2 2 2 - - 1=D1\n3 1 3 - 5 1=B2\n4 2 4 - 8 1=R\nEND 4\n";
		let mut t = Timeline::decode(data).unwrap();
		assert_eq!(t.slice(3, 4).unwrap().encode().unwrap(), data);
		let cut = t.slice(3, 3).unwrap();
		assert_eq!(cut.steps()[0].state.window, 1);
		assert!(cut.barriers()[1].pause);
		assert_eq!(cut.barriers()[1].signals.len(), 3);
		assert!(Timeline::decode(&data.replace("900", "0")).is_err());
		assert!(Timeline::decode(&data.replace("apply", "bad")).is_err());
		t.edit(3, Edit::Later).unwrap();
		assert!(t.barriers()[3].pause);
	}
	#[test]
	fn editing_keeps_passive_updates() {
		let mut t = Timeline::parse(DATA.as_bytes()).unwrap();
		assert_eq!(t.delta(2).unwrap().len(), 3);
		assert_eq!(t.slice(2, 2).unwrap().steps().len(), 3);
		let p = t.slice(4, 4).unwrap();
		assert_eq!(p.steps()[0].action, None);
		assert_eq!(p.steps()[0].state, t.steps()[2].state);
		assert!(t.edit(3, Edit::Delete).is_err());
		assert_eq!(t.edit(2, Edit::Later).unwrap(), 3);
		assert_eq!(t.edit(3, Edit::Earlier).unwrap(), 2);
		assert_eq!(t.edit(2, Edit::Duplicate).unwrap(), 4);
		t.edit(4, Edit::Replace(7)).unwrap();
		assert_eq!(t.steps()[3].action, Some(7));
		t.edit(4, Edit::Delete).unwrap();
		assert_eq!(t.encode().unwrap(), DATA);
	}
	#[test]
	fn stale_responses_and_ime_cancellation_are_not_success() {
		let mut s = Timeline::parse(DATA.as_bytes()).unwrap().steps()[2].state.clone();
		let mut wait = Completion::all(
			1,
			Duration::from_secs(1),
			[
				Condition::Signal(Signal::Applied { request: 3, generation: 2 }),
				Condition::Gate(1, Gate::Ready),
				Condition::Signal(Signal::Committed {
					scope: 1,
					field: 7,
					epoch: 8,
				}),
				Condition::Signal(Signal::EnterConsumed {
					scope: 1,
					field: 7,
					epoch: 8,
				}),
			],
		);
		let applied = Some(Signal::Applied { request: 3, generation: 2 });
		let now = Duration::ZERO;
		s.window = 2;
		assert!(!wait.poll(now, &s, applied).unwrap());
		s.window = 1;
		for ev in [
			Signal::Applied { request: 3, generation: 1 },
			Signal::Applied { request: 2, generation: 2 },
			Signal::Committed {
				scope: 1,
				field: 7,
				epoch: 7,
			},
			Signal::Committed {
				scope: 1,
				field: 7,
				epoch: 8,
			},
			Signal::EnterConsumed {
				scope: 1,
				field: 7,
				epoch: 8,
			},
		] {
			assert!(!wait.poll(now, &s, Some(ev)).unwrap());
		}
		s.gates[0].1 = Gate::Running(2);
		assert!(!wait.poll(now, &s, applied).unwrap());
		s.gates[0].1 = Gate::Ready;
		assert!(wait.poll(now, &s, None).unwrap());
		assert_eq!(
			Completion::all(1, now, []).poll(now, &s, None).unwrap_err().kind(),
			io::ErrorKind::TimedOut
		);
	}
}
