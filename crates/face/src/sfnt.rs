// Copyright 2019 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Not a port: a reader for the tables of TrueType and OpenType fonts that
// PDFium asks FreeType about, written from the OpenType specification and
// Apple's TrueType Reference Manual. What a damaged table means (which
// tables may be cut short, which entries are skipped, which glyphs fail)
// follows FreeType, since that is what PDFium is written against.

//! The sfnt container and its tables: `head`, `hhea`, `maxp`, `hmtx`,
//! `OS/2`, `post`, `name`, `cmap`, `loca` and `glyf`.

use std::cell::OnceCell;

use crate::fixed::{hypot, mul_fix};
use crate::interp::{DropOutMode, Hinter, MaxProfile, Programs, TAG_ON, Zone};
use crate::outline::{FixedMatrix, Outline, PointTag, Vector};
use crate::pstables::MAC_STANDARD_NAMES;

pub(crate) const fn tag(t: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*t)
}

pub(crate) const TAG_TTCF: u32 = tag(b"ttcf");
pub(crate) const TAG_OTTO: u32 = tag(b"OTTO");
pub(crate) const TAG_TRUE: u32 = tag(b"true");
const TAG_TYP1: u32 = tag(b"typ1");
pub(crate) const TAG_A5KBD: u32 = 0xA56B_6264;
pub(crate) const TAG_A5LST: u32 = 0xA56C_7374;

/// The most points and contours of an outline.
const MAX_POINTS: usize = 0xFFFF;
/// How deep composite glyphs may be nested. FreeType has no such limit; no
/// real font comes near it.
const MAX_COMPONENT_DEPTH: u32 = 100;
/// How many component glyphs one glyph may load in all; composite glyphs of
/// a damaged font can ask for an endless number.
const MAX_COMPONENT_LOADS: u32 = 20_000;

fn u8_at(d: &[u8], pos: usize) -> Option<u8> {
    d.get(pos).copied()
}

fn u16_at(d: &[u8], pos: usize) -> Option<u16> {
    let b = d.get(pos..pos.checked_add(2)?)?;
    Some(u16::from_be_bytes([b[0], b[1]]))
}

fn i16_at(d: &[u8], pos: usize) -> Option<i16> {
    u16_at(d, pos).map(|v| v as i16)
}

fn u24_at(d: &[u8], pos: usize) -> Option<u32> {
    let b = d.get(pos..pos.checked_add(3)?)?;
    Some(u32::from_be_bytes([0, b[0], b[1], b[2]]))
}

fn u32_at(d: &[u8], pos: usize) -> Option<u32> {
    let b = d.get(pos..pos.checked_add(4)?)?;
    Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

/// An entry of the table directory.
#[derive(Clone, Copy, Debug)]
struct TableRecord {
    tag: u32,
    offset: usize,
    length: usize,
}

/// The `head` table.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Head {
    pub units_per_em: u16,
    pub x_min: i16,
    pub y_min: i16,
    pub x_max: i16,
    pub y_max: i16,
    pub mac_style: u16,
    pub index_to_loc_format: i16,
}

/// The `hhea` table.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Hhea {
    pub ascender: i16,
    pub descender: i16,
    pub line_gap: i16,
    pub number_of_h_metrics: u16,
}

/// The `OS/2` table.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Os2 {
    pub version: u16,
    pub weight_class: u16,
    pub fs_type: u16,
    pub panose: [u8; 10],
    pub unicode_range: [u32; 4],
    pub fs_selection: u16,
    pub typo_ascender: i16,
    pub typo_descender: i16,
    pub typo_line_gap: i16,
    pub win_ascent: u16,
    pub win_descent: u16,
    pub code_page_range: [u32; 2],
}

/// The `post` table.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Post {
    pub format: u32,
    pub underline_position: i16,
    pub underline_thickness: i16,
    pub is_fixed_pitch: u32,
}

/// An entry of the `name` table.
#[derive(Clone, Copy, Debug)]
struct NameRecord {
    platform_id: u16,
    encoding_id: u16,
    language_id: u16,
    name_id: u16,
    offset: usize,
    length: usize,
}

/// The name of a glyph in the `post` table.
#[derive(Clone, Copy, Debug)]
enum PostName {
    /// One of the 258 names of the Macintosh glyph set.
    Mac(u16),
    /// A string of the table.
    String { offset: usize, length: usize },
    /// The table ends before the string.
    Missing,
}

const CMAP_UNSORTED: u8 = 1;
const CMAP_OVERLAPPING: u8 = 2;

/// A subtable of the `cmap` table.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CharMap {
    pub platform_id: u16,
    pub encoding_id: u16,
    pub format: u16,
    /// Where the subtable starts.
    offset: usize,
    /// Where the `cmap` table ends.
    limit: usize,
    flags: u8,
}

/// The tables of one font of an sfnt file.
#[derive(Debug)]
pub(crate) struct Sfnt {
    pub num_faces: u32,
    pub format_tag: u32,
    tables: Vec<TableRecord>,
    pub has_head: bool,
    pub head: Head,
    /// `numGlyphs` of `maxp`, corrected by `loca`.
    pub num_glyphs: u32,
    /// The number of glyphs as `maxp` gives it, before `load_loca`.
    pub maxp_glyphs: u32,
    max_profile: MaxProfile,
    pub hhea: Option<Hhea>,
    /// Where `hmtx` starts and its size.
    hmtx: (usize, usize),
    /// Where `vmtx` starts, its size and the number of full entries it has,
    /// if the font has vertical metrics.
    vmtx: Option<(usize, usize, u16)>,
    pub os2: Option<Os2>,
    pub post: Option<Post>,
    names: Vec<NameRecord>,
    pub charmaps: Vec<CharMap>,
    /// Where `glyf` starts and its size.
    glyf: (usize, usize),
    /// Where `loca` starts and the number of its entries.
    loca: Option<(usize, usize)>,
    post_names: OnceCell<Option<Vec<PostName>>>,
}

fn is_sfnt_tag(t: u32) -> bool {
    matches!(t, 0x0001_0000 | 0x0002_0000 | TAG_OTTO | TAG_TRUE | TAG_TYP1 | TAG_A5KBD | TAG_A5LST)
}

impl Sfnt {
    /// `sfnt_init_face` and `sfnt_load_face`: the directory and the tables
    /// every sfnt font has. `None` where FreeType does not open the font.
    /// `need_head` is false for an OpenType font that may be an "SVG CEF"
    /// font without a `head` table: then only the directory is read.
    pub(crate) fn parse(d: &[u8], face_index: u32) -> Option<Sfnt> {
        let first_tag = u32_at(d, 0)?;
        if first_tag != TAG_TTCF && !is_sfnt_tag(first_tag) {
            return None;
        }
        let (num_faces, offset) = if first_tag == TAG_TTCF {
            let count = u32_at(d, 8)?;
            // A rough estimate: every font needs a header of its own.
            // FreeType refuses versions 1 and 2 with a minor version.
            let version = u32_at(d, 4)?;
            if matches!(version >> 16, 1 | 2) && version & 0xFFFF != 0 {
                return None;
            }
            if count == 0 || count as usize > d.len() / 32 {
                return None;
            }
            d.get(12..12usize.checked_add(count as usize * 4)?)?;
            if face_index >= count {
                return None;
            }
            (count, u32_at(d, 12 + face_index as usize * 4)? as usize)
        } else {
            if face_index != 0 {
                return None;
            }
            (1, 0)
        };

        // The table directory.
        let format_tag = u32_at(d, offset)?;
        let mut num_tables = usize::from(u16_at(d, offset.checked_add(4)?)?);
        d.get(offset..offset.checked_add(12)?)?;
        let dir = offset + 12;
        let size = d.len();
        if format_tag != TAG_OTTO {
            // `check_table_dir`
            let mut valid_entries = 0;
            let mut has_head = false;
            let mut has_sing = false;
            let mut has_meta = false;
            for nn in 0..num_tables {
                let pos = dir + nn * 16;
                let Some(entry) = d.get(pos..pos + 16) else {
                    // What cannot be read is not there; FreeType also drops
                    // the entry before it.
                    num_tables = nn.saturating_sub(1);
                    break;
                };
                let t = u32::from_be_bytes([entry[0], entry[1], entry[2], entry[3]]);
                let table_offset = u32::from_be_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
                let length = u32::from_be_bytes([entry[12], entry[13], entry[14], entry[15]]) as usize;
                // Invalid tables are ignored.
                if table_offset > size {
                    continue;
                } else if length > size - table_offset {
                    // Some tables have such a simple structure that cutting
                    // them short is harmless.
                    if t == tag(b"hmtx") || t == tag(b"vmtx") {
                        valid_entries += 1;
                    } else {
                        continue;
                    }
                } else {
                    valid_entries += 1;
                }
                if t == tag(b"head") || t == tag(b"bhed") {
                    has_head = true;
                    // The length should be 0x36, but certain font tools
                    // make it 0x38.
                    if length < 0x36 {
                        return None;
                    }
                    // The magic number.
                    u32_at(d, table_offset + 12)?;
                } else if t == tag(b"SING") {
                    has_sing = true;
                } else if t == tag(b"META") {
                    has_meta = true;
                }
            }
            if valid_entries == 0 {
                return None;
            }
            // If `SING' and `META' tables are present, there is no `head'.
            if !(has_head || (has_sing && has_meta)) {
                return None;
            }
        } else if num_tables == 0 {
            return None;
        }
        d.get(dir..dir.checked_add(num_tables * 16)?)?;
        let mut tables: Vec<TableRecord> = Vec::new();
        for nn in 0..num_tables {
            let pos = dir + nn * 16;
            let t = u32_at(d, pos)?;
            let table_offset = u32_at(d, pos + 8)? as usize;
            let mut length = u32_at(d, pos + 12)? as usize;
            if table_offset > size {
                continue;
            } else if length > size - table_offset {
                if t == tag(b"hmtx") || t == tag(b"vmtx") {
                    // The length of a metrics table is made a multiple of 4.
                    length = (size - table_offset) & !3;
                } else {
                    continue;
                }
            }
            // The first of two tables with one tag counts.
            if tables.iter().any(|e| e.tag == t) {
                continue;
            }
            tables.push(TableRecord { tag: t, offset: table_offset, length });
        }

        let mut font = Sfnt {
            num_faces,
            format_tag,
            tables,
            has_head: false,
            head: Head::default(),
            num_glyphs: 0,
            maxp_glyphs: 0,
            max_profile: MaxProfile::default(),
            hhea: None,
            hmtx: (0, 0),
            vmtx: None,
            os2: None,
            post: None,
            names: Vec::new(),
            charmaps: Vec::new(),
            glyf: (0, 0),
            loca: None,
            post_names: OnceCell::new(),
        };
        font.load_tables(d)?;
        Some(font)
    }

