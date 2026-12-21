//! cargo run --example text_canvas --no-default-features --features ellipsis
//! The host owns this 8-bit coverage buffer. There is no window or toolkit canvas.
use unuit_desktop::{TextCache, TextEngine, TextError, TextMode, TextPlan, TextStyle};

fn mask(engine: &mut TextEngine, plan: &TextPlan, width: usize, height: usize) -> Result<Vec<u8>, TextError> {
	let mut mask = vec![0u8; width * height];
	engine.text_pixels(plan, 0xffffff, |x, y, [_, _, _, a]| {
		let (Ok(x), Ok(y)) = (usize::try_from(x), usize::try_from(y)) else {
			return;
		};
		if x < width && y < height {
			let dst = &mut mask[y * width + x];
			*dst = a + ((255 - a as u16) * *dst as u16 / 255) as u8;
		}
	})?;
	Ok(mask)
}
fn main() {
	let mut engine = TextEngine::new(1.25).unwrap();
	let title = TextStyle {
		size: 15.,
		weight: 500,
		line_height: 22.,
	};
	let path = "D:/Production/Workspaces/Studio/Applications/Preview/Editor-02.exe";
	let family = engine.select_font(&["Yu Gothic UI", "Noto Sans CJK JP", "DejaVu Sans"]);
	println!("Preferred family: {family:?}");
	let mut cache = TextCache::new(32);
	let plan = cache.prepare(&mut engine, title, path, TextMode::Middle(240.)).unwrap();
	let pixels = mask(&mut engine, &plan, 300, 32).unwrap();
	println!("{} ({} bytes of coverage)", plan.display(), pixels.len());
	assert_eq!(plan.original(), path);
}

#[test]
fn retained_mask() {
	let mut engine = TextEngine::new(1.).unwrap();
	let mut other = TextEngine::new(1.).unwrap();
	let style = TextStyle {
		size: 15.,
		weight: 500,
		line_height: 22.,
	};
	let paths = [
		"D:/Workspace/Applications/Preview/Editor-01.exe",
		"D:/Workspace/Applications/Preview/Editor-02.exe",
	];
	for scale in [1., 1.25, 1.5, 1.75, 2.] {
		assert!(engine.set_scale(scale));
		let [a, b] = paths.map(|p| engine.prepare(style, p, TextMode::Middle(210.)).unwrap());
		assert_eq!(a.original(), paths[0]);
		assert!(a.elided() && b.elided());
		assert_ne!(a.display(), b.display());
		let (w, h) = ((210. * scale).ceil() as usize, (22. * scale).ceil() as usize);
		let first = mask(&mut engine, &a, w, h).unwrap();
		assert_ne!(first, mask(&mut engine, &b, w, h).unwrap());
		assert_eq!(first, mask(&mut engine, &a, w, h).unwrap());
		assert_eq!(mask(&mut other, &a, w, h), Err(TextError::StalePlan));
		let version = "2.2.0-rc.1.test.12345";
		let last = engine.prepare(style, version, TextMode::Natural).unwrap();
		let next = engine.prepare(style, "2.2.0-rc.1.test.12346", TextMode::Natural).unwrap();
		let width = (last.size().width * scale).ceil() as usize;
		assert_ne!(
			mask(&mut engine, &last, width, h).unwrap(),
			mask(&mut engine, &next, width, h).unwrap()
		);
		let two = engine.prepare(style, "First\nSecond", TextMode::Natural).unwrap();
		assert!((two.size().height - 44.).abs() < 0.01);
		assert!(engine.set_scale(scale + 0.25));
		assert_eq!(mask(&mut engine, &a, w, h), Err(TextError::StalePlan));
	}
	assert!(matches!(
		engine.prepare(TextStyle { size: 0., ..style }, "", TextMode::Natural),
		Err(TextError::InvalidStyle)
	));
}
