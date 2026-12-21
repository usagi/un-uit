//! Isolated offscreen measurement. No host window, input capture or presentation.
#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() -> windows::core::Result<()> {
	use std::time::Instant;
	use unuit_d2d::{Align, Alpha, Canvas, Color, area};
	use windows::Win32::System::Threading::{GR_GDIOBJECTS, GetCurrentProcess, GetGuiResources};
	fn count() -> u32 {
		// SAFETY: the current process pseudo-handle is valid for this call.
		unsafe { GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS) }
	}
	fn sample(dpi: u32, frames: usize) -> windows::core::Result<()> {
		let mut c = Canvas::new(320 * dpi / 96, 200 * dpi / 96, dpi as f32, Alpha::Premultiplied)?;
		let text = c.font("Yu Gothic UI", "ja-JP", 16., true, Align::Center)?;
		let white = Color::rgb(0xffffff);
		let mut timings = Vec::with_capacity(frames);
		for i in 0..frames + 8 {
			let start = Instant::now();
			c.draw(Color::TRANSPARENT, |f| {
				f.line((144., 80.), (176., 80.), 2., white)?;
				f.line((160., 64.), (160., 96.), 2., white)?;
				f.circle((160., 80.), 44., 3., Color::rgba(0, 100))?;
				f.arc((160., 80.), 44., (i % 91) as f32 / 90., 3., Color::rgb(0x62ead4))?;
				f.fill(area(40., 140., 240., 40.), 10., Color::rgba(0x071828, 210))?;
				f.text(&text, "正面を向いてください", area(40., 140., 240., 40.), white)
			})?;
			if i >= 8 {
				timings.push(start.elapsed());
			}
		}
		if frames > 0 {
			timings.sort_unstable();
			println!(
				"{dpi} DPI, {frames} frames: median {:?}, p95 {:?}",
				timings[frames / 2],
				timings[(frames * 95).div_ceil(100) - 1]
			);
		}
		Ok(())
	}
	for dpi in [96, 144, 192] {
		sample(dpi, 300)?;
	}
	// Keep a DC alive: a zero count would also indicate API failure.
	let anchor = Canvas::new(16, 16, 96., Alpha::Opaque)?;
	let before = count();
	assert!(before > 0);
	for _ in 0..64 {
		sample(96, 0)?;
	}
	let after = count();
	println!("GDI objects before/after 64 create/draw/drop cycles: {before}/{after}");
	assert_eq!(before, after);
	drop(anchor);
	Ok(())
}
