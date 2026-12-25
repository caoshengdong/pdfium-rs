// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! Cases for the port and for PDFium's own code, and a checksum of what the
//! port gives for each. tests/data/ref/driver.cpp is the other side: it reads
//! the cases from a file and computes the same checksums with the C++. What
//! goes into a checksum, and in which order, has to be the same in both.

#![allow(dead_code)]

use fpdf_font::font_encoding::{
    FontEncoding, PdfFontEncoding, char_code_from_unicode_for_encoding,
    char_name_from_predefined_char_set, unicode_from_apple_roman_char_code,
    unicodes_for_predefined_char_set,
};
use fpdf_font::{CMap, CMapParser, CidCoding, CidSet, FontGlobals, ToUnicodeMap};
use fxcrt::ByteString;
use fxge::FontEncoding as CharMapEncoding;
use parser::Object;

/// What a case asks. The numbers are those of the driver.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The input is the name of a predefined CMap.
    PredefinedCMap = 0,
    /// The input is a CMap.
    EmbeddedCMap = 1,
    /// The input is a ToUnicode CMap.
    ToUnicode = 2,
    /// The input is the ordering of a character collection.
    Ordering = 3,
    /// The CID to Unicode maps.
    Cid2Unicode = 4,
    /// The tables and functions of the encodings.
    Encodings = 5,
    /// The input is the number of an encoding and changes to it.
    Realize = 6,
}

#[derive(Clone, Debug)]
pub struct Case {
    pub kind: Kind,
    /// The codes below this one are looked up.
    pub limit: u32,
    pub data: Vec<u8>,
    /// More codes to look up.
    pub probes: Vec<u32>,
    /// Strings to take apart into character codes.
    pub strings: Vec<Vec<u8>>,
}

impl Case {
    pub fn new(kind: Kind, data: impl Into<Vec<u8>>) -> Self {
        Case {
            kind,
            limit: 0,
            data: data.into(),
            probes: Vec::new(),
            strings: Vec::new(),
        }
    }
}

/// The file that the driver reads.
pub fn to_file(cases: &[Case]) -> Vec<u8> {
    fn put(out: &mut Vec<u8>, v: usize) {
        out.extend((v as u32).to_le_bytes());
    }
    fn put_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
        put(out, bytes.len());
        out.extend(bytes);
    }
    let mut out = Vec::new();
    put(&mut out, cases.len());
    for case in cases {
        out.push(case.kind as u8);
        put(&mut out, case.limit as usize);
        put_bytes(&mut out, &case.data);
        put(&mut out, case.probes.len());
        for &probe in &case.probes {
            put(&mut out, probe as usize);
        }
        put(&mut out, case.strings.len());
        for string in &case.strings {
            put_bytes(&mut out, string);
        }
    }
    out
}

/// FNV-1a over the numbers put in, four bytes each, little-endian; and, if
/// asked for, the numbers as text, as the driver prints them.
pub struct Sink {
    hash: u64,
    text: Option<String>,
}

impl Sink {
    fn section(&mut self, name: &str) {
        if let Some(text) = &mut self.text {
            text.push('\n');
            text.push_str(name);
            text.push(':');
        }
    }

    fn put(&mut self, v: u32) {
        for byte in v.to_le_bytes() {
            self.hash = (self.hash ^ byte as u64).wrapping_mul(0x100000001b3);
        }
        if let Some(text) = &mut self.text {
            text.push_str(&format!(" {v:x}"));
        }
    }

    fn put_bytes(&mut self, bytes: &[u8]) {
        self.put(bytes.len() as u32);
        for &byte in bytes {
            self.put(byte as u32);
        }
    }
}

/// What stands for `CPDF_Font::kInvalidCharCode`.
fn code_or_invalid(code: Option<u32>) -> u32 {
    code.unwrap_or(u32::MAX)
}

fn codes(case: &Case) -> impl Iterator<Item = u32> + '_ {
    (0..case.limit).chain(case.probes.iter().copied())
}