    /// `tt_face_lookup_table`: where a table is and its size. A table of no
    /// length counts as missing.
    pub(crate) fn table(&self, t: u32) -> Option<(usize, usize)> {
        self.tables.iter().find(|e| e.tag == t && e.length != 0).map(|e| (e.offset, e.length))
    }

    /// The bytes of a table.
    pub(crate) fn table_data<'a>(&self, d: &'a [u8], t: u32) -> Option<&'a [u8]> {
        let (offset, length) = self.table(t)?;
        d.get(offset..offset.checked_add(length)?)
    }

    /// The bytes from the start of a table to the end of the font. The
    /// tables with fields at fixed places are read without regard to the
    /// length the directory gives.
    fn table_start<'a>(&self, d: &'a [u8], t: u32) -> Option<&'a [u8]> {
        d.get(self.table(t)?.0..)
    }

    pub(crate) fn has_table(&self, t: u32) -> bool {
        self.table(t).is_some()
    }

    /// `sfnt_load_face`.
    fn load_tables(&mut self, d: &[u8]) -> Option<()> {
        // `head`; of a font without one (an "SVG CEF" OpenType font) no other
        // table is read.
        if let Some(h) = self.table_start(d, tag(b"head")) {
            h.get(..54)?;
            self.has_head = true;
            self.head = Head {
                units_per_em: u16_at(h, 18)?,
                x_min: i16_at(h, 36)?,
                y_min: i16_at(h, 38)?,
                x_max: i16_at(h, 40)?,
                y_max: i16_at(h, 42)?,
                mac_style: u16_at(h, 44)?,
                index_to_loc_format: i16_at(h, 50)?,
            };
            if !(16..=16384).contains(&self.head.units_per_em) {
                return None;
            }
        } else if self.format_tag == TAG_OTTO {
            // Nothing says that this one is missing.
            self.os2 = Some(Os2::default());
            return Some(());
        } else {
            return None;
        }

        // The following tables are often not present in fonts embedded in
        // PDF documents, so they are not required.
        if let Some(m) = self.table_start(d, tag(b"maxp")) {
            self.num_glyphs = u32::from(u16_at(m, 4)?);
            self.maxp_glyphs = self.num_glyphs;
            // The version is a signed number.
            if u32_at(m, 0)? as i32 >= 0x10000 {
                m.get(..32)?;
                let field = |pos: usize| u16_at(m, pos).unwrap_or(0);
                self.max_profile = MaxProfile {
                    max_twilight_points: field(16),
                    max_storage: field(18),
                    // An old version of a font tool gives too low a number.
                    max_function_defs: field(20).max(64),
                    max_instruction_defs: field(22),
                    max_stack_elements: field(24),
                };
            }
        }
        self.load_cmap(d);
        self.load_name(d);
        self.post = self.load_post(d);

        // `hhea` and `hmtx`.
        match self.table_start(d, tag(b"hhea")) {
            Some(h) if h.len() >= 36 => {
                self.hhea = Some(Hhea {
                    ascender: i16_at(h, 4)?,
                    descender: i16_at(h, 6)?,
                    line_gap: i16_at(h, 8)?,
                    number_of_h_metrics: u16_at(h, 34)?,
                });
                self.hmtx = self.table(tag(b"hmtx"))?;
            }
            Some(_) => return None,
            // No `hhea' table is necessary for SFNT Mac fonts.
            None if self.format_tag == TAG_TRUE => {}
            None => return None,
        }

        // `vhea` and `vmtx`; a font need not have them.
        self.vmtx = self.table_start(d, tag(b"vhea")).filter(|h| h.len() >= 36).and_then(|h| {
            let (offset, size) = self.table(tag(b"vmtx"))?;
            Some((offset, size, u16_at(h, 34)?))
        });

        // `OS/2`: any error makes the table count as missing.
        self.os2 = self.table_start(d, tag(b"OS/2")).and_then(|o| {
            let mut os2 = Os2 {
                version: u16_at(o, 0)?,
                weight_class: u16_at(o, 4)?,
                fs_type: u16_at(o, 8)?,
                fs_selection: u16_at(o, 62)?,
                typo_ascender: i16_at(o, 68)?,
                typo_descender: i16_at(o, 70)?,
                typo_line_gap: i16_at(o, 72)?,
                win_ascent: u16_at(o, 74)?,
                win_descent: u16_at(o, 76)?,
                ..Os2::default()
            };
            os2.panose.copy_from_slice(o.get(32..42)?);
            for (i, range) in os2.unicode_range.iter_mut().enumerate() {
                *range = u32_at(o, 42 + i * 4)?;
            }
            if os2.version >= 1 {
                os2.code_page_range = [u32_at(o, 78)?, u32_at(o, 82)?];
            }
            if os2.version >= 2 {
                // sxHeight, sCapHeight, usDefaultChar, usBreakChar and
                // usMaxContext must be there.
                o.get(86..96)?;
            }
            if os2.version >= 5 {
                o.get(96..100)?;
            }
            // 0xFFFF is how FreeType marks a missing table.
            (os2.version != 0xFFFF).then_some(os2)
        });
        Some(())
    }

    /// `tt_face_load_post`: `None` where FreeType reports an error, which
    /// also takes the glyph names away.
    fn load_post(&self, d: &[u8]) -> Option<Post> {
        let p = self.table_start(d, tag(b"post"))?;
        let post = Post {
            format: u32_at(p, 0)?,
            underline_position: i16_at(p, 8)?,
            underline_thickness: i16_at(p, 10)?,
            is_fixed_pitch: u32_at(p, 12)?,
        };
        p.get(..32)?;
        matches!(post.format, 0x0001_0000 | 0x0002_0000 | 0x0002_5000 | 0x0003_0000).then_some(post)
    }

    /// `tt_face_load_name`.
    fn load_name(&mut self, d: &[u8]) {
        let Some((table_pos, table_len)) = self.table(tag(b"name")) else {
            return;
        };
        let Some(t) = d.get(table_pos..table_pos + table_len) else {
            return;
        };
        let (Some(format), Some(count), Some(storage_offset)) = (u16_at(t, 0), u16_at(t, 2), u16_at(t, 4)) else {
            return;
        };
        let count = usize::from(count);
        let mut storage_start = 6 + 12 * count;
        let storage_limit = table_len;
        if storage_start > storage_limit {
            return;
        }
        // Format 1 has language tag records, which come first.
        let mut lang_tags: Vec<usize> = Vec::new();
        if format == 1 {
            let Some(num_lang_tags) = u16_at(t, storage_start) else {
                return;
            };
            let records = storage_start + 2;
            storage_start += 2 + 4 * usize::from(num_lang_tags);
            if storage_start > storage_limit {
                return;
            }
            for i in 0..usize::from(num_lang_tags) {
                let length = usize::from(u16_at(t, records + i * 4).unwrap_or(0));
                let string_offset = usize::from(u16_at(t, records + i * 4 + 2).unwrap_or(0)) + usize::from(storage_offset);
                // An invalid entry is kept with no length.
                let valid = string_offset >= storage_start && string_offset + length <= storage_limit;
                lang_tags.push(if valid { length } else { 0 });
            }
        }
        for i in 0..count {
            let r = 6 + i * 12;
            let Some(rec) = t.get(r..r + 12) else {
                break;
            };
            let field = |k: usize| u16::from_be_bytes([rec[k * 2], rec[k * 2 + 1]]);
            let length = usize::from(field(4));
            // The name must not be empty and must lie within the table.
            if length == 0 {
                continue;
            }
            let string_offset = usize::from(field(5)) + usize::from(storage_offset);
            if string_offset < storage_start || string_offset + length > storage_limit {
                continue;
            }
            // A language tag must be one of the table.
            let language_id = field(2);
            if format == 1 && language_id >= 0x8000 {
                match lang_tags.get(usize::from(language_id - 0x8000)) {
                    Some(&len) if len != 0 => {}
                    _ => continue,
                }
            }
            self.names.push(NameRecord {
                platform_id: field(0),
                encoding_id: field(1),
                language_id,
                name_id: field(3),
                offset: table_pos + string_offset,
                length,
            });
        }
    }

    /// `tt_face_get_name`: a name as ASCII, the English one if there is
    /// one. Characters outside ASCII become question marks.
    pub(crate) fn get_name(&self, d: &[u8], name_id: u16) -> Option<Vec<u8>> {
        let mut found_apple_roman = None;
        let mut found_apple_english = None;
        let mut found_win = None;
        let mut found_unicode = None;
        let mut is_english = false;
        for (n, rec) in self.names.iter().enumerate() {
            if rec.name_id != name_id || rec.length == 0 {
                continue;
            }
            match rec.platform_id {
                // Unicode and ISO: only when there is nothing else.
                0 | 2 => found_unicode = Some(n),
                1 => {
                    // Some fonts use an English language id, others a Roman
                    // encoding id, for the English name.
                    if rec.language_id == 0 {
                        found_apple_english = Some(n);
                    } else if rec.encoding_id == 0 {
                        found_apple_roman = Some(n);
                    }
                }
                3 => {
                    // A name that is not English is taken only when there
                    // is nothing else.
                    if (found_win.is_none() || (rec.language_id & 0x3FF) == 0x009)
                        && matches!(rec.encoding_id, 0 | 1 | 10)
                    {
                        is_english = (rec.language_id & 0x3FF) == 0x009;
                        found_win = Some(n);
                    }
                }
                _ => {}
            }
        }
        let found_apple = found_apple_english.or(found_apple_roman);

        // Some fonts contain invalid Unicode or Macintosh entries; names in
        // Windows formats are favoured, provided they are English.
        let (rec, utf16) = if let Some(win) = found_win
            && !(found_apple.is_some() && !is_english)
        {
            (&self.names[win], true)
        } else if let Some(apple) = found_apple {
            (&self.names[apple], false)
        } else {
            (&self.names[found_unicode?], true)
        };
        let bytes = d.get(rec.offset..rec.offset + rec.length)?;
        let ascii = |code: u16| if !(32..=127).contains(&code) { b'?' } else { code as u8 };
        let mut out = Vec::new();
        if utf16 {
            for pair in bytes.as_chunks::<2>().0 {
                let code = u16::from_be_bytes([pair[0], pair[1]]);
                if code == 0 {
                    break;
                }
                out.push(ascii(code));
            }
        } else {
            for &b in bytes {
                if b == 0 {
                    break;
                }
                out.push(ascii(u16::from(b)));
            }
        }
        Some(out)
    }

    /// The family name: the typographic family (16) before the font family
    /// (1), and before both the WWS family (21) unless the font says that
    /// its names are WWS names already.
    pub(crate) fn family_name(&self, d: &[u8]) -> Option<Vec<u8>> {
        let wws = self.os2.is_some_and(|o| o.fs_selection & 256 != 0);
        let mut name = None;
        if !wws {
            name = self.get_name(d, 21);
        }
        name.or_else(|| self.get_name(d, 16)).or_else(|| self.get_name(d, 1))
    }

    /// The style name: ids 22, 17 and 2, as for the family name.
    pub(crate) fn style_name(&self, d: &[u8]) -> Option<Vec<u8>> {
        let wws = self.os2.is_some_and(|o| o.fs_selection & 256 != 0);
        let mut name = None;
        if !wws {
            name = self.get_name(d, 22);
        }
        name.or_else(|| self.get_name(d, 17)).or_else(|| self.get_name(d, 2))
    }

    /// `sfnt_get_ps_name`: name 6, from a Windows entry before an Apple
    /// one; characters that a PostScript name cannot have are left out.
    pub(crate) fn ps_name(&self, d: &[u8]) -> Option<Vec<u8>> {
        let mut win = None;
        let mut apple = None;
        for (n, rec) in self.names.iter().enumerate() {
            if rec.name_id != 6 || rec.length == 0 {
                continue;
            }
            if rec.platform_id == 3
                && (rec.encoding_id == 1 || rec.encoding_id == 0)
                && (rec.language_id == 0x409 || win.is_none())
            {
                win = Some(n);
            }
            if rec.platform_id == 1 && rec.encoding_id == 0 && (rec.language_id == 0 || apple.is_none()) {
                apple = Some(n);
            }
        }
        // Printable ASCII, without the ten characters that delimit
        // PostScript tokens.
        let is_postscript = |c: u8| (33..=126).contains(&c) && !b"[](){}<>/%".contains(&c);
        if let Some(win) = win {
            let rec = &self.names[win];
            if let Some(bytes) = d.get(rec.offset..rec.offset + rec.length) {
                return Some(
                    bytes.as_chunks::<2>().0.iter().filter(|p| p[0] == 0 && is_postscript(p[1])).map(|p| p[1]).collect(),
                );
            }
        }
        let rec = &self.names[apple?];
        let bytes = d.get(rec.offset..rec.offset + rec.length)?;
        Some(bytes.iter().copied().filter(|&c| is_postscript(c)).collect())
    }

    /// `tt_face_get_metrics`: the advance width and the left side bearing
    /// of a glyph, zero where the table does not reach.
    pub(crate) fn h_metrics(&self, d: &[u8], glyph: u32) -> (u16, i16) {
        Self::metrics(d, self.hmtx, self.hhea.map_or(0, |h| h.number_of_h_metrics), glyph)
    }

    /// `TT_Get_VMetrics`: the advance height and the top side bearing, made
    /// up where the font has none.
    fn v_metrics(&self, d: &[u8], glyph: u32, y_max: i16) -> (u16, i16) {
        if let Some((offset, size, count)) = self.vmtx {
            return Self::metrics(d, (offset, size), count, glyph);
        }
        let (ascender, descender) = match (self.os2, self.hhea) {
            (Some(os2), _) => (os2.typo_ascender, os2.typo_descender),
            (None, hhea) => hhea.map_or((0, 0), |h| (h.ascender, h.descender)),
        };
        (ascender.abs_diff(descender), ascender.wrapping_sub(y_max))
    }

    /// An entry of `hmtx` or `vmtx`, of which `count` are full ones.
    fn metrics(d: &[u8], table: (usize, usize), count: u16, glyph: u32) -> (u16, i16) {
        let k = usize::from(count);
        if k == 0 {
            return (0, 0);
        }
        let (table_pos, table_size) = table;
        let table_end = table_pos + table_size;
        let glyph = glyph as usize;
        let read = |pos: usize, size: usize| if pos + size > table_end { None } else { u16_at(d, pos) };
        if glyph < k {
            let pos = table_pos + 4 * glyph;
            if pos + 4 > table_end {
                return (0, 0);
            }
            match (u16_at(d, pos), u16_at(d, pos + 2)) {
                (Some(advance), Some(bearing)) => (advance, bearing as i16),
                (Some(advance), None) => (advance, 0),
                _ => (0, 0),
            }
        } else {
            let pos = table_pos + 4 * (k - 1);
            let Some(advance) = read(pos, 2) else {
                return (0, 0);
            };
            let pos = pos + 4 + 2 * (glyph - k);
            (advance, read(pos, 2).map_or(0, |b| b as i16))
        }
    }

    /// `tt_face_load_loca`: finds `glyf` and `loca`, and corrects the number
    /// of glyphs where the two disagree. `None` when there is no `loca`.
    pub(crate) fn load_loca(&mut self, d: &[u8]) -> Option<()> {
        // The size of `glyf` is needed for malformed `loca` tables; a font
        // need not have a `glyf` table at all.
        self.glyf = self.table(tag(b"glyf")).unwrap_or((0, 0));
        let (pos, mut table_len) = self.table(tag(b"loca"))?;
        let shift = if self.head.index_to_loc_format != 0 { 2 } else { 1 };
        let max_len = if shift == 2 { 0x40000 } else { 0x20000 };
        if table_len >= max_len {
            table_len = max_len - 1;
        }
        let mut num_locations = table_len >> shift;
        let num_glyphs = self.num_glyphs as usize;
        // Only the case where `maxp` gives the larger value is handled.
        if num_locations != num_glyphs + 1 && num_locations <= num_glyphs {
            let new_loca_len = (num_glyphs + 1) << shift;
            // The distance to the next table in the file.
            let dist = self
                .tables
                .iter()
                .filter(|e| e.offset > pos)
                .map(|e| e.offset - pos)
                .min()
                .unwrap_or_else(|| d.len().saturating_sub(pos));
            if new_loca_len <= dist {
                num_locations = num_glyphs + 1;
            } else {
                self.num_glyphs = num_locations.saturating_sub(1) as u32;
            }
        }
        d.get(pos..pos.checked_add(num_locations << shift)?)?;
        self.loca = Some((pos, num_locations));
        Some(())
    }

    /// `tt_face_get_location`: where a glyph starts in `glyf` and an upper
    /// bound of its size.
    fn get_location(&self, d: &[u8], glyph: u32) -> (usize, usize) {
        let Some((pos, num_locations)) = self.loca else {
            return (0, 0);
        };
        let glyf_len = self.glyf.1;
        let gindex = glyph as usize;
        let mut pos1 = 0usize;
        let mut pos2 = 0usize;
        if gindex < num_locations {
            if self.head.index_to_loc_format != 0 {
                pos1 = u32_at(d, pos + gindex * 4).unwrap_or(0) as usize;
                pos2 = pos1;
                if gindex + 1 < num_locations {
                    pos2 = u32_at(d, pos + gindex * 4 + 4).unwrap_or(0) as usize;
                }
            } else {
                pos1 = usize::from(u16_at(d, pos + gindex * 2).unwrap_or(0));
                pos2 = pos1;
                if gindex + 1 < num_locations {
                    pos2 = usize::from(u16_at(d, pos + gindex * 2 + 2).unwrap_or(0));
                }
                pos1 <<= 1;
                pos2 <<= 1;
            }
        }
        // Broken location data.
        if pos1 > glyf_len {
            return (0, 0);
        }
        if pos2 > glyf_len {
            // The last entry is sanitized.
            if gindex + 2 == num_locations {
                pos2 = glyf_len;
            } else {
                return (0, 0);
            }
        }
        // The table should be ordered, but there are fonts where it is
        // not: then only an upper bound of the size is known.
        let size = if pos2 >= pos1 { pos2 - pos1 } else { glyf_len - pos1 };
        (pos1, size)
    }

    /// `tt_check_single_notdef`: only glyph 0 has an outline.
    pub(crate) fn only_notdef_has_outline(&self, d: &[u8]) -> bool {
        let mut result = false;
        let mut glyph_index = 0;
        for i in 0..self.num_glyphs {
            let (_, size) = self.get_location(d, i);
            // Only one outline is wanted.
            if size > 0 {
                if result {
                    return false;
                }
                result = true;
                glyph_index = i;
            }
        }
        result && (glyph_index == 0 || self.glyph_name(d, glyph_index, self.num_glyphs) == Some(b".notdef"))
    }

    /// The instructions of the font.
    pub(crate) fn programs<'a>(&self, d: &'a [u8], is_tricky: bool) -> Programs<'a> {
        let table = |t: &[u8; 4]| self.table_data(d, tag(t)).unwrap_or(&[]);
        Programs {
            font_program: table(b"fpgm"),
            cvt_program: table(b"prep"),
            cvt: table(b"cvt "),
            smoothing: table(b"gasp"),
            max_profile: self.max_profile,
            num_glyphs: self.num_glyphs,
            is_tricky,
        }
    }

    /// `TT_Load_Glyph` without hinting: the outline of a glyph with its
    /// origin on the left side bearing point, and its advance. With
    /// `scale` (16.16 factors for x and y) the points are in 26.6 pixels,
    /// otherwise in font units.
    pub(crate) fn load_glyph(&self, d: &[u8], glyph: u32, scale: Option<(i64, i64)>) -> Option<LoadedGlyph> {
        self.load(d, glyph, scale, None)
    }

    /// `TT_Load_Glyph` with hinting, for the size the hinter has. A
    /// `pedantic` load fails where the instructions make a mistake.
    pub(crate) fn load_glyph_hinted(
        &self,
        d: &[u8],
        glyph: u32,
        hinter: &mut Hinter,
        is_tricky: bool,
        pedantic: bool,
    ) -> Option<LoadedGlyph> {
        let programs = self.programs(d, is_tricky);
        let wants_hinting = hinter.start_glyph(&programs, pedantic).ok()?;
        let metrics = hinter.metrics();
        let scale = Some((metrics.x_scale, metrics.y_scale));
        if wants_hinting {
            return self.load(d, glyph, scale, Some((hinter, programs)));
        }
        // Even so the font says how thin strokes are kept.
        let mut loaded = self.load(d, glyph, scale, None)?;
        loaded.drop_out_modes = vec![hinter.drop_out_mode(); loaded.outline.contours.len()];
        Some(loaded)
    }

    fn load<'a>(
        &'a self,
        d: &'a [u8],
        glyph: u32,
        scale: Option<(i64, i64)>,
        hinting: Option<(&'a mut Hinter, Programs<'a>)>,
    ) -> Option<LoadedGlyph> {
        let mut loader = Loader {
            font: self,
            d,
            scale,
            hinting,
            outline: Outline::new(),
            overlap: false,
            drop_out_modes: Vec::new(),
            composites: Vec::new(),
            phantom: [Vector::default(); 4],
            loads: 0,
        };
        loader.load(glyph, 0)?;
        let [pp1, pp2, ..] = loader.phantom;
        // A mode counts until a contour has another one.
        let mut drop_out_modes = Vec::new();
        if let Some((hinter, _)) = &loader.hinting {
            let mut mode = hinter.drop_out_mode();
            drop_out_modes.extend(loader.drop_out_modes.iter().map(|own| {
                mode = own.unwrap_or(mode);
                mode
            }));
        }
        // (0,0) is the origin of the glyph, whatever bit 1 of the flags of
        // `head` says.
        if pp1.x != 0 {
            loader.outline.translate(pp1.x.wrapping_neg(), 0);
        }
        Some(LoadedGlyph {
            outline: loader.outline,
            advance: pp2.x.wrapping_sub(pp1.x),
            overlap: loader.overlap,
            drop_out_modes,
        })
    }

    /// The names of the glyphs in a `post` table of format 2.0 or 2.5.
    fn load_post_names(&self, d: &[u8]) -> Option<Vec<PostName>> {
        let (pos, post_len) = self.table(tag(b"post"))?;
        let t = d.get(pos..pos + post_len)?;
        let format = self.post?.format;
        if post_len < 34 {
            return None;
        }
        let num_glyphs = usize::from(u16_at(t, 32)?);
        let rest = post_len - 34;
        if format == 0x0002_0000 {
            // The number of glyphs in this table can be smaller than the
            // value in `maxp` (cf. cyberbit.ttf).
            if num_glyphs > self.num_glyphs as usize || num_glyphs * 2 > rest {
                return None;
            }
            let indices: Vec<u16> = (0..num_glyphs).map(|n| u16_at(t, 34 + n * 2).unwrap_or(0)).collect();
            let num_names = indices.iter().map(|&i| usize::from(i).saturating_sub(257)).max().unwrap_or(0);
            // The strings: a length byte, then that many characters.
            let strings_start = 34 + num_glyphs * 2;
            let mut strings: Vec<PostName> = Vec::with_capacity(num_names);
            let mut p = strings_start;
            while p < post_len && strings.len() < num_names {
                let len = usize::from(t[p]);
                if len > 63 {
                    return None;
                }
                let length = len.min(post_len - p - 1);
                strings.push(PostName::String { offset: pos + p + 1, length });
                p += len + 1;
            }
            // FreeType ends each name where the next one starts; the last
            // one it reads has no next one, and goes on to the first zero
            // byte, or to the end of the table.
            if let Some(PostName::String { offset, length }) = strings.last_mut() {
                *length = (pos + post_len).saturating_sub(*offset);
            }
            Some(
                indices
                    .iter()
                    .map(|&idx| {
                        if idx < 258 {
                            PostName::Mac(idx)
                        } else {
                            strings.get(usize::from(idx) - 258).copied().unwrap_or(PostName::Missing)
                        }
                    })
                    .collect(),
            )
        } else {
            // Format 2.5: the standard names in another order.
            if num_glyphs > self.num_glyphs as usize || !(1..=258).contains(&num_glyphs) || num_glyphs > rest {
                return None;
            }
            let mut names = Vec::with_capacity(num_glyphs);
            for n in 0..num_glyphs {
                let idx = n as i32 + i32::from(t[34 + n] as i8);
                if !(0..258).contains(&idx) {
                    return None;
                }
                names.push(PostName::Mac(idx as u16));
            }
            Some(names)
        }
    }

    /// `tt_face_get_ps_name`: the name of a glyph in the `post` table;
    /// `.notdef` where the table has none. `None` for a glyph the font does
    /// not have.
    pub(crate) fn glyph_name<'a>(&self, d: &'a [u8], glyph: u32, num_glyphs: u32) -> Option<&'a [u8]> {
        if glyph >= num_glyphs {
            return None;
        }
        let notdef: &'static [u8] = b".notdef";
        let Some(post) = self.post else {
            return Some(notdef);
        };
        match post.format {
            0x0001_0000 => {
                Some(MAC_STANDARD_NAMES.get(glyph as usize).map_or(notdef, |n| n.as_bytes()))
            }
            0x0002_0000 | 0x0002_5000 => {
                // Errors of the table are ignored: its names are `.notdef`.
                let Some(names) = self.post_names.get_or_init(|| self.load_post_names(d)) else {
                    return Some(notdef);
                };
                Some(match names.get(glyph as usize) {
                    Some(PostName::Mac(i)) => MAC_STANDARD_NAMES.get(usize::from(*i)).map_or(notdef, |n| n.as_bytes()),
                    Some(PostName::String { offset, length }) => {
                        let s = d.get(*offset..*offset + *length).unwrap_or(&[]);
                        // A C string to FreeType.
                        s.split(|&b| b == 0).next().unwrap_or(&[])
                    }
                    Some(PostName::Missing) => b"",
                    None => notdef,
                })
            }
            _ => Some(notdef),
        }
    }

    /// The `fvar` table says that this is a variable font with outlines
    /// that vary.
    pub(crate) fn is_variable(&self, d: &[u8]) -> bool {
        let Some(fvar) = self.table_data(d, tag(b"fvar")) else {
            return false;
        };
        let header = (|| {
            Some((
                u32_at(fvar, 0)?,
                usize::from(u16_at(fvar, 4)?),
                usize::from(u16_at(fvar, 8)?),
                u16_at(fvar, 10)?,
                usize::from(u16_at(fvar, 12)?),
                usize::from(u16_at(fvar, 14)?),
            ))
        })();
        let Some((version, offset, num_axes, axis_size, num_instances, instance_size)) = header else {
            return false;
        };
        if version != 0x0001_0000
            || axis_size != 20
            || num_axes == 0
            || num_axes > 0x3FFE
            || !(instance_size == 4 + 4 * num_axes || instance_size == 6 + 4 * num_axes)
            || num_instances > 0x7EFF
            || offset + axis_size as usize * num_axes + num_instances * instance_size > fvar.len()
        {
            return false;
        }
        (self.has_table(tag(b"glyf")) && self.has_table(tag(b"gvar"))) || self.has_table(tag(b"CFF2"))
    }

    /// `tt_face_load_cmap` and `tt_face_build_cmaps`: the subtables of
    /// `cmap` that are well formed.
    fn load_cmap(&mut self, d: &[u8]) {
        let Some((table, size)) = self.table(tag(b"cmap")) else {
            return;
        };
        let limit = table + size;
        let Some(t) = d.get(..limit) else {
            return;
        };
        // The version should be zero; FreeType does not look at it.
        if size < 4 {
            return;
        }
        let num_cmaps = usize::from(u16_at(t, table + 2).unwrap_or(0));
        for n in 0..num_cmaps {
            let p = table + 4 + n * 8;
            if p + 8 > limit {
                break;
            }
            let (Some(platform_id), Some(encoding_id), Some(offset)) = (u16_at(t, p), u16_at(t, p + 2), u32_at(t, p + 4))
            else {
                break;
            };
            let offset = offset as usize;
            if offset == 0 || offset > size - 2 {
                continue;
            }
            let Some(format) = u16_at(t, table + offset) else {
                continue;
            };
            let mut cmap = CharMap { platform_id, encoding_id, format, offset: table + offset, limit, flags: 0 };
            if cmap.validate(t).is_some() {
                self.charmaps.push(cmap);
            }
        }
    }
}

