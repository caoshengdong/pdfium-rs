// Copyright 2019 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fxge/cfx_folderfontinfo_unittest.cpp, fx_font_unittest.cpp

use super::*;
use crate::font_util::{FONT_PITCH_FAMILY_FIXED, FONT_PITCH_FAMILY_ROMAN};
use std::rc::Rc;

const ARIAL: &str = "Arial";
const COURIER_NEW: &str = "Courier New";
const TIMES_NEW_ROMAN: &str = "TimesNewRoman";
const SYMBOL: &str = "Symbol";
const BOOKSHELF_SYMBOL7: &str = "Bookshelf Symbol 7";
const CALIBRI: &str = "Calibri";
const BOOKSHELF: &str = "Bookshelf";
const BOOK: &str = "Book";
const TOFU_BOLD: &str = "Tofu, Bold Italic";
const TOFU: &str = "Tofu";
const LATO_ULTRA_BOLD: &str = "Lato Ultra-Bold";
const LATO: &str = "Lato";
const OXYGEN_SANS_SANS_BOLD: &str = "Oxygen-Sans Sans-Bold";
const OXYGEN_SANS: &str = "Oxygen-Sans";
const OXYGEN: &str = "Oxygen";
const COMIC_SANS_MS: &str = "Comic Sans MS";

fn with_fonts(mapping: FontMapping, fonts: &[(&str, u32)]) -> FolderFontInfo {
    let info = FolderFontInfo::new(mapping);
    for (name, charsets) in fonts {
        info.font_list.borrow_mut().insert(FontFaceInfo {
            file_path: PathBuf::new(),
            face_name: ByteString::from(*name),
            font_tables: Vec::new(),
            font_offset: 0,
            file_size: 0,
            styles: 0,
            charsets: *charsets,
        });
    }
    info
}

#[test]
fn test_find_font() {
    let ansi = charset_flag(Charset::Ansi);
    let symbol = charset_flag(Charset::Symbol);
    let info = with_fonts(
        FontMapping::None,
        &[
            (ARIAL, ansi),
            (COURIER_NEW, ansi),
            (TIMES_NEW_ROMAN, 0),
            (BOOKSHELF_SYMBOL7, symbol),
            (SYMBOL, symbol),
            (TOFU_BOLD, symbol),
            (LATO_ULTRA_BOLD, ansi),
            (OXYGEN_SANS_SANS_BOLD, ansi),
            (COMIC_SANS_MS, ansi),
        ],
    );
    let find_font = |weight, charset, pitch_family, family: &str, match_name| {
        let family = ByteString::from(family);
        let font = info.find_font(weight, false, charset, pitch_family, &family, match_name)?;
        info.get_face_name(font)
    };
    let find = |charset, family, match_name| {
        find_font(0, charset, FONT_PITCH_FAMILY_ROMAN, family, match_name)
    };
    let name = |name: &str| Some(ByteString::from(name));

    // Find "Symbol" font
    assert_eq!(name(SYMBOL), find(Charset::Symbol, SYMBOL, true));

    // Find "Calibri" font that is not present in the installed fonts
    assert_eq!(None, find(Charset::Symbol, CALIBRI, true));

    // Find the closest matching font to "Bookshelf" font that is present in
    // the installed fonts
    assert_eq!(
        name(BOOKSHELF_SYMBOL7),
        find(Charset::Symbol, BOOKSHELF, true)
    );

    // Find "Book" font is expected to fail, because none of the installed
    // fonts is in the same font family.
    assert_eq!(None, find(Charset::Symbol, BOOK, true));

    // Find the closest matching font for "Tofu" in the installed fonts, which
    // has "," following the string "Tofu".
    assert_eq!(name(TOFU_BOLD), find(Charset::Symbol, TOFU, true));

    // Find the closest matching font for "Lato" in the installed fonts, which
    // has a space character following the string "Lato".
    assert_eq!(name(LATO_ULTRA_BOLD), find(Charset::Ansi, LATO, true));

    // Find the closest matching font for "Oxygen" in the installed fonts,
    // which has "-" following the string "Oxygen".
    assert_eq!(
        name(OXYGEN_SANS_SANS_BOLD),
        find(Charset::Ansi, OXYGEN, true)
    );

    // Find the closest matching font for "Oxygen-Sans" in the installed
    // fonts, to test matching a family name with "-".
    assert_eq!(
        name(OXYGEN_SANS_SANS_BOLD),
        find(Charset::Ansi, OXYGEN_SANS, true)
    );

    // Find "Symbol" font when name matching is false
    assert_eq!(
        name(BOOKSHELF_SYMBOL7),
        find(Charset::Symbol, SYMBOL, false)
    );

    assert_eq!(
        name(COMIC_SANS_MS),
        find_font(
            700,
            Charset::Ansi,
            FONT_PITCH_FAMILY_FIXED,
            COMIC_SANS_MS,
            true
        )
    );
}

fn resource(name: &str) -> String {
    format!("{}/tests/resources/{name}", env!("CARGO_MANIFEST_DIR"))
}

/// From fx_font_unittest.cpp.
#[test]
fn read_font_name_from_microsoft_entries() {
    let mut font_mapper = FontMapper::new();
    let mut folder_font_info = FolderFontInfo::new(FontMapping::None);
    folder_font_info.add_path(resource("font_tests"));

    font_mapper.set_system_font_info(Rc::new(FolderFontInfo::new(FontMapping::None)));
    folder_font_info.enum_font_list(&mut font_mapper);

    assert_eq!(1, font_mapper.get_face_size());
    assert_eq!("Test", *font_mapper.get_face_name(0).unwrap());
}

