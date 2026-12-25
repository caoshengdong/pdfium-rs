// Copyright 2019 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! What the tests share: the fonts PDFium embeds, and a dump of everything
//! PDFium asks of a face, in the format of the reference program that asks
//! FreeType the same (`tests/data/ftdump.c`).

#![allow(dead_code)]

use std::fmt::Write;

use face::{Face, FontEncoding, Glyph, Outline, OutlineSink, PointTag, Vector};

/// The glyph list of PDFium, as the `fontdata` crate ports it.
pub fn unicode_from_name(name: &[u8]) -> u32 {
    fontdata::fxft_unicode_from_adobe_name(name)
}

pub fn open(data: &'static [u8]) -> Option<Face> {
    Face::new(data, 0, unicode_from_name)
}

/// The 16 fonts PDFium embeds, by the names of their files.
pub fn embedded_fonts() -> Vec<(&'static str, &'static [u8])> {
    vec![
        ("FoxitDingbats.cff", &fontdata::chromefontdata::FOXIT_DINGBATS_FONT_DATA[..]),
        ("FoxitFixed.cff", &fontdata::chromefontdata::FOXIT_FIXED_FONT_DATA[..]),
        ("FoxitFixedBold.cff", &fontdata::chromefontdata::FOXIT_FIXED_BOLD_FONT_DATA[..]),
        ("FoxitFixedBoldItalic.cff", &fontdata::chromefontdata::FOXIT_FIXED_BOLD_ITALIC_FONT_DATA[..]),
        ("FoxitFixedItalic.cff", &fontdata::chromefontdata::FOXIT_FIXED_ITALIC_FONT_DATA[..]),
        ("FoxitSans.cff", &fontdata::chromefontdata::FOXIT_SANS_FONT_DATA[..]),
        ("FoxitSansBold.cff", &fontdata::chromefontdata::FOXIT_SANS_BOLD_FONT_DATA[..]),
        ("FoxitSansBoldItalic.cff", &fontdata::chromefontdata::FOXIT_SANS_BOLD_ITALIC_FONT_DATA[..]),
        ("FoxitSansItalic.cff", &fontdata::chromefontdata::FOXIT_SANS_ITALIC_FONT_DATA[..]),
        ("FoxitSansMM.pfb", &fontdata::chromefontdata::FOXIT_SANS_MM_FONT_DATA[..]),
        ("FoxitSerif.cff", &fontdata::chromefontdata::FOXIT_SERIF_FONT_DATA[..]),
        ("FoxitSerifBold.cff", &fontdata::chromefontdata::FOXIT_SERIF_BOLD_FONT_DATA[..]),
        ("FoxitSerifBoldItalic.cff", &fontdata::chromefontdata::FOXIT_SERIF_BOLD_ITALIC_FONT_DATA[..]),
        ("FoxitSerifItalic.cff", &fontdata::chromefontdata::FOXIT_SERIF_ITALIC_FONT_DATA[..]),
        ("FoxitSerifMM.pfb", &fontdata::chromefontdata::FOXIT_SERIF_MM_FONT_DATA[..]),
        ("FoxitSymbol.cff", &fontdata::chromefontdata::FOXIT_SYMBOL_FONT_DATA[..]),
    ]
}

const FNV_OFFSET: u32 = 2166136261;

pub fn fnv_step(mut h: u32, s: &[u8]) -> u32 {
    for &b in s {
        h ^= u32::from(b);
        h = h.wrapping_mul(16777619);
    }
    h
}

pub fn fnv(s: &[u8]) -> u32 {
    fnv_step(FNV_OFFSET, s)
}

fn lossy(s: Option<&[u8]>) -> String {
    match s {
        Some(s) => String::from_utf8_lossy(s).into_owned(),
        None => "(null)".to_string(),
    }
}

/// `outline_text` of the reference program.
fn outline_text(o: &Outline, b: &mut String) {
    let _ = write!(b, "nc={} np={} |", o.contours.len(), o.points.len());
    for (i, end) in o.contours.iter().enumerate() {
        let _ = write!(b, "{}{}", if i > 0 { " " } else { "" }, end);
    }
    b.push('|');
    for (i, (p, t)) in o.points.iter().zip(&o.tags).enumerate() {
        let c = match t {
            PointTag::On => 'o',
            PointTag::Conic => 'q',
            PointTag::Cubic => 'c',
        };
        let _ = write!(b, "{}{}{},{}", if i > 0 { " " } else { "" }, c, p.x, p.y);
    }
}

struct TextSink(String);

impl OutlineSink for TextSink {
    fn move_to(&mut self, to: Vector) {
        let _ = write!(self.0, " M{},{}", to.x, to.y);
    }
    fn line_to(&mut self, to: Vector) {
        let _ = write!(self.0, " L{},{}", to.x, to.y);
    }
    fn conic_to(&mut self, control: Vector, to: Vector) {
        let _ = write!(self.0, " Q{},{} {},{}", control.x, control.y, to.x, to.y);
    }
    fn cubic_to(&mut self, control1: Vector, control2: Vector, to: Vector) {
        let _ = write!(self.0, " C{},{} {},{} {},{}", control1.x, control1.y, control2.x, control2.y, to.x, to.y);
    }
}

/// `glyph_text`: the metrics and the outline of a glyph loaded without
/// scaling, and its decomposition.
pub fn glyph_text(glyph: Option<&Glyph>) -> (String, String) {
    let Some(glyph) = glyph else {
        return ("err".to_string(), String::new());
    };
    let m = &glyph.metrics;
    let mut b =
        format!("adv={} bx={} by={} w={} h={} ", m.hori_advance, m.hori_bearing_x, m.hori_bearing_y, m.width, m.height);
    outline_text(&glyph.outline, &mut b);
    let mut sink = TextSink("|".to_string());
    if glyph.outline.decompose(&mut sink).is_err() {
        sink.0.push_str(" !err");
    }
    (b, sink.0)
}

