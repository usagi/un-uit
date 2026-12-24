//! Cross-platform color emoji support for `Canvas` (feature: `color-emoji`).
//!
//! - **Vector (`COLR` v0 + `CPAL` v0)**: pure safe Rust parser for Windows `seguiemj.ttf`
//!   and any other `COLR` v0 font, rasterized through `ab_glyph` outlines.
//! - **Bitmap (`CBDT`/`CBLC` PNG & `sbix` PNG)**: uses `ttf-parser` + `png` for Linux
//!   `NotoColorEmoji.ttf` and macOS `Apple Color Emoji`, with a bounded decode cache.
//! - **Ligatures (`GSUB` LookupType 4)**: resolves multi-codepoint emoji clusters such as
//!   country flags (regional indicator pairs), subdivision tag flags, ZWJ flags, and other
//!   color emoji ligatures via `ttf-parser` (`opentype-layout`).
use std::{
	collections::{HashMap, VecDeque},
	io::Cursor,
	sync::Arc,
};
use ttf_parser::{Face, GlyphId, RasterImageFormat, gsub::SubstitutionSubtable, opentype_layout::Coverage};

const MAX_BITMAP_DIM: usize = 1024;
const BITMAP_CACHE_CAP: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct BaseGlyph {
	glyph_id: u16,
	first_layer: u16,
	num_layers: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LayerRecord {
	glyph_id: u16,
	palette_index: u16,
}

/// Active color emoji capabilities currently loaded in [`Fonts`](super::Fonts).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ColorEmojiStatus {
	/// At least one `COLR` v0 + `CPAL` v0 vector color font is loaded.
	pub colr: bool,
	/// At least one `CBDT`/`CBLC` or `sbix` PNG bitmap color font is loaded.
	pub bitmap: bool,
	/// At least one loaded color font provides `GSUB` LookupType 4 ligatures (flags / ZWJ).
	pub ligatures: bool,
}

impl ColorEmojiStatus {
	/// Returns `true` when at least one color emoji font (`COLR` or bitmap) is active.
	pub const fn available(self) -> bool {
		self.colr || self.bitmap
	}
}

/// One resolved `COLR` v0 layer: outline glyph ID and optional RGBA color
/// (`None` means `palette_index == 0xFFFF`, i.e. use the caller's foreground ink).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ColorLayer {
	pub glyph_id: u16,
	/// `(0x00RRGGBB, alpha 0..=255)` or `None` for foreground color.
	pub color: Option<(u32, u8)>,
}

/// Returns true for invisible emoji formatting code points (variation selectors, ZWJ, and tags).
pub(crate) fn is_ignored_emoji_format(c: char) -> bool {
	matches!(c, '\u{fe0e}' | '\u{fe0f}' | '\u{200d}' | '\u{e0020}'..='\u{e007f}')
}

/// Pre-parsed OpenType `GSUB` LookupType 4 (LigatureSubst) map keyed by glyph ID sequence.
pub(crate) struct LigatureTable {
	map: HashMap<Box<[u16]>, u16>,
}

impl LigatureTable {
	fn empty() -> Self {
		Self { map: HashMap::new() }
	}

	pub(crate) fn parse(data: &[u8], index: u32) -> Self {
		let Ok(face) = Face::parse(data, index) else {
			return Self::empty();
		};
		let Some(gsub) = face.tables().gsub else {
			return Self::empty();
		};
		let mut map = HashMap::new();
		for lookup in gsub.lookups {
			for subtable in lookup.subtables.into_iter::<SubstitutionSubtable<'_>>() {
				let SubstitutionSubtable::Ligature(lig_sub) = subtable else {
					continue;
				};
				let mut insert_for = |first_gid: u16, cov_idx: u16| {
					let Some(set) = lig_sub.ligature_sets.get(cov_idx) else {
						return;
					};
					for lig in set {
						if lig.components.is_empty() || lig.glyph.0 == 0 {
							continue;
						}
						let mut key = Vec::with_capacity(1 + lig.components.len() as usize);
						key.push(first_gid);
						for comp in lig.components {
							key.push(comp.0);
						}
						map.entry(key.into_boxed_slice()).or_insert(lig.glyph.0);
					}
				};
				match lig_sub.coverage {
					Coverage::Format1 { glyphs } => {
						for (i, g) in glyphs.into_iter().enumerate() {
							if let Ok(cov_idx) = u16::try_from(i) {
								insert_for(g.0, cov_idx);
							}
						}
					}
					Coverage::Format2 { records } => {
						for rec in records {
							for gid in rec.start.0..=rec.end.0 {
								if let Some(cov_idx) = rec.value.checked_add(gid - rec.start.0) {
									insert_for(gid, cov_idx);
								}
							}
						}
					}
				}
			}
		}
		Self { map }
	}

	pub(crate) fn is_empty(&self) -> bool {
		self.map.is_empty()
	}

	pub(crate) fn lookup(&self, gids: &[u16]) -> Option<u16> {
		self.map.get(gids).copied()
	}
}

/// Resolve a multi-codepoint cluster via `table`. Tries the exact sequence first, then retries
/// with variation selectors (`U+FE0E`/`U+FE0F`) stripped since both `seguiemj.ttf` and
/// `NotoColorEmoji.ttf` store ZWJ flag ligatures without `U+FE0F`.
pub(crate) fn resolve_ligature_with(table: &LigatureTable, cluster: &str, mut glyph_of: impl FnMut(char) -> Option<u16>) -> Option<u16> {
	if table.is_empty() || cluster.chars().nth(1).is_none() {
		return None;
	}
	let mut raw = Vec::new();
	let mut raw_ok = true;
	let mut stripped = Vec::new();
	let mut stripped_ok = true;
	let mut saw_vs = false;
	for ch in cluster.chars() {
		let is_vs = matches!(ch, '\u{fe0e}' | '\u{fe0f}');
		saw_vs |= is_vs;
		let gid = glyph_of(ch).filter(|&g| g != 0);
		if let Some(g) = gid {
			raw.push(g);
			if !is_vs {
				stripped.push(g);
			}
		} else {
			raw_ok = false;
			if !is_vs {
				stripped_ok = false;
			}
		}
	}
	if raw_ok
		&& raw.len() >= 2
		&& let Some(gid) = table.lookup(&raw)
	{
		return Some(gid);
	}
	if saw_vs && stripped_ok && stripped.len() >= 2 {
		return table.lookup(&stripped);
	}
	None
}

