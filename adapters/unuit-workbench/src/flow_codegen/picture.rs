use super::{SampleInk, Samples, ViewSample};
use std::fmt::Write;

/// Geometry in thousandths of the view. Text is a local slot, never a string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Draw {
	/// Closed even-odd polygon.
	Fill {
		points: Vec<[u16; 2]>,
		ink: SampleInk,
	},
	/// Closed contours, even-odd rule. None begins a clip; Some fills.
	Compound {
		contours: Vec<Vec<[u16; 2]>>,
		ink: Option<SampleInk>,
	},
	/// Clip (at most eight levels) lasting through the matching EndClip.
	Clip {
		points: Vec<[u16; 2]>,
	},
	EndClip,
	CurveText {
		points: [[u16; 2]; 4],
		size: u16,
		slot: u16,
		ink: SampleInk,
	},
	Gradient {
		rect: [u16; 4],
		from: SampleInk,
		to: SampleInk,
		vertical: bool,
		opacity: u8,
	},
	Path {
		points: Vec<[u16; 2]>,
		width: u16,
		ink: SampleInk,
	},
	Cubic {
		points: [[u16; 2]; 4],
		width: u16,
		ink: SampleInk,
	},
	Label {
		rect: [u16; 4],
		slot: u16,
		size: u16,
		ink: SampleInk,
	},
	Box {
		rect: [u16; 4],
		radius: u16,
		ink: SampleInk,
	},
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture(Vec<Draw>);
impl Picture {
	/// Bound work and validate all geometry before exposing it to the host.
	pub fn new(commands: Vec<Draw>) -> Result<Self, String> {
		let point = |p: &[u16; 2]| p.iter().all(|&v| v <= 1000);
		let rect = |[x, y, w, h]: [u16; 4]| w != 0 && h != 0 && x.saturating_add(w) <= 1000 && y.saturating_add(h) <= 1000;
		let mut segments = 0;
		let mut depth = 0usize;
		if commands.is_empty()
			|| commands.len() > 256
			|| !commands.iter().all(|c| match c {
				Draw::Fill { points, .. } | Draw::Clip { points } => {
					depth += usize::from(matches!(c, Draw::Clip { .. }));
					if depth > 8 {
						return false;
					}
					segments += points.len();
					(3..=256).contains(&points.len()) && points.iter().all(point)
				}
				Draw::Compound { contours, ink } => {
					depth += usize::from(ink.is_none());
					depth <= 8
						&& (1..=64).contains(&contours.len())
						&& contours.iter().all(|p| {
							segments += p.len();
							(3..=256).contains(&p.len()) && p.iter().all(point)
						})
				}
				Draw::EndClip => {
					if depth == 0 {
						return false;
					}
					depth -= 1;
					true
				}
				Draw::CurveText { points, size, slot, .. } => {
					segments += 32;
					points.iter().all(point) && points.windows(2).any(|p| p[0] != p[1]) && *slot < 64 && (1..=1000).contains(size)
				}

				Draw::Gradient { rect: r, .. } => rect(*r),
				Draw::Box { rect: r, radius, .. } => rect(*r) && *radius <= 1000,
				Draw::Label { rect: r, size, slot, .. } => rect(*r) && (1..=1000).contains(size) && *slot < 64,
				Draw::Path { points, width, .. } => {
					segments += points.len().saturating_sub(1);
					(2..=256).contains(&points.len()) && points.iter().all(point) && (1..=250).contains(width)
				}
				Draw::Cubic { points, width, .. } => {
					segments += 32;
					points.iter().all(point) && (1..=250).contains(width)
				}
			})
			|| depth != 0
			|| segments > 1024
		{
			return Err("invalid preview geometry or complexity".into());
		}
		Ok(Self(commands))
	}
	pub fn commands(&self) -> &[Draw] {
		&self.0
	}
	pub(super) fn encode(&self, id: u32, height: u16, s: &mut String) {
		write!(s, "v {id} {height}").unwrap();
		for op in &self.0 {
			let (code, ink, data, pts) = match op {
				Draw::CurveText { points, slot, size, ink } => {
					write!(s, " a {slot}").unwrap();
					("", ink, *size, points.as_flattened())
				}
				Draw::Fill { points, ink } => {
					write!(s, " f {} {}", points.len(), *ink as u8).unwrap();
					for [x, y] in points {
						write!(s, " {x} {y}").unwrap()
					}
					continue;
				}
				Draw::Compound { contours, ink } => {
					write!(s, " m {} {}", ink.map_or(3, |v| v as u8), contours.len()).unwrap();
					for p in contours {
						write!(s, " {}", p.len()).unwrap();
						for [x, y] in p {
							write!(s, " {x} {y}").unwrap()
						}
					}
					continue;
				}
				Draw::Clip { points } => {
					write!(s, " k {}", points.len()).unwrap();
					for [x, y] in points {
						write!(s, " {x} {y}").unwrap()
					}
					continue;
				}
				Draw::EndClip => {
					s.push_str(" e");
					continue;
				}

				Draw::Gradient {
					rect,
					from,
					to,
					vertical,
					opacity,
				} => {
					write!(s, " {} {opacity}", if *vertical { "y" } else { "x" }).unwrap();
					("", from, *to as u16, &rect[..])
				}
				Draw::Box { rect, radius, ink } => ("b", ink, *radius, &rect[..]),
				Draw::Label { rect, slot, size, ink } => {
					write!(s, " t {slot}").unwrap();
					("", ink, *size, &rect[..])
				}
				Draw::Path { points, width, ink } => {
					write!(s, " p {}", points.len()).unwrap();
					("", ink, *width, points.as_flattened())
				}
				Draw::Cubic { points, width, ink } => ("c", ink, *width, points.as_flattened()),
			};
			if !code.is_empty() {
				write!(s, " {code}").unwrap()
			}
			write!(s, " {} {data}", *ink as u8).unwrap();
			for v in pts {
				write!(s, " {v}").unwrap()
			}
		}
		s.push('\n')
	}
}
impl Samples {
	pub fn picture(&self, id: u32) -> Option<&Picture> {
		self.1.get(&id)
	}
	pub fn register_picture(&mut self, id: u32, height: u16, picture: Picture) -> Result<(), String> {
		if id == 0 || self.0.len() >= 128 || self.0.contains_key(&id) || !(8..=2048).contains(&height) {
			return Err("invalid preview registration".into());
		}
		self.0.insert(id, ViewSample { height, marks: vec![] });
		self.1.insert(id, picture);
		Ok(())
	}
	pub(super) fn read_picture(&mut self, s: &str) -> Option<()> {
		let mut it = s.split_whitespace();
		let id = it.next()?.parse().ok()?;
		let h = it.next()?.parse().ok()?;
		let ink = |v| match v {
			0 => Some(SampleInk::Accent),
			1 => Some(SampleInk::Primary),
			2 => Some(SampleInk::Muted),
			_ => None,
		};
		let mut ops = vec![];
		let mut budget = 1024usize;
		while let Some(tag) = it.next() {
			if ops.len() == 256 {
				return None;
			}
			let mut n = || it.next()?.parse::<u16>().ok();
			if tag == "m" {
				let color = match n()? {
					3 => None,
					v => Some(ink(v)?),
				};
				let count = n()?;
				if !(1..=64).contains(&count) {
					return None;
				}
				let mut contours = vec![];
				for _ in 0..count {
					let len = n()? as usize;
					if !(3..=256).contains(&len) {
						return None;
					}
					budget = budget.checked_sub(len)?;
					let mut pts = Vec::with_capacity(len);
					for _ in 0..len {
						pts.push([n()?, n()?])
					}
					contours.push(pts)
				}
				ops.push(Draw::Compound { contours, ink: color });
				continue;
			}
			if tag == "e" {
				ops.push(Draw::EndClip);
				continue;
			}
			if matches!(tag, "f" | "k") {
				let count = n()? as usize;
				if !(3..=256).contains(&count) {
					return None;
				}
				budget = budget.checked_sub(count)?;
				let color = if tag == "f" { Some(ink(n()?)?) } else { None };
				let mut points = vec![];
				for _ in 0..count {
					points.push([n()?, n()?])
				}
				ops.push(if let Some(ink) = color {
					Draw::Fill { points, ink }
				} else {
					Draw::Clip { points }
				});
				continue;
			}
			let extra = if matches!(tag, "a" | "x" | "y" | "p" | "t") { n()? } else { 0 };
			let i = ink(n()?)?;
			let v = n()?;
			let mut rect = || Some([n()?, n()?, n()?, n()?]);
			ops.push(match tag {
				"x" | "y" => Draw::Gradient {
					opacity: extra.try_into().ok()?,
					rect: rect()?,
					from: i,
					to: ink(v)?,
					vertical: tag == "y",
				},
				"t" => Draw::Label {
					rect: rect()?,
					slot: extra,
					size: v,
					ink: i,
				},
				"b" => Draw::Box {
					rect: rect()?,
					radius: v,
					ink: i,
				},
				"p" if (2..=256).contains(&extra) => {
					budget = budget.checked_sub(extra as usize - 1)?;
					let mut points = vec![];
					for _ in 0..extra {
						points.push([n()?, n()?])
					}
					Draw::Path { points, width: v, ink: i }
				}
				"c" | "a" => {
					budget = budget.checked_sub(32)?;
					let mut points = [[0; 2]; 4];
					for p in &mut points {
						*p = [n()?, n()?]
					}
					if tag == "a" {
						Draw::CurveText {
							points,
							size: v,
							ink: i,
							slot: extra,
						}
					} else {
						Draw::Cubic { points, width: v, ink: i }
					}
				}
				_ => return None,
			});
		}
		self.register_picture(id, h, Picture::new(ops).ok()?).ok()
	}
}

