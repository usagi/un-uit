//! Use the same text shaping and placements as the two interactive previews.
//! Only issue identities are compared. No labels or field values go to disk.
use super::*;
use std::collections::BTreeSet;
type Issue = (u16, u16, u8, bool, Id, &'static str);
type Metrics = std::collections::BTreeMap<Issue, (i32, i32, i64, usize)>;
fn inspect(doc: Document, fonts: &mut software::Fonts, metrics: &mut Metrics) -> BTreeSet<Issue> {
	let mut m = Studio::new();
	m.doc = doc;
	let mut out = BTreeSet::new();
	// Rasterization isn't needed. The canvas clips ink after layout and shaping.
	let mut scratch = [0];
	let mut c = Canvas::new(&mut scratch, 1, 1., fonts).unwrap();
	for width in [320u16, 390, 768, 1000, 1440] {
		for (scale, z) in SCALES.iter().enumerate() {
			for theme in 0..3 {
				for long in [false, true] {
					m.views[0] = Sample {
						theme,
						scale,
						long,
						scroll: 0.,
						issue: 0,
					};
					render(&m, &mut c, unuit::area(0., 0., width as f32, 640.), 0);
					for &(id, why, _) in m.issues.borrow()[0].iter() {
						let issue = (width, (z * 100.) as u16, theme as u8, long, id, why);
						out.insert(issue);
						if let Some(v) = m.metrics.borrow().get(&id) {
							metrics.insert(issue, *v);
						}
					}
				}
			}
		}
	}
	out
}
fn compare(
	current: &Document,
	old: Option<&Document>,
	now: &BTreeSet<Issue>,
	before: &BTreeSet<Issue>,
	metrics: &Metrics,
) -> (String, usize, usize) {
	let mut t = String::from("change\twidth\tscale\ttheme\ttext\tid\tissue\tcontrol_dip\tusable_dip\tcolumns\tactual_columns\n");
	let mut new = 0;
	let mut removed = 0;
	if let Some(old) = old {
		// Compare only common controls so an insertion alone never changes the order.
		let order = |a: &Document, b: &Document| {
			a.tree()
				.into_iter()
				.map(|(id, _)| id)
				.filter(|&id| {
					let n = a.get(id);
					n.enabled && n.kind != Group && b.nodes.iter().any(|v| v.id == id && v.kind == n.kind && v.enabled)
				})
				.collect::<Vec<_>>()
		};
		for (was, id) in order(old, current).into_iter().zip(order(current, old)) {
			if was != id {
				writeln!(t, "+\t-\t-\t-\t-\t{id}\t操作順変更\t-\t-\t-\t-").unwrap();
				new += 1;
			}
		}
		for n in &old.nodes {
			let reason = match current.nodes.iter().find(|p| p.id == n.id) {
				None => "要素消失",
				Some(p) if p.kind != n.kind => "種類変更",
				Some(p) if n.enabled && !p.enabled => "無効化",
				Some(p) if n.group != p.group => "親変更",
				_ => continue,
			};
			writeln!(t, "+\t-\t-\t-\t-\t{}\t{reason}\t-\t-\t-\t-", n.id).unwrap();
			new += 1
		}
	}
	for issue in now.union(before) {
		let sign = if old.is_none() {
			"*"
		} else if !before.contains(issue) {
			new += 1;
			"+"
		} else if !now.contains(issue) {
			removed += 1;
			"-"
		} else {
			"="
		};
		let (w, s, theme, long, id, why) = *issue;
		let dims = metrics
			.get(issue)
			.map(|(a, b, c, d)| format!("{a}\t{b}\t{c}\t{d}"))
			.unwrap_or_else(|| "-\t-\t-\t-".into());
		writeln!(
			t,
			"{sign}\t{w}\t{s}\t{}\t{}\t{id}\t{why}\t{dims}",
			["dark", "light", "contrast"][theme as usize],
			if long { "long" } else { "original" }
		)
		.unwrap()
	}
	(t, new, removed)
}
fn report(doc: Document, base: Option<Document>) -> std::io::Result<(String, usize)> {
	let routes = tape::audit_routes(&doc).map_err(std::io::Error::other)?;
	let mut fonts = software::Fonts::system()?;
	let mut metrics = Metrics::new();
	let before = base
		.as_ref()
		.map(|d| inspect(d.clone(), &mut fonts, &mut metrics))
		.unwrap_or_default();
	let now = inspect(doc.clone(), &mut fonts, &mut metrics);
	let (tsv, added, removed) = compare(&doc, base.as_ref(), &now, &before, &metrics);
	let file = document::save(std::path::Path::new("."), ".tsv", &tsv)?;
	Ok((
		format!(
			"150条件   操作経路 {routes}   指摘 {}   新規 {added}   解消候補 {removed}   {}",
			now.len(),
			file.display()
		),
		added,
	))
}
pub(super) fn launch(m: &mut Studio, delta: bool) {
	if m.pending.is_some() {
		m.status = "診断実行中".into();
		return;
	}
	if delta && m.baseline.is_none() {
		m.status = "先に「基準に設定」を押してください".into();
		return;
	}
	let Some(reply) = m.reply.clone() else { return };
	let doc = m.doc.clone();
	let old = if delta { m.baseline.clone() } else { None };
	let result = m.report.clone();
	m.pending = Some(m.design_epoch as u64);
	m.status = "150条件を診断中…".into();
	std::thread::spawn(move || {
		let message = report(doc, old).map(|r| r.0).unwrap_or_else(|e| format!("診断失敗   {e}"));
		*result.lock().unwrap() = Some(message);
		reply.post(Edit::Report);
	});
}
pub(super) fn finish(m: &mut Studio) {
	if let Some(msg) = m.report.lock().unwrap().take() {
		m.status = if m.pending.take() == Some(m.design_epoch as u64) {
			msg
		} else {
			format!("変更前の結果   {msg}")
		};
	}
}
pub(super) fn cli() -> native::Result<()> {
	let mut args = std::env::args_os().skip(2);
	let input = args.next().ok_or("--audit CURRENT.unui [BASE.unui]")?;
	let doc = document::read_file(std::path::Path::new(&input))?.0;
	let base = args
		.next()
		.map(|p| document::read_file(std::path::Path::new(&p)).map(|r| r.0))
		.transpose()?;
	if args.next().is_some() {
		return Err("unexpected arguments".into());
	}
	let (message, added) = report(doc, base)?;
	println!("{message}");
	if added > 0 {
		return Err("new findings".into());
	}
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn compare_by_identity() {
		let mut m = Studio::new();
		let base = m.doc.clone();
		let old = BTreeSet::from([(320, 200, 1, true, 101, "省略")]);
		let new = BTreeSet::from([(320, 200, 1, true, 101, "省略のみ")]);
		assert_eq!(compare(&m.doc, Some(&base), &old, &old, &Metrics::new()).1, 0);
		let (tsv, n, gone) = compare(&m.doc, Some(&base), &new, &old, &Metrics::new());
		assert_eq!((n, gone), (1, 1));
		assert!(!tsv.contains("夜明け"));
		m.dispatch(Edit::Action(10)).unwrap();
		assert_eq!(compare(&m.doc, Some(&base), &old, &old, &Metrics::new()).1, 0);
		m.dispatch(Edit::Drop(103, 101)).unwrap();
		assert!(compare(&m.doc, Some(&base), &old, &old, &Metrics::new()).0.contains("操作順変更"));
		m.dispatch(Edit::Action(45)).unwrap();
		assert!(compare(&m.doc, Some(&base), &old, &old, &Metrics::new()).0.contains("要素消失"));
	}
}
