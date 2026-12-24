//! Optional host geometry, independent of the form's automatic layout.
//! UNRECT 1 base_width base_height min_width min_height
//! id kind link-or-~ anchor x y width height (whitespace separated).
use super::Document;
use std::fmt::Write;
use unuit::{Bounds, area};

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Slot {
	pub id: u32,
	pub anchor: [u8; 2],
	pub rect: Bounds,
}
impl Slot {
	pub fn resolve(self, dx: f32, dy: f32) -> Bounds {
		let mut b = self.rect;
		match self.anchor[0] {
			b'C' => b.x += dx * 0.5,
			b'R' => b.x += dx,
			b'X' => b.w += dx,
			_ => {}
		}
		match self.anchor[1] {
			b'C' => b.y += dy * 0.5,
			b'B' => b.y += dy,
			b'Y' => b.h += dy,
			_ => {}
		}
		b
	}
}
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Map {
	pub base: [f32; 2],
	pub min: [f32; 2],
	pub slots: Vec<Slot>,
}
fn number(s: &str) -> Result<f32, String> {
	s.parse::<f32>()
		.ok()
		.filter(|v| v.is_finite() && (0.0..=65536.).contains(v))
		.ok_or_else(|| format!("invalid DIP: {s}"))
}
impl Map {
	pub fn parse(doc: &Document, src: &str) -> Result<Self, String> {
		let mut lines = src.lines().filter(|s| !s.trim().is_empty());
		let head = lines.next().unwrap_or_default().split_whitespace().collect::<Vec<_>>();
		let ["UNRECT", "1", w, h, mw, mh] = head.as_slice() else {
			return Err("expected UNRECT 1 width height min_width min_height".into());
		};
		let mut map = Self {
			base: [number(w)?, number(h)?],
			min: [number(mw)?, number(mh)?],
			slots: vec![],
		};
		for line in lines {
			let fields = line.split_whitespace().collect::<Vec<_>>();
			let [id, kind, key, anchor, x, y, w, h] = fields.as_slice() else {
				return Err("expected id kind link anchor x y width height".into());
			};
			let id = id.parse::<u32>().map_err(|_| "invalid ID")?;
			let n = doc.nodes.iter().find(|n| n.id == id).ok_or_else(|| format!("unknown #{id}"))?;
			if n.kind.tag() != *kind || (if n.link.is_empty() { "~" } else { &n.link }) != *key {
				return Err(format!("#{id}: kind or binding changed"));
			}
			if map.slots.iter().any(|r| r.id == id) {
				return Err(format!("duplicate #{id}"));
			}
			let [a @ (b'L' | b'R' | b'X' | b'C'), b @ (b'T' | b'B' | b'Y' | b'C')] = anchor.as_bytes() else {
				return Err(format!("#{id}: expected L/R/X/C and T/B/Y/C"));
			};
			map.slots.push(Slot {
				id,
				anchor: [*a, *b],
				rect: area(number(x)?, number(y)?, number(w)?, number(h)?),
			});
		}
		map.validate()?;
		Ok(map)
	}
	pub fn validate(&self) -> Result<(), String> {
		if self.slots.is_empty() || (0..2).any(|k| self.min[k] < 1. || self.min[k] > self.base[k]) {
			return Err("invalid host size or empty layout".into());
		}
		// Each edge is affine along one independent axis. Require a separating
		// axis across the full range, including intermediate sizes.
		let at = |s: Slot, size: [f32; 2]| s.resolve(size[0] - self.base[0], size[1] - self.base[1]);
		let max = [65536.; 2];
		for (i, &a) in self.slots.iter().enumerate() {
			let lo = at(a, self.min);
			let hi = at(a, max);
			if !(lo.x >= 0. && lo.y >= 0. && lo.w >= 1. && lo.h >= 1. && lo.right() <= self.min[0] && lo.bottom() <= self.min[1]) {
				return Err(format!("#{}: outside canvas or too small", a.id));
			}
			for &b in &self.slots[..i] {
				let l = at(b, self.min);
				let h = at(b, max);
				if !(lo.right() <= l.x && hi.right() <= h.x
					|| l.right() <= lo.x && h.right() <= hi.x
					|| lo.bottom() <= l.y && hi.bottom() <= h.y
					|| l.bottom() <= lo.y && h.bottom() <= hi.y)
				{
					return Err(format!("#{} / #{}: overlap", a.id, b.id));
				}
			}
		}
		Ok(())
	}
	#[cfg_attr(not(test), allow(dead_code))]
	pub fn encode(&self, doc: &Document) -> String {
		let [w, h] = self.base;
		let [mw, mh] = self.min;
		let mut s = format!("UNRECT 1 {w} {h} {mw} {mh}\n");
		for a in &self.slots {
			let n = doc.get(a.id);
			let b = a.rect;
			writeln!(
				s,
				"{} {} {} {}{} {} {} {} {}",
				a.id,
				n.kind.tag(),
				if n.link.is_empty() { "~" } else { &n.link },
				a.anchor[0] as char,
				a.anchor[1] as char,
				b.x,
				b.y,
				b.w,
				b.h
			)
			.unwrap();
		}
		s
	}
	pub fn rust(&self) -> String {
		let mut s = format!(
			"// Generated host rectangles in logical units.\npub const BASE: [f32;2] = {:?};\npub const MIN: [f32;2] = {:?};\n",
			self.base, self.min
		);
		s.push_str("pub fn bounds(id:u32, width:f32, height:f32)->Option<[f32;4]>{\n    if !(MIN[0]..=65536.).contains(&width) || !(MIN[1]..=65536.).contains(&height) {return None}\n    let dx=width-BASE[0]; let dy=height-BASE[1];\n    let _=(dx,dy);\n    Some(match id {\n");
		for a in &self.slots {
			let b = a.rect;
			let [x, y] = a.anchor;
			let part = |v: f32, on: bool, d: &str| if on { format!("{v:?}+{d}") } else { format!("{v:?}") };
			writeln!(
				s,
				"        {} => [{}, {}, {}, {}],",
				a.id,
				part(b.x, x == b'R' || x == b'C', if x == b'C' { "dx*0.5" } else { "dx" }),
				part(b.y, y == b'B' || y == b'C', if y == b'C' { "dy*0.5" } else { "dy" }),
				part(b.w, x == b'X', "dx"),
				part(b.h, y == b'Y', "dy")
			)
			.unwrap();
		}
		s.push_str("        _ => return None,\n    })\n}\n");
		s
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn anchors_and_partial_import() {
		let src = "UNUIT\t3\t4\t3\n1\t0\tgroup\t1\t1\t0\t8\t0\t1\t\t0\tRoot\n2\t1\taction\t1\t1\t0\t8\t0\t1\tstart\t0\tStart\n3\t1\taction\t1\t1\t0\t8\t0\t1\tstop\t0\tStop\n";
		let (doc, _) = Document::parse(src).unwrap();
		let one = "UNRECT 1 800 600 640 480\n2 action start RB 650 500 100 50\n";
		let m = Map::parse(&doc, one).unwrap();
		assert_eq!(m.slots[0].resolve(-160., -120.), area(490., 380., 100., 50.));
		assert_eq!(Map::parse(&doc, &m.encode(&doc)).unwrap(), m);
		assert!(!m.rust().contains("3 =>"));
		let parse = |line: &str| Map::parse(&doc, &format!("{one}{line}"));
		let both = parse("3 action stop XY 10 10 600 400").unwrap();
		assert_eq!(both.slots[1].resolve(10., 20.), area(10., 10., 610., 420.));
		for line in [
			"3 action stop LT 500 390 40 20",
			"3 action stop LT 700 100 30 10",
			"3 action stop LT NaN 0 20 30",
			"3 action renamed RT 0 0 10 10",
			"3 action stop LT 0 0 0 1",
			"2 action start LT 0 0 1 1",
			"4 action stop LT 0 0 1 1",
		] {
			assert!(parse(line).is_err(), "{line}");
		}
	}
}