fn dump_cmap(cmap: &CMap, case: &Case, sink: &mut Sink) {
    sink.section("properties");
    sink.put(cmap.is_loaded() as u32);
    sink.put(cmap.is_vert_writing() as u32);
    sink.put(match cmap.get_charset() {
        CidSet::Unknown => 0,
        CidSet::Gb1 => 1,
        CidSet::Cns1 => 2,
        CidSet::Japan1 => 3,
        CidSet::Korea1 => 4,
        CidSet::Unicode => 5,
    });
    sink.put(match cmap.get_coding() {
        CidCoding::Unknown => 0,
        CidCoding::Gb => 1,
        CidCoding::Big5 => 2,
        CidCoding::Jis => 3,
        CidCoding::Korea => 4,
        CidCoding::Ucs2 => 5,
        CidCoding::Cid => 6,
        CidCoding::Utf16 => 7,
    });
    sink.put(cmap.is_direct_charcode_to_cid_table_is_empty() as u32);
    sink.put_bytes(cmap.get_embed_map().map_or("", |map| map.name()).as_bytes());
    sink.section("cids");
    for code in codes(case) {
        sink.put(cmap.cid_from_char_code(code) as u32);
    }
    for &code in &case.probes {
        sink.section("char");
        sink.put(code);
        sink.put(cmap.get_char_size(code) as u32);
        let mut str = ByteString::from("x");
        cmap.append_char(&mut str, code);
        sink.put_bytes(&str);
    }
    for string in &case.strings {
        sink.section("string");
        let mut offset = 0;
        // Once more than needed, to read past the end.
        loop {
            let last = offset >= string.len();
            let code = cmap.get_next_char(string, &mut offset);
            sink.put(code);
            sink.put(offset as u32);
            if last {
                break;
            }
        }
        sink.put(cmap.count_char(string) as u32);
    }
}

fn dump_to_unicode(map: &ToUnicodeMap, case: &Case, sink: &mut Sink) {
    sink.section("lookup");
    for code in codes(case) {
        let text = map.lookup_wide(code);
        sink.put(text.len() as u32);
        for &c in &text {
            sink.put(c);
        }
        // The string is the same text.
        let string: Vec<u16> = map.lookup(code).encode_utf16().collect();
        let mut units = Vec::new();
        for &c in &text {
            match char::from_u32(c) {
                Some(c) => units.extend(c.encode_utf16(&mut [0; 2]).iter()),
                None => units.push(c as u16),
            }
        }
        assert_eq!(string.len(), units.len());
        for (a, b) in string.iter().zip(&units) {
            assert!(a == b || (*a == 0xfffd && (0xd800..0xe000).contains(b)));
        }
    }
    sink.section("reverse");
    for code in codes(case) {
        sink.put(code_or_invalid(map.reverse_lookup(code)));
    }
    sink.section("count");
    for code in 0..16 {
        sink.put(map.get_unicode_count_by_charcode_for_testing(code) as u32);
    }
}

fn dump_cid2unicode(sink: &mut Sink) {
    for set in [
        CidSet::Unknown,
        CidSet::Gb1,
        CidSet::Cns1,
        CidSet::Japan1,
        CidSet::Korea1,
        CidSet::Unicode,
    ] {
        sink.section("set");
        let map = FontGlobals::get_instance().get_cid2unicode_map(set);
        sink.put(map.is_loaded() as u32);
        for cid in 0..=0xffff {
            sink.put(map.unicode_from_cid(cid));
        }
    }
}

/// The encodings in the order of the C++ enum.
const ENCODINGS: [FontEncoding; 9] = [
    FontEncoding::Builtin,
    FontEncoding::WinAnsi,
    FontEncoding::MacRoman,
    FontEncoding::MacExpert,
    FontEncoding::Standard,
    FontEncoding::AdobeSymbol,
    FontEncoding::ZapfDingbats,
    FontEncoding::PdfDoc,
    FontEncoding::MsSymbol,
];

/// The same for `fxge::FontEncoding`.
const CHAR_MAP_ENCODINGS: [CharMapEncoding; 14] = [
    CharMapEncoding::AdobeCustom,
    CharMapEncoding::AdobeExpert,
    CharMapEncoding::AdobeStandard,
    CharMapEncoding::AppleRoman,
    CharMapEncoding::Big5,
    CharMapEncoding::Gb2312,
    CharMapEncoding::Johab,
    CharMapEncoding::Latin1,
    CharMapEncoding::None,
    CharMapEncoding::OldLatin2,
    CharMapEncoding::Sjis,
    CharMapEncoding::Symbol,
    CharMapEncoding::Unicode,
    CharMapEncoding::Wansung,
];