/// Flags of a component of a composite glyph.
const ARGS_ARE_WORDS: u16 = 0x0001;
const ARGS_ARE_XY_VALUES: u16 = 0x0002;
const ROUND_XY_TO_GRID: u16 = 0x0004;
const WE_HAVE_A_SCALE: u16 = 0x0008;
const MORE_COMPONENTS: u16 = 0x0020;
const WE_HAVE_AN_XY_SCALE: u16 = 0x0040;
const WE_HAVE_A_2X2: u16 = 0x0080;
const WE_HAVE_INSTR: u16 = 0x0100;
const USE_MY_METRICS: u16 = 0x0200;
const OVERLAP_COMPOUND: u16 = 0x0400;
const SCALED_COMPONENT_OFFSET: u16 = 0x0800;

/// The flag of the first point of a simple glyph whose contours overlap.
const OVERLAP_SIMPLE: u8 = 0x40;

/// A glyph as it is in the font, or scaled.
pub(crate) struct LoadedGlyph {
    pub outline: Outline,
    pub advance: i64,
    /// `FT_OUTLINE_OVERLAP`: the font says that contours overlap.
    pub overlap: bool,
    /// The drop-out mode of each contour of a hinted glyph.
    pub drop_out_modes: Vec<DropOutMode>,
}

