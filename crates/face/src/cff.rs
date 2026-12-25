// Copyright 2019 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Not a port: a reader for the Compact Font Format, written from Adobe
// Technical Note #5176 (The Compact Font Format Specification). Where the
// specification leaves a choice (damaged offsets, predefined encodings of
// subsetted fonts, CID-keyed fonts without an sfnt wrapper), it does what
// FreeType does, since that is what PDFium is written against.

//! CFF fonts: bare (the fonts PDFium embeds, `FontFile3` streams) or as the
//! `CFF ` table of an OpenType font.

use crate::cff_hints::{Blues, HintDict};
use crate::charstring::{CharstringSource, GlyphProgramResult, Hinting, run_charstring, run_charstring_hinted};
use crate::fixed::{div_fix, mul_div, mul_fix};
use crate::outline::{FixedMatrix, Vector};
use crate::pstables::{
    CFF_EXPERT_CHARSET, CFF_EXPERT_ENCODING, CFF_EXPERTSUBSET_CHARSET, CFF_STANDARD_ENCODING, standard_string,
};

/// The SID FreeType uses for "no such entry".
const NO_SID: u16 = 0xFFFF;

fn be16(d: &[u8], pos: usize) -> Option<u16> {
    let b = d.get(pos..pos.checked_add(2)?)?;
    Some(u16::from_be_bytes([b[0], b[1]]))
}

/// An INDEX: `count` objects of variable length.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Index {
    pub(crate) count: u32,
    off_size: u8,
    /// Position of the offset array.
    offsets: usize,
    /// Position of the byte before the object data: offsets count from one.
    data: usize,
    /// Size of the object data.
    data_size: usize,
    /// Position after the INDEX.
    pub(crate) end: usize,
}

impl Index {
    /// Reads the INDEX at `pos`. `None` where FreeType refuses the font: the
    /// INDEX must lie within the data.
    fn parse(d: &[u8], pos: usize) -> Option<Index> {
        Self::parse_sized(d, pos, u32::from(be16(d, pos)?), 2)
    }

    /// Reads the INDEX of a CFF2 font at `pos`: its count has four bytes.
    pub(crate) fn parse_cff2(d: &[u8], pos: usize) -> Option<Index> {
        let b = d.get(pos..pos.checked_add(4)?)?;
        Self::parse_sized(d, pos, u32::from_be_bytes([b[0], b[1], b[2], b[3]]), 4)
    }

    fn parse_sized(d: &[u8], pos: usize, count: u32, count_size: usize) -> Option<Index> {
        if count == 0 {
            return Some(Index { end: pos + count_size, ..Index::default() });
        }
        let off_size = *d.get(pos + count_size)?;
        if !(1..=4).contains(&off_size) {
            return None;
        }
        let offsets = pos + count_size + 1;
        let array_len = (count as usize + 1) * usize::from(off_size);
        let data = offsets.checked_add(array_len)?.checked_sub(1)?;
        let mut index = Index { count, off_size, offsets, data, data_size: 0, end: 0 };
        // The offset of the end of the last object gives the size.
        let size = index.offset(d, count)?;
        if size == 0 {
            return None;
        }
        index.data_size = size - 1;
        index.end = (data + 1).checked_add(index.data_size)?;
        if index.end > d.len() {
            return None;
        }
        Some(index)
    }

    fn offset(&self, d: &[u8], i: u32) -> Option<usize> {
        let size = usize::from(self.off_size);
        let pos = self.offsets.checked_add(i as usize * size)?;
        let b = d.get(pos..pos.checked_add(size)?)?;
        Some(b.iter().fold(0usize, |acc, &x| (acc << 8) | usize::from(x)))
    }

    /// `cff_index_access_element`: object `i`. Offsets that go backwards
    /// give an empty object rather than an error, and an object may go on
    /// beyond the INDEX, to the end of the data.
    pub(crate) fn get<'a>(&self, d: &'a [u8], i: u32) -> Option<&'a [u8]> {
        if i >= self.count {
            return None;
        }
        let off1 = self.offset(d, i)?;
        // An end of zero is one that is missing: the next one counts.
        let mut element = i + 1;
        let mut off2 = self.offset(d, element)?;
        while off1 != 0 && off2 == 0 && element < self.count {
            element += 1;
            off2 = self.offset(d, element)?;
        }
        off2 = off2.min(d.len() - self.data);
        if off1 == 0 || off2 <= off1 {
            return Some(&[]);
        }
        d.get(self.data + off1..self.data + off2)
    }
}

/// An INDEX as `cff_index_get_pointers` reads it, which does it for strings
/// and subroutines: every object begins where the one before it ends.
#[derive(Clone, Debug, Default)]
pub(crate) struct ObjectTable {
    index: Index,
    /// The ends of the objects of an INDEX with damaged offsets.
    ends: Option<Vec<usize>>,
}

impl ObjectTable {
    pub(crate) fn new(d: &[u8], index: Index) -> Self {
        let mut end = 0;
        let mut ordered = index.count == 0 || index.offset(d, 0) == Some(1);
        let mut ends = Vec::new();
        for i in 1..=index.count {
            // An offset of zero is taken for a very large one.
            let next = match index.offset(d, i).unwrap_or(0) {
                0 => usize::MAX,
                v => v - 1,
            };
            let valid = next.max(end).min(index.data_size);
            if ordered && valid != next {
                ordered = false;
                ends = (1..i).filter_map(|k| Some(index.offset(d, k)?.saturating_sub(1))).collect();
            }
            if !ordered {
                ends.push(valid);
            }
            end = valid;
        }
        Self { index, ends: (!ordered).then_some(ends) }
    }

    pub(crate) fn count(&self) -> u32 {
        self.index.count
    }

