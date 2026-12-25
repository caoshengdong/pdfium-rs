// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxge/cfx_cttgsubtable.cpp, cfx_cttgsubtable.h

//! The part of the 'GSUB' table that replaces glyphs in vertical writing.

use std::collections::BTreeSet;

use crate::font_util::make_tag;

fn is_vertical_feature_tag(tag: u32) -> bool {
    tag == make_tag(b"vrt2") || tag == make_tag(b"vert")
}

type FeatureIndices = Vec<u16>;
type ScriptRecord = Vec<FeatureIndices>;

#[derive(Debug, Default)]
struct FeatureRecord {
    feature_tag: u32,
    lookup_list_indices: Vec<u16>,
}

#[derive(Debug, Default)]
struct RangeRecord {
    start: u16,
    end: u16,
    start_coverage_index: u16,
}

#[derive(Debug, Default)]
enum CoverageFormat {
    #[default]
    None,
    /// Format 1.
    GlyphArray(Vec<u16>),
    /// Format 2.
    RangeRecords(Vec<RangeRecord>),
}

#[derive(Debug, Default)]
enum TableData {
    #[default]
    None,
    /// Format 1.
    DeltaGlyphId(i16),
    /// Format 2.
    Substitutes(Vec<u16>),
}

#[derive(Debug, Default)]
struct SubTable {
    coverage: CoverageFormat,
    table_data: TableData,
}

#[derive(Debug, Default)]
struct Lookup {
    lookup_type: u16,
    sub_tables: Vec<SubTable>,
}

/// How many list entries of a table are read at most. The lists of a table
/// may share their bytes, so its size does not bound the work.
const MAX_ENTRIES: usize = 1 << 20;

/// Reads the table. The original ends the process when a read goes beyond
/// the table; here such a read gives `None`, which ends the list it is for,
/// and what was read so far is kept.
struct Parser {
    entries_left: usize,
}

struct Span<'a>(&'a [u8]);

impl Span<'_> {
    fn skip(&mut self, count: usize) -> Option<()> {
        self.0 = self.0.get(count..)?;
        Some(())
    }

    fn get_u16(&mut self) -> Option<u16> {
        let (bytes, rest) = self.0.split_first_chunk::<2>()?;
        self.0 = rest;
        Some(u16::from_be_bytes(*bytes))
    }

    fn get_u32(&mut self) -> Option<u32> {
        let (bytes, rest) = self.0.split_first_chunk::<4>()?;
        self.0 = rest;
        Some(u32::from_be_bytes(*bytes))
    }
}

