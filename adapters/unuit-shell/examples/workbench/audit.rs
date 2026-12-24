//! Observe the exact text runs used for drawing, before the scrolling viewport clips them.
use super::*;
use standard::Prepared;
pub(super) struct Audit<'a, 'b> {
	pub canvas: &'a mut Canvas<'b>,
	pub runs: Vec<(Bounds, String, bool)>,
	pub cuts: Vec<(Bounds, &'static str)>,
	pub clip: Option<Bounds>,
}
pub(super) fn intersect(a: Bounds, b: Bounds) -> Bounds {
	let x = a.x.max(b.x);
	let y = a.y.max(b.y);
	unuit::area(
		x,
		y,
		((a.x + a.w).min(b.x + b.w) - x).max(0.),
		((a.y + a.h).min(b.y + b.h) - y).max(0.),
	)
}
impl Surface for Audit<'_, '_> {
	type Text = std::sync::Arc<software::Run>;
	fn prepare(&mut self, t: &str, size: f32, h: f32, mode: Mode) -> Result<Self::Text, Error> {
		self.canvas.prepare(t, size, h, mode)
	}
	fn text(&mut self, b: Bounds, r: &Self::Text, color: u32, scroll: f32) {
		let plan = r.plan();
		self.runs.push((b, plan.display().to_string(), plan.elided()));
		if plan.elided() || plan.lines().any(|l| l.width() > b.w + 0.5) || scroll > 0.5 {
			self.cuts.push((
				b,
				if plan.display().trim_matches(['…', ' ', '.']).is_empty() {
					"省略のみ"
				} else if plan.elided() {
					"省略"
				} else {
					"表示幅不足"
				},
			));
		}
		if let Some(clip) = self.clip {
			self.canvas.clipped(clip, |c| c.text(b, r, color, scroll)).unwrap()
		} else {
			self.canvas.text(b, r, color, scroll)
		}
	}
	fn rect(&mut self, b: Bounds, r: f32, color: u32, stroke: f32) {
		if let Some(clip) = self.clip {
			self.canvas.clipped(clip, |c| c.rect(b, r, color, stroke)).unwrap()
		} else {
			self.canvas.rect(b, r, color, stroke)
		}
	}
	fn clipped<R>(&mut self, b: Bounds, draw: impl FnOnce(&mut Self) -> R) -> Result<R, Error> {
		let old = self.clip;
		self.clip = Some(old.map_or(b, |p| intersect(p, b)));
		let result = draw(self);
		self.clip = old;
		Ok(result)
	}
}
pub(super) fn check(rects: &[(Id, Bounds, bool)], cuts: &[(Bounds, &'static str)], issues: &mut Vec<(Id, &'static str)>) {
	for (i, &(id, r, on)) in rects.iter().enumerate() {
		if on && (r.w < 32. || r.h < 32.) {
			issues.push((id, "操作域 <32"))
		}
		if on {
			for &(other, b, active) in &rects[..i] {
				let overlap = intersect(r, b);
				if active && overlap.w > 0.5 && overlap.h > 0.5 {
					issues.extend([(id, "操作域重複"), (other, "操作域重複")])
				}
			}
		}
		for &(b, reason) in cuts {
			if r.contains(b.x + b.w * 0.5, b.y + b.h * 0.5) {
				issues.push((id, reason))
			}
		}
	}
}
