//! Opt-in, local observation for integration tests. Start the trusted Workbench
//! executable from a test host. Call [Observer::sample] after each committed
//! transition (including asynchronous changes), then [Observer::finish].
//! Pass stable, non-sensitive IDs only. Never derive them from input or user data.
//!
//! A host can report a transition with
//! ```
//! use unuit_workbench::observe::{Observer,Snapshot,Gate};
//! fn after_change(link:&mut Observer) -> std::io::Result<()> {
//!     link.sample(Some(2), Snapshot {window:1,page:3,focus:Some((1,7)),
//!         gates:vec![(5,Gate::Disabled(1)),(6,Gate::Ready)]})
//! }
//! ```
//! The Workbench command `--observation-actions FILE` prints validated step
//! and stimulus ID pairs, one per line. Wait for each resulting transition
//! before sending the next test action. The trace is limited to 8 MiB.
//!
//! Record once with [Observer::record], then run the same test with [Observer::check].
//! The monitor prints each change immediately. The oracle checks ordered semantic
//! states, not frame counts or elapsed time. [actions] exposes optional stimulus
//! IDs for a host-controlled replay driver. No product code is executed by the monitor.
use std::{
	fs::File,
	io::{self, BufRead, BufReader, Read, Write},
	path::Path,
	process::{Child, Command, Stdio},
	sync::mpsc::{SyncSender, sync_channel},
	thread::{self, JoinHandle},
};

const HEADER: &str = "UNUIT-OBS 1\n";
const LIMIT: usize = 8 * 1024 * 1024;
const LINE: usize = 32768;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
	Ready,
	Disabled(u32),
	Running(u32),
}

/// A full snapshot of the observed subset. Gate payloads identify reasons.
/// Use unique command IDs per site. Focus is (scope, control).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
	pub window: u32,
	pub page: u32,
	pub focus: Option<(u32, u32)>,
	pub gates: Vec<(u32, Gate)>,
}