/// Parsed `COLR` v0 + `CPAL` v0 lookup tables for a single font face.
pub(crate) struct ColrTable {
	bases: Vec<BaseGlyph>,
	layers: Vec<LayerRecord>,
	/// First palette entries packed as `(0x00RRGGBB, alpha)`.
	palette: Vec<(u32, u8)>,
	ligatures: LigatureTable,
}

fn be_u16(data: &[u8], off: usize) -> Option<u16> {
	let bytes: [u8; 2] = data.get(off..off + 2)?.try_into().ok()?;
	Some(u16::from_be_bytes(bytes))
}

fn be_u32(data: &[u8], off: usize) -> Option<u32> {
	let bytes: [u8; 4] = data.get(off..off + 4)?.try_into().ok()?;
	Some(u32::from_be_bytes(bytes))
}

fn sfnt_offset(data: &[u8], index: u32) -> Option<usize> {
	let tag = data.get(0..4)?;
	if tag == b"ttcf" {
		let count = be_u32(data, 8)?;
		if index >= count {
			return None;
		}
		let off = 12_usize.checked_add((index as usize).checked_mul(4)?)?;
		Some(be_u32(data, off)? as usize)
	} else if index == 0 {
		Some(0)
	} else {
		None
	}
}

fn find_table<'a>(data: &'a [u8], sfnt: usize, wanted: &[u8; 4]) -> Option<&'a [u8]> {
	let num_tables = be_u16(data, sfnt.checked_add(4)?)? as usize;
	let records = sfnt.checked_add(12)?;
	for i in 0..num_tables {
		let rec = records.checked_add(i.checked_mul(16)?)?;
		if data.get(rec..rec + 4)? == wanted {
			let off = be_u32(data, rec + 8)? as usize;
			let len = be_u32(data, rec + 12)? as usize;
			return data.get(off..off.checked_add(len)?);
		}
	}
	None
}

impl ColrTable {
	/// Parse `COLR` v0 records and `CPAL` palette 0 from an SFNT or TTC font buffer.
	/// Returns `None` if either table is absent, malformed, or has no `COLR` v0 glyphs.
	pub(crate) fn parse(data: &[u8], index: u32) -> Option<Self> {
		let sfnt = sfnt_offset(data, index)?;
		let colr = find_table(data, sfnt, b"COLR")?;
		let cpal = find_table(data, sfnt, b"CPAL")?;

		// COLR v0 header (shared prefix in v1 as well): 14 bytes.
		let colr_ver = be_u16(colr, 0)?;
		if colr_ver > 1 {
			return None;
		}
		let num_bases = be_u16(colr, 2)? as usize;
		let base_off = be_u32(colr, 4)? as usize;
		let layer_off = be_u32(colr, 8)? as usize;
		let num_layers = be_u16(colr, 12)? as usize;
		if num_bases == 0 || num_layers == 0 {
			return None;
		}

		// CPAL v0 header (shared prefix in v1 as well): 12 bytes + palette indices.
		let cpal_ver = be_u16(cpal, 0)?;
		if cpal_ver > 1 {
			return None;
		}
		let num_entries = be_u16(cpal, 2)? as usize;
		let num_palettes = be_u16(cpal, 4)? as usize;
		let num_colors = be_u16(cpal, 6)? as usize;
		let color_off = be_u32(cpal, 8)? as usize;
		if num_entries == 0 || num_palettes == 0 || num_colors == 0 {
			return None;
		}
		let first_color_idx = be_u16(cpal, 12)? as usize;
		if first_color_idx.checked_add(num_entries)? > num_colors {
			return None;
		}
		let palette_bytes_start = color_off.checked_add(first_color_idx.checked_mul(4)?)?;
		let palette_bytes = cpal.get(palette_bytes_start..palette_bytes_start.checked_add(num_entries.checked_mul(4)?)?)?;

		let base_bytes = colr.get(base_off..base_off.checked_add(num_bases.checked_mul(6)?)?)?;
		let layer_bytes = colr.get(layer_off..layer_off.checked_add(num_layers.checked_mul(4)?)?)?;

		let mut bases = Vec::with_capacity(num_bases);
		for chunk in base_bytes.as_chunks::<6>().0 {
			let glyph_id = u16::from_be_bytes([chunk[0], chunk[1]]);
			let first_layer = u16::from_be_bytes([chunk[2], chunk[3]]);
			let count = u16::from_be_bytes([chunk[4], chunk[5]]);
			let end = (first_layer as usize).checked_add(count as usize)?;
			if end > num_layers {
				return None;
			}
			bases.push(BaseGlyph {
				glyph_id,
				first_layer,
				num_layers: count,
			});
		}
		// Ensure sorted order for binary_search_by_key even on non-conforming fonts.
		if !bases.windows(2).all(|w| w[0].glyph_id <= w[1].glyph_id) {
			bases.sort_unstable_by_key(|b| b.glyph_id);
		}

		let mut layers = Vec::with_capacity(num_layers);
		for chunk in layer_bytes.as_chunks::<4>().0 {
			layers.push(LayerRecord {
				glyph_id: u16::from_be_bytes([chunk[0], chunk[1]]),
				palette_index: u16::from_be_bytes([chunk[2], chunk[3]]),
			});
		}

		// CPAL color records are stored in BGRA byte order.
		let mut palette = Vec::with_capacity(num_entries);
		for chunk in palette_bytes.as_chunks::<4>().0 {
			let rgb = ((chunk[2] as u32) << 16) | ((chunk[1] as u32) << 8) | (chunk[0] as u32);
			palette.push((rgb, chunk[3]));
		}

		let ligatures = LigatureTable::parse(data, index);
		Some(Self {
			bases,
			layers,
			palette,
			ligatures,
		})
	}

	pub(crate) fn has_ligatures(&self) -> bool {
		!self.ligatures.is_empty()
	}

	pub(crate) fn resolve_ligature(&self, cluster: &str, glyph_of: impl FnMut(char) -> Option<u16>) -> Option<u16> {
		resolve_ligature_with(&self.ligatures, cluster, glyph_of)
	}

