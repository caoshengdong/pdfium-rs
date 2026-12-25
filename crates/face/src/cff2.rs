// Copyright 2019 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Not a port: PDFium leaves CFF2 to FreeType. Written from the OpenType
// specification ("CFF2 - Compact Font Format (CFF) Version 2").

//! The `CFF2` table of a variable OpenType font: glyphs as charstrings
//! whose values vary with the design. Only the font as it is designed
//! (every axis at its default) is read: `blend` keeps its values and drops
//! their deltas.

use crate::cff::{
    FdSelect, Index, ObjectTable, Operand, hint_scales, parse_cff2_dict, parse_cff2_private_dict, read_hints, subr_bias,
};
use crate::cff_hints::{Blues, HintDict};
use crate::charstring::{CharstringSource, GlyphProgramResult, Hinting, run_charstring, run_charstring_hinted};

fn be16(d: &[u8], pos: usize) -> Option<u16> {
    let b = d.get(pos..pos.checked_add(2)?)?;
    Some(u16::from_be_bytes([b[0], b[1]]))
}

fn be32(d: &[u8], pos: usize) -> Option<u32> {
    let b = d.get(pos..pos.checked_add(4)?)?;
    Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

fn offset(o: &[Operand], i: usize) -> Option<usize> {
    usize::try_from(o.get(i)?.num()).ok()
}

/// A Font DICT of the FDArray: the Private DICT of some of the glyphs.
#[derive(Clone, Debug, Default)]
struct SubFont {
    local_subrs: ObjectTable,
    vsindex: u32,
    hints: HintDict,
}

/// A CFF2 font. The methods take the bytes of the table it was parsed of.
#[derive(Clone, Debug)]
pub(crate) struct Cff2Font {
    pub num_glyphs: u32,
    global_subrs: ObjectTable,
    charstrings: Index,
    subfonts: Vec<SubFont>,
    fd_select: FdSelect,
    /// The number of regions of each item variation data of the variation
    /// store.
    region_counts: Vec<u16>,
}

impl Cff2Font {
    /// `cff_font_load` for a CFF2 table. `None` where the table cannot be
    /// used.
    pub(crate) fn parse(d: &[u8]) -> Option<Cff2Font> {
        if *d.first()? != 2 {
            return None;
        }
        let header_size = usize::from(*d.get(2)?);
        let top_size = usize::from(be16(d, 3)?);
        if header_size < 5 {
            return None;
        }
        let top = d.get(header_size..header_size.checked_add(top_size)?)?;
        let mut charstrings_offset = 0;
        let mut fd_array_offset = 0;
        let mut fd_select_offset = 0;
        let mut vstore_offset = 0;
        parse_cff2_dict(top, |op, o| match op {
            17 => charstrings_offset = offset(o, 0).unwrap_or(0),
            24 => vstore_offset = offset(o, 0).unwrap_or(0),
            0x124 => fd_array_offset = offset(o, 0).unwrap_or(0),
            0x125 => fd_select_offset = offset(o, 0).unwrap_or(0),
            _ => {}
        })?;

        let global_subrs = ObjectTable::new(d, Index::parse_cff2(d, header_size + top_size)?);
        if charstrings_offset == 0 || fd_array_offset == 0 {
            return None;
        }
        let charstrings = Index::parse_cff2(d, charstrings_offset)?;
        let num_glyphs = charstrings.count;

        // The variation store: a length, then an item variation store.
        let mut region_counts = Vec::new();
        if vstore_offset != 0 {
            let base = vstore_offset.checked_add(2)?;
            if be16(d, base)? != 1 {
                return None;
            }
            let data_count = usize::from(be16(d, base + 6)?);
            for i in 0..data_count {
                let data = base.checked_add(be32(d, base + 8 + 4 * i)? as usize)?;
                // The number of items, of deltas in words, and of regions.
                region_counts.push(be16(d, data.checked_add(4)?)?);
            }
        }

        let fd_array = Index::parse_cff2(d, fd_array_offset)?;
        if fd_array.count == 0 || fd_array.count > 256 {
            return None;
        }
        let mut subfonts = Vec::with_capacity(fd_array.count as usize);
        for i in 0..fd_array.count {
            let dict = fd_array.get(d, i)?;
            let mut private = (0usize, 0usize);
            parse_cff2_dict(dict, |op, o| {
                if op == 18 {
                    private = (offset(o, 0).unwrap_or(0), offset(o, 1).unwrap_or(0));
                }
            })?;
            let mut sub = SubFont::default();
            let (size, start) = private;
            if size != 0 && start != 0 {
                let dict = d.get(start..start.checked_add(size)?)?;
                let mut subrs_offset = 0;
                sub.hints = HintDict::of_private_dict();
                parse_cff2_private_dict(dict, &region_counts, |op, o| match op {
                    19 => subrs_offset = offset(o, 0).unwrap_or(0),
                    22 => sub.vsindex = o.first().and_then(|v| u32::try_from(v.num()).ok()).unwrap_or(0),
                    _ => read_hints(&mut sub.hints, op, o),
                })?;
                if subrs_offset != 0 {
                    sub.local_subrs = ObjectTable::new(d, Index::parse_cff2(d, start.checked_add(subrs_offset)?)?);
                }
            }
            subfonts.push(sub);
        }

        let fd_select =
            if fd_select_offset != 0 { FdSelect::parse(d, fd_select_offset, num_glyphs)? } else { FdSelect::None };

        Some(Cff2Font { num_glyphs, global_subrs, charstrings, subfonts, fd_select, region_counts })
    }

    /// The outline of a glyph for the font as it is designed: in font units,
    /// or in 26.6 pixels with a `scale` (16.16). The hints are applied if
    /// there is a scale and `hinted_upem`, the units per em of the face. The
    /// advance is not in the charstring: `advance_x` is 0.
    pub(crate) fn load_glyph(
        &self,
        d: &[u8],
        glyph: u32,
        scale: Option<(i64, i64)>,
        hinted_upem: Option<u32>,
    ) -> Option<GlyphProgramResult> {
        let charstring = self.charstrings.get(d, glyph)?;
        let fd = usize::from(self.fd_select.get(d, glyph)).min(self.subfonts.len().checked_sub(1)?);
        let sub = self.subfonts.get(fd)?;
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
        if let Some((x_scale, y_scale)) = scale
            && hint_scales.is_none()
        {
            result.outline.scale(x_scale, y_scale);
        }
        result.advance_x = 0;
        Some(result)
    }
}

struct Source<'a> {
    font: &'a Cff2Font,
    data: &'a [u8],
    sub: &'a SubFont,
}