fn glyph_section(face: &Face, out: &mut String, tag: &str, detail_mod: u32, verbose: bool) {
    let n = face.get_glyph_count().max(0) as u32;
    let mut stride = 1;
    if !verbose && n > 1200 {
        stride = n.div_ceil(1200);
    }
    let mut all = FNV_OFFSET;
    let mut allm = FNV_OFFSET;
    let mut errs = 0;
    for gid in 0..n {
        let glyph = face.load_glyph(gid);
        let (b, d) = glyph_text(glyph.as_ref());
        if b == "err" {
            errs += 1;
        }
        let h = fnv_step(fnv(b.as_bytes()), d.as_bytes());
        all = fnv_step(all, format!("{h:08x}").as_bytes());
        // The metrics only: the text up to " nc=".
        let cut = b.find(" nc=").unwrap_or(b.len());
        let hm = fnv(&b.as_bytes()[..cut]);
        allm = fnv_step(allm, format!("{hm:08x}").as_bytes());
        if gid % stride == 0 {
            let _ = writeln!(out, "{tag} {gid} {hm:08x} {h:08x}");
        }
        if verbose && detail_mod > 0 && gid % detail_mod == 0 {
            let _ = writeln!(out, "{tag}d {gid} {b}");
        }
    }
    let _ = writeln!(out, "{tag}_all count={n} errs={errs} metrics={allm:08x} full={all:08x}");
}

fn encoding_tag(encoding: FontEncoding) -> &'static str {
    match encoding {
        FontEncoding::Unicode => "unic",
        FontEncoding::Symbol => "symb",
        FontEncoding::AppleRoman => "armn",
        FontEncoding::AdobeStandard => "ADOB",
        FontEncoding::AdobeExpert => "ADBE",
        FontEncoding::AdobeCustom => "ADBC",
        FontEncoding::Latin1 => "lat1",
        FontEncoding::Sjis => "sjis",
        FontEncoding::Gb2312 => "gb??",
        FontEncoding::Big5 => "big5",
        FontEncoding::Wansung => "wans",
        FontEncoding::Johab => "joha",
        FontEncoding::OldLatin2 => "lat2",
        FontEncoding::None => "none",
    }
}

fn styled_section(face: &Face, out: &mut String, skew: i32, level: i64, vertical: bool, verbose: bool) {
    let n = face.get_glyph_count().max(0) as u32;
    let mut stride = 1;
    if !verbose && n > 300 {
        stride = n.div_ceil(300);
    }
    if verbose && n > 2000 {
        stride = n.div_ceil(2000);
    }
    let _ = writeln!(out, "styled skew={skew} level={level} vertical={}", u8::from(vertical));
    let mut all = FNV_OFFSET;
    let mut cnt = 0;
    let mut gid = 0;
    while gid < n {
        let mut b = String::new();
        match face.load_glyph_outline(gid, skew, vertical, level) {
            Some(outline) => outline_text(&outline, &mut b),
            None => b.push_str("err"),
        }
        let h = fnv(b.as_bytes());
        all = fnv_step(all, format!("{h:08x}").as_bytes());
        cnt += 1;
        let _ = writeln!(out, "s {gid} {h:08x}");
        if verbose && (gid / stride) % 16 == 0 {
            let _ = writeln!(out, "sd {gid} {b}");
        }
        gid += stride;
    }
    let _ = writeln!(out, "styled_all count={cnt} full={all:08x}");
}

