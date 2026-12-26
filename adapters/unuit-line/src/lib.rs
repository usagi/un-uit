//! Lightweight horizontal LTR labels and fields with a host-owned font and painter.
//! Independent cluster advances only. For contextual shaping, bidi, ligatures or
//! complex scripts use a shaping engine instead. No font discovery or event loop.
//!
//! ```
//! # #[cfg(feature="edit")] {
//! use unuit_line::{Editor, Key, Mode, Plan, Reply, Selection};
//! let mut field = Editor::new("ABC".into()).unwrap();
//! field.select(Selection { anchor: 1, caret: 2 }).unwrap();
//! field.preedit("入力", Some(Selection::at(6))).unwrap();
//! let view = field.display();
//! // Substitute the painter's real grapheme advances here.
//! let plan = Plan::new(&view.text, Mode::Natural, |_| 10.).unwrap();
//! let line = plan.lines().next().unwrap();
//! assert_eq!(line.x(view.selection.unwrap().caret), Some(30.));
//! assert_eq!(field.value(), "ABC");
//! assert_eq!(field.commit("入力").unwrap(), Reply::Changed);
//! assert_eq!(field.key(Key::Enter, false), Reply::Consumed);
//! assert_eq!(field.value(), "A入力C");
//! # }
//! ```
#![forbid(unsafe_code)]
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;
#[cfg(feature = "edit")]
mod edit;
#[cfg(feature = "edit")]
pub use edit::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
	InvalidMetric,
	TooNarrow,
	NotSingleLine,
	InvalidBoundary,
	Composing,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mode {
	Natural,
	End(f32),
	Middle(f32),
	/// Prefer Unicode line break opportunities. Long words break at graphemes.
	#[cfg(feature = "wrap")]
	Wrap(f32),
}
#[derive(Debug, Clone, Copy)]
struct Stop {
	byte: usize,
	x: f32,
}
/// A line in display bytes. Positions are in caller units from the line's left edge.
#[derive(Clone, Copy)]
pub struct Line<'a> {
	stops: &'a [Stop],
}
impl Line<'_> {
	pub fn bytes(self) -> Range<usize> {
		self.stops[0].byte..self.stops.last().unwrap().byte
	}
	pub fn width(self) -> f32 {
		self.stops.last().unwrap().x - self.stops[0].x
	}
	pub fn x(self, byte: usize) -> Option<f32> {
		self.stops
			.binary_search_by_key(&byte, |s| s.byte)
			.ok()
			.map(|i| self.stops[i].x - self.stops[0].x)
	}
	/// Nearest grapheme boundary, clamped at either end.
	pub fn hit(self, x: f32) -> usize {
		let x = x + self.stops[0].x;
		let i = self.stops.partition_point(|s| s.x < x);
		let i = if i > 0 && (i == self.stops.len() || x - self.stops[i - 1].x < self.stops[i].x - x) {
			i - 1
		} else {
			i
		};
		self.stops[i].byte
	}
	pub fn cells(&self) -> impl Iterator<Item = (Range<usize>, f32)> + '_ {
		self.stops.windows(2).map(|w| (w[0].byte..w[1].byte, w[0].x - self.stops[0].x))
	}
	/// Scroll offset for a viewport of positive width, leaving room for the caret.
	pub fn reveal(self, byte: usize, offset: f32, width: f32) -> Result<f32, Error> {
		if !offset.is_finite() || !width.is_finite() || width <= 0. {
			return Err(Error::InvalidMetric);
		}
		let x = self.x(byte).ok_or(Error::InvalidBoundary)?;
		Ok(offset.clamp((x - width).max(0.), x).min((self.width() - width).max(0.)))
	}
}
fn single(s: &str) -> Result<(), Error> {
	if s.chars().any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')) {
		Err(Error::NotSingleLine)
	} else {
		Ok(())
	}
}
fn measure(s: &str, advance: &mut impl FnMut(&str) -> f32) -> Result<Vec<Stop>, Error> {
	let mut v = vec![Stop { byte: 0, x: 0. }];
	let mut x = 0.;
	for (i, g) in s.grapheme_indices(true) {
		let dx = advance(g);
		x += dx;
		if dx < 0. || !x.is_finite() {
			return Err(Error::InvalidMetric);
		}
		v.push(Stop { byte: i + g.len(), x });
	}
	Ok(v)
}
/// Cache per immutable source, metrics and width. The original is never elided.
pub struct Plan {
	source: String,
	short: Option<String>,
	stops: Vec<Stop>,
	ends: Vec<usize>,
}
impl Plan {
	pub fn original(&self) -> &str {
		&self.source
	}
	pub fn display(&self) -> &str {
		self.short.as_deref().unwrap_or(&self.source)
	}
	pub fn elided(&self) -> bool {
		self.short.is_some()
	}
	pub fn lines(&self) -> impl ExactSizeIterator<Item = Line<'_>> {
		let mut start = 0;
		self.ends.iter().map(move |&end| {
			let line = Line {
				stops: &self.stops[start..=end],
			};
			start = end;
			line
		})
	}
	/// The callback must supply deterministic nonnegative advances in the
	/// same units as the width. For elision it may also receive an ellipsis.
	/// Use Natural for editing: shortened display offsets are not source offsets.
	pub fn new(source: &str, mode: Mode, mut advance: impl FnMut(&str) -> f32) -> Result<Self, Error> {
		single(source)?;
		let mut stops = measure(source, &mut advance)?;
		let mut ends = Vec::new();
		let mut short = None;
		let w = match mode {
			Mode::Natural => f32::MAX,
			Mode::End(w) | Mode::Middle(w) => w,
			#[cfg(feature = "wrap")]
			Mode::Wrap(w) => w,
		};
		if !w.is_finite() || w <= 0. {
			return Err(Error::InvalidMetric);
		}
		let last = stops.len() - 1;
		let total = stops[last].x;
		if total > w {
			match mode {
				Mode::Natural => unreachable!(),
				Mode::End(_) | Mode::Middle(_) => {
					let ellipsis = advance("…");
					if !ellipsis.is_finite() || ellipsis < 0. {
						return Err(Error::InvalidMetric);
					}
					if ellipsis > w {
						return Err(Error::TooNarrow);
					}
					let mut a = 0;
					let mut b = last;
					while a + 1 < b {
						let tail = matches!(mode, Mode::Middle(_)) && total - stops[b].x <= stops[a].x;
						let (i, j) = if tail { (a, b - 1) } else { (a + 1, b) };
						if stops[i].x + (total - stops[j].x) + ellipsis > w {
							break;
						}
						(a, b) = (i, j);
					}
					let text = format!("{}…{}", &source[..stops[a].byte], &source[stops[b].byte..]);
					stops = measure(&text, &mut advance)?;
					if stops.last().unwrap().x > w + 0.001 {
						return Err(Error::TooNarrow);
					}
					short = Some(text);
				}
				#[cfg(feature = "wrap")]
				Mode::Wrap(_) => {
					let mut breaks = unicode_linebreak::linebreaks(source).peekable();
					let (mut start, mut preferred) = (0, 0);
					for i in 1..=last {
						if stops[i].x - stops[start].x > w {
							let end = if preferred > start { preferred } else { i - 1 };
							if end == start {
								return Err(Error::TooNarrow);
							}
							ends.push(end);
							start = end;
							if stops[i].x - stops[start].x > w {
								if i - 1 == start || stops[i].x - stops[i - 1].x > w {
									return Err(Error::TooNarrow);
								}
								ends.push(i - 1);
								start = i - 1;
							}
						}
						while let Some(&(pos, _)) = breaks.peek() {
							if pos > stops[i].byte {
								break;
							}
							if pos == stops[i].byte {
								preferred = i
							}
							breaks.next();
						}
					}
				}
			}
		}
		ends.push(stops.len() - 1);
		Ok(Self {
			source: source.into(),
			short,
			stops,
			ends,
		})
	}
	/// Wrap like [`Mode::Wrap`], but keep at most `lines` lines. When text is left over,
	/// the last line ends in an ellipsis. [`Plan::elided`] tells whether that happened.
	#[cfg(feature = "wrap")]
	pub fn wrapped(source: &str, width: f32, lines: usize, mut advance: impl FnMut(&str) -> f32) -> Result<Self, Error> {
		if lines == 0 {
			return Err(Error::InvalidMetric);
		}
		let full = Self::new(source, Mode::Wrap(width), &mut advance)?;
		if full.ends.len() <= lines {
			return Ok(full);
		}
		let kept = lines - 1;
		let start = full.lines().nth(kept).map_or(0, |l| l.bytes().start);
		let rest = Self::new(&source[start..], Mode::End(width), &mut advance)?;
		let text = format!("{}{}", &source[..start], rest.display());
		let stops = measure(&text, &mut advance)?;
		let mut ends = full.ends;
		ends.truncate(kept);
		ends.push(stops.len() - 1);
		Ok(Self {
			source: full.source,
			short: rest.elided().then_some(text),
			stops,
			ends,
		})
	}
}