	pub(crate) fn contains(&self, glyph_id: u16) -> bool {
		self.bases.binary_search_by_key(&glyph_id, |b| b.glyph_id).is_ok()
	}

	pub(crate) fn layers(&self, glyph_id: u16) -> Option<impl Iterator<Item = ColorLayer> + '_> {
		let idx = self.bases.binary_search_by_key(&glyph_id, |b| b.glyph_id).ok()?;
		let base = self.bases[idx];
		let start = base.first_layer as usize;
		let end = start + base.num_layers as usize;
		Some(self.layers[start..end].iter().map(|layer| {
			let color = if layer.palette_index == 0xffff {
				None
			} else {
				self.palette.get(layer.palette_index as usize).copied()
			};
			ColorLayer {
				glyph_id: layer.glyph_id,
				color,
			}
		}))
	}
}

/// Decoded straight-alpha RGBA8888 bitmap emoji glyph.
pub(crate) struct DecodedBitmap {
	pub rgba: Vec<u8>,
	pub width: usize,
	pub height: usize,
}

/// Embedded PNG bitmap emoji font (`CBDT`/`CBLC` on Linux, `sbix` on macOS).
pub(crate) struct BitmapEmojiFace {
	data: Arc<[u8]>,
	index: u32,
	units_per_em: f32,
	ligatures: LigatureTable,
	cache: VecDeque<(u16, u16, Arc<DecodedBitmap>)>,
}

impl BitmapEmojiFace {
	/// Return true if the font at `(data, index)` contains a `CBDT` or `sbix` color bitmap table.
	pub(crate) fn has_bitmap_table(data: &[u8], index: u32) -> bool {
		Face::parse(data, index).is_ok_and(|face| face.tables().cbdt.is_some() || face.tables().sbix.is_some())
	}

	pub(crate) fn parse(data: Vec<u8>, index: u32) -> Option<Self> {
		let upem = {
			let face = Face::parse(&data, index).ok()?;
			if face.tables().cbdt.is_none() && face.tables().sbix.is_none() {
				return None;
			}
			let upem = face.units_per_em() as f32;
			if !upem.is_finite() || upem <= 0. {
				return None;
			}
			upem
		};
		let ligatures = LigatureTable::parse(&data, index);
		Some(Self {
			data: Arc::from(data),
			index,
			units_per_em: upem,
			ligatures,
			cache: VecDeque::new(),
		})
	}

	pub(crate) fn has_ligatures(&self) -> bool {
		!self.ligatures.is_empty()
	}

	pub(crate) fn resolve_ligature(&self, cluster: &str) -> Option<u16> {
		if self.ligatures.is_empty() {
			return None;
		}
		let face = Face::parse(&self.data, self.index).ok()?;
		let lig_gid = resolve_ligature_with(&self.ligatures, cluster, |ch| face.glyph_index(ch).map(|g| g.0).filter(|&g| g != 0))?;
		let img = face.glyph_raster_image(GlyphId(lig_gid), u16::MAX)?;
		(img.format == RasterImageFormat::PNG).then_some(lig_gid)
	}

	pub(crate) fn glyph_id(&self, ch: char) -> Option<u16> {
		let face = Face::parse(&self.data, self.index).ok()?;
		let gid = face.glyph_index(ch)?;
		if gid.0 == 0 {
			return None;
		}
		let img = face.glyph_raster_image(gid, u16::MAX)?;
		(img.format == RasterImageFormat::PNG).then_some(gid.0)
	}

	pub(crate) fn advance(&self, gid: u16, size: f32) -> f32 {
		let adv = Face::parse(&self.data, self.index)
			.ok()
			.and_then(|face| face.glyph_hor_advance(GlyphId(gid)))
			.filter(|&a| a > 0);
		match adv {
			Some(a) => a as f32 * size / self.units_per_em,
			None => size,
		}
	}

	pub(crate) fn decode(&mut self, gid: u16, target_px: f32) -> Option<Arc<DecodedBitmap>> {
		let ppem = target_px.round().clamp(1., u16::MAX as f32) as u16;
		let (strike_ppem, bmp) = {
			let face = Face::parse(&self.data, self.index).ok()?;
			let img = face.glyph_raster_image(GlyphId(gid), ppem)?;
			if img.format != RasterImageFormat::PNG {
				return None;
			}
			if let Some((_, _, cached)) = self.cache.iter().find(|(g, p, _)| *g == gid && *p == img.pixels_per_em) {
				return Some(cached.clone());
			}
			(img.pixels_per_em, Arc::new(decode_png_rgba(img.data)?))
		};
		if self.cache.len() >= BITMAP_CACHE_CAP {
			self.cache.pop_front();
		}
		self.cache.push_back((gid, strike_ppem, bmp.clone()));
		Some(bmp)
	}
}

fn decode_png_rgba(bytes: &[u8]) -> Option<DecodedBitmap> {
	let mut decoder = png::Decoder::new(Cursor::new(bytes));
	decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
	let mut reader = decoder.read_info().ok()?;
	let info = reader.info();
	let (w, h) = (info.width as usize, info.height as usize);
	if w == 0 || h == 0 || w > MAX_BITMAP_DIM || h > MAX_BITMAP_DIM {
		return None;
	}
	let buf_len = reader.output_buffer_size()?;
	let mut raw = vec![0u8; buf_len];
	let frame = reader.next_frame(&mut raw).ok()?;
	let data = &raw[..frame.buffer_size()];
	let count = w.checked_mul(h)?;
	let mut rgba = Vec::with_capacity(count.checked_mul(4)?);
	match frame.color_type {
		png::ColorType::Rgba => {
			if data.len() != count * 4 {
				return None;
			}
			rgba.extend_from_slice(data);
		}
		png::ColorType::Rgb => {
			if data.len() != count * 3 {
				return None;
			}
			for &[r, g, b] in data.as_chunks::<3>().0 {
				rgba.extend_from_slice(&[r, g, b, 255]);
			}
		}
		png::ColorType::GrayscaleAlpha => {
			if data.len() != count * 2 {
				return None;
			}
			for &[l, a] in data.as_chunks::<2>().0 {
				rgba.extend_from_slice(&[l, l, l, a]);
			}
		}
		png::ColorType::Grayscale => {
			if data.len() != count {
				return None;
			}
			for &l in data {
				rgba.extend_from_slice(&[l, l, l, 255]);
			}
		}
		png::ColorType::Indexed => return None,
	}
	Some(DecodedBitmap { rgba, width: w, height: h })
}