struct SubGlyph {
    flags: u16,
    index: u32,
    arg1: i32,
    arg2: i32,
    transform: FixedMatrix,
}

/// The tags of points as an instruction sees them, with four phantom points
/// after them. None is touched.
fn tag_bytes(tags: &[PointTag]) -> Vec<u8> {
    let bytes = tags.iter().map(|&tag| if tag == PointTag::On { TAG_ON } else { 0 });
    bytes.chain([0; 4]).collect()
}

/// `TT_LoaderRec`.
struct Loader<'a> {
    font: &'a Sfnt,
    d: &'a [u8],
    scale: Option<(i64, i64)>,
    /// What runs the instructions of a hinted glyph.
    hinting: Option<(&'a mut Hinter, Programs<'a>)>,
    outline: Outline,
    overlap: bool,
    /// The drop-out mode a contour sets, for each contour.
    drop_out_modes: Vec<Option<DropOutMode>>,
    /// The composite glyphs being loaded, by depth.
    composites: Vec<u32>,
    /// The phantom points: the origin and the advance, then the same for
    /// vertical writing.
    phantom: [Vector; 4],
    loads: u32,
}

impl<'a> Loader<'a> {
    /// `load_truetype_glyph`.
    fn load(&mut self, glyph: u32, recurse_count: u32) -> Option<()> {
        // Some fonts have an incorrect value of `maxComponentDepth`, which
        // FreeType then corrects.
        if recurse_count > MAX_COMPONENT_DEPTH {
            return None;
        }
        if glyph >= self.font.num_glyphs {
            return None;
        }
        self.loads += 1;
        if self.loads > MAX_COMPONENT_LOADS {
            return None;
        }
        let (x_scale, y_scale) = self.scale.unwrap_or((0x10000, 0x10000));
        let scaled = self.scale.is_some();

        let (offset, byte_len) = self.font.get_location(self.d, glyph);
        let mut data: &'a [u8] = &[];
        let mut n_contours = 0i16;
        let mut x_min = 0i64;
        let mut y_max = 0i16;
        if byte_len > 0 {
            let start = self.font.glyf.0.checked_add(offset)?;
            data = self.d.get(start..start.checked_add(byte_len)?)?;
            // The glyph header.
            if data.len() < 10 {
                return None;
            }
            n_contours = i16_at(data, 0)?;
            x_min = i64::from(i16_at(data, 2)?);
            y_max = i16_at(data, 8)?;
        }
        let (advance, left_bearing) = self.font.h_metrics(self.d, glyph);
        if byte_len == 0 || n_contours == 0 {
            x_min = 0;
            y_max = 0;
        }
        // The phantom points.
        let left = x_min - i64::from(left_bearing);
        self.phantom = [Vector::new(left, 0), Vector::new(left + i64::from(advance), 0), Vector::default(), Vector::default()];
        if self.hinting.is_some() {
            let (vertical_advance, top_bearing) = self.font.v_metrics(self.d, glyph, y_max);
            self.phantom[2].y = i64::from(y_max) + i64::from(top_bearing);
            self.phantom[3].y = self.phantom[2].y - i64::from(vertical_advance);
            // The vertical ones are in the middle of the advance.
            self.phantom[2].x = i64::from(advance / 2);
            self.phantom[3].x = self.phantom[2].x;
        }
        // The hinter wants the phantom points of a simple glyph in font
        // units, too.
        let unscaled_phantom = self.phantom;
        if scaled {
            for point in &mut self.phantom {
                *point = Vector::new(mul_fix(point.x, x_scale), mul_fix(point.y, y_scale));
            }
        }
        if byte_len == 0 || n_contours == 0 {
            return Some(());
        }

        if n_contours > 0 {
            self.load_simple(&data[10..], n_contours as usize, x_scale, y_scale, scaled, unscaled_phantom)
        } else {
            // A composite glyph. A glyph must not be a component of
            // itself.
            self.composites.truncate(recurse_count as usize);
            if self.composites.contains(&glyph) {
                return None;
            }
            while self.composites.len() < recurse_count as usize {
                self.composites.push(u32::MAX);
            }
            self.composites.push(glyph);

            let start_point = self.outline.points.len();
            let start_contour = self.outline.contours.len();
            let (subglyphs, length) = self.read_composite(&data[10..])?;
            self.overlap |= subglyphs.first().is_some_and(|s| s.flags & OVERLAP_COMPOUND != 0);
            for subglyph in &subglyphs {
                let phantom = self.phantom;
                let num_base_points = self.outline.points.len();
                self.load(subglyph.index, recurse_count + 1)?;
                // The phantom points of the composite, unless it takes the
                // metrics of this component.
                if subglyph.flags & USE_MY_METRICS == 0 {
                    self.phantom = phantom;
                }
                if self.outline.points.len() == num_base_points {
                    continue;
                }
                self.process_component(subglyph, start_point, num_base_points, x_scale, y_scale, scaled)?;
            }
            let has_instructions = subglyphs.last().is_some_and(|s| s.flags & WE_HAVE_INSTR != 0);
            if self.hinting.is_some() && has_instructions && self.outline.points.len() > start_point {
                self.hint_composite(&data[10 + length..], start_point, start_contour)?;
            }
            Some(())
        }
    }