    pub(crate) fn get<'a>(&self, d: &'a [u8], i: u32) -> Option<&'a [u8]> {
        let Some(ends) = &self.ends else {
            return self.index.get(d, i);
        };
        let end = *ends.get(i as usize)?;
        let start = if i == 0 { 0 } else { ends[i as usize - 1] };
        let base = self.index.data + 1;
        d.get(base + start..base + end)
    }
}

/// An operand of a DICT.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Operand {
    /// An integer. One of four bytes (operator 29) is not negative:
    /// FreeType reads it without its sign where `long` has 64 bits, which
    /// is where PDFium is built.
    Int(i64),
    Real(f64),
}

impl Operand {
    /// `cff_parse_num`: a real is cut to its integer part.
    pub(crate) fn num(self) -> i64 {
        match self {
            Operand::Int(v) => v,
            Operand::Real(v) => (v.floor()).clamp(-32768.0, 32767.0) as i64,
        }
    }
    /// `cff_parse_fixed`: 16.16.
    fn fixed(self) -> i64 {
        match self {
            Operand::Int(v) => {
                if v > 0x7FFF {
                    0x7FFF_FFFF
                } else if v < -0x7FFF {
                    -0x7FFF_FFFF
                } else {
                    v << 16
                }
            }
            Operand::Real(v) => (v * 65536.0).round().clamp(-2147483647.0, 2147483647.0) as i64,
        }
    }
    fn real(self) -> f64 {
        match self {
            Operand::Int(v) => v as f64,
            Operand::Real(v) => v,
        }
    }
}

/// Reads a real number operand (operator 30): nibbles of binary-coded
/// decimal. Returns the value and the position after it, `None` where the
/// DICT ends within the number.
fn parse_real(d: &[u8], mut pos: usize) -> Option<(f64, usize)> {
    let mut text = String::new();
    'bytes: loop {
        let b = *d.get(pos)?;
        pos += 1;
        for nibble in [b >> 4, b & 0xF] {
            match nibble {
                0..=9 => text.push((b'0' + nibble) as char),
                0xA => text.push('.'),
                0xB => text.push('E'),
                0xC => text.push_str("E-"),
                0xE => text.push('-'),
                0xF => break 'bytes,
                _ => {}
            }
        }
        if text.len() > 64 {
            // More digits than any number needs; skip to the end marker.
            text.truncate(64);
        }
    }
    // A malformed number counts as zero.
    Some((text.parse::<f64>().ok().filter(|v| v.is_finite()).unwrap_or(0.0), pos))
}

/// The two DICTs of a CFF font.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DictKind {
    /// A Top DICT or a Font DICT.
    Top,
    Private,
}

/// How many operands `cff_parser_run` wants for an operator: a known
/// operator with fewer makes the font invalid, except that an array may be
/// empty. What is not known is passed over.
fn min_operands(kind: DictKind, op: u16) -> usize {
    match kind {
        DictKind::Top => match op {
            0..=4 | 13 | 15..=17 | 0x100..=0x106 | 0x108 | 0x114 | 0x115 | 0x11F..=0x126 => 1,
            18 => 2,
            0x11E => 3,
            5 => 4,
            0x118 => 5,
            0x107 => 6,
            _ => 0,
        },
        DictKind::Private => match op {
            10 | 11 | 19..=21 | 0x109..=0x10B | 0x10E | 0x111..=0x113 => 1,
            _ => 0,
        },
    }
}

/// `cff_parser_run`: walks a DICT, calling `f` with every operator (two-byte
/// operators as `0x100 | second byte`) and the operands before it. `None`
/// where FreeType does not open the font, which is also what `f` may say.
fn parse_dict(d: &[u8], kind: DictKind, mut f: impl FnMut(u16, &[Operand]) -> Option<()>) -> Option<()> {
    parse_any_dict(d, None, |op, operands| {
        if operands.len() < min_operands(kind, op) {
            return None;
        }
        f(op, operands)
    })
}

/// A DICT of a CFF2 font: `vsindex` (22), `blend` (23) and `vstore` (24)
/// are operators there, and the stack is deeper.
pub(crate) fn parse_cff2_dict(d: &[u8], f: impl FnMut(u16, &[Operand])) -> Option<()> {
    parse_cff2_private_dict(d, &[], f)
}

/// [`parse_cff2_dict`] for a Private DICT, whose values `blend` may vary:
/// they are read for the font as it is designed. `region_counts` has the
/// number of deltas of each value for every `vsindex`.
pub(crate) fn parse_cff2_private_dict(
    d: &[u8],
    region_counts: &[u16],
    mut f: impl FnMut(u16, &[Operand]),
) -> Option<()> {
    parse_any_dict(d, Some(region_counts), |op, operands| {
        f(op, operands);
        Some(())
    })
}