#[cfg(test)]
mod tests {
	use super::*;

	fn build_synthetic_sfnt_tables(mut tables: Vec<(&[u8; 4], Vec<u8>)>) -> Vec<u8> {
		tables.sort_by_key(|(tag, _)| **tag);
		let num = tables.len();
		let mut out = Vec::new();
		out.extend_from_slice(&0x0001_0000_u32.to_be_bytes());
		out.extend_from_slice(&(num as u16).to_be_bytes());
		out.extend_from_slice(&[0; 6]);
		let mut offset = 12 + num * 16;
		for (tag, data) in &tables {
			out.extend_from_slice(*tag);
			out.extend_from_slice(&0_u32.to_be_bytes());
			out.extend_from_slice(&(offset as u32).to_be_bytes());
			out.extend_from_slice(&(data.len() as u32).to_be_bytes());
			offset += data.len();
		}
		for (_, data) in tables {
			out.extend_from_slice(&data);
		}
		out
	}

	fn encode_test_png_2x2() -> Vec<u8> {
		let mut buf = Vec::new();
		{
			let mut enc = png::Encoder::new(&mut buf, 2, 2);
			enc.set_color(png::ColorType::Rgba);
			enc.set_depth(png::BitDepth::Eight);
			let mut writer = enc.write_header().unwrap();
			// Distinct colors: red, green, blue, yellow.
			let px = [255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 220, 0, 255];
			writer.write_image_data(&px).unwrap();
		}
		buf
	}

	fn build_synthetic_cbdt_font(codepoint: u32, png_bytes: &[u8]) -> Vec<u8> {
		// head (54 bytes): units_per_em = 1024 at offset 18.
		let mut head = vec![0u8; 54];
		head[0..4].copy_from_slice(&0x0001_0000_u32.to_be_bytes());
		head[18..20].copy_from_slice(&1024_u16.to_be_bytes());

		// hhea (36 bytes): asc=800, desc=-200, numberOfHMetrics=2.
		let mut hhea = vec![0u8; 36];
		hhea[0..4].copy_from_slice(&0x0001_0000_u32.to_be_bytes());
		hhea[4..6].copy_from_slice(&800_i16.to_be_bytes());
		hhea[6..8].copy_from_slice(&(-200_i16).to_be_bytes());
		hhea[34..36].copy_from_slice(&2_u16.to_be_bytes());

		// maxp (6 bytes): version 0.5, numGlyphs=2.
		let mut maxp = Vec::new();
		maxp.extend_from_slice(&0x0000_5000_u32.to_be_bytes());
		maxp.extend_from_slice(&2_u16.to_be_bytes());

		// hmtx: gid 0 = 512, gid 1 = 1024.
		let mut hmtx = Vec::new();
		for adv in [512_u16, 1024_u16] {
			hmtx.extend_from_slice(&adv.to_be_bytes());
			hmtx.extend_from_slice(&0_i16.to_be_bytes());
		}

		// cmap format 12 mapping codepoint -> gid 1.
		let mut cmap = Vec::new();
		cmap.extend_from_slice(&0_u16.to_be_bytes()); // version
		cmap.extend_from_slice(&1_u16.to_be_bytes()); // numTables
		cmap.extend_from_slice(&3_u16.to_be_bytes()); // platformID=Windows
		cmap.extend_from_slice(&10_u16.to_be_bytes()); // encodingID=Unicode full
		cmap.extend_from_slice(&12_u32.to_be_bytes()); // subtable offset
		cmap.extend_from_slice(&12_u16.to_be_bytes()); // format 12
		cmap.extend_from_slice(&0_u16.to_be_bytes()); // reserved
		cmap.extend_from_slice(&28_u32.to_be_bytes()); // length
		cmap.extend_from_slice(&0_u32.to_be_bytes()); // language
		cmap.extend_from_slice(&1_u32.to_be_bytes()); // numGroups
		cmap.extend_from_slice(&codepoint.to_be_bytes());
		cmap.extend_from_slice(&codepoint.to_be_bytes());
		cmap.extend_from_slice(&1_u32.to_be_bytes()); // startGlyphID

		// CBDT v3.0: header (4 bytes) + format 17 record (5 + 4 + png_bytes.len()).
		let mut cbdt = Vec::new();
		cbdt.extend_from_slice(&3_u16.to_be_bytes());
		cbdt.extend_from_slice(&0_u16.to_be_bytes());
		let rec_len = 5 + 4 + png_bytes.len();
		cbdt.extend_from_slice(&[2, 2, 0, 2, 2]); // h=2, w=2, bx=0, by=2, adv=2
		cbdt.extend_from_slice(&(png_bytes.len() as u32).to_be_bytes());
		cbdt.extend_from_slice(png_bytes);

		// CBLC v3.0: header (8) + BitmapSizeTable (48) + IndexSubTableArray (8) + IndexSubTable1 (16).
		let mut cblc = Vec::new();
		cblc.extend_from_slice(&3_u16.to_be_bytes()); // majorVersion
		cblc.extend_from_slice(&0_u16.to_be_bytes()); // minorVersion
		cblc.extend_from_slice(&1_u32.to_be_bytes()); // numSizes
		let mut bst = vec![0u8; 48];
		bst[0..4].copy_from_slice(&56_u32.to_be_bytes()); // indexSubTableArrayOffset
		bst[4..8].copy_from_slice(&24_u32.to_be_bytes()); // indexTablesSize
		bst[8..12].copy_from_slice(&1_u32.to_be_bytes()); // numberOfIndexSubTables
		bst[40..42].copy_from_slice(&1_u16.to_be_bytes()); // startGlyphIndex
		bst[42..44].copy_from_slice(&1_u16.to_be_bytes()); // endGlyphIndex
		bst[44] = 64; // ppemX
		bst[45] = 64; // ppemY
		bst[46] = 32; // bitDepth
		bst[47] = 1; // flags: horizontal
		cblc.extend_from_slice(&bst);
		// IndexSubTableArray (8 bytes)
		cblc.extend_from_slice(&1_u16.to_be_bytes()); // firstGlyphIndex
		cblc.extend_from_slice(&1_u16.to_be_bytes()); // lastGlyphIndex
		cblc.extend_from_slice(&8_u32.to_be_bytes()); // offset from array start
		// IndexSubTable1 (16 bytes): header (8) + sbitOffsets[2] (8)
		cblc.extend_from_slice(&1_u16.to_be_bytes()); // indexFormat=1
		cblc.extend_from_slice(&17_u16.to_be_bytes()); // imageFormat=17 (small metrics + PNG)
		cblc.extend_from_slice(&4_u32.to_be_bytes()); // imageDataOffset in CBDT
		cblc.extend_from_slice(&0_u32.to_be_bytes());
		cblc.extend_from_slice(&(rec_len as u32).to_be_bytes());

		build_synthetic_sfnt_tables(vec![
			(b"CBDT", cbdt),
			(b"CBLC", cblc),
			(b"cmap", cmap),
			(b"head", head),
			(b"hhea", hhea),
			(b"hmtx", hmtx),
			(b"maxp", maxp),
		])
	}