    /// `TT_Process_Composite_Glyph`: runs the instructions of a composite
    /// glyph, which follow its components.
    fn hint_composite(&mut self, data: &'a [u8], start_point: usize, start_contour: usize) -> Option<()> {
        let n_ins = usize::from(u16_at(data, 0)?);
        if n_ins == 0 {
            return Some(());
        }
        let instructions = data.get(2..2 + n_ins)?;
        let points = &self.outline.points[start_point..];
        let mut zone = Zone {
            cur: points.iter().chain(&self.phantom).copied().collect(),
            tags: tag_bytes(&self.outline.tags[start_point..]),
            contours: self.outline.contours[start_contour..].iter().map(|end| end - start_point).collect(),
            ..Zone::default()
        };
        self.outline.points.truncate(start_point);
        self.outline.tags.truncate(start_point);
        self.hint_zone(&mut zone, instructions, true)?;
        Some(())
    }

    /// `TT_Hint_Glyph`: runs instructions on a zone, whose last four points
    /// are the phantom points, and adds its points to the outline.
    fn hint_zone(&mut self, zone: &mut Zone, instructions: &[u8], is_composite: bool) -> Option<Option<DropOutMode>> {
        let (hinter, programs) = self.hinting.as_mut()?;
        let mode = hinter.hint_glyph(programs, zone, instructions, is_composite).ok()?;
        let n_points = zone.cur.len() - 4;
        // In backward compatibility mode nothing moves along x, so that the
        // advance stays as it is, too.
        if !hinter.backward_compatibility() {
            self.phantom.copy_from_slice(&zone.cur[n_points..]);
        }
        self.outline.points.extend_from_slice(&zone.cur[..n_points]);
        self.outline
            .tags
            .extend(zone.tags[..n_points].iter().map(|tag| if tag & TAG_ON != 0 { PointTag::On } else { PointTag::Conic }));
        Some(mode)
    }

    /// `TT_Load_Simple_Glyph` and the scaling of `TT_Process_Simple_Glyph`.
    fn load_simple(
        &mut self,
        data: &'a [u8],
        n_contours: usize,
        x_scale: i64,
        y_scale: i64,
        scaled: bool,
        unscaled_phantom: [Vector; 4],
    ) -> Option<()> {
        // The end points of the contours and the size of the instructions.
        data.get(..(n_contours + 1) * 2)?;
        let base = self.outline.points.len();
        if self.outline.contours.len() + n_contours > MAX_POINTS {
            return None;
        }
        let mut ends = Vec::with_capacity(n_contours);
        let mut prev = 0usize;
        for i in 0..n_contours {
            let end = usize::from(u16_at(data, i * 2)?);
            // Unordered contours are invalid.
            if i > 0 && end <= prev {
                return None;
            }
            prev = end;
            ends.push(end);
        }
        let n_points = prev + 1;
        // Four phantom points are added to every glyph.
        if base + n_points + 4 > MAX_POINTS {
            return None;
        }
        let mut p = n_contours * 2;
        let n_ins = usize::from(u16_at(data, p)?);
        p += 2;
        if p + n_ins > data.len() {
            return None;
        }
        let instructions = &data[p..p + n_ins];
        p += n_ins;

        // The flags.
        let mut flags: Vec<u8> = Vec::with_capacity(n_points);
        while flags.len() < n_points {
            let c = *data.get(p)?;
            p += 1;
            flags.push(c);
            if c & 8 != 0 {
                let count = usize::from(*data.get(p)?);
                p += 1;
                if flags.len() + count > n_points {
                    return None;
                }
                flags.extend(std::iter::repeat_n(c, count));
            }
        }

        self.overlap |= flags[0] & OVERLAP_SIMPLE != 0;

        // The coordinates: first all x, then all y, each relative to the
        // one before.
        let mut xs = Vec::with_capacity(n_points);
        let mut x = 0i64;
        for &f in &flags {
            let mut delta = 0i64;
            if f & 2 != 0 {
                delta = i64::from(*data.get(p)?);
                p += 1;
                if f & 16 == 0 {
                    delta = -delta;
                }
            } else if f & 16 == 0 {
                delta = i64::from(i16_at(data, p)?);
                p += 2;
            }
            x += delta;
            xs.push(x);
        }
        let mut orus = Vec::new();
        let mut y = 0i64;
        for (i, &f) in flags.iter().enumerate() {
            let mut delta = 0i64;
            if f & 4 != 0 {
                delta = i64::from(*data.get(p)?);
                p += 1;
                if f & 32 == 0 {
                    delta = -delta;
                }
            } else if f & 32 == 0 {
                delta = i64::from(i16_at(data, p)?);
                p += 2;
            }
            y += delta;
            let (mut px, mut py) = (xs[i], y);
            if self.hinting.is_some() {
                orus.push(Vector::new(px, py));
            }
            if scaled {
                px = mul_fix(px, x_scale);
                py = mul_fix(py, y_scale);
            }
            self.outline.points.push(Vector::new(px, py));
            self.outline.tags.push(if f & 1 != 0 { PointTag::On } else { PointTag::Conic });
        }
        self.outline.contours.extend(ends.iter().map(|&e| base + e));
        self.drop_out_modes.resize(self.outline.contours.len(), None);

        if self.hinting.is_some() {
            orus.extend(unscaled_phantom);
            let first_contour = self.outline.contours.len() - n_contours;
            let mut zone = Zone {
                org: Vec::new(),
                cur: self.outline.points[base..].iter().chain(&self.phantom).copied().collect(),
                orus,
                tags: tag_bytes(&self.outline.tags[base..]),
                contours: ends,
            };
            self.outline.points.truncate(base);
            self.outline.tags.truncate(base);
            self.drop_out_modes[first_contour] = self.hint_zone(&mut zone, instructions, false)?;
        }
        Some(())
    }