/// `region_counts` is `None` for the DICTs of a CFF font.
fn parse_any_dict(
    d: &[u8],
    region_counts: Option<&[u16]>,
    mut f: impl FnMut(u16, &[Operand]) -> Option<()>,
) -> Option<()> {
    // FreeType's parser stacks.
    let stack_size = if region_counts.is_some() { 513 } else { 97 };
    let mut vsindex = 0;
    let mut operands: Vec<Operand> = Vec::new();
    let mut pos = 0;
    while pos < d.len() {
        let b0 = d[pos];
        pos += 1;
        // An operand. FreeType takes the reserved byte 27 for one, too.
        if b0 >= 27 && b0 != 31 && b0 != 255 {
            if operands.len() >= stack_size {
                return None;
            }
            // A number that the end of the DICT cuts short is zero; no
            // operator can follow it.
            let b1 = i64::from(d.get(pos).copied().unwrap_or(0));
            let (operand, len) = match b0 {
                28 => (Operand::Int(be16(d, pos).map_or(0, |v| i64::from(v as i16))), 2),
                29 => {
                    let v = d.get(pos..pos + 4).map_or(0, |b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
                    (Operand::Int(i64::from(v)), 4)
                }
                30 => {
                    let Some((v, next)) = parse_real(d, pos) else {
                        return Some(());
                    };
                    (Operand::Real(v), next - pos)
                }
                247..=250 => (Operand::Int((i64::from(b0) - 247) * 256 + b1 + 108), 1),
                251..=254 => (Operand::Int(-(i64::from(b0) - 251) * 256 - b1 - 108), 1),
                _ => (Operand::Int(i64::from(b0) - 139), 0),
            };
            operands.push(operand);
            pos += len;
            continue;
        }
        let op = if b0 == 12 {
            let b1 = *d.get(pos)?;
            pos += 1;
            0x100 | u16::from(b1)
        } else {
            u16::from(b0)
        };
        if let Some(region_counts) = region_counts {
            if op == 22 {
                vsindex = operands.first().map_or(0, |v| v.num());
            } else if op == 23 {
                // `blend': the values stay, what comes after them goes.
                let regions = usize::try_from(vsindex).ok().and_then(|i| region_counts.get(i));
                let count = operands.pop().and_then(|n| usize::try_from(n.num()).ok());
                if let (Some(&regions), Some(count)) = (regions, count)
                    && let Some(first) = operands.len().checked_sub(count.saturating_mul(usize::from(regions) + 1))
                {
                    operands.truncate(first + count);
                } else {
                    operands.clear();
                }
                continue;
            }
        }
        f(op, &operands)?;
        operands.clear();
    }
    Some(())
}

/// What a font or a font of the FDArray has of its own.
#[derive(Clone, Debug)]
pub(crate) struct SubFont {
    /// `defaultWidthX`, an integer.
    default_width: i32,
    /// `nominalWidthX`, an integer.
    nominal_width: i32,
    local_subrs: ObjectTable,
    hints: HintDict,
    has_font_matrix: bool,
    /// The FontMatrix with its scale taken out: 16.16.
    pub(crate) font_matrix: FixedMatrix,
    pub(crate) font_offset: Vector,
    /// The scale that was taken out of the FontMatrix.
    pub(crate) units_per_em: u64,
}

impl Default for SubFont {
    fn default() -> Self {
        Self {
            default_width: 0,
            nominal_width: 0,
            local_subrs: ObjectTable::default(),
            hints: HintDict::default(),
            has_font_matrix: false,
            font_matrix: FixedMatrix::IDENTITY,
            font_offset: Vector::default(),
            units_per_em: 1000,
        }
    }
}

/// The Top DICT.
#[derive(Clone, Debug)]
pub(crate) struct TopDict {
    pub full_name: u16,
    pub family_name: u16,
    pub weight: u16,
    pub is_fixed_pitch: bool,
    /// 16.16.
    pub italic_angle: i64,
    /// 16.16.
    pub underline_position: i64,
    /// 16.16.
    pub underline_thickness: i64,
    /// xMin, yMin, xMax, yMax: 16.16.
    pub font_bbox: [i64; 4],
    charset_offset: usize,
    encoding_offset: usize,
    charstrings_offset: usize,
    private_size: usize,
    private_offset: usize,
    pub cid_registry: u16,
    pub cid_font_name: u16,
    /// The SID of PostScript code embedded in the font.
    pub embedded_postscript: u16,
    fd_array_offset: usize,
    fd_select_offset: usize,
    font_matrix: Option<[f64; 6]>,
}

impl Default for TopDict {
    fn default() -> Self {
        Self {
            full_name: NO_SID,
            family_name: NO_SID,
            weight: NO_SID,
            is_fixed_pitch: false,
            italic_angle: 0,
            underline_position: -(100 << 16),
            underline_thickness: 50 << 16,
            font_bbox: [0; 4],
            charset_offset: 0,
            encoding_offset: 0,
            charstrings_offset: 0,
            private_size: 0,
            private_offset: 0,
            cid_registry: NO_SID,
            cid_font_name: NO_SID,
            embedded_postscript: NO_SID,
            fd_array_offset: 0,
            fd_select_offset: 0,
            font_matrix: None,
        }
    }
}

fn parse_top_dict(d: &[u8]) -> Option<TopDict> {
    let mut top = TopDict::default();
    parse_dict(d, DictKind::Top, |op, o| {
        // `parse_dict` has looked at the number of operands.
        let Some(&first) = o.first() else {
            return Some(());
        };
        match op {
            2 => top.full_name = sid(first),
            3 => top.family_name = sid(first),
            4 => top.weight = sid(first),
            5 => {
                // `cff_parse_font_bbox` rounds to whole units.
                for (slot, v) in top.font_bbox.iter_mut().zip(o) {
                    *slot = crate::fixed::round_fix(v.fixed());
                }
            }
            15 => top.charset_offset = offset(first),
            16 => top.encoding_offset = offset(first),
            17 => top.charstrings_offset = offset(first),
            18 => (top.private_size, top.private_offset) = private_range(o)?,
            0x101 => top.is_fixed_pitch = first.num() != 0,
            0x102 => top.italic_angle = first.fixed(),
            0x103 => top.underline_position = first.fixed(),
            0x104 => top.underline_thickness = first.fixed(),
            0x107 => top.font_matrix = Some(font_matrix(o)),
            0x115 => top.embedded_postscript = sid(first),
            // `cff_parse_multiple_master`: the number of master designs.
            0x118 => return (2..=16).contains(&first.num()).then_some(()),
            0x11E => top.cid_registry = sid(first),
            0x124 => top.fd_array_offset = offset(first),
            0x125 => top.fd_select_offset = offset(first),
            0x126 => top.cid_font_name = sid(first),
            _ => {}
        }
        Some(())
    })?;
    Some(top)
}

/// An offset. A negative one is beyond the end of any font.
fn offset(v: Operand) -> usize {
    usize::try_from(v.num()).unwrap_or(usize::MAX)
}

/// The number of a string. What is not in the range of one names no string,
/// but it is not the "no such entry" either.
fn sid(v: Operand) -> u16 {
    match v.num() {
        0xFFFF => NO_SID,
        n => u16::try_from(n).unwrap_or(NO_SID - 1),
    }
}

/// `cff_parse_private_dict`: the size and the offset of a Private DICT.
fn private_range(o: &[Operand]) -> Option<(usize, usize)> {
    Some((usize::try_from(o.first()?.num()).ok()?, usize::try_from(o.get(1)?.num()).ok()?))
}

fn font_matrix(o: &[Operand]) -> [f64; 6] {
    let mut m = [0f64; 6];
    for (slot, v) in m.iter_mut().zip(o) {
        *slot = v.real();
    }
    m
}

/// The FontMatrix as FreeType keeps it: the scale of the y axis goes into
/// the units per em, what is left is a 16.16 matrix (the identity for nearly
/// every font) and an offset in font units.
fn split_font_matrix(m: &[f64; 6]) -> (FixedMatrix, Vector, u64) {
    let temp = if m[3] != 0.0 { m[3].abs() } else { m[1].abs() };
    if temp <= 0.0 || !temp.is_finite() || m.iter().any(|v| !v.is_finite()) {
        return (FixedMatrix::IDENTITY, Vector::default(), 1);
    }
    let fx = |v: f64| (v / temp * 65536.0).round().clamp(-2147483647.0, 2147483647.0) as i64;
    let upm = (1.0 / temp).round().clamp(1.0, 4294967295.0) as u64;
    let matrix = FixedMatrix { xx: fx(m[0]), yx: fx(m[1]), xy: fx(m[2]), yy: fx(m[3]) };
    let offset = Vector::new(fx(m[4]) >> 16, fx(m[5]) >> 16);
    (matrix, offset, upm)
}

/// The operators of a Private DICT that hinting needs.
pub(crate) fn read_hints(hints: &mut HintDict, op: u16, o: &[Operand]) {
    // An array of differences, cut to `most` values. FreeType has zeros
    // behind the last one.
    let zones = |most: usize| {
        let mut sum = 0i32;
        let mut edges = o.iter().take(most).map(|v| {
            sum = sum.wrapping_add(v.fixed() as i32);
            sum
        });
        std::iter::from_fn(|| Some((edges.next()?, edges.next().unwrap_or(0)))).collect::<Vec<_>>()
    };
    // `BlueShift' and `BlueFuzz': unlikely values are not taken.
    let small = |default: i32| {
        let v = o.first()?.num() << 16;
        Some(if (0..=1000 << 16).contains(&v) { v as i32 } else { default << 16 })
    };
    match op {
        6 => {
            hints.blue_values = zones(14);
            hints.blue_values.truncate(o.len() / 2);
        }
        7 => hints.other_blues = zones(10),
        8 => {
            hints.family_blues = zones(14);
            if o.len() < 2 {
                hints.family_blues.clear();
            }
        }
        9 => hints.family_other_blues = zones(10),
        0x109 => {
            if let Some(v) = o.first() {
                // FreeType keeps a thousand times the value.
                let thousandfold = (v.real() * 1000.0 * 65536.0).round().clamp(-2147483647.0, 2147483647.0) as i64;
                hints.blue_scale = div_fix(thousandfold, 1000 << 16) as i32;
            }
        }
        0x10A => hints.blue_shift = small(7).unwrap_or(hints.blue_shift),
        0x10B => hints.blue_fuzz = small(1).unwrap_or(hints.blue_fuzz),
        0x111 => hints.language_group = o.first().map_or(0, |v| v.num()),
        _ => {}
    }
}

/// `cf2_getScaleAndHintFlag` and `cf2_checkTransform`: the scales for a
/// hinted load of a font with `units_per_em`. `Some(None)` for a glyph that is
/// too large for the engine, which FreeType then loads without hints; `None`
/// for a size without pixels.
pub(crate) fn hint_scales(scale: (i64, i64), units_per_em: u32) -> Option<Option<(i32, i32)>> {
    let of = |v: i64| (v as i32).wrapping_add(32) / 64;
    let (x, y) = (of(scale.0), of(scale.1));
    if x <= 0 || y <= 0 {
        return None;
    }
    let most = div_fix(2000 << 16, i64::from(units_per_em) << 16);
    let is_too_big = units_per_em > 0x7FFF || i64::from(x) > most || i64::from(y) > most;
    Some((!is_too_big).then_some((x, y)))
}

/// `cff_subfont_load`, the part after the Top or Font DICT: the Private DICT
/// and its local subroutines.
fn load_private(d: &[u8], size: usize, offset: usize, sub: &mut SubFont) -> Option<()> {
    if offset == 0 || size == 0 {
        return Some(());
    }
    let dict = d.get(offset..offset.checked_add(size)?)?;
    let mut subrs_offset = 0usize;
    sub.hints = HintDict::of_private_dict();
    parse_dict(dict, DictKind::Private, |op, o| {
        read_hints(&mut sub.hints, op, o);
        match (op, o.first()) {
            (19, Some(&v)) => subrs_offset = self::offset(v),
            (20, Some(v)) => sub.default_width = v.num() as i32,
            (21, Some(v)) => sub.nominal_width = v.num() as i32,
            _ => {}
        }
        Some(())
    })?;
    if subrs_offset != 0 {
        sub.local_subrs = ObjectTable::new(d, Index::parse(d, offset.checked_add(subrs_offset)?)?);
    }
    Some(())
}

/// `CFF_FDSelect`: which font of the FDArray a glyph belongs to.
#[derive(Clone, Debug, Default)]
pub(crate) enum FdSelect {
    #[default]
    None,
    /// One byte a glyph, at this position.
    Format0 { data: usize, len: usize },
    /// Ranges of three bytes at this position, then a sentinel.
    Format3 { data: usize, len: usize },
}

impl FdSelect {
    pub(crate) fn parse(d: &[u8], pos: usize, num_glyphs: u32) -> Option<FdSelect> {
        match *d.get(pos)? {
            0 => {
                let len = num_glyphs as usize;
                d.get(pos + 1..(pos + 1).checked_add(len)?)?;
                Some(FdSelect::Format0 { data: pos + 1, len })
            }
            3 => {
                let num_ranges = usize::from(be16(d, pos + 1)?);
                let len = num_ranges * 3 + 2;
                d.get(pos + 3..(pos + 3).checked_add(len)?)?;
                Some(FdSelect::Format3 { data: pos + 3, len })
            }
            _ => None,
        }
    }

    /// `cff_fd_select_get`.
    pub(crate) fn get(&self, d: &[u8], glyph: u32) -> u8 {
        match *self {
            FdSelect::None => 0,
            FdSelect::Format0 { data, len } => {
                if (glyph as usize) < len {
                    d.get(data + glyph as usize).copied().unwrap_or(0)
                } else {
                    0
                }
            }
            FdSelect::Format3 { data, len } => {
                let Some(table) = d.get(data..data + len) else {
                    return 0;
                };
                let mut p = 2;
                let mut first = be16(table, 0).map_or(0, u32::from);
                loop {
                    if glyph < first {
                        return 0;
                    }
                    let (Some(&fd), Some(limit)) = (table.get(p), be16(table, p + 1)) else {
                        return 0;
                    };
                    p += 3;
                    if glyph < u32::from(limit) {
                        return fd;
                    }
                    first = u32::from(limit);
                    if p >= table.len() {
                        return 0;
                    }
                }
            }
        }
    }
}

/// `CFF_Encoding`: codes to glyphs and to SIDs.
#[derive(Clone, Debug)]
pub(crate) struct Encoding {
    /// 0 for the Standard Encoding, 1 for the Expert Encoding, anything else
    /// for an encoding of the font's own.
    pub offset: usize,
    pub count: u32,
    pub codes: [u16; 256],
    #[allow(dead_code)]
    pub sids: [u16; 256],
}

/// A CFF font program.
#[derive(Clone, Debug)]
pub(crate) struct CffFont {
    /// How many fonts the Name INDEX lists.
    pub num_faces: u32,
    /// The name of the font in the Name INDEX.
    pub font_name: Vec<u8>,
    pub top: TopDict,
    strings: ObjectTable,
    global_subrs: ObjectTable,
    charstrings: Index,
    /// The number of charstrings.
    pub num_glyphs: u32,
    /// The SID of every glyph, or its CID in a CID-keyed font.
    pub charset_sids: Vec<u16>,
    /// CID to glyph, for a CID-keyed font without an sfnt wrapper.
    charset_cids: Option<Vec<u16>>,
    /// The highest CID of the charset.
    pub max_cid: u32,
    pub encoding: Option<Encoding>,
    top_font: SubFont,
    subfonts: Vec<SubFont>,
    fd_select: FdSelect,
}

/// `cff_charset_load`.
fn load_charset(d: &[u8], offset: usize, num_glyphs: u32) -> Option<Vec<u16>> {
    let n = num_glyphs as usize;
    if offset > 2 {
        let format = *d.get(offset)?;
        let mut sids = vec![0u16; n];
        let mut pos = offset + 1;
        match format {
            0 => {
                if n > 0 {
                    d.get(pos..pos.checked_add((n - 1) * 2)?)?;
                    for sid in sids.iter_mut().skip(1) {
                        *sid = be16(d, pos)?;
                        pos += 2;
                    }
                }
            }
            1 | 2 => {
                let mut j = 1usize;
                while j < n {
                    // The first SID of the range and the number of glyphs
                    // left in it.
                    let mut glyph_sid = u32::from(be16(d, pos)?);
                    pos += 2;
                    let mut nleft = if format == 2 {
                        let v = u32::from(be16(d, pos)?);
                        pos += 2;
                        v
                    } else {
                        let v = u32::from(*d.get(pos)?);
                        pos += 1;
                        v
                    };
                    // Rescue some of the SIDs if `nleft' is too large.
                    if glyph_sid > 0xFFFF - nleft {
                        nleft = 0xFFFF - glyph_sid;
                    }
                    let mut i = 0;
                    while j < n && i <= nleft {
                        sids[j] = glyph_sid as u16;
                        i += 1;
                        j += 1;
                        glyph_sid += 1;
                    }
                }
            }
            _ => return None,
        }
        Some(sids)
    } else {
        // A predefined charset: the glyphs of the font must be its first
        // ones.
        match offset {
            0 => {
                if n > 229 {
                    return None;
                }
                // ISOAdobe: the SID of a glyph is its index.
                Some((0..n as u16).collect())
            }
            1 => CFF_EXPERT_CHARSET.get(..n).map(<[u16]>::to_vec),
            _ => CFF_EXPERTSUBSET_CHARSET.get(..n).map(<[u16]>::to_vec),
        }
    }
}

/// `cff_charset_compute_cids`: the inverse of the charset. When several
/// glyphs have one CID, the lowest glyph is chosen.
fn compute_cids(sids: &[u16]) -> (Vec<u16>, u32) {
    let max_cid = sids.iter().copied().max().unwrap_or(0);
    let mut cids = vec![0u16; usize::from(max_cid) + 1];
    for (j, &sid) in sids.iter().enumerate().rev() {
        cids[usize::from(sid)] = j as u16;
    }
    (cids, u32::from(max_cid))
}

/// `cff_encoding_load`.
fn load_encoding(d: &[u8], offset: usize, sids_of: &[u16]) -> Option<Encoding> {
    let num_glyphs = sids_of.len();
    let mut enc = Encoding { offset, count: 0, codes: [0; 256], sids: [0; 256] };
    if offset > 1 {
        let format = *d.get(offset)?;
        let count = usize::from(*d.get(offset + 1)?);
        let mut pos = offset + 2;
        match format & 0x7F {
            0 => {
                // Glyph 0 is always .notdef and is never coded in the font:
                // the number of codes is `count + 1'.
                enc.count = count as u32 + 1;
                d.get(pos..pos + count)?;
                for j in 1..=count {
                    let code = usize::from(d[pos]);
                    pos += 1;
                    if j < num_glyphs
                        && let Some(&sid) = sids_of.get(j)
                    {
                        enc.codes[code] = j as u16;
                        enc.sids[code] = sid;
                    }
                }
            }
            1 => {
                let mut i = 1usize;
                for _ in 0..count {
                    // The first code of the range and the number of codes
                    // left in it.
                    let first_code = usize::from(*d.get(pos)?);
                    let nleft = usize::from(*d.get(pos + 1)?) + 1;
                    pos += 2;
                    if nleft as u32 > enc.count {
                        enc.count = nleft as u32;
                    }
                    for (code, k) in (first_code..).zip(i..i + nleft) {
                        if k < num_glyphs
                            && code < 256
                            && let Some(&sid) = sids_of.get(k)
                        {
                            enc.codes[code] = k as u16;
                            enc.sids[code] = sid;
                        }
                    }
                    i += nleft;
                }
                if enc.count > 256 {
                    enc.count = 256;
                }
            }
            _ => return None,
        }

        // Supplemental encodings.
        if format & 0x80 != 0 {
            let count = usize::from(*d.get(pos)?);
            pos += 1;
            for _ in 0..count {
                let code = usize::from(*d.get(pos)?);
                let sid = be16(d, pos + 1)?;
                pos += 3;
                enc.sids[code] = sid;
                // The glyph that has this SID.
                if let Some(gindex) = sids_of.iter().position(|&s| s == sid) {
                    enc.codes[code] = gindex as u16;
                }
            }
        }
    } else {
        // A predefined encoding; the font need not have all its glyphs.
        let table = if offset == 0 { &CFF_STANDARD_ENCODING } else { &CFF_EXPERT_ENCODING };
        let (cids, max_cid) = compute_cids(sids_of);
        for j in 0..256 {
            let sid = table[j];
            let gid = if sid != 0 && u32::from(sid) <= max_cid { cids[usize::from(sid)] } else { 0 };
            if gid != 0 {
                enc.codes[j] = gid;
                enc.sids[j] = sid;
                enc.count = j as u32 + 1;
            }
        }
    }
    Some(enc)
}

impl CffFont {
    /// `cff_font_load`: reads font `face_index` of a CFF. `pure_cff` says
    /// that there is no sfnt around it; `sfnt_upem` is the units per em of
    /// the `head` table otherwise. `None` where FreeType does not open the
    /// font.
    pub(crate) fn parse(d: &[u8], face_index: u32, pure_cff: bool, sfnt_upem: u32) -> Option<CffFont> {
        // Header: major, minor, header size, offset size.
        let major = *d.first()?;
        let header_size = usize::from(*d.get(2)?);
        let abs_offset_size = *d.get(3)?;
        if major != 1 || header_size < 4 || abs_offset_size > 4 {
            return None;
        }

        let name_index = Index::parse(d, header_size)?;
        let top_index = Index::parse(d, name_index.end)?;
        let strings = Index::parse(d, top_index.end)?;
        let global_subrs = Index::parse(d, strings.end)?;

        // The Top DICT INDEX must have as many entries as the Name INDEX.
        if top_index.count != name_index.count {
            return None;
        }
        let num_faces = top_index.count;
        if face_index >= num_faces {
            return None;
        }
        let font_name = name_index.get(d, face_index)?.to_vec();

        let top_data = top_index.get(d, face_index)?;
        let top = parse_top_dict(top_data)?;

        let mut top_font = SubFont::default();
        if let Some(m) = &top.font_matrix {
            let (matrix, offset, upm) = split_font_matrix(m);
            top_font.has_font_matrix = true;
            top_font.font_matrix = matrix;
            top_font.font_offset = offset;
            top_font.units_per_em = upm;
        } else {
            top_font.units_per_em = if pure_cff { 1000 } else { u64::from(sfnt_upem) };
        }
        let is_cid = top.cid_registry != NO_SID;
        if !is_cid {
            load_private(d, top.private_size, top.private_offset, &mut top_font)?;
        }

        if top.charstrings_offset == 0 {
            return None;
        }
        let charstrings = Index::parse(d, top.charstrings_offset)?;
        let num_glyphs = charstrings.count;

        // The fonts of a CID-keyed font.
        let mut subfonts = Vec::new();
        let mut fd_select = FdSelect::None;
        if is_cid {
            let fd_index = Index::parse(d, top.fd_array_offset)?;
            // FreeType's CFF_MAX_CID_FONTS.
            if fd_index.count > 256 {
                return None;
            }
            for i in 0..fd_index.count {
                let dict = fd_index.get(d, i)?;
                let mut sub = SubFont::default();
                let mut private = (0usize, 0usize);
                let mut matrix = None;
                parse_dict(dict, DictKind::Top, |op, o| {
                    match op {
                        18 => private = private_range(o)?,
                        0x107 => matrix = Some(font_matrix(o)),
                        _ => {}
                    }
                    Some(())
                })?;
                load_private(d, private.0, private.1, &mut sub)?;
                if let Some(m) = matrix {
                    let (fm, offset, upm) = split_font_matrix(&m);
                    sub.has_font_matrix = true;
                    sub.font_matrix = fm;
                    sub.font_offset = offset;
                    sub.units_per_em = upm;
                    // A matrix of the top font is concatenated.
                    if top_font.has_font_matrix {
                        let scaling =
                            if top_font.units_per_em > 1 && upm > 1 { top_font.units_per_em.min(upm) as i64 } else { 1 };
                        let a = top_font.font_matrix;
                        let b = sub.font_matrix;
                        let val = 0x10000 * scaling;
                        sub.font_matrix = FixedMatrix {
                            xx: mul_div(a.xx, b.xx, val) + mul_div(a.xy, b.yx, val),
                            xy: mul_div(a.xx, b.xy, val) + mul_div(a.xy, b.yy, val),
                            yx: mul_div(a.yx, b.xx, val) + mul_div(a.yy, b.yx, val),
                            yy: mul_div(a.yx, b.xy, val) + mul_div(a.yy, b.yy, val),
                        };
                        sub.units_per_em =
                            mul_div(upm as i64, top_font.units_per_em as i64, scaling).clamp(1, i64::from(u32::MAX))
                                as u64;
                    }
                } else {
                    sub.font_matrix = top_font.font_matrix;
                    sub.font_offset = top_font.font_offset;
                    sub.units_per_em = top_font.units_per_em;
                }
                subfonts.push(sub);
            }
            fd_select = FdSelect::parse(d, top.fd_select_offset, num_glyphs)?;
        }

        // The charset and the encoding.
        let mut charset_sids = Vec::new();
        let mut charset_cids = None;
        let mut max_cid = 0;
        let mut encoding = None;
        if num_glyphs > 0 {
            charset_sids = load_charset(d, top.charset_offset, num_glyphs)?;
            if is_cid && pure_cff {
                let (cids, max) = compute_cids(&charset_sids);
                charset_cids = Some(cids);
                max_cid = max;
            }
            // CID-keyed fonts do not have an encoding.
            if !is_cid {
                encoding = Some(load_encoding(d, top.encoding_offset, &charset_sids)?);
            }
        }

        Some(CffFont {
            num_faces,
            font_name,
            top,
            strings: ObjectTable::new(d, strings),
            global_subrs: ObjectTable::new(d, global_subrs),
            charstrings,
            num_glyphs,
            charset_sids,
            charset_cids,
            max_cid,
            encoding,
            top_font,
            subfonts,
            fd_select,
        })
    }

    pub(crate) fn is_cid(&self) -> bool {
        self.top.cid_registry != NO_SID
    }

    /// The units per em of the top font.
    pub(crate) fn units_per_em(&self) -> u64 {
        self.top_font.units_per_em
    }

    /// `cff_index_get_sid_string`.
    pub(crate) fn sid_string<'a>(&self, d: &'a [u8], sid: u16) -> Option<&'a [u8]> {
        if sid == NO_SID {
            return None;
        }
        if sid > 390 {
            let s = self.strings.get(d, u32::from(sid) - 391)?;
            // FreeType keeps them as C strings.
            let end = s.iter().position(|&b| b == 0).unwrap_or(s.len());
            return Some(&s[..end]);
        }
        standard_string(sid).map(str::as_bytes)
    }

    /// The name of a glyph: the string of its SID.
    pub(crate) fn glyph_name<'a>(&self, d: &'a [u8], glyph: u32) -> Option<&'a [u8]> {
        let sid = *self.charset_sids.get(glyph as usize)?;
        self.sid_string(d, sid)
    }

    /// The glyph a CID stands for in a CID-keyed font without an sfnt
    /// wrapper, where FreeType counts glyphs by CID.
    pub(crate) fn cid_to_gindex(&self, cid: u32) -> Option<u32> {
        let cids = self.charset_cids.as_ref()?;
        cids.get(cid as usize).map(|&g| u32::from(g))
    }

    pub(crate) fn has_cid_map(&self) -> bool {
        self.charset_cids.is_some()
    }

    /// `cff_lookup_glyph_by_stdcharcode`.
    fn glyph_by_std_code(&self, code: i32) -> Option<u32> {
        if self.charset_sids.is_empty() || self.is_cid() {
            return None;
        }
        let code = u8::try_from(code).ok()?;
        let sid = CFF_STANDARD_ENCODING[usize::from(code)];
        self.charset_sids.iter().position(|&s| s == sid).map(|g| g as u32)
    }

    /// `cff_slot_load`: the outline in font units, or in 26.6 pixels with a
    /// `scale` (16.16), and the advance: the one the charstring gives, or
    /// `hmtx_advance` for an OpenType font, which takes it from `hmtx`.
    /// `glyph` is an index into the charstrings. The hints are applied if
    /// there is a scale and `hinted_upem`, the units per em of the face.
    pub(crate) fn load_glyph(
        &self,
        d: &[u8],
        glyph: u32,
        hmtx_advance: Option<i64>,
        scale: Option<(i64, i64)>,
        hinted_upem: Option<u32>,
    ) -> Option<GlyphProgramResult> {
        let charstring = self.charstrings.get(d, glyph)?;
        let sub = if self.subfonts.is_empty() {
            &self.top_font
        } else {
            let fd = usize::from(self.fd_select.get(d, glyph)).min(self.subfonts.len() - 1);
            &self.subfonts[fd]
        };
        // A font of the FDArray with units of its own is brought to the
        // units of the top font.
        let (top_upem, sub_upem) = (self.top_font.units_per_em as i64, sub.units_per_em as i64);
        let scale = if !self.subfonts.is_empty() && top_upem != sub_upem {
            let (x, y) = scale.unwrap_or((0x10000, 0x10000));
            Some((mul_div(x, top_upem, sub_upem), mul_div(y, top_upem, sub_upem)))
        } else {
            scale
        };

        let source = Source { font: self, data: d, sub };
        let hint_scales = match (scale, hinted_upem) {
            (Some(scale), Some(units_per_em)) => hint_scales(scale, units_per_em)?,
            _ => None,
        };
        let mut result = match hint_scales {
            Some((scale_x, scale_y)) => {
                let blues = Blues::new(&sub.hints, scale_y);
                run_charstring_hinted(&source, charstring, Some(Hinting { scale_x, blues: &blues }))?
            }
            None => run_charstring(&source, charstring)?,
        };

        // `cf2_fixedToInt`: the width as a 16-bit integer.
        let mut advance = i64::from((((result.advance_x as u32).wrapping_add(0x8000)) >> 16) as u16 as i16);
        if let Some(hmtx_advance) = hmtx_advance {
            advance = hmtx_advance;
        }

        // Apply the font matrix, if any.
        let matrix = sub.font_matrix;
        if !matrix.is_identity() {
            result.outline.transform(&matrix);
            advance = mul_fix(advance, matrix.xx);
        }
        let offset = sub.font_offset;
        if offset.x != 0 || offset.y != 0 {
            result.outline.translate(offset.x, offset.y);
            advance += offset.x;
        }
        if let Some((x_scale, y_scale)) = scale {
            if hint_scales.is_none() {
                result.outline.scale(x_scale, y_scale);
            }
            advance = mul_fix(advance, x_scale);
        }
        result.advance_x = advance.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
        Some(result)
    }
}

