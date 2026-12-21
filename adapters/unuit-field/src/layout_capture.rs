//! Opt-in snapshots of final logical rectangles, without labels, values or pixels.
use std::{collections::BTreeMap, fmt::Write};

#[derive(Debug)]
pub struct LayoutCapture {
	size: [f32; 2],
	items: BTreeMap<u32, [f32; 4]>,
}
impl LayoutCapture {
	pub fn new(size: [f32; 2]) -> Result<Self, String> {
		if !size.iter().all(|v| (1.0..=65536.).contains(v)) {
			return Err("invalid parent size".into());
		}
		Ok(Self {
			size,
			items: BTreeMap::new(),
		})
	}
	/// Record one final draw/hit rectangle relative to the parent origin.
	pub fn record(&mut self, id: u32, rect: [f32; 4]) -> Result<(), String> {
		let [x, y, w, h] = rect;
		if !(x >= 0. && y >= 0. && w >= 1. && h >= 1. && x + w <= self.size[0] && y + h <= self.size[1]) {
			return Err(format!("#{id}: invalid bounds"));
		}
		if self.items.contains_key(&id) {
			return Err(format!("duplicate #{id}"));
		}
		self.items.insert(id, rect);
		Ok(())
	}
	pub fn encode(&self) -> Result<String, String> {
		if self.items.is_empty() {
			return Err("empty capture".into());
		}
		let [w, h] = self.size;
		let mut s = format!("UNFRAME 1 {w} {h}\n");
		for (id, [x, y, w, h]) in &self.items {
			writeln!(s, "{id} {x} {y} {w} {h}").unwrap()
		}
		Ok(s)
	}
	pub fn parse(src: &str) -> Result<Self, String> {
		let mut lines = src
			.lines()
			.map(|l| l.split_whitespace().collect::<Vec<_>>())
			.filter(|l| !l.is_empty());
		let head = lines.next().unwrap_or_default();
		let ["UNFRAME", "1", w, h] = head.as_slice() else {
			return Err("expected UNFRAME 1 width height".into());
		};
		let n = |s: &str| s.parse::<f32>().map_err(|_| format!("invalid DIP: {s}"));
		let mut c = Self::new([n(w)?, n(h)?])?;
		for line in lines {
			let [id, x, y, w, h] = line.as_slice() else {
				return Err("expected id x y width height".into());
			};
			c.record(id.parse().map_err(|_| "invalid ID")?, [n(x)?, n(y)?, n(w)?, n(h)?])?;
		}
		if c.items.is_empty() {
			return Err("empty capture".into());
		}
		Ok(c)
	}
	/// Produce an unbound UNRECT capture for Workbench import. Require two
	/// independent size changes, so cross-axis motion cannot masquerade as anchoring.
	pub fn infer(frames: &[Self]) -> Result<String, String> {
		let base = frames.first().ok_or("missing samples")?;
		let [w, h] = base.size;
		let mut min = base.size;
		let mut longest = [0f32; 2];
		for f in frames {
			if f.items.is_empty() || f.items.keys().ne(base.items.keys()) {
				return Err("inconsistent IDs across samples".into());
			}
			let d = [f.size[0] - w, f.size[1] - h];
			if d[0].hypot(d[1]) > longest[0].hypot(longest[1]) {
				longest = d
			}
			for (m, v) in min.iter_mut().zip(f.size) {
				*m = m.min(v)
			}
		}
		let [a, b] = longest;
		if !frames
			.iter()
			.any(|f| (a * (f.size[1] - h) - b * (f.size[0] - w)).abs() > 0.1 * a.hypot(b))
		{
			return Err("vary width and height independently".into());
		}
		let mut out = format!("UNRECT 1 {w} {h} {} {}\n", min[0], min[1]);
		for (&id, r) in &base.items {
			let axis = |k: usize, letters: &str| -> Result<char, String> {
				let mut found = None;
				for (letter, (shift, grow)) in letters.chars().zip([(0., 0.), (1., 0.), (0., 1.), (0.5, 0.)]) {
					if frames.iter().all(|f| {
						let d = f.size[k] - base.size[k];
						let v = f.items[&id];
						(r[k] + d * shift - v[k]).abs() <= 0.01 && (r[k + 2] + d * grow - v[k + 2]).abs() <= 0.01
					}) {
						if found.is_some() {
							return Err(format!("#{id}: ambiguous anchor"));
						}
						found = Some(letter)
					}
				}
				found.ok_or_else(|| {
					format!(
						"#{id}: inconsistent {} axis, check breakpoints or DPI",
						["horizontal", "vertical"][k]
					)
				})
			};
			let [x, y, rw, rh] = r;
			writeln!(out, "{id} {}{} {x} {y} {rw} {rh}", axis(0, "LRXC")?, axis(1, "TBYC")?).unwrap();
		}
		Ok(out)
	}
}
#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn independent_samples() {
		let sample = |x: f32, y: f32| {
			let mut f = LayoutCapture::new([200. + x, 150. + y]).unwrap();
			for (id, r) in [
				(3, [20. + x / 2., 20. + y / 2., 30., 20.]),
				(1, [0., 0., 50. + x, 50. + y]),
				(2, [160. + x, 120. + y, 40., 30.]),
				(4, [1., 1., 10., 10.]),
			] {
				f.record(id, r).unwrap()
			}
			assert!(f.record(4, [1.; 4]).is_err());
			LayoutCapture::parse(&f.encode().unwrap()).unwrap()
		};
		let mut f = [sample(0., 0.), sample(50., 0.), sample(0., 80.), sample(20., 40.)];
		let s = LayoutCapture::infer(&f).unwrap();
		for tag in ["1 XY", "2 RB", "3 CC", "4 LT"] {
			assert!(s.contains(tag))
		}
		assert!(LayoutCapture::infer(&[sample(0., 0.), sample(1., 1.), sample(3., 3.)]).is_err());
		f[3].items.get_mut(&1).unwrap()[2] += 1.;
		assert!(LayoutCapture::infer(&f).is_err());
		f[3].items.remove(&1);
		assert!(LayoutCapture::infer(&f).is_err());
		assert!(LayoutCapture::parse("UNFRAME 1 200 150\n1 1 NaN 40 20").is_err());
	}
}