/// Everything PDFium asks of a face, as text: line for line what the
/// reference program prints for FreeType.
pub fn dump(label: &str, data: impl Into<face::FaceData> + Clone, index: u32, verbose: bool) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "FONT {label} index={index}");
    let Some(mut face) = Face::new(data.clone(), index, unicode_from_name) else {
        out.push_str("open fail\n");
        return out;
    };
    out.push_str("open ok\n");
    let _ = writeln!(out, "faces {}", face.get_num_faces());
    let _ = writeln!(out, "format {}", face.font_format().as_str());
    let _ = writeln!(
        out,
        "flags scalable={} sfnt={} fixed={} names={} tricky={} mm={} cid={} bold={} italic={}",
        u8::from(face.is_scalable()),
        u8::from(face.is_tt_ot()),
        u8::from(face.is_fixed_width()),
        u8::from(face.has_glyph_names()),
        u8::from(face.is_tricky()),
        u8::from(face.has_multiple_masters()),
        u8::from(face.is_cid_keyed()),
        u8::from(face.is_bold()),
        u8::from(face.is_italic())
    );
    let _ = writeln!(out, "family {}", lossy(face.family_name()));
    let _ = writeln!(out, "style {}", lossy(face.style_name()));
    let _ = writeln!(out, "psname {}", lossy(face.postscript_name()));
    let _ = writeln!(
        out,
        "metrics upem={} asc={} desc={} height={} ul_pos={} ul_thick={}",
        face.get_units_per_em(),
        face.get_ascender(),
        face.get_descender(),
        face.get_height(),
        face.get_underline_position(),
        face.get_underline_thickness()
    );
    let bbox = face.get_bbox();
    let _ = writeln!(out, "bbox {} {} {} {}", bbox.left, bbox.top, bbox.right, bbox.bottom);
    let _ = writeln!(out, "glyphs {}", face.get_glyph_count());
    match face.get_os2() {
        None => out.push_str("os2 none\n"),
        Some(os2) => {
            let _ = write!(
                out,
                "os2 version={} weight={} fstype={} fssel={} panose=",
                os2.version, os2.us_weight_class, os2.fs_type, os2.fs_selection
            );
            for b in os2.panose {
                let _ = write!(out, "{b:02x}");
            }
            let u = os2.ul_unicode_range;
            let c = os2.ul_code_page_range;
            let _ = writeln!(out, " ur={:08x},{:08x},{:08x},{:08x} cpr={:08x},{:08x}", u[0], u[1], u[2], u[3], c[0], c[1]);
        }
    }
    let _ = writeln!(out, "fstype {}", face.get_fs_type_flags());
    for t in
        ["head", "hhea", "maxp", "OS/2", "name", "cmap", "post", "GSUB", "hmtx", "loca", "glyf", "CFF ", "CFF2", "kern", "zzzz"]
    {
        let b = t.as_bytes();
        match face.get_sfnt_table(u32::from_be_bytes([b[0], b[1], b[2], b[3]])) {
            Some(table) if !table.is_empty() => {
                let _ = writeln!(out, "table {t} {} {:08x}", table.len(), fnv(table));
            }
            _ => {
                let _ = writeln!(out, "table {t} none");
            }
        }
    }

    // Character maps.
    let count = face.get_char_map_count();
    let cur = face.get_current_char_map().map_or(-1, |i| i as i64);
    let _ = writeln!(out, "charmaps {count} current={cur}");
    for i in 0..count {
        let _ = writeln!(
            out,
            "charmap {i} pid={} eid={} enc={}",
            face.get_char_map_platform_id_by_index(i),
            face.get_char_map_encoding_id_by_index(i),
            encoding_tag(face.get_char_map_encoding_by_index(i))
        );
    }
    let orig = face.get_current_char_map();
    for encoding in [
        FontEncoding::Unicode,
        FontEncoding::Symbol,
        FontEncoding::AppleRoman,
        FontEncoding::AdobeStandard,
        FontEncoding::AdobeExpert,
        FontEncoding::AdobeCustom,
        FontEncoding::Latin1,
        FontEncoding::Sjis,
        FontEncoding::Gb2312,
        FontEncoding::Big5,
        FontEncoding::Wansung,
        FontEncoding::Johab,
        FontEncoding::OldLatin2,
        FontEncoding::None,
    ] {
        // Each test starts from the state the previous one left.
        let ok = face.select_char_map(encoding);
        let idx = face.get_current_char_map().map_or(-1, |i| i as i64);
        let _ = writeln!(out, "select {} {} now={idx}", encoding_tag(encoding), if ok { "ok" } else { "fail" });
    }
    for i in 0..count {
        if !face.set_char_map(Some(i)) {
            let _ = writeln!(out, "cmap {i} set=fail");
            continue;
        }
        let _ = writeln!(out, "cmap {i} set=ok");
        let mut h = FNV_OFFSET;
        let mut tmp = String::new();
        for c in 0..0x30000u32 {
            tmp.clear();
            let _ = write!(tmp, "{},", face.get_char_index(c));
            h = fnv_step(h, tmp.as_bytes());
        }
        let _ = writeln!(out, "lookup {h:08x}");
        if verbose {
            for c in 0..0x180u32 {
                let g = face.get_char_index(c);
                if g != 0 {
                    let _ = writeln!(out, "l {c} {g}");
                }
            }
        }
        let mut h = FNV_OFFSET;
        let mut n = 0u64;
        let (mut code, mut gid) = face.get_first_char();
        let _ = writeln!(out, "first {code} {gid}");
        while gid != 0 {
            tmp.clear();
            let _ = write!(tmp, "{code}:{gid},");
            h = fnv_step(h, tmp.as_bytes());
            n += 1;
            if verbose && n <= 400 {
                let _ = writeln!(out, "e {code} {gid}");
            }
            (code, gid) = face.get_next_char(code);
        }
        let _ = writeln!(out, "enum {n} {h:08x}");
    }
    if orig.is_some() {
        face.set_char_map(orig);
    }

    // Glyph names.
    let glyphs = face.get_glyph_count().max(0) as u32;
    if face.has_glyph_names() {
        let mut h = FNV_OFFSET;
        let stride = if !verbose && glyphs > 300 { glyphs.div_ceil(300) } else { 1 };
        for g in 0..glyphs {
            let name = face.glyph_name(g);
            // The reference program reads names into 256 bytes.
            let text: &[u8] = match name {
                Some(n) => &n[..n.len().min(255)],
                None => b"<err>",
            };
            h = fnv_step(h, text);
            h = fnv_step(h, b"\n");
            if verbose {
                let _ = writeln!(out, "n {g} {}", String::from_utf8_lossy(text));
            }
            if g % stride == 0 && name.is_some() && !text.is_empty() {
                let _ = writeln!(out, "ni {} {}", String::from_utf8_lossy(text), face.get_name_index(text));
            }
        }
        let _ = writeln!(out, "names {glyphs} {h:08x}");
    } else {
        out.push_str("names none\n");
    }
    for probe in [".notdef", "space", "A", "a", "Aacute", "uni0041", "nonexistent.glyph", "a1", "alpha", ""] {
        let _ = writeln!(out, "nprobe [{probe}] {}", face.get_name_index(probe.as_bytes()));
    }

    // Glyphs.
    glyph_section(&face, &mut out, "g", 1, verbose);

    // Multiple masters (Type 1 only).
    match face.get_mm_var().filter(|_| !face.is_tt_ot()) {
        Some(mm) => {
            let _ = writeln!(out, "mm axes={} designs={}", mm.axis.len(), mm.num_designs);
            for (i, axis) in mm.axis.iter().enumerate() {
                let _ = writeln!(
                    out,
                    "axis {i} {} min={} def={} max={}",
                    String::from_utf8_lossy(axis.name.as_bytes()),
                    axis.minimum,
                    axis.def,
                    axis.maximum
                );
            }
            for set in
                [[50, 50], [1450, 1450], [400, 500], [700, 600], [900, 300], [250, 1000], [0, 0], [2000, 3000], [400, 0], [123, 777]]
            {
                let ok = face.set_mm_design_coordinates(&set);
                let _ = writeln!(out, "mmset {} {} {}", set[0], set[1], if ok { "ok" } else { "fail" });
                glyph_section(&face, &mut out, "m", 16, verbose);
            }
            // PDFium's CFX_Face::AdjustVariationParams, step by step.
            let axis_def = |i: usize| mm.axis.get(i).map_or(0, |a| a.def / 65536);
            for [gid, dest_width, weight] in [
                [36, 0, 0],
                [36, 0, 400],
                [36, 500, 400],
                [36, 722, 700],
                [68, 300, 900],
                [68, 1200, 300],
                [3, 250, 0],
                [90, 2000, 500],
                [1, 10, 100],
                [50, 600, 1900],
            ] {
                let mut coords = [if weight == 0 { axis_def(0) } else { weight }, 0];
                let mut early = 0;
                if dest_width == 0 {
                    coords[1] = axis_def(1);
                } else {
                    let min_param = mm.axis[1].minimum / 65536;
                    let max_param = mm.axis[1].maximum / 65536;
                    let upem = i64::from(face.get_units_per_em());
                    let mut width_at = |param: i64| {
                        coords[1] = param;
                        face.set_mm_design_coordinates(&coords);
                        face.load_glyph(gid as u32).map_or(0, |g| g.metrics.hori_advance) * 1000 / upem
                    };
                    let min_width = width_at(min_param);
                    let max_width = width_at(max_param);
                    if max_width == min_width {
                        early = 1;
                    } else {
                        coords[1] = min_param + (max_param - min_param) * (dest_width - min_width) / (max_width - min_width);
                    }
                }
                if early == 0 {
                    face.set_mm_design_coordinates(&coords);
                }
                let by_hand = face.get_mm_weight_vector();
                let (b, _) = glyph_text(face.load_glyph(gid as u32).as_ref());
                let _ = writeln!(
                    out,
                    "adjust gid={gid} dest_width={dest_width} weight={weight} early={early} coords={},{} {b}",
                    coords[0], coords[1]
                );
                // The method of the face must come to the same design.
                face.adjust_variation_params(gid as u32, dest_width as i32, weight as i32);
                assert_eq!(face.get_mm_weight_vector(), by_hand, "adjust_variation_params {gid} {dest_width} {weight}");
            }
            // Back to the font's own weight vector.
            face = Face::new(data, index, unicode_from_name).expect("the font opened before");
        }
        None => out.push_str("mm none\n"),
    }

    // What CFX_Face::LoadGlyphPath does before it walks the outline.
    styled_section(&face, &mut out, 0, 0, false, verbose);
    styled_section(&face, &mut out, 0, 70, false, verbose);
    styled_section(&face, &mut out, -21, 106, false, verbose);
    styled_section(&face, &mut out, -58, 14, true, verbose);
    styled_section(&face, &mut out, 0, 7, false, verbose);
    out
}