	#[test]
	fn parses_colr_v0_and_cpal_bgra_and_foreground() {
		let mut colr = Vec::new();
		colr.extend_from_slice(&0_u16.to_be_bytes()); // version 0
		colr.extend_from_slice(&1_u16.to_be_bytes()); // 1 base glyph
		colr.extend_from_slice(&14_u32.to_be_bytes()); // base offset
		colr.extend_from_slice(&20_u32.to_be_bytes()); // layer offset
		colr.extend_from_slice(&2_u16.to_be_bytes()); // 2 layers
		// Base record: gid=42, first=0, count=2
		colr.extend_from_slice(&42_u16.to_be_bytes());
		colr.extend_from_slice(&0_u16.to_be_bytes());
		colr.extend_from_slice(&2_u16.to_be_bytes());
		// Layer 0: gid=100, palette_index=0
		colr.extend_from_slice(&100_u16.to_be_bytes());
		colr.extend_from_slice(&0_u16.to_be_bytes());
		// Layer 1: gid=101, palette_index=0xFFFF (foreground)
		colr.extend_from_slice(&101_u16.to_be_bytes());
		colr.extend_from_slice(&0xffff_u16.to_be_bytes());

		let mut cpal = Vec::new();
		cpal.extend_from_slice(&0_u16.to_be_bytes()); // version 0
		cpal.extend_from_slice(&1_u16.to_be_bytes()); // num_entries
		cpal.extend_from_slice(&1_u16.to_be_bytes()); // num_palettes
		cpal.extend_from_slice(&1_u16.to_be_bytes()); // num_colors
		cpal.extend_from_slice(&14_u32.to_be_bytes()); // color_records_array_offset
		cpal.extend_from_slice(&0_u16.to_be_bytes()); // palette[0] start index
		// BGRA: blue=0x33, green=0x22, red=0x11, alpha=0x80 => RGB 0x112233, alpha 0x80
		cpal.extend_from_slice(&[0x33, 0x22, 0x11, 0x80]);

		let sfnt = build_synthetic_sfnt_tables(vec![(b"COLR", colr), (b"CPAL", cpal)]);
		let table = ColrTable::parse(&sfnt, 0).expect("valid COLR/CPAL");
		assert!(table.contains(42));
		assert!(!table.contains(7));
		let layers: Vec<_> = table.layers(42).unwrap().collect();
		assert_eq!(
			layers,
			vec![
				ColorLayer {
					glyph_id: 100,
					color: Some((0x112233, 0x80))
				},
				ColorLayer {
					glyph_id: 101,
					color: None
				},
			]
		);
		assert!(ColrTable::parse(&sfnt, 1).is_none());
		assert!(ColrTable::parse(&sfnt[..16], 0).is_none());
	}

	#[test]
	fn decodes_cbdt_png_and_renders_multicolor() {
		use crate::{Canvas, Fonts, Mode, Surface};
		use std::collections::BTreeSet;
		use unuit::area;

		let png_bytes = encode_test_png_2x2();
		let font_data = build_synthetic_cbdt_font('🐇' as u32, &png_bytes);
		let mut fonts = Fonts::empty_for_test();
		fonts.add_color_fallback(font_data, 0).expect("load synthetic CBDT font");
		assert_eq!(fonts.missing("🐇"), None);

		let run = fonts.prepare("🐇", 24., 32., Mode::Natural).unwrap();
		let width = run.plan.lines().next().unwrap().width();
		assert!((width - 24.).abs() < 1e-3, "expected 24.0 advance from hmtx, got {width}");

		let mut pixels = vec![0x000000; 40 * 40];
		{
			let mut canvas = Canvas::new(&mut pixels, 40, 1., &mut fonts).unwrap();
			canvas.text(area(4., 4., 32., 32.), &run, 0xffffff, 0.);
		}
		let colors: BTreeSet<u32> = pixels.into_iter().filter(|&p| p != 0x000000).collect();
		assert!(colors.len() >= 3, "expected multi-color PNG pixels, got {colors:?}");
	}

	fn build_cmap_format12(mappings: &[(u32, u32)]) -> Vec<u8> {
		let mut sorted = mappings.to_vec();
		sorted.sort_by_key(|&(cp, _)| cp);
		let mut cmap = Vec::new();
		cmap.extend_from_slice(&0_u16.to_be_bytes()); // version
		cmap.extend_from_slice(&1_u16.to_be_bytes()); // numTables
		cmap.extend_from_slice(&3_u16.to_be_bytes()); // platformID=Windows
		cmap.extend_from_slice(&10_u16.to_be_bytes()); // encodingID=Unicode full
		cmap.extend_from_slice(&12_u32.to_be_bytes()); // subtable offset
		let length = 16 + sorted.len() * 12;
		cmap.extend_from_slice(&12_u16.to_be_bytes()); // format 12
		cmap.extend_from_slice(&0_u16.to_be_bytes()); // reserved
		cmap.extend_from_slice(&(length as u32).to_be_bytes());
		cmap.extend_from_slice(&0_u32.to_be_bytes()); // language
		cmap.extend_from_slice(&(sorted.len() as u32).to_be_bytes());
		for (cp, gid) in sorted {
			cmap.extend_from_slice(&cp.to_be_bytes());
			cmap.extend_from_slice(&cp.to_be_bytes());
			cmap.extend_from_slice(&gid.to_be_bytes());
		}
		cmap
	}

