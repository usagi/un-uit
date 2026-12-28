//! Run only trusted disposable drivers. No executable names or paths come
//! from the route. Windows with different lifetimes must have different guards.
use crate::{
	observe::{self, Snapshot},
	timeline::{Signal, Timeline},
};
use std::{
	fs,
	io::{self, BufRead, BufReader, Read, Write},
	path::Path,
	process::{Command, Stdio},
	sync::mpsc,
	thread,
	time::{Duration, Instant},
};
fn err(s: impl Into<String>) -> io::Error {
	io::Error::other(s.into())
}

/// A step is one-based. In interactive mode the callback may wait for
/// permission before sending a stimulus. Keep event processing in the
/// product independent of this wait. Return an error to abort.
pub fn play(
	t: &Timeline,
	frames: Option<&Path>,
	mut before: impl FnMut(usize, bool) -> io::Result<()>,
	mut observed: impl FnMut(usize, &Snapshot),
) -> io::Result<()> {
	let mut d = Command::new(std::env::var_os("UNUIT_DRIVER").ok_or_else(|| err("set UNUIT_DRIVER to a trusted test driver"))?);
	if let Some(p) = std::env::var_os("UNUIT_FIXTURE") {
		d.arg(p);
	}
	d.env_remove("UNUIT_FRAMES");
	if let Some(path) = frames {
		fs::create_dir(path)?;
		d.env("UNUIT_FRAMES", path.canonicalize()?);
	}
	let routed = t.steps().iter().any(|s| s.state.window != t.steps()[0].state.window) || std::env::var_os("UNUIT_ROUTED").is_some();
	if routed {
		d.env("UNUIT_ROUTED", "1");
	}
	let mut child = d.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
	let mut tx = child.stdin.take().unwrap();
	let mut pipe = BufReader::new(child.stdout.take().unwrap());
	let (send, rx) = mpsc::sync_channel(8);
	thread::spawn(move || {
		loop {
			let mut s = String::new();
			match pipe.by_ref().take(32768).read_line(&mut s) {
				Ok(0) => break,
				Ok(_) if s.ends_with('\n') => {
					if send.send(Ok(s.replace("\r\n", "\n"))).is_err() {
						break;
					}
				}
				_ => {
					let _ = send.send(Err(err("broken driver response")));
					break;
				}
			}
		}
	});
	let result = (|| {
		let mut last = std::collections::BTreeMap::new();
		for (i, (step, rule)) in t.steps().iter().zip(t.barriers()).enumerate() {
			let n = i + 1;
			before(n, rule.pause)?;
			let deadline = Instant::now() + Duration::from_millis(rule.timeout_ms.into());
			let receive = || {
				rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
					.map_err(|e| err(format!("step {n}: {e}")))?
			};
			let w = step.state.window;
			if routed && step.action.is_some() {
				let previous = last.get(&w).ok_or_else(|| err(format!("step {n}: missing target precondition")))?;
				writeln!(tx, "? {n} {w}")?;
				let (site, a) = observe::parse(&receive()?, n)?;
				if a.is_some()
					|| &site != previous
					|| site
						.gates
						.iter()
						.any(|(id, g)| *id == u32::MAX - 1 && matches!(g, observe::Gate::Disabled(_)))
				{
					return Err(err(format!("step {n}: target changed before input")));
				}
			}
			let a = step.action.map_or_else(|| "-".into(), |a| a.to_string());
			if routed {
				writeln!(tx, "{n} {a} {w}")?;
			} else {
				writeln!(tx, "{n} {a}")?;
			}
			let mut pending = rule.signals.iter().peekable();
			let response = loop {
				let line = receive()?;
				if let Some(raw) = line.strip_prefix("! ") {
					let mut parts = raw.split_ascii_whitespace();
					let number = parts.next().and_then(|v| v.parse().ok());
					let window = parts.next().and_then(|v| v.parse().ok());
					let signal = Signal::from_token(parts.next().unwrap_or(""))?;
					if parts.next().is_some() {
						return Err(err("invalid completion"));
					}
					if number == Some(n) && window == Some(w) && pending.peek() == Some(&&signal) {
						pending.next();
					}
					if Instant::now() >= deadline {
						return Err(err("completion timed out"));
					}
					continue;
				}
				break line;
			};
			let (state, action) = observe::parse(&response, n)?;
			observed(n, &state);
			if let Some(missing) = pending.next() {
				return Err(err(format!("step {n}: missing {}", missing.token())));
			}
			if state != step.state || action != step.action {
				return Err(err(format!(
					"step {n}: expected {}got {}",
					step.state.line(n, step.action),
					response
				)));
			}
			last.insert(w, state);
		}
		Ok(())
	})();
	drop(tx);
	let finish = Instant::now() + Duration::from_secs(3);
	while child.try_wait()?.is_none() {
		if Instant::now() >= finish {
			let _ = child.kill();
			break;
		}
		thread::sleep(Duration::from_millis(10));
	}
	let status = child.wait()?;
	result?;
	if !status.success() {
		return Err(err(format!("driver exited {status}")));
	}
	match rx.recv_timeout(Duration::from_secs(1)) {
		Err(mpsc::RecvTimeoutError::Disconnected) => Ok(()),
		_ => Err(err("extra transition or open output after final step")),
	}
}