impl CharstringSource for Source<'_> {
    fn is_type1(&self) -> bool {
        false
    }
    fn is_cff2(&self) -> bool {
        true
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
    fn seac_component(&self, _code: i32) -> Option<&[u8]> {
        None
    }
    fn default_vsindex(&self) -> u32 {
        self.sub.vsindex
    }
    fn blend_region_count(&self, vsindex: u32) -> Option<usize> {
        self.font.region_counts.get(vsindex as usize).map(|&n| usize::from(n))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outline::PointTag;

    /// A CFF2 font of one glyph, or of none that can be used.
    fn font(charstring: &[u8]) -> Vec<u8> {
        // The header, with a Top DICT of 11 bytes at 5; then at 16 an
        // empty Global Subr INDEX (4 bytes), at 20 the variation store,
        // at 46 the FDArray, at 54 the CharStrings INDEX.
        let mut d = vec![2, 0, 5, 0, 11];
        d.extend_from_slice(&[28, 0, 54, 17]); // CharStrings
        d.extend_from_slice(&[28, 0, 46, 12, 36]); // FDArray
        d.extend_from_slice(&[139 + 20, 24]); // vstore
        assert_eq!(d.len(), 16);
        d.extend_from_slice(&[0, 0, 0, 0]);
        // The variation store: its length; format 1, the region list at
        // 22 (not read), one item variation data at 12: no items, no
        // deltas in words, two regions.
        d.extend_from_slice(&[0, 24, 0, 1, 0, 0, 0, 22, 0, 1, 0, 0, 0, 12]);
        d.extend_from_slice(&[0, 0, 0, 0, 0, 2, 0, 0, 0, 1, 0, 0]);
        assert_eq!(d.len(), 46);
        // The FDArray: one Font DICT, empty.
        d.extend_from_slice(&[0, 0, 0, 1, 1, 1, 1, 0]);
        d.truncate(d.len() - 1);
        d.push(1);
        assert_eq!(d.len(), 54);
        // The CharStrings INDEX: one charstring.
        d.extend_from_slice(&[0, 0, 0, 1, 1, 1, 1 + charstring.len() as u8]);
        d.extend_from_slice(charstring);
        d
    }

    #[test]
    fn blend_keeps_the_values() {
        // 100 200 rmoveto; 50 (deltas 7 9) 1 blend hlineto; 0 60 (deltas of
        // both: 1 2 3 4) 2 blend rlineto; no endchar.
        let n = |v: i32| (v + 139) as u8;
        let charstring = [
            n(100), 247, 92, 21, // 100 200 rmoveto
            n(50), n(7), n(9), n(1), 16, 6, // 50 hlineto
            n(0), n(60), n(1), n(2), n(3), n(4), n(2), 16, 5, // 0 60 rlineto
        ];
        let d = font(&charstring);
        let font = Cff2Font::parse(&d).expect("a CFF2 font");
        assert_eq!(font.num_glyphs, 1);
        let glyph = font.load_glyph(&d, 0, None, None).expect("a glyph");
        let points: Vec<(i64, i64)> = glyph.outline.points.iter().map(|p| (p.x, p.y)).collect();
        assert_eq!(points, [(100, 200), (150, 200), (150, 260)]);
        assert!(glyph.outline.tags.iter().all(|&t| t == PointTag::On));
        assert_eq!(glyph.outline.contours, [2]);
        assert!(font.load_glyph(&d, 1, None, None).is_none());
    }

    #[test]
    fn broken_charstrings() {
        // `blend` with nothing to blend, with too few operands, with a
        // count that is not a number of values; `vsindex` after `blend`; a
        // variation data the font does not have.
        let n = |v: i32| (v + 139) as u8;
        for charstring in [
            &[16][..],
            &[n(3), 16],
            &[n(1), n(2), n(5), 16],
            &[n(-1), 16],
            &[n(50), n(7), n(9), n(1), 16, n(0), 15],
            &[n(1), 15, n(50), n(7), n(9), n(1), 16, 6],
            &[255, 0, 1, 0, 0, 16],
        ] {
            let d = font(charstring);
            let font = Cff2Font::parse(&d).expect("a CFF2 font");
            assert!(font.load_glyph(&d, 0, None, None).is_none(), "{charstring:?}");
        }
        // `return` and `endchar` do nothing.
        let d = font(&[n(10), n(20), 21, 11, 14, n(30), 6, n(40), 7]);
        let font = Cff2Font::parse(&d).expect("a CFF2 font");
        let glyph = font.load_glyph(&d, 0, None, None).expect("a glyph");
        let points: Vec<(i64, i64)> = glyph.outline.points.iter().map(|p| (p.x, p.y)).collect();
        assert_eq!(points, [(10, 20), (40, 20), (40, 60)]);
    }

    #[test]
    fn not_cff2() {
        assert!(Cff2Font::parse(&[]).is_none());
        assert!(Cff2Font::parse(&[1, 0, 4, 1]).is_none());
        assert!(Cff2Font::parse(&[2, 0, 5, 0, 0]).is_none());
        let d = font(&[14]);
        for len in 0..d.len() {
            // Cut short: no font, or one whose glyph is cut short.
            if let Some(font) = Cff2Font::parse(&d[..len]) {
                let _ = font.load_glyph(&d[..len], 0, None, None);
            }
        }
    }
}