	type LigatureEntry = (u16, Vec<(Vec<u16>, u16)>);

	/// Build a minimal `GSUB` v1.0 table with one LookupType 4 (LigatureSubst) lookup.
	/// `entries` maps `first_gid -> &[(component_gids, ligature_gid)]`.
	fn build_gsub_ligature_table(mut entries: Vec<LigatureEntry>) -> Vec<u8> {
		entries.sort_by_key(|(first, _)| *first);
		let mut sub = Vec::new();
		let nsets = entries.len();
		// Header: format(2) + covOff(2) + setCount(2) + setOffsets(2*nsets)
		let header_len = 6 + nsets * 2;
		sub.extend_from_slice(&1_u16.to_be_bytes());
		sub.extend_from_slice(&0_u16.to_be_bytes()); // covOff placeholder
		sub.extend_from_slice(&(nsets as u16).to_be_bytes());
		let set_offs_pos = sub.len();
		sub.resize(header_len, 0);

		for (i, (_, ligs)) in entries.iter().enumerate() {
			let set_off = sub.len();
			sub[set_offs_pos + i * 2..set_offs_pos + i * 2 + 2].copy_from_slice(&(set_off as u16).to_be_bytes());
			let mut set_bytes = Vec::new();
			set_bytes.extend_from_slice(&(ligs.len() as u16).to_be_bytes());
			let lig_offs_pos = set_bytes.len();
			set_bytes.resize(2 + ligs.len() * 2, 0);
			for (li, (comps, lgid)) in ligs.iter().enumerate() {
				let loff = set_bytes.len();
				set_bytes[lig_offs_pos + li * 2..lig_offs_pos + li * 2 + 2].copy_from_slice(&(loff as u16).to_be_bytes());
				set_bytes.extend_from_slice(&lgid.to_be_bytes());
				set_bytes.extend_from_slice(&((1 + comps.len()) as u16).to_be_bytes());
				for &c in comps {
					set_bytes.extend_from_slice(&c.to_be_bytes());
				}
			}
			sub.extend_from_slice(&set_bytes);
		}
		// Coverage format 1
		let cov_off = sub.len();
		sub[2..4].copy_from_slice(&(cov_off as u16).to_be_bytes());
		sub.extend_from_slice(&1_u16.to_be_bytes());
		sub.extend_from_slice(&(nsets as u16).to_be_bytes());
		for (first, _) in &entries {
			sub.extend_from_slice(&first.to_be_bytes());
		}

		// GSUB header(10) + ScriptList(4) + FeatureList(4) + LookupList(12 + sub.len())
		let mut gsub = Vec::new();
		gsub.extend_from_slice(&1_u16.to_be_bytes()); // majorVersion
		gsub.extend_from_slice(&0_u16.to_be_bytes()); // minorVersion
		gsub.extend_from_slice(&10_u16.to_be_bytes()); // scriptListOffset
		gsub.extend_from_slice(&12_u16.to_be_bytes()); // featureListOffset
		gsub.extend_from_slice(&14_u16.to_be_bytes()); // lookupListOffset
		gsub.extend_from_slice(&0_u16.to_be_bytes()); // empty ScriptList
		gsub.extend_from_slice(&0_u16.to_be_bytes()); // empty FeatureList
		// LookupList: count=1, offset[0]=4
		gsub.extend_from_slice(&1_u16.to_be_bytes());
		gsub.extend_from_slice(&4_u16.to_be_bytes());
		// Lookup: type=4, flags=0, subtableCount=1, subtableOffset[0]=8
		gsub.extend_from_slice(&4_u16.to_be_bytes());
		gsub.extend_from_slice(&0_u16.to_be_bytes());
		gsub.extend_from_slice(&1_u16.to_be_bytes());
		gsub.extend_from_slice(&8_u16.to_be_bytes());
		gsub.extend_from_slice(&sub);
		gsub
	}

	fn build_synthetic_cbdt_flag_font(png_bytes: &[u8]) -> Vec<u8> {
		// gid 0 = .notdef, gid 1 = U+1F1EF (J), gid 2 = U+1F1F5 (P), gid 3 = JP flag (PNG only on gid 3).
		let mut head = vec![0u8; 54];
		head[0..4].copy_from_slice(&0x0001_0000_u32.to_be_bytes());
		head[18..20].copy_from_slice(&1024_u16.to_be_bytes());

		let mut hhea = vec![0u8; 36];
		hhea[0..4].copy_from_slice(&0x0001_0000_u32.to_be_bytes());
		hhea[4..6].copy_from_slice(&800_i16.to_be_bytes());
		hhea[6..8].copy_from_slice(&(-200_i16).to_be_bytes());
		hhea[34..36].copy_from_slice(&4_u16.to_be_bytes());

		let mut maxp = Vec::new();
		maxp.extend_from_slice(&0x0000_5000_u32.to_be_bytes());
		maxp.extend_from_slice(&4_u16.to_be_bytes());

		let mut hmtx = Vec::new();
		for adv in [512_u16, 1024_u16, 1024_u16, 1024_u16] {
			hmtx.extend_from_slice(&adv.to_be_bytes());
			hmtx.extend_from_slice(&0_i16.to_be_bytes());
		}

		let cmap = build_cmap_format12(&[(0x1f1ef, 1), (0x1f1f5, 2)]);
		let gsub = build_gsub_ligature_table(vec![(1, vec![(vec![2], 3)])]);

		let mut cbdt = Vec::new();
		cbdt.extend_from_slice(&3_u16.to_be_bytes());
		cbdt.extend_from_slice(&0_u16.to_be_bytes());
		let rec_len = 5 + 4 + png_bytes.len();
		cbdt.extend_from_slice(&[2, 2, 0, 2, 2]);
		cbdt.extend_from_slice(&(png_bytes.len() as u32).to_be_bytes());
		cbdt.extend_from_slice(png_bytes);

		let mut cblc = Vec::new();
		cblc.extend_from_slice(&3_u16.to_be_bytes());
		cblc.extend_from_slice(&0_u16.to_be_bytes());
		cblc.extend_from_slice(&1_u32.to_be_bytes());
		let mut bst = vec![0u8; 48];
		bst[0..4].copy_from_slice(&56_u32.to_be_bytes());
		bst[4..8].copy_from_slice(&24_u32.to_be_bytes());
		bst[8..12].copy_from_slice(&1_u32.to_be_bytes());
		bst[40..42].copy_from_slice(&3_u16.to_be_bytes()); // startGlyphIndex = 3 ONLY
		bst[42..44].copy_from_slice(&3_u16.to_be_bytes()); // endGlyphIndex = 3 ONLY
		bst[44] = 64;
		bst[45] = 64;
		bst[46] = 32;
		bst[47] = 1;
		cblc.extend_from_slice(&bst);
		cblc.extend_from_slice(&3_u16.to_be_bytes());
		cblc.extend_from_slice(&3_u16.to_be_bytes());
		cblc.extend_from_slice(&8_u32.to_be_bytes());
		cblc.extend_from_slice(&1_u16.to_be_bytes());
		cblc.extend_from_slice(&17_u16.to_be_bytes());
		cblc.extend_from_slice(&4_u32.to_be_bytes());
		cblc.extend_from_slice(&0_u32.to_be_bytes());
		cblc.extend_from_slice(&(rec_len as u32).to_be_bytes());

		build_synthetic_sfnt_tables(vec![
			(b"CBDT", cbdt),
			(b"CBLC", cblc),
			(b"GSUB", gsub),
			(b"cmap", cmap),
			(b"head", head),
			(b"hhea", hhea),
			(b"hmtx", hmtx),
			(b"maxp", maxp),
		])
	}