fn invalid(msg: impl Into<String>) -> io::Error {
	io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

impl Snapshot {
	pub(crate) fn normalize(&mut self) -> io::Result<()> {
		if self.gates.len() > 1024 {
			return Err(invalid("too many commands"));
		}
		self.gates.sort_unstable_by_key(|e| e.0);
		if self.gates.windows(2).any(|w| w[0].0 == w[1].0) {
			return Err(invalid("duplicate command"));
		}
		Ok(())
	}
	pub(crate) fn line(&self, n: usize, action: Option<u32>) -> String {
		use std::fmt::Write;
		let mut s = format!("{n} {} {} ", self.window, self.page);
		match self.focus {
			Some((a, b)) => write!(s, "{a}.{b}").unwrap(),
			None => s.push('-'),
		}
		match action {
			Some(a) => write!(s, " {a}").unwrap(),
			None => s.push_str(" -"),
		}
		for (id, g) in &self.gates {
			write!(s, " {id}=").unwrap();
			match g {
				Gate::Ready => s.push('R'),
				Gate::Disabled(code) => write!(s, "D{code}").unwrap(),
				Gate::Running(code) => write!(s, "B{code}").unwrap(),
			}
		}
		s.push('\n');
		s
	}
}

fn number(s: &str) -> io::Result<u32> {
	s.parse().map_err(|_| invalid("invalid ID"))
}
pub(crate) fn parse(line: &str, n: usize) -> io::Result<(Snapshot, Option<u32>)> {
	let mut fields = line.split_whitespace();
	let mut next = || fields.next().ok_or_else(|| invalid("missing field"));
	next()?;
	let window = number(next()?)?;
	let page = number(next()?)?;
	let focus = match next()? {
		"-" => None,
		pair => {
			let (a, b) = pair.split_once('.').ok_or_else(|| invalid("invalid focus"))?;
			Some((number(a)?, number(b)?))
		}
	};
	let action = match next()? {
		"-" => None,
		v => Some(number(v)?),
	};
	let mut gates = Vec::new();
	for field in fields {
		let (id, state) = field.split_once('=').ok_or_else(|| invalid("invalid command"))?;
		let g = if state == "R" {
			Gate::Ready
		} else if let Some(v) = state.strip_prefix('D') {
			Gate::Disabled(number(v)?)
		} else if let Some(v) = state.strip_prefix('B') {
			Gate::Running(number(v)?)
		} else {
			return Err(invalid("invalid gate"));
		};
		gates.push((number(id)?, g));
	}
	let mut state = Snapshot {
		window,
		page,
		focus,
		gates,
	};
	state.normalize()?;
	if state.line(n, action) != line {
		return Err(invalid(format!("invalid sequence or encoding at step {n}")));
	}
	Ok((state, action))
}

/// The application thread only enqueues changes. Queue overflow invalidates
/// the run instead of dropping transitions or blocking the window loop.
/// Finish outside the input callback. Dropping without finish aborts recording.
pub struct Observer {
	child: Child,
	writer: Option<JoinHandle<io::Result<()>>>,
	tx: Option<SyncSender<String>>,
	last: Option<Snapshot>,
	count: usize,
}

impl Observer {
	/// Create a new baseline. Never overwrites an existing file.
	pub fn record(exe: &Path, file: &Path) -> io::Result<Self> {
		Self::start(exe, file, "--observe")
	}
	/// Record with a separate live timeline window. Closing it before END aborts recording.
	pub fn watch(exe: &Path, file: &Path) -> io::Result<Self> {
		Self::start(exe, file, "--watch")
	}
	/// Compare live against a previously recorded baseline.
	pub fn check(exe: &Path, file: &Path) -> io::Result<Self> {
		Self::start(exe, file, "--check-observation")
	}
	fn start(exe: &Path, file: &Path, flag: &str) -> io::Result<Self> {
		let mut child = Command::new(exe).arg(flag).arg(file).stdin(Stdio::piped()).spawn()?;
		let mut pipe = child.stdin.take().unwrap();
		let (tx, rx) = sync_channel::<String>(128);
		let writer = thread::Builder::new().spawn(move || {
			pipe.write_all(HEADER.as_bytes())?;
			for line in rx {
				pipe.write_all(line.as_bytes())?;
			}
			Ok(())
		});
		match writer {
			Ok(writer) => Ok(Self {
				child,
				writer: Some(writer),
				tx: Some(tx),
				last: None,
				count: 0,
			}),
			Err(e) => {
				let _ = child.wait();
				Err(e)
			}
		}
	}
	/// Use None for passive changes. Explicit actions are always preserved,
	/// including repeated attempts that leave the state unchanged.
	pub fn sample(&mut self, action: Option<u32>, mut state: Snapshot) -> io::Result<()> {
		let Some(tx) = self.tx.take() else {
			return Err(invalid("observation aborted"));
		};
		state.normalize()?;
		if action.is_some() || self.last.as_ref() != Some(&state) {
			tx.try_send(state.line(self.count + 1, action))
				.map_err(|e| io::Error::other(e.to_string()))?;
			self.count += 1;
			self.last = Some(state);
		}
		self.tx = Some(tx);
		Ok(())
	}
	/// Wait for baseline creation or the verification verdict.
	pub fn finish(mut self) -> io::Result<()> {
		let tx = self.tx.take().ok_or_else(|| invalid("observation aborted"))?;
		tx.send(format!("END {}\n", self.count))
			.map_err(|_| io::Error::other("observer disconnected"))?;
		drop(tx);
		let result = self.writer.take().unwrap().join();
		let status = self.child.wait()?;
		if !status.success() {
			return Err(io::Error::other(format!("Workbench observation failed ({status})")));
		}
		result.map_err(|_| io::Error::other("observation writer failed"))?
	}
}
impl Drop for Observer {
	fn drop(&mut self) {
		if let Some(writer) = self.writer.take() {
			self.tx.take();
			let _ = self.child.kill();
			let _ = writer.join();
			let _ = self.child.wait();
		}
	}
}

pub(crate) fn read(
	mut input: impl BufRead,
	mut step: impl FnMut(usize, &str, &Snapshot, Option<u32>) -> io::Result<()>,
) -> io::Result<String> {
	let mut data = String::new();
	let mut n = 0;
	loop {
		let start = data.len();
		let len = input.by_ref().take(LINE as u64).read_line(&mut data)?;
		if len == 0 || len >= LINE || data.len() > LIMIT || !data.ends_with('\n') {
			return Err(invalid("incomplete or oversized observation"));
		}
		let line = &data[start..];
		if start == 0 {
			if line != HEADER {
				return Err(invalid("unsupported observation format"));
			}
		} else if line.starts_with("END ") {
			if n == 0 || line != format!("END {n}\n") || !input.fill_buf()?.is_empty() {
				return Err(invalid("invalid observation end"));
			}
			return Ok(data);
		} else {
			n += 1;
			let (state, action) = parse(line, n)?;
			step(n, line, &state, action)?;
		}
	}
}

/// Return (step, stimulus ID) pairs in order after validating the entire file.
/// Only replay whitelisted actions in a disposable test environment.
pub fn actions(file: &Path) -> io::Result<Vec<(usize, u32)>> {
	let mut result = vec![];
	read(BufReader::new(File::open(file)?), |n, _, _, a| {
		if let Some(id) = a {
			result.push((n, id));
		}
		Ok(())
	})?;
	Ok(result)
}

fn compare(input: impl BufRead, mut log: impl Write, baseline: Option<&str>) -> io::Result<String> {
	let mut expected = baseline.map(|s| s.lines().skip(1));
	let data = read(input, |n, line, s, a| {
		writeln!(
			log,
			"step {n} action {a:?} window {} page {} focus {:?} gates {:?} | {}",
			s.window,
			s.page,
			s.focus,
			s.gates,
			line.trim_end()
		)?;
		log.flush()?;
		if let Some(rows) = expected.as_mut() {
			let want = rows.next().ok_or_else(|| invalid("extra step"))?;
			if want != line.trim_end() {
				return Err(invalid(format!("step {n}: expected {want}, got {}", line.trim_end())));
			}
		}
		Ok(())
	})?;
	if let Some(want) = expected.and_then(|mut r| r.next())
		&& !want.starts_with("END ")
	{
		return Err(invalid(format!("missing step {want}")));
	}
	Ok(data)
}

/// Follow a validated stream. Save only after the last numbered event and explicit END.
pub fn follow(input: impl BufRead, file: &Path, mut show: impl FnMut(usize, &Snapshot, Option<u32>) -> io::Result<()>) -> io::Result<()> {
	let data = read(input, |n, _, s, a| show(n, s, a))?;
	let mut out = File::create_new(file)?;
	out.write_all(data.as_bytes())?;
	out.sync_all()
}

/// Workbench CLI receiver. Validate before creating the destination.
/// The stream uses a versioned header, numbered snapshots and an explicit end.
/// Each snapshot is step, window, page, focus, action, then ID=R/Dcode/Bcode.
pub fn monitor(input: impl BufRead, log: impl Write, file: &Path, check: bool) -> io::Result<()> {
	let baseline = if check {
		Some(read(BufReader::new(File::open(file)?), |_, _, _, _| Ok(()))?)
	} else {
		None
	};
	let data = compare(input, log, baseline.as_deref())?;
	if !check {
		let mut out = File::create_new(file)?;
		out.write_all(data.as_bytes())?;
		out.sync_all()?;
	}
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;
	const TRACE: &str = "UNUIT-OBS 1\n1 1 1 - - 5=D7\n2 1 2 1.0 3 5=R 7=B0\nEND 2\n";
	#[test]
	fn exact_route() {
		let mut log = vec![];
		assert_eq!(compare(TRACE.as_bytes(), &mut log, Some(TRACE)).unwrap(), TRACE);
		assert_eq!(log.iter().filter(|b| **b == b'\n').count(), 2);
		for bad in [
			"2 1 3 1.0 3 5=R 7=B0",
			"2 1 2 - 3 5=R 7=B0",
			"2 1 2 1.0 3 5=D1 7=B0",
			"2 1 2 1.0 4 5=R 7=B0",
		] {
			let different = TRACE.replace(TRACE.lines().nth(2).unwrap(), bad);
			assert!(compare(different.as_bytes(), io::sink(), None).is_ok());
			assert!(compare(different.as_bytes(), io::sink(), Some(TRACE)).is_err());
		}
		let short = "UNUIT-OBS 1\n1 1 1 - - 5=D7\nEND 1\n";
		assert!(compare(short.as_bytes(), io::sink(), Some(TRACE)).is_err());
		assert!(compare(TRACE.as_bytes(), io::sink(), Some(short)).is_err());
	}
	#[test]
	fn file_roundtrip() {
		let path = std::env::temp_dir().join(format!(
			"unuit-obs-{}-{}.test",
			std::process::id(),
			std::time::SystemTime::now()
				.duration_since(std::time::UNIX_EPOCH)
				.unwrap()
				.as_nanos()
		));
		assert!(monitor(&TRACE.as_bytes()[..20], io::sink(), &path, false).is_err());
		assert!(!path.exists());
		monitor(TRACE.as_bytes(), io::sink(), &path, false).unwrap();
		assert!(monitor(TRACE.as_bytes(), io::sink(), &path, false).is_err());
		assert_eq!(actions(&path).unwrap(), vec![(2, 3)]);
		monitor(TRACE.as_bytes(), io::sink(), &path, true).unwrap();
		std::fs::remove_file(path).unwrap();
	}
	#[test]
	fn reject_broken_stream() {
		for bad in [
			TRACE.replace("END 2\n", ""),
			TRACE.replace("7=B0", "5=D0"),
			TRACE.replace("2 1 2", "3 1 2"),
			TRACE.replace("END 2", "END 1"),
			TRACE.replace("5=R", "5=text"),
			format!("{TRACE}\n"),
			"UNUIT-OBS 1\nEND 0\n".into(),
		] {
			assert!(compare(bad.as_bytes(), io::sink(), None).is_err());
		}
	}
}