    /// `TT_Load_Composite_Glyph`: the components, and how many bytes they
    /// take.
    fn read_composite(&self, data: &[u8]) -> Option<(Vec<SubGlyph>, usize)> {
        let mut subglyphs = Vec::new();
        let mut p = 0usize;
        loop {
            let flags = u16_at(data, p)?;
            let index = u32::from(u16_at(data, p + 2)?);
            p += 4;
            // Composites that have components with invalid glyph indices
            // are rejected.
            if index >= self.font.num_glyphs {
                return None;
            }
            let mut count = 2;
            if flags & ARGS_ARE_WORDS != 0 {
                count += 2;
            }
            if flags & WE_HAVE_A_SCALE != 0 {
                count += 2;
            } else if flags & WE_HAVE_AN_XY_SCALE != 0 {
                count += 4;
            } else if flags & WE_HAVE_A_2X2 != 0 {
                count += 8;
            }
            data.get(p..p + count)?;

            // The arguments: an offset, or two points to match.
            let (arg1, arg2);
            if flags & ARGS_ARE_XY_VALUES != 0 {
                if flags & ARGS_ARE_WORDS != 0 {
                    arg1 = i32::from(i16_at(data, p)?);
                    arg2 = i32::from(i16_at(data, p + 2)?);
                    p += 4;
                } else {
                    arg1 = i32::from(u8_at(data, p)? as i8);
                    arg2 = i32::from(u8_at(data, p + 1)? as i8);
                    p += 2;
                }
            } else if flags & ARGS_ARE_WORDS != 0 {
                arg1 = i32::from(u16_at(data, p)?);
                arg2 = i32::from(u16_at(data, p + 2)?);
                p += 4;
            } else {
                arg1 = i32::from(u8_at(data, p)?);
                arg2 = i32::from(u8_at(data, p + 1)?);
                p += 2;
            }

            // The transformation: 2.14 numbers.
            let mut transform = FixedMatrix::IDENTITY;
            let next = |p: &mut usize| -> Option<i64> {
                let v = i64::from(i16_at(data, *p)?) * 4;
                *p += 2;
                Some(v)
            };
            if flags & WE_HAVE_A_SCALE != 0 {
                transform.xx = next(&mut p)?;
                transform.yy = transform.xx;
            } else if flags & WE_HAVE_AN_XY_SCALE != 0 {
                transform.xx = next(&mut p)?;
                transform.yy = next(&mut p)?;
            } else if flags & WE_HAVE_A_2X2 != 0 {
                transform.xx = next(&mut p)?;
                transform.yx = next(&mut p)?;
                transform.xy = next(&mut p)?;
                transform.yy = next(&mut p)?;
            }
            subglyphs.push(SubGlyph { flags, index, arg1, arg2, transform });
            if flags & MORE_COMPONENTS == 0 {
                break;
            }
            if subglyphs.len() > MAX_POINTS {
                return None;
            }
        }
        Some((subglyphs, p))
    }

    /// `TT_Process_Composite_Component`: places the points of a component,
    /// those from `num_base_points` on.
    fn process_component(
        &mut self,
        subglyph: &SubGlyph,
        start_point: usize,
        num_base_points: usize,
        x_scale: i64,
        y_scale: i64,
        scaled: bool,
    ) -> Option<()> {
        let have_scale = subglyph.flags & (WE_HAVE_A_SCALE | WE_HAVE_AN_XY_SCALE | WE_HAVE_A_2X2) != 0;
        if have_scale {
            for point in &mut self.outline.points[num_base_points..] {
                *point = subglyph.transform.apply(*point);
            }
        }

        let (mut x, mut y);
        if subglyph.flags & ARGS_ARE_XY_VALUES == 0 {
            // Match point `l` of the new component to point `k` of the
            // components loaded before.
            let num_points = self.outline.points.len();
            let k = (subglyph.arg1 as u32 as usize).checked_add(start_point)?;
            let l = (subglyph.arg2 as u32 as usize).checked_add(num_base_points)?;
            if k >= num_base_points || l >= num_points {
                return None;
            }
            let p1 = self.outline.points[k];
            let p2 = self.outline.points[l];
            x = p1.x - p2.x;
            y = p1.y - p2.y;
        } else {
            x = i64::from(subglyph.arg1);
            y = i64::from(subglyph.arg2);
            if x == 0 && y == 0 {
                return Some(());
            }
            // Offsets are scaled with the component only when the font
            // asks for it.
            if have_scale && subglyph.flags & SCALED_COMPONENT_OFFSET != 0 {
                let mac_xscale = hypot(subglyph.transform.xx, subglyph.transform.xy);
                let mac_yscale = hypot(subglyph.transform.yy, subglyph.transform.yx);
                x = mul_fix(x, mac_xscale);
                y = mul_fix(y, mac_yscale);
            }
            if scaled {
                x = mul_fix(x, x_scale);
                y = mul_fix(y, y_scale);
                if let Some((_, programs)) = &self.hinting
                    && subglyph.flags & ROUND_XY_TO_GRID != 0
                {
                    // Only tricky fonts are fitted along x.
                    if programs.is_tricky {
                        x = (x + 32) & !63;
                    }
                    y = (y + 32) & !63;
                }
            }
        }
        if x != 0 || y != 0 {
            for point in &mut self.outline.points[num_base_points..] {
                point.x += x;
                point.y += y;
            }
        }
        Some(())
    }
}