	#[test]
	fn resolves_cbdt_gsub_flag_ligature_and_renders_single_advance() {
		use crate::{Canvas, Fonts, Mode, Surface};
		use std::collections::BTreeSet;
		use unuit::area;

		let png_bytes = encode_test_png_2x2();
		let font_data = build_synthetic_cbdt_flag_font(&png_bytes);
		let mut fonts = Fonts::empty_for_test();
		assert_eq!(fonts.color_emoji_status(), ColorEmojiStatus::default());
		assert!(!fonts.color_emoji_status().available());

		fonts.add_color_fallback(font_data, 0).expect("load synthetic flag CBDT font");
		let status = fonts.color_emoji_status();
		assert!(status.available() && status.bitmap && status.ligatures && !status.colr);
		assert_eq!(fonts.missing("🇯🇵"), None);

		let run = fonts.prepare("🇯🇵", 24., 32., Mode::Natural).unwrap();
		let width = run.plan.lines().next().unwrap().width();
		assert!((width - 24.).abs() < 1e-3, "expected single-flag advance 24.0, got {width}");

		let mut pixels = vec![0x000000; 48 * 40];
		{
			let mut canvas = Canvas::new(&mut pixels, 48, 1., &mut fonts).unwrap();
			canvas.text(area(4., 4., 40., 32.), &run, 0xffffff, 0.);
		}
		let colors: BTreeSet<u32> = pixels.into_iter().filter(|&p| p != 0x000000).collect();
		assert!(colors.len() >= 3, "expected multi-color flag PNG pixels, got {colors:?}");
	}

	#[test]
	fn resolves_colr_v0_gsub_flag_ligature_with_and_without_vs16() {
		let mut colr = Vec::new();
		colr.extend_from_slice(&0_u16.to_be_bytes());
		colr.extend_from_slice(&2_u16.to_be_bytes()); // 2 base glyphs
		colr.extend_from_slice(&14_u32.to_be_bytes()); // base offset
		colr.extend_from_slice(&26_u32.to_be_bytes()); // layer offset
		colr.extend_from_slice(&4_u16.to_be_bytes()); // 4 layers
		// gid 12 = JP flag (layers 0..2), gid 23 = rainbow flag (layers 2..4)
		colr.extend_from_slice(&12_u16.to_be_bytes());
		colr.extend_from_slice(&0_u16.to_be_bytes());
		colr.extend_from_slice(&2_u16.to_be_bytes());
		colr.extend_from_slice(&23_u16.to_be_bytes());
		colr.extend_from_slice(&2_u16.to_be_bytes());
		colr.extend_from_slice(&2_u16.to_be_bytes());
		// Layers
		for (g, pal) in [(100_u16, 0_u16), (101, 1), (102, 0), (103, 1)] {
			colr.extend_from_slice(&g.to_be_bytes());
			colr.extend_from_slice(&pal.to_be_bytes());
		}

		let mut cpal = Vec::new();
		cpal.extend_from_slice(&0_u16.to_be_bytes());
		cpal.extend_from_slice(&2_u16.to_be_bytes());
		cpal.extend_from_slice(&1_u16.to_be_bytes());
		cpal.extend_from_slice(&2_u16.to_be_bytes());
		cpal.extend_from_slice(&14_u32.to_be_bytes());
		cpal.extend_from_slice(&0_u16.to_be_bytes());
		cpal.extend_from_slice(&[0xff, 0xff, 0xff, 0xff]); // white
		cpal.extend_from_slice(&[0x00, 0x00, 0xee, 0xff]); // red (BGRA)

		let mut head = vec![0u8; 54];
		head[0..4].copy_from_slice(&0x0001_0000_u32.to_be_bytes());
		head[18..20].copy_from_slice(&1024_u16.to_be_bytes());

		let mut hhea = vec![0u8; 36];
		hhea[0..4].copy_from_slice(&0x0001_0000_u32.to_be_bytes());
		hhea[34..36].copy_from_slice(&1_u16.to_be_bytes());

		let mut maxp = Vec::new();
		maxp.extend_from_slice(&0x0000_5000_u32.to_be_bytes());
		maxp.extend_from_slice(&104_u16.to_be_bytes());

		let gsub = build_gsub_ligature_table(vec![(10, vec![(vec![11], 12)]), (20, vec![(vec![21, 22], 23)])]);
		let sfnt = build_synthetic_sfnt_tables(vec![
			(b"COLR", colr),
			(b"CPAL", cpal),
			(b"GSUB", gsub),
			(b"head", head),
			(b"hhea", hhea),
			(b"maxp", maxp),
		]);
		let table = ColrTable::parse(&sfnt, 0).expect("valid COLR/CPAL/GSUB");
		let glyph_of = |c: char| match c {
			'🇯' => Some(10),
			'🇵' => Some(11),
			'🏳' => Some(20),
			'\u{200d}' => Some(21),
			'🌈' => Some(22),
			_ => None,
		};
		assert_eq!(table.resolve_ligature("🇯🇵", glyph_of), Some(12));
		// Rainbow flag includes U+FE0F while GSUB omits it.
		assert_eq!(table.resolve_ligature("🏳️‍🌈", glyph_of), Some(23));
		assert_eq!(table.layers(23).unwrap().count(), 2);
	}