struct Frame {
	w: u32,
	h: u32,
	rgb: Vec<u8>,
}
impl Frame {
	fn read(path: &Path) -> io::Result<Self> {
		let meta = path.symlink_metadata()?;
		if !meta.is_file() || meta.len() > 64 * 1024 * 1024 {
			return Err(err("invalid frame file"));
		}
		let mut data = vec![];
		fs::File::open(path)?.take(64 * 1024 * 1024 + 1).read_to_end(&mut data)?;
		let mut lines = data.splitn(4, |&c| c == 10);
		let bad = || err("expected bounded P6 RGB frame");
		if lines.next() != Some(&b"P6"[..]) {
			return Err(bad());
		}
		let (w, h) = std::str::from_utf8(lines.next().ok_or_else(bad)?)
			.ok()
			.and_then(|s| s.split_once(' '))
			.ok_or_else(bad)?;
		let w: u32 = w.parse().map_err(|_| bad())?;
		let h: u32 = h.parse().map_err(|_| bad())?;
		if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 20_000_000 || lines.next() != Some(&b"255"[..]) {
			return Err(bad());
		}
		let rgb = lines.next().ok_or_else(bad)?;
		if rgb.len() != (w * h * 3) as usize {
			return Err(bad());
		}
		Ok(Self { w, h, rgb: rgb.to_vec() })
	}
	fn bmp(&self, path: &Path) -> io::Result<()> {
		let mut out = io::BufWriter::new(fs::File::create_new(path)?);
		out.write_all(b"BM")?;
		for n in [
			54 + self.w * self.h * 4,
			0,
			54,
			40,
			self.w,
			self.h,
			(32 << 16) | 1,
			0,
			0,
			0,
			0,
			0,
			0,
		] {
			out.write_all(&n.to_le_bytes())?;
		}
		for row in self.rgb.chunks_exact(self.w as usize * 3).rev() {
			for p in row.as_chunks::<3>().0 {
				out.write_all(&[p[2], p[1], p[0], 255])?;
			}
		}
		out.flush()
	}
}
fn compare(a: Frame, mut b: Frame, out: &Path) -> io::Result<usize> {
	a.bmp(&out.join("expected.bmp"))?;
	b.bmp(&out.join("actual.bmp"))?;
	let same_size = (a.w, a.h) == (b.w, b.h);
	let mut count = 0;
	for (i, p) in b.rgb.as_chunks_mut::<3>().0.iter_mut().enumerate() {
		let x = i % b.w as usize;
		let y = i / b.w as usize;
		let j = (y * a.w as usize + x) * 3;
		if x < a.w as usize && y < a.h as usize && a.rgb[j..j + 3] == *p {
			for c in p {
				*c /= 4;
			}
		} else {
			count += 1;
			p.copy_from_slice(&[255, 64, 113])
		}
	}
	b.bmp(&out.join("difference.bmp"))?;
	fs::write(
		out.join("index.html"),
		format!(
			r#"<!doctype html><meta charset="utf-8"><title>Workbench / comparison</title>
<style>body{{background:#121828;color:#fafafa;font:16px system-ui;margin:3vw}}main{{display:grid;grid-template-columns:1fr 1fr;gap:2vw}}img{{width:100%;margin-top:10px}}a{{color:#98e5dc}}</style>
<h2>Expected and observed frames</h2><main><a href="expected.bmp">Expected · {} × {}<img src="expected.bmp"></a><a href="actual.bmp">Observed · {} × {}<img src="actual.bmp"></a></main><p>{count} changed pixels in observed frame · <a href="difference.bmp">Open difference</a></p><img src="difference.bmp">"#,
			a.w, a.h, b.w, b.h
		),
	)?;
	if !same_size {
		return Err(err("frame dimensions changed"));
	}
	Ok(count)
}

/// Each .route or .plan runs in a fresh driver. Capture is explicitly
/// opt-in. The fixture must mask private regions before writing N.ppm.
/// Reference frames live under NAME.route.frames or NAME.plan.frames.
/// Compare the first failed step; a passing route also checks any supplied
/// pixel baselines. Never update baselines on failure.
pub fn batch(input: &Path, out: &Path, capture: bool) -> io::Result<()> {
	let mut files = vec![];
	for item in fs::read_dir(input)? {
		let item = item?;
		if item.file_type()?.is_file() && matches!(item.path().extension().and_then(|s| s.to_str()), Some("route" | "plan")) {
			files.push(item.path());
		}
	}
	if files.is_empty() {
		return Err(err("no routes"));
	}
	files.sort();
	fs::create_dir(out)?;
	let mut report = fs::File::create_new(out.join("results.txt"))?;
	let mut failures = 0;
	for (i, p) in files.iter().enumerate() {
		let case = out.join(format!("{:03}", i + 1));
		fs::create_dir(&case)?;
		let frames = case.join("frames");
		let mut step = 0;
		let result = Timeline::load(p).and_then(|t| {
			play(
				&t,
				capture.then_some(frames.as_path()),
				|n, _| {
					step = n;
					Ok(())
				},
				|_, _| {},
			)
		});
		let mut failure = result.err().map(|e| e.to_string());
		if capture {
			let mut name = p.as_os_str().to_owned();
			name.push(".frames");
			let base = Path::new(&name);
			let start = if failure.is_some() { step.max(1) } else { 1 };
			for n in start..=step {
				let file = format!("{n}.ppm");
				let result = (|| -> io::Result<Option<usize>> {
					let actual = Frame::read(&frames.join(&file))?;
					let expected = base.join(file);
					if !expected.try_exists()? {
						if failure.is_some() {
							return Err(err("no reference frame"));
						}
						return Ok(None);
					}
					let a = Frame::read(&expected)?;
					if failure.is_none() && (a.w, a.h, &a.rgb) == (actual.w, actual.h, &actual.rgb) {
						return Ok(None);
					}
					compare(a, actual, &case).map(Some)
				})();
				let note = match result {
					Ok(None) => continue,
					Ok(Some(k)) => format!("{k} different pixels"),
					Err(e) => e.to_string(),
				};
				let description = format!("step {n}: {note}");
				if let Some(reason) = failure.as_mut() {
					reason.push_str(&format!("; {description}"))
				} else {
					failure = Some(description)
				}
				break;
			}
		}
		let verdict = match failure {
			Some(reason) => {
				failures += 1;
				format!("FAIL {reason}")
			}
			None => "PASS".into(),
		};
		writeln!(report, "{:03} {:?} {verdict}", i + 1, p.file_name().unwrap())?;
	}
	if failures > 0 {
		return Err(err(format!("{failures} of {} routes failed", files.len())));
	}
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn compare_pixels_and_reject_truncated_frame() {
		let dir = std::env::temp_dir().join(format!(
			"unuit-pixels-{}-{}",
			std::process::id(),
			std::time::SystemTime::now()
				.duration_since(std::time::UNIX_EPOCH)
				.unwrap()
				.as_nanos()
		));
		fs::create_dir(&dir).unwrap();
		let p = dir.join("sample.ppm");
		fs::write(&p, b"P6\n2 1\n255\nabcdef").unwrap();
		let a = Frame::read(&p).unwrap();
		let mut b = Frame::read(&p).unwrap();
		b.rgb[1] = 1;
		assert_eq!(compare(a, b, &dir).unwrap(), 1);
		assert_eq!(&fs::read(dir.join("difference.bmp")).unwrap()[54..58], &[113, 64, 255, 255]);
		fs::write(&p, b"P6\n2 1\n255\nabc").unwrap();
		assert!(Frame::read(&p).is_err());
		fs::remove_dir_all(dir).unwrap();
	}
}