impl CharMap {
    /// The checks FreeType makes before it lists a subtable. `t` is the
    /// font up to the end of the `cmap` table.
    fn validate(&mut self, t: &[u8]) -> Option<()> {
        let table = self.offset;
        let avail = self.limit - table;
        match self.format {
            0 => {
                let length = usize::from(u16_at(t, table + 2)?);
                (length <= avail && length >= 262).then_some(())
            }
            2 => {
                let length = usize::from(u16_at(t, table + 2)?);
                if length > avail || length < 6 + 512 {
                    return None;
                }
                // The sub-header keys.
                let mut max_subs = 0usize;
                for n in 0..256 {
                    let idx = usize::from(u16_at(t, table + 6 + n * 2)?) >> 3;
                    max_subs = max_subs.max(idx);
                }
                let subs = table + 518;
                let glyph_ids = subs + (max_subs + 1) * 8;
                if glyph_ids > self.limit {
                    return None;
                }
                for n in 0..=max_subs {
                    let p = subs + n * 8;
                    let code_count = usize::from(u16_at(t, p + 2)?);
                    let offset = usize::from(u16_at(t, p + 6)?);
                    if code_count == 0 {
                        continue;
                    }
                    if offset != 0 {
                        let ids = p + 6 + offset;
                        if ids < glyph_ids || ids + code_count * 2 > table + length {
                            return None;
                        }
                    }
                }
                Some(())
            }
            4 => {
                let mut length = usize::from(u16_at(t, table + 2)?);
                // In certain fonts the length is wrong and goes out of
                // bounds.
                if length > avail {
                    length = avail;
                }
                if length < 16 {
                    return None;
                }
                let num_segs = usize::from(u16_at(t, table + 6)?);
                if num_segs & 1 != 0 {
                    return None;
                }
                let num_segs = num_segs / 2;
                // A length that is too short for the segments does not
                // matter as long as they are there.
                let ends = table + 14;
                let starts = table + 16 + num_segs * 2;
                let deltas = starts + num_segs * 2;
                let offsets = deltas + num_segs * 2;
                let glyph_ids = offsets + num_segs * 2;
                let mut last_start = 0u32;
                let mut last_end = 0u32;
                for n in 0..num_segs {
                    let start = u32::from(u16_at(t, starts + n * 2)?);
                    let end = u32::from(u16_at(t, ends + n * 2)?);
                    let delta = u16_at(t, deltas + n * 2)?;
                    let p = offsets + n * 2;
                    let offset = usize::from(u16_at(t, p)?);
                    if start > end {
                        return None;
                    }
                    // Some popular Asian fonts have overlapping ranges.
                    if n > 0 && start <= last_end {
                        if last_start > start || last_end > end {
                            self.flags |= CMAP_UNSORTED;
                        } else {
                            self.flags |= CMAP_OVERLAPPING;
                        }
                    }
                    if offset != 0 && offset != 0xFFFF {
                        // Some fonts handle the last segment incorrectly.
                        if n != num_segs - 1 || !(start == 0xFFFF && end == 0xFFFF) {
                            let ids = p + offset;
                            if ids < glyph_ids || ids + (end - start + 1) as usize * 2 > self.limit {
                                return None;
                            }
                        }
                    } else if offset == 0xFFFF {
                        // Some fonts use a range offset of 0xFFFF to mean
                        // a missing glyph.
                        if n != num_segs - 1 || !(start == 0xFFFF && end == 0xFFFF && delta == 1) {
                            return None;
                        }
                    }
                    last_start = start;
                    last_end = end;
                }
                Some(())
            }
            6 => {
                let length = usize::from(u16_at(t, table + 2)?);
                if length > avail || length < 10 {
                    return None;
                }
                let count = usize::from(u16_at(t, table + 8)?);
                (length >= 10 + count * 2).then_some(())
            }
            8 => {
                let length = u32_at(t, table + 4)? as usize;
                if length > avail || length < 8192 + 16 {
                    return None;
                }
                let groups = table + 12 + 8192 + 4;
                let num_groups = u32_at(t, groups - 4)? as usize;
                if num_groups > (self.limit - groups) / 12 {
                    return None;
                }
                self.validate_groups(t, groups, num_groups)
            }
            10 => {
                let length = u32_at(t, table + 4)? as usize;
                let count = u32_at(t, table + 16)? as usize;
                (length <= avail && length >= 20 && (length - 20) / 2 >= count).then_some(())
            }
            12 | 13 => {
                let length = u32_at(t, table + 4)? as usize;
                let num_groups = u32_at(t, table + 12)? as usize;
                if length > avail || length < 16 || (length - 16) / 12 < num_groups {
                    return None;
                }
                self.validate_groups(t, table + 16, num_groups)
            }
            14 => {
                let length = u32_at(t, table + 2)? as usize;
                let num_selectors = u32_at(t, table + 6)? as usize;
                if length > avail || length < 10 || (length - 10) / 11 < num_selectors {
                    return None;
                }
                let mut last_var_sel = 0u32;
                for n in 0..num_selectors {
                    let p = table + 10 + n * 11;
                    let var_sel = u24_at(t, p)?;
                    let def_off = u32_at(t, p + 3)? as usize;
                    let nondef_off = u32_at(t, p + 7)? as usize;
                    if def_off >= length || nondef_off >= length {
                        return None;
                    }
                    if var_sel < last_var_sel {
                        return None;
                    }
                    last_var_sel = var_sel + 1;
                    // The default table: ranges of characters.
                    if def_off != 0 {
                        let defp = table + def_off;
                        let num_ranges = u32_at(t, defp)? as usize;
                        if num_ranges > (self.limit - defp - 4) / 4 {
                            return None;
                        }
                        let mut last_base = 0u32;
                        for i in 0..num_ranges {
                            let base = u24_at(t, defp + 4 + i * 4)?;
                            let cnt = u32::from(u8_at(t, defp + 4 + i * 4 + 3)?);
                            if base + cnt >= 0x11_0000 || base < last_base {
                                return None;
                            }
                            last_base = base + cnt + 1;
                        }
                    }
                    // The other table: characters with their glyphs.
                    if nondef_off != 0 {
                        let ndp = table + nondef_off;
                        let num_mappings = u32_at(t, ndp)? as usize;
                        if num_mappings > (self.limit - ndp - 4) / 5 {
                            return None;
                        }
                        let mut last_uni = 0u32;
                        for i in 0..num_mappings {
                            let uni = u24_at(t, ndp + 4 + i * 5)?;
                            if uni >= 0x11_0000 || uni < last_uni {
                                return None;
                            }
                            last_uni = uni + 1;
                        }
                    }
                }
                Some(())
            }
            _ => None,
        }
    }

    /// Groups of formats 8, 12 and 13 must be in increasing order.
    fn validate_groups(&self, t: &[u8], groups: usize, num_groups: usize) -> Option<()> {
        let mut last = 0u32;
        for n in 0..num_groups {
            let start = u32_at(t, groups + n * 12)?;
            let end = u32_at(t, groups + n * 12 + 4)?;
            if start > end || (n > 0 && start <= last) {
                return None;
            }
            last = end;
        }
        Some(())
    }

    /// Where the groups of formats 8, 12 and 13 start, and how many.
    fn groups(&self, d: &[u8]) -> Option<(usize, usize)> {
        let at = if self.format == 8 { self.offset + 12 + 8192 } else { self.offset + 12 };
        Some((at + 4, u32_at(d, at)? as usize))
    }

    /// The glyph of a character in a segment of format 4.
    fn format4_segment(&self, d: &[u8], num_segs: usize, i: usize, code: u32) -> Option<u32> {
        let table = self.offset;
        let ends = table + 14;
        let starts = table + 16 + num_segs * 2;
        let deltas = starts + num_segs * 2;
        let offsets = deltas + num_segs * 2;
        let start = u32::from(u16_at(d, starts + i * 2)?);
        let end = u32::from(u16_at(d, ends + i * 2)?);
        if code < start || code > end {
            return None;
        }
        let mut delta = u32::from(u16_at(d, deltas + i * 2)?);
        let p = offsets + i * 2;
        let mut offset = usize::from(u16_at(d, p)?);
        // Some fonts have an incorrect last segment.
        if i + 1 >= num_segs && start == 0xFFFF && end == 0xFFFF && offset != 0 && p + offset + 2 > self.limit {
            delta = 1;
            offset = 0;
        }
        if offset == 0xFFFF {
            return Some(0);
        }
        if offset != 0 {
            let p = p + offset + (code - start) as usize * 2;
            if p + 2 > self.limit {
                return Some(0);
            }
            let gindex = u32::from(u16_at(d, p)?);
            Some(if gindex != 0 { (gindex + delta) & 0xFFFF } else { 0 })
        } else {
            Some((code + delta) & 0xFFFF)
        }
    }

    /// The first segment of format 4 that ends at or after a character.
    fn format4_search(&self, d: &[u8], num_segs: usize, code: u32) -> usize {
        let ends = self.offset + 14;
        let (mut min, mut max) = (0usize, num_segs);
        while min < max {
            let mid = (min + max) / 2;
            let end = u32::from(u16_at(d, ends + mid * 2).unwrap_or(0xFFFF));
            if end < code {
                min = mid + 1;
            } else {
                max = mid;
            }
        }
        min
    }

    fn format4_char_index(&self, d: &[u8], code: u32, num_glyphs: u32) -> u32 {
        if code >= 0x10000 {
            return 0;
        }
        let num_segs = usize::from(u16_at(d, self.offset + 6).unwrap_or(0)) / 2;
        if self.flags & (CMAP_UNSORTED | CMAP_OVERLAPPING) != 0 {
            // Overlapping segments: the first one that gives a glyph.
            for i in 0..num_segs {
                if let Some(gindex) = self.format4_segment(d, num_segs, i, code)
                    && gindex != 0
                    && gindex < num_glyphs
                {
                    return gindex;
                }
            }
            return 0;
        }
        let i = self.format4_search(d, num_segs, code);
        if i >= num_segs {
            return 0;
        }
        self.format4_segment(d, num_segs, i, code).unwrap_or(0)
    }

    /// The glyph of a character, 0 if it has none. `d` is the font.
    pub(crate) fn char_index(&self, d: &[u8], code: u32, num_glyphs: u32) -> u32 {
        let table = self.offset;
        let found = match self.format {
            0 => {
                if code < 256 {
                    u8_at(d, table + 6 + code as usize).map(u32::from)
                } else {
                    None
                }
            }
            2 => self.format2_char_index(d, code),
            4 => Some(self.format4_char_index(d, code, num_glyphs)),
            6 => (|| {
                let start = u32::from(u16_at(d, table + 6)?);
                let count = u32::from(u16_at(d, table + 8)?);
                let idx = code.checked_sub(start)?;
                if idx < count { u16_at(d, table + 10 + idx as usize * 2).map(u32::from) } else { None }
            })(),
            10 => (|| {
                let start = u32_at(d, table + 12)?;
                let count = u32_at(d, table + 16)?;
                let idx = code.checked_sub(start)?;
                if idx < count { u16_at(d, table + 20 + idx as usize * 2).map(u32::from) } else { None }
            })(),
            8 | 12 | 13 => (|| {
                let (groups, num_groups) = self.groups(d)?;
                let n = self.group_search(d, groups, num_groups, code);
                if n >= num_groups {
                    return None;
                }
                let start = u32_at(d, groups + n * 12)?;
                if code < start {
                    return None;
                }
                let start_id = u32_at(d, groups + n * 12 + 8)?;
                if self.format == 13 { Some(start_id) } else { start_id.checked_add(code - start) }
            })(),
            _ => None,
        };
        found.unwrap_or(0)
    }

    fn format2_char_index(&self, d: &[u8], code: u32) -> Option<u32> {
        if code >= 0x10000 {
            return None;
        }
        let table = self.offset;
        let char_lo = (code & 0xFF) as usize;
        let char_hi = (code >> 8) as usize;
        let keys = table + 6;
        let subs = table + 518;
        let sub = if char_hi == 0 {
            // An 8-bit character code: sub-header 0 is used. The byte must
            // not be the first one of a 16-bit code.
            if u16_at(d, keys + char_lo * 2)? != 0 {
                return None;
            }
            subs
        } else {
            // A 16-bit character code: the high byte must not be a valid
            // one-byte code.
            let key = usize::from(u16_at(d, keys + char_hi * 2)? & !7);
            if key == 0 {
                return None;
            }
            subs + key
        };
        let start = usize::from(u16_at(d, sub)?);
        let count = usize::from(u16_at(d, sub + 2)?);
        let delta = u32::from(u16_at(d, sub + 4)?);
        let offset = usize::from(u16_at(d, sub + 6)?);
        let idx = char_lo.checked_sub(start)?;
        if idx >= count || offset == 0 {
            return None;
        }
        let p = sub + 6 + offset + 2 * idx;
        if p + 2 > self.limit {
            return None;
        }
        let gindex = u32::from(u16_at(d, p)?);
        Some(if gindex != 0 { (gindex + delta) & 0xFFFF } else { 0 })
    }