	#[cfg(all(any(target_os = "windows", target_os = "linux"), feature = "system-fonts"))]
	#[test]
	fn platform_system_fonts_render_flag_emojis_and_ligatures() {
		use crate::{Canvas, Fonts, Mode, Surface};
		use std::collections::BTreeSet;
		use unuit::area;

		let mut fonts = Fonts::system().expect("platform system fonts");
		let status = fonts.color_emoji_status();
		assert!(status.available() && status.ligatures, "unexpected status: {status:?}");
		#[cfg(target_os = "windows")]
		assert!(status.colr, "expected COLR on Windows, got {status:?}");
		#[cfg(target_os = "linux")]
		assert!(status.bitmap, "expected CBDT bitmap on Linux, got {status:?}");
		assert_eq!(fonts.missing("🏁🏳️‍🌈🏴‍☠️🇯🇵🇺🇸"), None);

		let width_of = |fonts: &mut Fonts, s: &str| {
			fonts
				.prepare(s, 28., 40., Mode::Natural)
				.unwrap()
				.plan
				.lines()
				.next()
				.unwrap()
				.width()
		};
		let chromatic_count = |fonts: &mut Fonts, s: &str| {
			let bg = 0xffffff;
			let mut pixels = vec![bg; 180 * 64];
			let run = fonts.prepare(s, 28., 40., Mode::Natural).unwrap();
			{
				let mut canvas = Canvas::new(&mut pixels, 180, 1., fonts).unwrap();
				canvas.text(area(4., 4., 172., 56.), &run, 0x000000, 0.);
			}
			pixels
				.into_iter()
				.filter(|&p| {
					let (r, g, b) = ((p >> 16) & 255, (p >> 8) & 255, p & 255);
					r != g || g != b
				})
				.collect::<BTreeSet<_>>()
				.len()
		};

		// Both Windows (seguiemj.ttf) and Linux (NotoColorEmoji.ttf) support ZWJ rainbow & pirate flags.
		let w_rainbow = width_of(&mut fonts, "🏳️‍🌈");
		let w_parts = width_of(&mut fonts, "🏳") + width_of(&mut fonts, "🌈");
		assert!(
			w_rainbow > 0. && w_rainbow < w_parts * 0.8,
			"expected rainbow flag ligature width < parts: rainbow={w_rainbow}, parts={w_parts}"
		);
		assert!(chromatic_count(&mut fonts, "🏳️‍🌈") >= 3, "expected multi-color rainbow flag");
		assert!(chromatic_count(&mut fonts, "🏴‍☠️") >= 1 || width_of(&mut fonts, "🏴‍☠️") > 0.);

		#[cfg(target_os = "linux")]
		{
			let w_jp = width_of(&mut fonts, "🇯🇵");
			let w_us = width_of(&mut fonts, "🇺🇸");
			let w_pair = width_of(&mut fonts, "🇯🇵🇺🇸");
			assert!(w_jp > 0. && w_jp < 28. * 1.6, "expected single-flag advance for JP, got {w_jp}");
			assert!((w_pair - (w_jp + w_us)).abs() < 1e-2, "expected pair={w_pair} == {w_jp}+{w_us}");
			assert!(chromatic_count(&mut fonts, "🇯🇵") >= 2, "expected colored JP flag");
			assert!(chromatic_count(&mut fonts, "🇺🇸") >= 3, "expected colored US flag");
			assert!(chromatic_count(&mut fonts, "🏴󠁧󠁢󠁥󠁮󠁧󠁿") >= 2, "expected colored England subdivision flag");
			assert!(width_of(&mut fonts, "🏴󠁧󠁢󠁥󠁮󠁧󠁿") < 28. * 1.6, "expected single-flag advance for England");
		}

		#[cfg(target_os = "windows")]
		{
			assert!(chromatic_count(&mut fonts, "🏁🚩🎌🏳️‍🌈") >= 3, "expected colored flags on Windows");
			assert!(
				width_of(&mut fonts, "🇯🇵") > 0.,
				"expected non-zero fallback width for JP on Windows"
			);
		}
	}

	#[cfg(all(any(target_os = "windows", target_os = "linux"), feature = "system-fonts"))]
	#[test]
	fn platform_system_fonts_render_multicolor_emoji_and_skip_vs16() {
		use crate::{Canvas, Fonts, Mode, Surface};
		use std::collections::BTreeSet;
		use unuit::area;

		let mut fonts = Fonts::system().expect("platform system fonts");
		assert_eq!(fonts.missing("🐇⚠️"), None);

		let bg = 0xffffff;
		let ink = 0x000000;
		let mut pixels = vec![bg; 160 * 64];
		let run = fonts.prepare("🐇⚠️", 28., 40., Mode::Natural).unwrap();
		{
			let mut canvas = Canvas::new(&mut pixels, 160, 1., &mut fonts).unwrap();
			canvas.text(area(4., 4., 152., 56.), &run, ink, 0.);
		}
		// Distinct chromatic pixels (r != g || g != b) prove color emoji painted in color.
		let chromatic: BTreeSet<u32> = pixels
			.iter()
			.copied()
			.filter(|&p| {
				let (r, g, b) = ((p >> 16) & 255, (p >> 8) & 255, p & 255);
				r != g || g != b
			})
			.collect();
		assert!(chromatic.len() >= 3, "expected multi-color emoji pixels, found {}", chromatic.len());

		// Adding VS16 after a BMP emoji must not increase width with a tofu box.
		let w_plain = fonts
			.prepare("⚠", 28., 40., Mode::Natural)
			.unwrap()
			.plan
			.lines()
			.next()
			.unwrap()
			.width();
		let w_vs16 = fonts
			.prepare("⚠️", 28., 40., Mode::Natural)
			.unwrap()
			.plan
			.lines()
			.next()
			.unwrap()
			.width();
		assert!(w_vs16 > 0. && (w_vs16 - w_plain).abs() <= 20.);
	}
}