/// Compares a dump with the reference, line by line. Gives the number of
/// lines that agree, the number of lines of the reference, and the first
/// lines that differ.
pub fn compare(ours: &str, reference: &str) -> (usize, usize, Vec<String>) {
    let ours: Vec<&str> = ours.lines().collect();
    let reference: Vec<&str> = reference.lines().collect();
    let mut same = 0;
    let mut diffs = Vec::new();
    for (i, r) in reference.iter().enumerate() {
        match ours.get(i) {
            Some(o) if o == r => same += 1,
            other => {
                if diffs.len() < 12 {
                    let cut = |s: &str| s.chars().take(300).collect::<String>();
                    diffs.push(format!(
                        "line {}:\n  freetype: {}\n  face:     {}",
                        i + 1,
                        cut(r),
                        cut(other.copied().unwrap_or("<missing>"))
                    ));
                }
            }
        }
    }
    if ours.len() > reference.len() && diffs.len() < 12 {
        diffs.push(format!("{} lines more than the reference", ours.len() - reference.len()));
    }
    (same, reference.len(), diffs)
}

/// The dump without the lines for single glyphs and names: what is kept of
/// the fonts that are not in this repository. The checksums over all
/// glyphs stay.
pub fn compact(dump: &str) -> String {
    let mut out = String::new();
    for line in dump.lines() {
        if !(line.starts_with("g ") || line.starts_with("s ") || line.starts_with("ni ")) {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

// ---- Fonts made here ------------------------------------------------------
//
// The fonts PDFium embeds are CFF and Type 1 fonts without an sfnt around
// them. These small sfnt fonts are made by the tests, so that TrueType
// outlines, the tables of an sfnt, OpenType with CFF outlines and
// collections are tested where there are no system fonts to read.

fn be16(v: &mut Vec<u8>, x: i32) {
    v.extend_from_slice(&(x as u16).to_be_bytes());
}

fn be32(v: &mut Vec<u8>, x: u32) {
    v.extend_from_slice(&x.to_be_bytes());
}

type Tables = Vec<(&'static [u8; 4], Vec<u8>)>;

/// Lays fonts out in a file: one font as an sfnt, several as a collection.
fn layout(version: u32, fonts: &[Tables]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut directory_at = Vec::new();
    let mut pos = 0;
    if fonts.len() > 1 {
        pos = 12 + 4 * fonts.len();
    }
    for tables in fonts {
        directory_at.push(pos);
        pos += 12 + 16 * tables.len();
    }
    if fonts.len() > 1 {
        out.extend_from_slice(b"ttcf");
        be32(&mut out, 0x0001_0000);
        be32(&mut out, fonts.len() as u32);
        for at in &directory_at {
            be32(&mut out, *at as u32);
        }
    }
    let mut data = Vec::new();
    for tables in fonts {
        let mut sorted: Vec<&(&[u8; 4], Vec<u8>)> = tables.iter().collect();
        sorted.sort_by_key(|t| *t.0);
        be32(&mut out, version);
        let n = sorted.len() as i32;
        let entry_selector = (n as u32).ilog2() as i32;
        be16(&mut out, n);
        be16(&mut out, 16 << entry_selector);
        be16(&mut out, entry_selector);
        be16(&mut out, n * 16 - (16 << entry_selector));
        for (tag, table) in sorted {
            out.extend_from_slice(*tag);
            let mut sum = 0u32;
            for chunk in table.chunks(4) {
                let mut word = [0u8; 4];
                word[..chunk.len()].copy_from_slice(chunk);
                sum = sum.wrapping_add(u32::from_be_bytes(word));
            }
            be32(&mut out, sum);
            be32(&mut out, (pos + data.len()) as u32);
            be32(&mut out, table.len() as u32);
            data.extend_from_slice(table);
            while data.len() % 4 != 0 {
                data.push(0);
            }
        }
    }
    out.extend_from_slice(&data);
    out
}

fn head_table(bbox: [i32; 4], mac_style: i32, loca_format: i32) -> Vec<u8> {
    let mut t = Vec::new();
    be32(&mut t, 0x0001_0000);
    be32(&mut t, 0x0001_8000);
    be32(&mut t, 0);
    be32(&mut t, 0x5F0F_3CF5);
    be16(&mut t, 0x000B);
    be16(&mut t, 1000);
    t.extend_from_slice(&[0; 16]);
    for v in bbox {
        be16(&mut t, v);
    }
    be16(&mut t, mac_style);
    be16(&mut t, 8);
    be16(&mut t, 2);
    be16(&mut t, loca_format);
    be16(&mut t, 0);
    t
}

fn hhea_table(ascender: i32, descender: i32, line_gap: i32, number_of_h_metrics: i32) -> Vec<u8> {
    let mut t = Vec::new();
    be32(&mut t, 0x0001_0000);
    for v in [ascender, descender, line_gap, 900, 0, 0, 900, 1, 0, 0, 0, 0, 0, 0, 0, number_of_h_metrics] {
        be16(&mut t, v);
    }
    t
}

fn os2_table(fs_type: i32, fs_selection: i32, weight: i32) -> Vec<u8> {
    let mut t = Vec::new();
    for v in [1, 520, weight, 5, fs_type] {
        be16(&mut t, v);
    }
    for v in [650, 600, 0, 75, 650, 600, 0, 350, 50, 250, 0x0805] {
        be16(&mut t, v);
    }
    t.extend_from_slice(&[2, 11, 6, 4, 2, 2, 2, 2, 2, 4]);
    for v in [0x8000_00AFu32, 0x1000_204A, 0x0000_0008, 0x0000_0001] {
        be32(&mut t, v);
    }
    t.extend_from_slice(b"TEST");
    for v in [fs_selection, 0x41, 0x43, 750, -250, 100, 900, 300] {
        be16(&mut t, v);
    }
    be32(&mut t, 0x2000_0093);
    be32(&mut t, 0x8000_0000);
    assert_eq!(t.len(), 86);
    t
}

fn name_table(family: &str, style: &str, ps_name: &str) -> Vec<u8> {
    let mut strings = Vec::new();
    let mut records = Vec::new();
    for (id, s) in [(1, family), (2, style), (6, ps_name)] {
        let offset = strings.len();
        for unit in s.encode_utf16() {
            strings.extend_from_slice(&unit.to_be_bytes());
        }
        for v in [3, 1, 0x409, id, (strings.len() - offset) as i32, offset as i32] {
            be16(&mut records, v);
        }
    }
    let mut t = Vec::new();
    be16(&mut t, 0);
    be16(&mut t, 3);
    be16(&mut t, 6 + records.len() as i32);
    t.extend_from_slice(&records);
    t.extend_from_slice(&strings);
    t
}

/// A `cmap` with a Macintosh table (format 0) and a Windows Unicode table
/// (format 4), both sending `first_code..=last_code` to glyphs from
/// `first_glyph` on.
fn cmap_table(first_code: i32, last_code: i32, first_glyph: i32) -> Vec<u8> {
    let mut mac = Vec::new();
    be16(&mut mac, 0);
    be16(&mut mac, 262);
    be16(&mut mac, 0);
    for code in 0..256 {
        mac.push(if (first_code..=last_code).contains(&code) { (first_glyph + code - first_code) as u8 } else { 0 });
    }
    let mut win = Vec::new();
    for v in [4, 32, 0, 4, 4, 1, 0, last_code, 0xFFFF, 0, first_code, 0xFFFF, first_glyph - first_code, 1, 0, 0] {
        be16(&mut win, v);
    }
    let mut t = Vec::new();
    be16(&mut t, 0);
    be16(&mut t, 2);
    be16(&mut t, 1);
    be16(&mut t, 0);
    be32(&mut t, 20);
    be16(&mut t, 3);
    be16(&mut t, 1);
    be32(&mut t, 20 + mac.len() as u32);
    t.extend_from_slice(&mac);
    t.extend_from_slice(&win);
    t
}

fn post_header(format: u32, is_fixed_pitch: u32) -> Vec<u8> {
    let mut t = Vec::new();
    be32(&mut t, format);
    be32(&mut t, 0);
    be16(&mut t, -75);
    be16(&mut t, 50);
    be32(&mut t, is_fixed_pitch);
    t.extend_from_slice(&[0; 16]);
    t
}

/// A simple glyph: contours of points `(x, y, on the curve)`.
fn simple_glyph(contours: &[&[(i32, i32, bool)]]) -> Vec<u8> {
    hinted_glyph(contours, &[])
}

fn hinted_glyph(contours: &[&[(i32, i32, bool)]], instructions: &[u8]) -> Vec<u8> {
    let points: Vec<(i32, i32, bool)> = contours.iter().flat_map(|c| c.iter().copied()).collect();
    let mut t = Vec::new();
    be16(&mut t, contours.len() as i32);
    for v in [
        points.iter().map(|p| p.0).min().unwrap_or(0),
        points.iter().map(|p| p.1).min().unwrap_or(0),
        points.iter().map(|p| p.0).max().unwrap_or(0),
        points.iter().map(|p| p.1).max().unwrap_or(0),
    ] {
        be16(&mut t, v);
    }
    let mut end = -1;
    for c in contours {
        end += c.len() as i32;
        be16(&mut t, end);
    }
    be16(&mut t, instructions.len() as i32);
    t.extend_from_slice(instructions);
    for p in &points {
        t.push(u8::from(p.2));
    }
    let mut last = 0;
    for p in &points {
        be16(&mut t, p.0 - last);
        last = p.0;
    }
    last = 0;
    for p in &points {
        be16(&mut t, p.1 - last);
        last = p.1;
    }
    if t.len() % 2 != 0 {
        t.push(0);
    }
    t
}

/// The tables of a TrueType font of five glyphs: `.notdef` (empty), a
/// square ("A"), a shape with curves in two contours ("B"), a composite of
/// both ("comp.alt") and a composite of the composite ("C").
fn truetype_tables(family: &str, bold: bool) -> Tables {
    let square: &[(i32, i32, bool)] = &[(100, 0, true), (100, 700, true), (500, 700, true), (500, 0, true)];
    let curves: [&[(i32, i32, bool)]; 2] = [
        // Starts with a control point; two control points in a row.
        &[(0, 300, false), (0, 600, false), (300, 600, true), (420, 600, false), (420, 300, true), (420, 0, false)],
        // Only control points.
        &[(150, 200, false), (150, 400, false), (300, 400, false), (300, 200, false)],
    ];
    let mut composite = Vec::new();
    be16(&mut composite, -1);
    for v in [100, -100, 730, 700] {
        be16(&mut composite, v);
    }
    // The square as it is, with its metrics; the curves at half size.
    for v in [0x0001 | 0x0002 | 0x0020 | 0x0200, 1, 0, 0] {
        be16(&mut composite, v);
    }
    for v in [0x0001 | 0x0002 | 0x0004 | 0x0008, 2, 520, -100, 0x2000] {
        be16(&mut composite, v);
    }
    let mut nested = Vec::new();
    be16(&mut nested, -1);
    for v in [-200, -100, 730, 1050] {
        be16(&mut nested, v);
    }
    // The composite, and the square turned and sheared by a 2x2 matrix,
    // placed with bytes.
    for v in [0x0001 | 0x0002 | 0x0020, 3, 0, 0] {
        be16(&mut nested, v);
    }
    be16(&mut nested, 0x0002 | 0x0080);
    be16(&mut nested, 1);
    nested.extend_from_slice(&[(-100i8) as u8, 50]);
    for v in [0, 0x4000, -0x2000, 0x1000] {
        be16(&mut nested, v);
    }

    let glyphs = [Vec::new(), simple_glyph(&[square]), simple_glyph(&curves), composite, nested];
    let mut glyf = Vec::new();
    let mut loca = Vec::new();
    for g in &glyphs {
        be16(&mut loca, (glyf.len() / 2) as i32);
        glyf.extend_from_slice(g);
    }
    be16(&mut loca, (glyf.len() / 2) as i32);

    let mut maxp = Vec::new();
    be32(&mut maxp, 0x0001_0000);
    for v in [glyphs.len() as i32, 10, 2, 18, 4, 1, 0, 0, 0, 0, 0, 0, 3, 2] {
        be16(&mut maxp, v);
    }
    let mut hmtx = Vec::new();
    for (advance, lsb) in [(500, 0), (600, 100), (520, 0), (900, 100)] {
        be16(&mut hmtx, advance);
        be16(&mut hmtx, lsb);
    }
    // The last glyph has the advance of the one before, and its own side
    // bearing.
    be16(&mut hmtx, -150);

    let mut post = post_header(0x0002_0000, 0);
    be16(&mut post, glyphs.len() as i32);
    for v in [0, 36, 37, 258, 38] {
        be16(&mut post, v);
    }
    post.push(8);
    post.extend_from_slice(b"comp.alt");

    let style = if bold { "Bold" } else { "Regular" };
    vec![
        (b"head", head_table([-200, -100, 730, 1050], i32::from(bold), 0)),
        (b"hhea", hhea_table(800, -200, 90, 4)),
        (b"maxp", maxp),
        (b"hmtx", hmtx),
        (b"loca", loca),
        (b"glyf", glyf),
        (b"cmap", cmap_table(0x41, 0x43, 1)),
        (b"post", post),
        (b"name", name_table(family, style, &format!("{}-{style}", family.replace(' ', "")))),
        (b"OS/2", os2_table(8, if bold { 0x20 } else { 0x40 }, if bold { 700 } else { 400 })),
    ]
}

/// A TrueType font made by hand.
pub fn synthetic_truetype() -> Vec<u8> {
    layout(0x0001_0000, &[truetype_tables("Face Test", false)])
}

/// A collection of two TrueType fonts made by hand.
pub fn synthetic_collection() -> Vec<u8> {
    layout(0x0001_0000, &[truetype_tables("Face Test", false), truetype_tables("Face Test Two", true)])
}

/// An OpenType font made by hand around the CFF font PDFium embeds for
/// Times-Italic. Its `hmtx` table has other advances than the CFF font,
/// and its `cmap` sends A to Z to glyphs 10 to 35.
pub fn synthetic_opentype() -> Vec<u8> {
    let cff = &fontdata::chromefontdata::FOXIT_SERIF_ITALIC_FONT_DATA[..];
    let glyphs = open(cff).expect("the embedded font opens").get_glyph_count();
    let mut maxp = Vec::new();
    be32(&mut maxp, 0x0000_5000);
    be16(&mut maxp, glyphs);
    let mut hmtx = Vec::new();
    for v in [700, 10, 333, 20] {
        be16(&mut hmtx, v);
    }
    for g in 2..glyphs {
        be16(&mut hmtx, g % 7);
    }
    let tables: Tables = vec![
        (b"CFF ", cff.to_vec()),
        (b"head", head_table([-150, -220, 1100, 900], 0, 0)),
        (b"hhea", hhea_table(0, 0, 0, 2)),
        (b"maxp", maxp),
        (b"hmtx", hmtx),
        (b"cmap", cmap_table(0x41, 0x5A, 10)),
        (b"post", post_header(0x0003_0000, 1)),
        (b"name", name_table("Face Test OT", "Bold Italic", "FaceTestOT-BoldItalic")),
        (b"OS/2", os2_table(0x0104, 0x21, 700)),
    ];
    layout(sfnt_tag(b"OTTO"), &[tables])
}

/// xorshift64*: the same numbers on every run.
pub struct Random(pub u64);

impl Random {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 { 0 } else { (self.next() % n as u64) as usize }
    }
    /// A number from `from` to `to`.
    pub fn range(&mut self, from: i32, to: i32) -> i32 {
        from + self.below((to - from + 1) as usize) as i32
    }
}

/// `PUSHW`
pub fn push(values: &[i32]) -> Vec<u8> {
    let mut t = Vec::new();
    for values in values.chunks(8) {
        t.push(0xB8 + values.len() as u8 - 1);
        for &value in values {
            be16(&mut t, value);
        }
    }
    t
}

/// The programs of a font, for [`hinting_font`].
#[derive(Clone, Default)]
pub struct HintingPrograms {
    pub font: Vec<u8>,
    pub control_value: Vec<u8>,
    /// In pairs of a simple glyph and a composite glyph, which has the glyph
    /// before it and the first one as components.
    pub glyphs: Vec<Vec<u8>>,
}

/// How many points each simple glyph of [`hinting_font`] has.
const HINTING_POINTS: i32 = 14;
const HINTING_CVTS: i32 = 20;
const HINTING_STORAGE: i32 = 16;
const HINTING_TWILIGHT_POINTS: i32 = 8;

/// A TrueType font with these programs, and shapes that mean nothing.
pub fn hinting_font(family: &str, programs: &HintingPrograms) -> Vec<u8> {
    let mut random = Random(0x1357_9BDF_0246_8ACE);
    let mut glyphs = vec![Vec::new()];
    for (i, instructions) in programs.glyphs.iter().enumerate() {
        if i % 2 == 0 {
            let points: Vec<(i32, i32, bool)> = (0..HINTING_POINTS)
                .map(|_| (random.range(-200, 1000), random.range(-300, 900), random.below(4) != 0))
                .collect();
            let (first, second) = points.split_at(8);
            glyphs.push(hinted_glyph(&[first, second], instructions));
        } else {
            let mut t = Vec::new();
            be16(&mut t, -1);
            for v in [-200, -300, 1000, 900] {
                be16(&mut t, v);
            }
            // The first component is placed on the grid (ROUND_XY_TO_GRID)
            // and gives the metrics (USE_MY_METRICS).
            for v in [0x0001 | 0x0002 | 0x0004 | 0x0020 | 0x0200, i as i32, random.range(-90, 90), 33] {
                be16(&mut t, v);
            }
            // The second is scaled and brings the instructions.
            for v in [0x0001 | 0x0002 | 0x0008 | 0x0100, 1, 57, random.range(-90, 90), 0x3000] {
                be16(&mut t, v);
            }
            be16(&mut t, instructions.len() as i32);
            t.extend_from_slice(instructions);
            glyphs.push(t);
        }
    }

    let mut glyf = Vec::new();
    let mut loca = Vec::new();
    let mut hmtx = Vec::new();
    for g in &glyphs {
        be32(&mut loca, glyf.len() as u32);
        glyf.extend_from_slice(g);
        be16(&mut hmtx, random.range(300, 900));
        be16(&mut hmtx, random.range(-100, 100));
    }
    be32(&mut loca, glyf.len() as u32);
    let mut cvt = Vec::new();
    for _ in 0..HINTING_CVTS {
        be16(&mut cvt, random.range(-800, 800));
    }

    let mut maxp = Vec::new();
    be32(&mut maxp, 0x0001_0000);
    let points = HINTING_POINTS;
    for v in [glyphs.len() as i32, points, 2, points * 2, 4, 2, HINTING_TWILIGHT_POINTS, HINTING_STORAGE] {
        be16(&mut maxp, v);
    }
    for v in [8, 2, 64, 1000, 2, 1] {
        be16(&mut maxp, v);
    }
    layout(
        0x0001_0000,
        &[vec![
            (b"head", head_table([-200, -300, 1000, 900], 0, 1)),
            (b"hhea", hhea_table(800, -200, 90, glyphs.len() as i32)),
            (b"maxp", maxp),
            (b"hmtx", hmtx),
            (b"loca", loca),
            (b"glyf", glyf),
            (b"cvt ", cvt),
            (b"fpgm", programs.font.clone()),
            (b"prep", programs.control_value.clone()),
            (b"cmap", cmap_table(0x41, 0x5A, 1)),
            (b"post", post_header(0x0003_0000, 0)),
            (b"name", name_table(family, "Regular", "FaceTestHinting")),
            (b"OS/2", os2_table(8, 0x40, 400)),
        ]],
    )
}

/// The first and the last opcode of instructions with the same operands, and
/// what these are, the one that is popped first last:
/// `0`, `1`, `2`: a point in the zone of `ZP0`, `ZP1`, `ZP2`; `p`: any point;
/// `c`: a control value; `s`: a place in the storage area; `v`: any value;
/// `n`: a small one; `b`: a byte; `o`: 0 or 1; `f`: a function; before `*`
/// as many points as `SLOOP` was set to; after `>` more opcodes.
const HINTING_INSTRUCTIONS: [(u8, u8, &str); 63] = [
    (0x00, 0x05, ""),       // SVTCA, SPVTCA, SFVTCA
    (0x06, 0x09, "12"),     // SPVTL, SFVTL
    (0x0A, 0x0B, "vv"),     // SPVFS, SFVFS
    (0x0C, 0x0C, ">\x21"),  // GPV POP
    (0x0E, 0x0E, ""),       // SFVTPV
    (0x0F, 0x0F, "21100"),  // ISECT
    (0x10, 0x12, "p"),      // SRP0, SRP1, SRP2
    (0x13, 0x16, "z"),      // SZP0, SZP1, SZP2, SZPS
    (0x18, 0x19, ""),       // RTG, RTHG
    (0x1A, 0x1A, "b"),      // SMD
    (0x1D, 0x1D, "b"),      // SCVTCI
    (0x1E, 0x1F, "b"),      // SSWCI, SSW
    (0x27, 0x27, "10"),     // ALIGNPTS
    (0x29, 0x29, "0"),      // UTP
    (0x2A, 0x2A, "nf"),     // LOOPCALL
    (0x2B, 0x2B, "f"),      // CALL
    (0x2E, 0x2F, "0"),      // MDAP
    (0x2E, 0x2F, "0"),      // MDAP
    (0x30, 0x31, ""),       // IUP
    (0x32, 0x33, "2*"),     // SHP
    (0x34, 0x35, "o"),      // SHC
    (0x36, 0x37, "o"),      // SHZ
    (0x38, 0x38, "2*v"),    // SHPIX
    (0x39, 0x39, "2*"),     // IP
    (0x39, 0x39, "2*"),     // IP
    (0x3A, 0x3B, "1v"),     // MSIRP
    (0x3C, 0x3C, "1*"),     // ALIGNRP
    (0x3D, 0x3D, ""),       // RTDG
    (0x3E, 0x3F, "0c"),     // MIAP
    (0x3E, 0x3F, "0c"),     // MIAP
    (0x43, 0x43, "1s>\x3A"), // RS MSIRP
    (0x44, 0x44, "cv"),     // WCVTP
    (0x45, 0x45, "sc>\x42"), // RCVT WS
    (0x46, 0x47, "s2>\x42"), // GC WS
    (0x48, 0x48, "2v"),     // SCFS
    (0x49, 0x4A, "s01>\x42"), // MD WS
    (0x4B, 0x4C, ">\x21"),  // MPPEM, MPS, POP
    (0x4D, 0x4E, ""),       // FLIPON, FLIPOFF
    (0x50, 0x55, "svv>\x42"), // LT, LTEQ, GT, GTEQ, EQ, NEQ, WS
    (0x56, 0x57, "sv>\x42"), // ODD, EVEN, WS
    (0x5C, 0x5C, "sv>\x42"), // NOT WS
    (0x5D, 0x5D, "b0b0n"),  // DELTAP1
    (0x5E, 0x5E, "b"),      // SDB
    (0x5F, 0x5F, "n"),      // SDS
    (0x60, 0x63, "svv>\x42"), // ADD, SUB, DIV, MUL, WS
    (0x64, 0x67, "sv>\x42"), // ABS, NEG, FLOOR, CEILING, WS
    (0x68, 0x6F, "sv>\x42"), // ROUND, NROUND, WS
    (0x70, 0x70, "cv"),     // WCVTF
    (0x71, 0x72, "b0b0n"),  // DELTAP2, DELTAP3
    (0x73, 0x75, "bcbcn"),  // DELTAC1, DELTAC2, DELTAC3
    (0x76, 0x77, "b"),      // SROUND, S45ROUND
    (0x7A, 0x7A, ""),       // ROFF
    (0x7C, 0x7D, ""),       // RUTG, RDTG
    (0x80, 0x80, "p*"),     // FLIPPT
    (0x81, 0x82, "pp"),     // FLIPRGON, FLIPRGOFF
    (0x86, 0x87, "12"),     // SDPVTL
    (0x88, 0x88, "sv>\x42"), // GETINFO WS
    (0x8A, 0x8A, "scv>\x44\x21"), // ROLL WCVTP POP
    (0x8B, 0x8C, "svv>\x42"), // MAX, MIN, WS
    (0xC0, 0xDF, "1"),      // MDRP
    (0xC0, 0xDF, "1"),      // MDRP
    (0xE0, 0xFF, "1c"),     // MIRP
    (0xE0, 0xFF, "1c"),     // MIRP
];

/// A program of `count` instructions chosen at random, for a font made with
/// [`hinting_font`]. Most, but not all of the points and numbers they ask for
/// are there.
pub fn random_program(random: &mut Random, count: usize) -> Vec<u8> {
    let mut program = Vec::new();
    let mut zones = [1; 3];
    for _ in 0..count {
        let (first, last, operands) = HINTING_INSTRUCTIONS[random.below(HINTING_INSTRUCTIONS.len())];
        let mut opcode = random.range(i32::from(first), i32::from(last)) as u8;
        let mut values = Vec::new();
        let (operands, more) = operands.split_once('>').unwrap_or((operands, ""));
        for operand in operands.chars() {
            let value = match operand {
                '0' | '1' | '2' if zones[operand as usize - 48] == 0 => random.range(0, HINTING_TWILIGHT_POINTS - 1),
                // The phantom points too.
                '0' | '1' | '2' | 'p' => random.range(0, HINTING_POINTS + 3),
                'c' => random.range(0, HINTING_CVTS - 1),
                's' => random.range(0, HINTING_STORAGE - 1),
                'n' => random.range(1, 4),
                'b' => random.range(0, 255),
                'o' => random.range(0, 1),
                'f' => random.range(0, 3),
                'z' => {
                    let zone = i32::from(random.below(4) != 0);
                    match opcode {
                        0x16 => zones = [zone; 3],
                        _ => zones[usize::from(opcode) - 0x13] = zone,
                    }
                    zone
                }
                '*' => {
                    // As many points of the same kind.
                    let point = values[0];
                    let count = random.range(1, 3);
                    values.extend((1..count).map(|i| (point + i) % HINTING_POINTS));
                    program.extend(push(&[count]));
                    program.push(0x17);
                    continue;
                }
                _ => match random.below(4) {
                    0 => [0, 64, 32, -32][random.below(4)],
                    1 => random.range(-0x8000, 0x7FFF),
                    _ => random.range(-400, 400),
                },
            };
            values.push(if random.below(60) == 0 { value + 40 } else { value });
        }
        // Two exceptions at most.
        if operands.len() == 5 && operands.ends_with('n') {
            values[4] = random.range(1, 2);
        }
        if values.is_empty() && opcode == 0x2A {
            opcode = 0x7A;
        }
        program.extend(push(&values));
        program.push(opcode);
        program.extend(more.bytes());
    }
    program
}

/// The programs of a font that uses all instructions, chosen at random.
pub fn random_programs(seed: u64, glyphs: usize) -> HintingPrograms {
    let mut random = Random(seed);
    let mut font = Vec::new();
    // Function 0: moves a point if the size is below 30.
    font.extend(push(&[0]));
    font.extend([0x2C, 0x4B]);
    font.extend(push(&[30]));
    font.extend([0x50, 0x58]);
    font.extend(push(&[3, 40]));
    font.extend([0x48, 0x1B]);
    font.extend(push(&[4, 40]));
    font.extend([0x48, 0x59, 0x2D]);
    // Function 1: adds to a stored number until that is above 5.
    font.extend(push(&[1]));
    font.push(0x2C);
    font.extend(push(&[2, 2]));
    font.push(0x43);
    font.extend(push(&[1]));
    font.extend([0x60, 0x42]);
    font.extend(push(&[-19, 2]));
    font.push(0x43);
    font.extend(push(&[5]));
    font.extend([0x50, 0x78, 0x2D]);
    // Function 2: calls the others.
    font.extend(push(&[2]));
    font.push(0x2C);
    font.extend(push(&[1, 0]));
    font.extend([0x2B, 0x2B, 0x2D]);
    // Function 3: an instruction of the font's own.
    font.extend(push(&[3]));
    font.extend([0x2C, 0x91, 0x2D]);
    font.extend(push(&[0x91]));
    font.push(0x89);
    font.extend(random_program(&mut random, 2));
    font.push(0x2D);

    let mut control_value = Vec::new();
    // SCANCTRL, SCANTYPE, SCVTCI, SDB, and native ClearType.
    for (value, opcode) in [(0x1FF, 0x85), (5, 0x8D), (40, 0x1D), (12, 0x5E)] {
        control_value.extend(push(&[value]));
        control_value.push(opcode);
    }
    for index in 0..4 {
        control_value.extend(push(&[index, random.range(-300, 300)]));
        control_value.push(0x44);
        control_value.extend(push(&[index, random.range(-300, 300)]));
        control_value.push(0x42);
    }
    let glyphs = (0..glyphs)
        .map(|i| {
            let mut program = if i % 5 < 3 { vec![] } else { [push(&[4, 3]), vec![0x8E]].concat() };
            let count = random.range(1, 12) as usize;
            program.extend(random_program(&mut random, count));
            program
        })
        .collect();
    HintingPrograms { font, control_value, glyphs }
}

/// Fonts whose instructions were chosen at random. The second has the name of
/// a font FreeType treats in its own way (`Face::is_tricky`).
pub fn hinting_fonts() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("hinting.ttf", hinting_font("Face Test Hinting", &random_programs(0x2468_ACE0_1357_9BDF, 999))),
        ("hinting-tricky.ttf", hinting_font("MingLiU", &random_programs(0x0F1E_2D3C_4B5A_6978, 400))),
    ]
}

fn sfnt_tag(tag: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*tag)
}