struct Source<'a> {
    font: &'a CffFont,
    data: &'a [u8],
    sub: &'a SubFont,
}

/// `cff_compute_bias` for Type 2 charstrings.
pub(crate) fn subr_bias(count: u32) -> i32 {
    if count < 1240 {
        107
    } else if count < 33900 {
        1131
    } else {
        32768
    }
}

impl CharstringSource for Source<'_> {
    fn is_type1(&self) -> bool {
        false
    }
    fn local_subr(&self, number: i32) -> Option<&[u8]> {
        let index = &self.sub.local_subrs;
        let idx = number.checked_add(subr_bias(index.count()))?;
        index.get(self.data, u32::try_from(idx).ok()?)
    }
    fn global_subr(&self, number: i32) -> Option<&[u8]> {
        let index = &self.font.global_subrs;
        let idx = number.checked_add(subr_bias(index.count()))?;
        index.get(self.data, u32::try_from(idx).ok()?)
    }
    fn seac_component(&self, code: i32) -> Option<&[u8]> {
        let glyph = self.font.glyph_by_std_code(code)?;
        self.font.charstrings.get(self.data, glyph)
    }
    fn default_width_x(&self) -> i32 {
        ((self.sub.default_width as u32) << 16) as i32
    }
    fn nominal_width_x(&self) -> i32 {
        ((self.sub.nominal_width as u32) << 16) as i32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_numbers() {
        // -2.25: e2 a2 5f
        assert_eq!(parse_real(&[0xE2, 0xA2, 0x5F], 0), Some((-2.25, 3)));
        // 0.140541E-3: 0a 14 05 41 c3 ff
        let (v, next) = parse_real(&[0x0A, 0x14, 0x05, 0x41, 0xC3, 0xFF], 0).unwrap();
        assert!((v - 0.140541e-3).abs() < 1e-12);
        assert_eq!(next, 6);
        // Unterminated.
        assert_eq!(parse_real(&[0x12, 0x34], 0), None);
    }

    #[test]
    fn dict_operands() {
        let mut seen = Vec::new();
        // 100 (0xEF), -200 (251 92), 1000 (28 03 E8), 100000 (29 ...) op 5;
        // then 1 op 12 1.
        let d = [0xEF, 251, 92, 28, 0x03, 0xE8, 29, 0, 1, 0x86, 0xA0, 5, 0x8C, 12, 1];
        parse_dict(&d, DictKind::Private, |op, o| {
            seen.push((op, o.iter().map(|v| v.num()).collect::<Vec<_>>()));
            Some(())
        })
        .unwrap();
        assert_eq!(seen, vec![(5, vec![100, -200, 1000, 100_000]), (0x101, vec![1])]);
        // Truncated operand.
        // A number cut short is harmless, an operator without operands or
        // cut short is not.
        assert!(parse_dict(&[28, 1], DictKind::Top, |_, _| None).is_some());
        assert!(parse_dict(&[17], DictKind::Top, |_, _| Some(())).is_none());
        assert!(parse_dict(&[139, 12], DictKind::Top, |_, _| Some(())).is_none());
    }

    #[test]
    fn font_matrix_split() {
        let (m, o, upm) = split_font_matrix(&[0.001, 0.0, 0.0, 0.001, 0.0, 0.0]);
        assert!(m.is_identity());
        assert_eq!((o.x, o.y, upm), (0, 0, 1000));
        let (m, _, upm) = split_font_matrix(&[0.000488281, 0.0, 0.0001, 0.000488281, 0.0, 0.0]);
        assert_eq!(upm, 2048);
        assert_eq!(m.xx, 0x10000);
        assert!(m.xy > 0);
        let (m, _, upm) = split_font_matrix(&[0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
        assert!(m.is_identity());
        assert_eq!(upm, 1);
    }

    #[test]
    fn index_reading() {
        // Two objects, "ab" and "", offsets of one byte.
        let d = [0, 2, 1, 1, 3, 3, b'a', b'b'];
        let idx = Index::parse(&d, 0).unwrap();
        assert_eq!(idx.count, 2);
        assert_eq!(idx.get(&d, 0), Some(&b"ab"[..]));
        assert_eq!(idx.get(&d, 1), Some(&b""[..]));
        assert_eq!(idx.get(&d, 2), None);
        assert_eq!(idx.end, 8);
        // Data beyond the end.
        assert!(Index::parse(&[0, 1, 1, 1, 9], 0).is_none());
        // Empty INDEX.
        let idx = Index::parse(&[0, 0], 0).unwrap();
        assert_eq!((idx.count, idx.end), (0, 2));
        // Bad offset size.
        assert!(Index::parse(&[0, 1, 5, 1, 2, 0], 0).is_none());
    }

    #[test]
    fn garbage_is_refused() {
        assert!(CffFont::parse(&[], 0, true, 1000).is_none());
        assert!(CffFont::parse(&[1, 0, 4, 1], 0, true, 1000).is_none());
        assert!(CffFont::parse(&[1, 0, 4, 1, 0, 0, 0, 0, 0, 0, 0, 0], 0, true, 1000).is_none());
    }
}