impl Parser {
    /// A list whose length is the next number in `sp`.
    fn list<T>(
        &mut self,
        sp: &mut Span<'_>,
        mut read: impl FnMut(&mut Self, &mut Span<'_>) -> Option<T>,
    ) -> Vec<T> {
        let mut result = Vec::new();
        for _ in 0..sp.get_u16().unwrap_or(0) {
            if self.entries_left == 0 {
                break;
            }
            self.entries_left -= 1;
            match read(self, sp) {
                Some(item) => result.push(item),
                None => break,
            }
        }
        result
    }

    fn u16_list(&mut self, sp: &mut Span<'_>) -> Vec<u16> {
        self.list(sp, |_, sp| sp.get_u16())
    }

    /// `ParseScriptList`
    fn parse_script_list(&mut self, raw: &[u8]) -> Vec<ScriptRecord> {
        self.list(&mut Span(raw), |this, sp| {
            // Skip over "ScriptTag" field.
            sp.skip(4)?;
            let offset = usize::from(sp.get_u16()?);
            Some(this.parse_script(raw.get(offset..).unwrap_or(&[])))
        })
    }

    /// `ParseScript`
    fn parse_script(&mut self, raw: &[u8]) -> ScriptRecord {
        // Skip over "DefaultLangSys" field.
        let mut sp = Span(raw);
        if sp.skip(2).is_none() {
            return ScriptRecord::new();
        }
        self.list(&mut sp, |this, sp| {
            // Skip over "LangSysTag" field.
            sp.skip(4)?;
            let offset = usize::from(sp.get_u16()?);
            Some(this.parse_lang_sys(raw.get(offset..).unwrap_or(&[])))
        })
    }

    /// `ParseLangSys`
    fn parse_lang_sys(&mut self, raw: &[u8]) -> FeatureIndices {
        // Skip over "LookupOrder" and "ReqFeatureIndex" fields.
        let mut sp = Span(raw);
        if sp.skip(4).is_none() {
            return FeatureIndices::new();
        }
        self.u16_list(&mut sp)
    }

    /// `ParseFeatureList`
    fn parse_feature_list(&mut self, raw: &[u8]) -> Vec<FeatureRecord> {
        self.list(&mut Span(raw), |this, sp| {
            let feature_tag = sp.get_u32()?;
            let offset = usize::from(sp.get_u16()?);
            Some(FeatureRecord {
                feature_tag,
                lookup_list_indices: this
                    .parse_feature_lookup_list_indices(raw.get(offset..).unwrap_or(&[])),
            })
        })
    }

    /// `ParseFeatureLookupListIndices`
    fn parse_feature_lookup_list_indices(&mut self, raw: &[u8]) -> Vec<u16> {
        // Skip over "FeatureParams" field.
        let mut sp = Span(raw);
        if sp.skip(2).is_none() {
            return Vec::new();
        }
        self.u16_list(&mut sp)
    }

    /// `ParseLookupList`
    fn parse_lookup_list(&mut self, raw: &[u8]) -> Vec<Lookup> {
        self.list(&mut Span(raw), |this, sp| {
            let offset = usize::from(sp.get_u16()?);
            Some(
                this.parse_lookup(raw.get(offset..).unwrap_or(&[]))
                    .unwrap_or_default(),
            )
        })
    }

    /// `ParseLookup`
    fn parse_lookup(&mut self, raw: &[u8]) -> Option<Lookup> {
        let mut sp = Span(raw);
        let lookup_type = sp.get_u16()?;
        // Skip over "LookupFlag" field.
        sp.skip(2)?;
        if lookup_type != 1 {
            return Some(Lookup {
                lookup_type,
                sub_tables: Vec::new(),
            });
        }
        let sub_tables = self.list(&mut sp, |this, sp| {
            let offset = usize::from(sp.get_u16()?);
            Some(
                this.parse_single_subst(raw.get(offset..).unwrap_or(&[]))
                    .unwrap_or_default(),
            )
        });
        Some(Lookup {
            lookup_type,
            sub_tables,
        })
    }

    /// `ParseCoverage`
    fn parse_coverage(&mut self, raw: &[u8]) -> CoverageFormat {
        let mut sp = Span(raw);
        match sp.get_u16() {
            Some(1) => CoverageFormat::GlyphArray(self.u16_list(&mut sp)),
            Some(2) => CoverageFormat::RangeRecords(self.list(&mut sp, |_, sp| {
                Some(RangeRecord {
                    start: sp.get_u16()?,
                    end: sp.get_u16()?,
                    start_coverage_index: sp.get_u16()?,
                })
            })),
            _ => CoverageFormat::None,
        }
    }

    /// `ParseSingleSubst`
    fn parse_single_subst(&mut self, raw: &[u8]) -> Option<SubTable> {
        let mut sp = Span(raw);
        let format = sp.get_u16()?;
        if format != 1 && format != 2 {
            return None;
        }
        let offset = usize::from(sp.get_u16()?);
        let coverage = self.parse_coverage(raw.get(offset..).unwrap_or(&[]));
        let table_data = if format == 1 {
            TableData::DeltaGlyphId(sp.get_u16()? as i16)
        } else {
            TableData::Substitutes(self.u16_list(&mut sp))
        };
        Some(SubTable {
            coverage,
            table_data,
        })
    }
}

/// `CFX_CTTGSUBTable`
#[derive(Debug, Default)]
pub struct CttGsubTable {
    feature_set: BTreeSet<usize>,
    feature_list: Vec<FeatureRecord>,
    lookup_list: Vec<Lookup>,
}

impl CttGsubTable {
    /// `CFX_CTTGSUBTable(span)`: reads a 'GSUB' table. A table that is not
    /// one replaces no glyph.
    pub fn new(gsub: &[u8]) -> Self {
        Self::load_gsub_table(gsub).unwrap_or_default()
    }

    /// `LoadGSUBTable`
    fn load_gsub_table(gsub: &[u8]) -> Option<Self> {
        let mut sp = Span(gsub);
        if sp.get_u32()? != 0x00010000 {
            return None;
        }

        let scriptlist = gsub.get(usize::from(sp.get_u16()?)..)?;
        let featurelist = gsub.get(usize::from(sp.get_u16()?)..)?;
        let lookuplist = gsub.get(usize::from(sp.get_u16()?)..)?;

        let mut parser = Parser {
            entries_left: MAX_ENTRIES,
        };
        let script_list = parser.parse_script_list(scriptlist);
        let feature_list = parser.parse_feature_list(featurelist);
        let lookup_list = parser.parse_lookup_list(lookuplist);

        let is_vertical = |index: &usize| {
            feature_list
                .get(*index)
                .is_some_and(|feature: &FeatureRecord| is_vertical_feature_tag(feature.feature_tag))
        };
        let mut feature_set: BTreeSet<usize> = script_list
            .iter()
            .flatten()
            .flatten()
            .map(|&index| usize::from(index))
            .filter(is_vertical)
            .collect();
        if feature_set.is_empty() {
            feature_set = (0..feature_list.len()).filter(is_vertical).collect();
        }
        Some(Self {
            feature_set,
            feature_list,
            lookup_list,
        })
    }