    /// The first group that ends at or after a character.
    fn group_search(&self, d: &[u8], groups: usize, num_groups: usize, code: u32) -> usize {
        let (mut min, mut max) = (0usize, num_groups);
        while min < max {
            let mid = (min + max) / 2;
            let end = u32_at(d, groups + mid * 12 + 4).unwrap_or(u32::MAX);
            if end < code {
                min = mid + 1;
            } else {
                max = mid;
            }
        }
        min
    }

    /// The next character after `code` that has a glyph the font has, with
    /// its glyph; `None` at the end.
    pub(crate) fn char_next(&self, d: &[u8], code: u32, num_glyphs: u32) -> Option<(u32, u32)> {
        let table = self.offset;
        let mut code = code.checked_add(1)?;
        match self.format {
            0 => {
                while code < 256 {
                    let gindex = u32::from(u8_at(d, table + 6 + code as usize)?);
                    if gindex != 0 {
                        return Some((code, gindex));
                    }
                    code += 1;
                }
                None
            }
            2 => {
                while code < 0x10000 {
                    // Only the low bytes of a sub-header's range can have
                    // glyphs.
                    if let Some(gindex) = self.format2_char_index(d, code)
                        && gindex != 0
                    {
                        return Some((code, gindex));
                    }
                    code += 1;
                }
                None
            }
            4 => {
                let num_segs = usize::from(u16_at(d, table + 6)?) / 2;
                let starts = table + 16 + num_segs * 2;
                let sorted = self.flags & (CMAP_UNSORTED | CMAP_OVERLAPPING) == 0;
                while code < 0x10000 {
                    if sorted {
                        let i = self.format4_search(d, num_segs, code);
                        if i >= num_segs {
                            return None;
                        }
                        let start = u32::from(u16_at(d, starts + i * 2)?);
                        let end = u32::from(u16_at(d, table + 14 + i * 2)?);
                        if code < start {
                            code = start;
                        }
                        // The rest of the segment.
                        while code <= end {
                            let gindex = self.format4_segment(d, num_segs, i, code).unwrap_or(0);
                            if gindex != 0 {
                                return Some((code, gindex));
                            }
                            code += 1;
                        }
                    } else {
                        let gindex = self.format4_char_index(d, code, num_glyphs);
                        if gindex != 0 {
                            return Some((code, gindex));
                        }
                        code += 1;
                    }
                }
                None
            }
            6 | 10 => {
                let (start, count, glyphs) = if self.format == 6 {
                    (u32::from(u16_at(d, table + 6)?), u32::from(u16_at(d, table + 8)?), table + 10)
                } else {
                    (u32_at(d, table + 12)?, u32_at(d, table + 16)?, table + 20)
                };
                if self.format == 6 && code >= 0x10000 {
                    return None;
                }
                if code < start {
                    code = start;
                }
                let mut idx = code - start;
                while idx < count {
                    let gindex = u32::from(u16_at(d, glyphs + idx as usize * 2)?);
                    if gindex != 0 {
                        return Some((start.checked_add(idx)?, gindex));
                    }
                    idx += 1;
                }
                None
            }
            8 | 12 | 13 => {
                let (groups, num_groups) = self.groups(d)?;
                let first = self.group_search(d, groups, num_groups, code);
                for n in first..num_groups {
                    let start = u32_at(d, groups + n * 12)?;
                    let end = u32_at(d, groups + n * 12 + 4)?;
                    let start_id = u32_at(d, groups + n * 12 + 8)?;
                    if code < start {
                        code = start;
                    }
                    if code > end {
                        continue;
                    }
                    if self.format == 13 {
                        if start_id == 0 || start_id >= num_glyphs {
                            continue;
                        }
                        return Some((code, start_id));
                    }
                    // An invalid group is ignored.
                    let Some(mut gindex) = start_id.checked_add(code - start) else {
                        continue;
                    };
                    // Does the first element of the group point to
                    // `.notdef`?
                    if gindex == 0 {
                        if code == end {
                            continue;
                        }
                        code += 1;
                        gindex += 1;
                    }
                    // If the glyph is invalid, the rest of the group is
                    // invalid, too.
                    if gindex >= num_glyphs {
                        continue;
                    }
                    return Some((code, gindex));
                }
                None
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmap_of(format: u16, body: &[u8]) -> (Vec<u8>, CharMap) {
        let mut d = body.to_vec();
        let mut cmap = CharMap { platform_id: 3, encoding_id: 1, format, offset: 0, limit: d.len(), flags: 0 };
        assert!(cmap.validate(&d).is_some());
        d.extend_from_slice(&[0; 4]);
        (d, cmap)
    }

    fn enumerate(d: &[u8], cmap: &CharMap, num_glyphs: u32) -> Vec<(u32, u32)> {
        let mut out = Vec::new();
        let mut code = 0;
        if cmap.char_index(d, 0, num_glyphs) != 0 {
            out.push((0, cmap.char_index(d, 0, num_glyphs)));
        }
        while let Some((next, gid)) = cmap.char_next(d, code, num_glyphs) {
            out.push((next, gid));
            code = next;
            assert!(out.len() < 100_000);
        }
        out
    }

    fn be(words: &[u16]) -> Vec<u8> {
        words.iter().flat_map(|w| w.to_be_bytes()).collect()
    }

    #[test]
    fn format4() {
        // Segments: 0x41..0x43 by delta, 0x61..0x62 through the glyph
        // array, and the final 0xFFFF.
        let body = be(&[
            4, 44, 0, 6, 0, 0, 0, // header: format, length, language, segCountX2, ...
            0x43, 0x62, 0xFFFF, // ends
            0,      // pad
            0x41, 0x61, 0xFFFF, // starts
            0xFFC4, 0, 1, // deltas: 0x41 -> 5
            0, 4, 0, // range offsets: segment 1 -> 4 bytes on, the array
            9, 0, // glyph array: 0x61 -> 9, 0x62 -> none
        ]);
        let (d, cmap) = cmap_of(4, &body);
        assert_eq!(cmap.char_index(&d, 0x41, 100), 5);
        assert_eq!(cmap.char_index(&d, 0x43, 100), 7);
        assert_eq!(cmap.char_index(&d, 0x44, 100), 0);
        assert_eq!(cmap.char_index(&d, 0x61, 100), 9);
        assert_eq!(cmap.char_index(&d, 0x62, 100), 0);
        assert_eq!(cmap.char_index(&d, 0xFFFF, 100), 0);
        assert_eq!(cmap.char_index(&d, 0x10041, 100), 0);
        assert_eq!(enumerate(&d, &cmap, 100), vec![(0x41, 5), (0x42, 6), (0x43, 7), (0x61, 9)]);
    }

    #[test]
    fn format12_and_13() {
        let mut body = be(&[12, 0]);
        for v in [16 + 24u32, 0, 2, 0x20, 0x22, 0, 0x1F600, 0x1F601, 50] {
            body.extend_from_slice(&v.to_be_bytes());
        }
        let (d, cmap) = cmap_of(12, &body);
        assert_eq!(cmap.char_index(&d, 0x21, 60), 1);
        assert_eq!(cmap.char_index(&d, 0x1F601, 60), 51);
        assert_eq!(cmap.char_index(&d, 0x1F602, 60), 0);
        // The first character of the first group has glyph 0; glyph 51 is
        // beyond a font of 51 glyphs.
        assert_eq!(enumerate(&d, &cmap, 60), vec![(0x21, 1), (0x22, 2), (0x1F600, 50), (0x1F601, 51)]);
        assert_eq!(enumerate(&d, &cmap, 51), vec![(0x21, 1), (0x22, 2), (0x1F600, 50)]);

        let mut body = be(&[13, 0]);
        for v in [16 + 12u32, 0, 1, 0x100, 0x102, 7] {
            body.extend_from_slice(&v.to_be_bytes());
        }
        let (d, cmap) = cmap_of(13, &body);
        assert_eq!(enumerate(&d, &cmap, 10), vec![(0x100, 7), (0x101, 7), (0x102, 7)]);
        assert_eq!(cmap.char_index(&d, 0x103, 10), 0);
    }

    #[test]
    fn format0_and_6() {
        let mut body = be(&[0, 262, 0]);
        let mut glyphs = [0u8; 256];
        glyphs[65] = 3;
        glyphs[255] = 4;
        body.extend_from_slice(&glyphs);
        let (d, cmap) = cmap_of(0, &body);
        assert_eq!(enumerate(&d, &cmap, 10), vec![(65, 3), (255, 4)]);

        let body = be(&[6, 16, 0, 0x30, 3, 1, 0, 2]);
        let (d, cmap) = cmap_of(6, &body);
        assert_eq!(enumerate(&d, &cmap, 10), vec![(0x30, 1), (0x32, 2)]);
        assert_eq!(cmap.char_index(&d, 0x33, 10), 0);
    }

    #[test]
    fn broken_subtables_are_not_listed() {
        // Format 12 with groups out of order.
        let mut body = be(&[12, 0]);
        for v in [16 + 24u32, 0, 2, 0x30, 0x32, 1, 0x20, 0x22, 5] {
            body.extend_from_slice(&v.to_be_bytes());
        }
        let mut cmap = CharMap { platform_id: 3, encoding_id: 10, format: 12, offset: 0, limit: body.len(), flags: 0 };
        assert!(cmap.validate(&body).is_none());
        // Format 4 that is too short for its segments.
        let body = be(&[4, 16, 0, 8, 0, 0, 0, 0]);
        let mut cmap = CharMap { platform_id: 3, encoding_id: 1, format: 4, offset: 0, limit: body.len(), flags: 0 };
        assert!(cmap.validate(&body).is_none());
        // An unknown format.
        let mut cmap = CharMap { platform_id: 3, encoding_id: 1, format: 99, offset: 0, limit: body.len(), flags: 0 };
        assert!(cmap.validate(&body).is_none());
    }

    #[test]
    fn not_sfnt() {
        assert!(Sfnt::parse(b"", 0).is_none());
        assert!(Sfnt::parse(b"wOFF\0\x01\0\0", 0).is_none());
        assert!(Sfnt::parse(&[0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0], 0).is_none());
        assert!(Sfnt::parse(b"ttcf\0\x01\0\0\0\0\0\x05", 0).is_none());
    }
}