/// Not in the original.
#[test]
fn reads_files_of_folders() {
    let paths = [
        PathBuf::from(resource("fonts")),
        PathBuf::from(resource("no such folder")),
        PathBuf::from(resource("NotoSansCJK")),
    ];
    let info = Rc::new(FolderFontInfo::with_paths(FontMapping::Linux, Some(&paths)));
    let mut font_mapper = FontMapper::new();
    font_mapper.set_system_font_info(info.clone());
    font_mapper.load_installed_fonts();
    assert!(font_mapper.has_installed_font(b"Ahem"));

    let font = info.get_font(&ByteString::from("Ahem")).unwrap();
    let size = info.get_font_data(font, TABLE_NONE, &mut []);
    let file = std::fs::read(resource("fonts/Ahem.ttf")).unwrap();
    assert_eq!(file.len(), size);
    let mut buffer = vec![0; size];
    assert_eq!(size, info.get_font_data(font, TABLE_NONE, &mut buffer));
    assert_eq!(file, buffer);
    assert_eq!(0, info.get_font_data(font, TABLE_TTCF, &mut []));
    assert_eq!(0, info.get_font_data(FontHandle(99), TABLE_NONE, &mut []));

    let mut subst_font = crate::font_subst::SubstFont::new();
    let face = font_mapper
        .find_subst_face(
            &ByteString::from("Ahem"),
            true,
            0,
            0,
            0,
            fxcrt::codepage::CodePage::DefAnsi,
            &mut subst_font,
        )
        .unwrap();
    assert_eq!("Ahem", *subst_font.get_family());
    assert_eq!(file.len(), face.get_data().len());
}

/// Not in the original.
#[test]
fn collections_are_read_face_by_face() {
    // Two faces that share all tables.
    let font = std::fs::read(resource("fonts/Ahem.ttf")).unwrap();
    let shift = 20u32;
    let mut ttc = b"ttcf\0\x01\0\0".to_vec();
    ttc.extend(2u32.to_be_bytes());
    ttc.extend(shift.to_be_bytes());
    ttc.extend(shift.to_be_bytes());
    ttc.extend(&font);
    let table_count = usize::from(u16::from_be_bytes([font[4], font[5]]));
    for i in 0..table_count {
        let at = shift as usize + 12 + i * 16 + 8;
        let offset = get_u32(&ttc, at).unwrap() + shift;
        ttc[at..at + 4].copy_from_slice(&offset.to_be_bytes());
    }
    let folder = std::env::temp_dir().join(format!("fxge-ttc-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("two.TTC"), &ttc).unwrap();
    // A collection that says it has more faces than fit, and an empty file.
    std::fs::write(folder.join("bad.ttc"), b"ttcf\0\x01\0\0\xff\xff\xff\xff").unwrap();
    std::fs::write(folder.join("empty.ttf"), b"").unwrap();

    let info = FolderFontInfo::with_paths(FontMapping::Mac, Some(std::slice::from_ref(&folder)));
    let mut font_mapper = FontMapper::new();
    font_mapper.set_system_font_info(Rc::new(info));
    let mut subst_font = crate::font_subst::SubstFont::new();
    let face = font_mapper.find_subst_face(
        &ByteString::from("Ahem"),
        true,
        0,
        0,
        0,
        fxcrt::codepage::CodePage::DefAnsi,
        &mut subst_font,
    );
    std::fs::remove_dir_all(&folder).unwrap();
    // The second face has the name of the first, which stays.
    let ansi_faces = (0..font_mapper.get_face_size()).count();
    assert!(ansi_faces >= 1);
    assert_eq!(ttc.len(), face.unwrap().get_data().len());
}

/// Not in the original.
#[test]
fn platform_choices() {
    let all = u32::MAX;
    let fonts = [
        ("Arial Bold", all),
        ("Courier New", all),
        ("TakaoPGothic", all),
        ("Hiragino Mincho Pro W6", all),
        ("UnDotum", all),
        ("AppleMyungjo", all),
    ];
    let mapper = FontMapper::new();
    let map = |mapping, weight, charset, name: &str| {
        let info = with_fonts(mapping, &fonts);
        let name = ByteString::from(name);
        let font = info.map_font(&mapper, weight, false, charset, 0, &name)?;
        info.get_face_name(font).map(|name| name.to_string())
    };
    let some = |name: &str| Some(name.to_string());
    let (linux, mac) = (FontMapping::Linux, FontMapping::Mac);
    for mapping in [linux, mac] {
        let map = |weight, charset, name| map(mapping, weight, charset, name);
        assert_eq!(
            some("Arial Bold"),
            map(700, Charset::Ansi, "Helvetica-Bold")
        );
        assert_eq!(some("Courier New"), map(400, Charset::Ansi, "Courier"));
    }
    assert_eq!(some("Arial Bold"), map(mac, 700, Charset::Ansi, "Arial"));
    assert_eq!(None, map(mac, 400, Charset::Ansi, "Arial"));
    assert_eq!(None, map(mac, 400, Charset::ChineseSimplified, "x"));
    assert_eq!(
        some("Hiragino Mincho Pro W6"),
        map(mac, 400, Charset::ShiftJis, "x")
    );
    assert_eq!(some("AppleMyungjo"), map(mac, 400, Charset::Hangul, "x"));
    assert_eq!(
        some("TakaoPGothic"),
        map(linux, 700, Charset::ShiftJis, "x")
    );
    assert_eq!(some("UnDotum"), map(linux, 400, Charset::Hangul, "x"));
    assert_eq!(None, map(FontMapping::None, 400, Charset::Ansi, "Courier"));
}