    /// `GetVerticalGlyph`: the glyph that stands for `glyphnum` in vertical
    /// writing, and 0 if there is none.
    pub fn get_vertical_glyph(&self, glyphnum: u32) -> u32 {
        self.feature_set
            .iter()
            .filter_map(|&item| self.feature_list.get(item))
            .find_map(|feature| self.get_vertical_glyph_sub(feature, glyphnum))
            .unwrap_or(0)
    }

    fn get_vertical_glyph_sub(&self, feature: &FeatureRecord, glyphnum: u32) -> Option<u32> {
        feature
            .lookup_list_indices
            .iter()
            .filter_map(|&index| self.lookup_list.get(usize::from(index)))
            .filter(|lookup| lookup.lookup_type == 1)
            .find_map(|lookup| Self::get_vertical_glyph_sub2(lookup, glyphnum))
    }

    fn get_vertical_glyph_sub2(lookup: &Lookup, glyphnum: u32) -> Option<u32> {
        lookup.sub_tables.iter().find_map(|sub_table| {
            let index = Self::get_coverage_index(&sub_table.coverage, glyphnum);
            match &sub_table.table_data {
                TableData::None => None,
                TableData::DeltaGlyphId(delta) => {
                    index.map(|_| glyphnum.wrapping_add_signed(i32::from(*delta)))
                }
                TableData::Substitutes(substitutes) => {
                    substitutes.get(index?).copied().map(u32::from)
                }
            }
        })
    }

    fn get_coverage_index(coverage: &CoverageFormat, g: u32) -> Option<usize> {
        match coverage {
            CoverageFormat::None => None,
            CoverageFormat::GlyphArray(glyph_array) => {
                glyph_array.iter().position(|&glyph| u32::from(glyph) == g)
            }
            CoverageFormat::RangeRecords(range_records) => {
                range_records.iter().find_map(|range_rec| {
                    let s = u32::from(range_rec.start);
                    let e = u32::from(range_rec.end);
                    let si = u32::from(range_rec.start_coverage_index);
                    (s <= g && g <= e).then(|| (si + g - s) as usize)
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A table with one 'vert' feature and one single substitution lookup.
    #[rustfmt::skip]
    const GSUB: &[u8] = &[
        0, 1, 0, 0,  0, 10,  0, 30,  0, 44,
        // Script list at 10: 'DFLT' at 8, with one LangSys at 8.
        0, 1, b'D', b'F', b'L', b'T', 0, 8,
        0, 0, 0, 0,  // no LangSys records
        0, 0, 0, 0, 0, 0, 0, 0,
        // Feature list at 30: 'vert' at 8, with lookup 0.
        0, 1, b'v', b'e', b'r', b't', 0, 8,
        0, 0, 0, 1, 0, 0,
        // Lookup list at 44: a lookup at 4.
        0, 1, 0, 4,
        0, 1, 0, 0, 0, 2, 0, 10, 0, 28,
        // Format 1 at 10 of the lookup: 5..=6 become 7..=8.
        0, 1, 0, 6, 0, 2,
        0, 2, 0, 1, 0, 5, 0, 6, 0, 0, 0, 0,
        // Format 2 at 28 of the lookup: 9 and 11 become 100 and 101.
        0, 2, 0, 10, 0, 2, 0, 100, 0, 101,
        0, 1, 0, 2, 0, 9, 0, 11,
    ];

    #[test]
    fn vertical_glyphs() {
        let table = CttGsubTable::new(GSUB);
        let glyphs: Vec<u32> = [4, 5, 6, 7, 9, 10, 11]
            .iter()
            .map(|&g| table.get_vertical_glyph(g))
            .collect();
        assert_eq!(vec![0, 7, 8, 0, 100, 0, 101], glyphs);
    }

    #[test]
    fn damaged_tables_do_not_panic() {
        for len in 0..GSUB.len() {
            CttGsubTable::new(&GSUB[..len]).get_vertical_glyph(11);
        }
        for index in 0..GSUB.len() {
            for value in [0, 1, 2, 0x7f, 0xff] {
                let mut gsub = GSUB.to_vec();
                gsub[index] = value;
                CttGsubTable::new(&gsub).get_vertical_glyph(11);
            }
        }
    }

    /// Lists that point back at themselves ask for more entries than there
    /// is memory.
    #[test]
    fn shared_lists_are_bounded() {
        let mut gsub = vec![0xff; 0x20000];
        gsub[..10].copy_from_slice(&[0, 1, 0, 0, 0, 10, 0, 10, 0, 10]);
        for byte in &mut gsub[10..] {
            *byte = 1;
        }
        let table = CttGsubTable::new(&gsub);
        assert_eq!(0, table.get_vertical_glyph(1));
    }
}