#[test]
fn vector_packets_are_bounded_and_have_no_string_operand() {
	use SampleInk::*;
	let p = Picture::new(vec![
		Draw::Clip {
			points: vec![[10, 10], [890, 60], [930, 804], [110, 920]],
		},
		Draw::Compound {
			ink: None,
			contours: vec![
				vec![[0, 0], [1000, 0], [1000, 1000], [0, 1000]],
				vec![[250, 250], [750, 250], [750, 750], [250, 750]],
			],
		},
		Draw::Compound {
			ink: Some(Accent),
			contours: vec![vec![[0, 0], [400, 0], [400, 600]]],
		},
		Draw::Fill {
			points: vec![[10, 310], [950, 610], [120, 410]],
			ink: Primary,
		},
		Draw::CurveText {
			points: [[10, 460], [350, 170], [640, 710], [980, 490]],
			slot: 1,
			size: 121,
			ink: Accent,
		},
		Draw::Gradient {
			rect: [0, 0, 1000, 1000],
			from: Accent,
			to: Muted,
			opacity: 44,
			vertical: true,
		},
		Draw::Label {
			slot: 2,
			size: 100,
			ink: Muted,
			rect: [10, 20, 700, 170],
		},
		Draw::Cubic {
			points: [[0, 100], [20, 15], [40, 200], [700, 400]],
			width: 15,
			ink: Accent,
		},
		Draw::Path {
			points: vec![[1, 2], [60, 300], [900, 500]],
			width: 10,
			ink: Primary,
		},
		Draw::Box {
			rect: [90, 10, 40, 80],
			ink: Accent,
			radius: 20,
		},
		Draw::EndClip,
		Draw::EndClip,
	])
	.unwrap();
	let mut s = Samples::default();
	s.register_picture(5, 96, p).unwrap();
	let wire = s.encode();
	assert!(Samples::parse(&wire.replace(" e\n", "\n")).is_none());
	assert!(Picture::new(vec![Draw::EndClip]).is_err());
	assert_eq!(Samples::parse(&wire), Some(s));
	for bad in [
		wire.replace(" t 2 ", " t 64 "),
		wire.replace(" t 2 ", " t private "),
		wire.replace(" y 44 ", " x 256 "),
		wire.replace(" p 3 ", " p 257 "),
		wire.replace("900 500", "900 1001"),
		wire.repeat(2),
	] {
		assert!(Samples::parse(&bad).is_none())
	}
}

#[test]
fn clip_depth_and_contour_limits() {
	let make = |n| {
		let mut ops = vec![
			Draw::Clip {
				points: vec![[0, 0], [20, 0], [10, 10]]
			};
			n
		];
		ops.extend(vec![Draw::EndClip; n]);
		Picture::new(ops)
	};
	assert!(make(8).is_ok() && make(9).is_err());
	for contours in [vec![], vec![vec![[0, 0]; 2]], vec![vec![[1, 2]; 256]; 5]] {
		assert!(
			Picture::new(vec![Draw::Compound {
				contours,
				ink: Some(SampleInk::Muted)
			}])
			.is_err()
		)
	}
}