fn dump_encodings(sink: &mut Sink) {
    for encoding in ENCODINGS {
        sink.section("unicodes");
        let unicodes = unicodes_for_predefined_char_set(encoding).map_or(&[][..], |u| &u[..]);
        sink.put(unicodes.len() as u32);
        for &unicode in unicodes {
            sink.put(unicode as u32);
        }
        sink.section("names");
        for code in 0..=255 {
            let name = char_name_from_predefined_char_set(encoding, code);
            assert_ne!(name, Some(""));
            sink.put_bytes(name.unwrap_or("").as_bytes());
        }
        let font_encoding = PdfFontEncoding::new(encoding);
        sink.section("unicode from code");
        for code in 0..=255 {
            sink.put(font_encoding.unicode_from_char_code(code));
        }
        sink.section("code from unicode");
        for unicode in (0..0x10100).chain([0x7fffffff, 0x80000000, 0xffffffff]) {
            sink.put(code_or_invalid(
                font_encoding.char_code_from_unicode(unicode),
            ));
        }
    }
    sink.section("apple roman");
    for code in 0..=255 {
        sink.put(unicode_from_apple_roman_char_code(code));
    }
    for encoding in CHAR_MAP_ENCODINGS {
        sink.section("char map");
        for unicode in 0..0x10100 {
            sink.put(char_code_from_unicode_for_encoding(encoding, unicode));
        }
    }
}

/// The text that the objects of the driver's stubs write.
fn object_text(object: &Object, encoding: &PdfFontEncoding) -> String {
    match object {
        Object::Name(name) => format!("/{}", name.get_string()),
        Object::Dictionary(dict) => {
            assert_eq!(dict.size(), 2);
            let diff = dict.get_array_for("Differences").unwrap();
            let mut text = format!(
                "<< /BaseEncoding /{} /Differences [",
                dict.get_name_for("BaseEncoding")
            );
            for i in (0..diff.size()).step_by(2) {
                let code = diff.get_integer_at(i);
                let unicode = encoding.unicode_from_char_code(code as u8);
                // The stub has the value in place of the name.
                assert_eq!(
                    diff.get_byte_string_at(i + 1),
                    fontdata::fxft_adobe_name_from_unicode(unicode).as_str()
                );
                text += &format!(" {code} /u{unicode:x}");
            }
            text + " ] >>"
        }
        _ => panic!("unexpected object"),
    }
}

fn dump_realize(case: &Case, sink: &mut Sink) {
    let mut encoding = PdfFontEncoding::new(ENCODINGS[case.data[0] as usize]);
    for change in case.data[1..].as_chunks::<3>().0 {
        encoding.set_unicode(change[0], u16::from_le_bytes([change[1], change[2]]) as u32);
    }
    let text = encoding
        .realize()
        .map_or("none".to_string(), |object| object_text(&object, &encoding));
    sink.section(&text);
    sink.put_bytes(text.as_bytes());
}

fn dump(case: &Case, sink: &mut Sink) {
    match case.kind {
        Kind::PredefinedCMap => dump_cmap(
            &FontGlobals::get_instance().get_predefined_cmap(&case.data),
            case,
            sink,
        ),
        Kind::EmbeddedCMap => dump_cmap(&CMap::from_embedded_data(&case.data), case, sink),
        Kind::ToUnicode => dump_to_unicode(&ToUnicodeMap::from_data(&case.data), case, sink),
        Kind::Ordering => sink.put(match CMapParser::charset_from_ordering(&case.data) {
            CidSet::Unknown => 0,
            CidSet::Gb1 => 1,
            CidSet::Cns1 => 2,
            CidSet::Japan1 => 3,
            CidSet::Korea1 => 4,
            CidSet::Unicode => 5,
        }),
        Kind::Cid2Unicode => dump_cid2unicode(sink),
        Kind::Encodings => dump_encodings(sink),
        Kind::Realize => dump_realize(case, sink),
    }
}

/// The checksum of what the port gives for a case.
pub fn checksum(case: &Case) -> u64 {
    let mut sink = Sink {
        hash: 0xcbf29ce484222325,
        text: None,
    };
    dump(case, &mut sink);
    sink.hash
}

/// All that goes into the checksum, as `driver <cases> <number>` prints it.
pub fn text(case: &Case) -> String {
    let mut sink = Sink {
        hash: 0xcbf29ce484222325,
        text: Some(String::new()),
    };
    dump(case, &mut sink);
    sink.text.unwrap_or_default()
}

/// A linear congruential generator, so that the cases are always the same.
pub struct Lcg(pub u64);

impl Lcg {
    /// A number below `n`.
    pub fn next(&mut self, n: u32) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) % n as u64) as u32
    }

    /// True once in `n` times.
    pub fn once_in(&mut self, n: u32) -> bool {
        self.next(n) == 0
    }

    pub fn pick<'a, T: ?Sized>(&mut self, items: &[&'a T]) -> &'a T {
        items[self.next(items.len() as u32) as usize]
    }
}