/// A Type 1 font in a PFB file as a PFA file: the encrypted part in
/// hexadecimal, no segment headers.
pub fn pfb_to_pfa(pfb: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos + 6 <= pfb.len() && pfb[pos] == 0x80 && pfb[pos + 1] != 3 {
        let size = u32::from_le_bytes([pfb[pos + 2], pfb[pos + 3], pfb[pos + 4], pfb[pos + 5]]) as usize;
        let segment = &pfb[pos + 6..(pos + 6 + size).min(pfb.len())];
        if pfb[pos + 1] == 1 {
            out.extend_from_slice(segment);
        } else {
            for (i, b) in segment.iter().enumerate() {
                out.extend_from_slice(format!("{b:02x}").as_bytes());
                if i % 32 == 31 {
                    out.push(b'\n');
                }
            }
            out.push(b'\n');
        }
        pos += 6 + size;
    }
    out
}

/// The fonts made here, by the names their reference dumps have.
pub fn synthetic_fonts() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("synthetic.ttf", synthetic_truetype()),
        ("synthetic.ttc", synthetic_collection()),
        ("synthetic.otf", synthetic_opentype()),
        ("synthetic.pfa", pfb_to_pfa(&fontdata::chromefontdata::FOXIT_SERIF_MM_FONT_DATA[..])),
    ]
}
