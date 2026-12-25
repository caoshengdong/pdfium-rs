// Copyright 2019 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fxge/cfx_fontmapper_unittest.cpp

use super::*;
use std::cell::Cell;
use std::collections::VecDeque;

const FONT_HANDLE: FontHandle = FontHandle(12345);

/// What `MockSystemFontInfo` was called with, `DeleteFont` included.
#[derive(Clone, Debug, PartialEq)]
enum Call {
    EnumFontList,
    MapFont(i32, bool, Charset, u32, ByteString),
    GetFont,
    /// The table and the size of the buffer.
    GetFontData(u32, usize),
    GetFaceName,
    GetFontCharset,
    DeleteFont,
}

#[derive(Default)]
struct MockSystemFontInfo {
    calls: RefCell<Vec<Call>>,
    mapped_font: Cell<Option<FontHandle>>,
    /// The answers of `GetFontData`: what it copies, and what it returns.
    font_data: RefCell<VecDeque<(Vec<u8>, usize)>>,
}

impl MockSystemFontInfo {
    fn call(&self, call: Call) {
        self.calls.borrow_mut().push(call);
    }

    fn answer_font_data(&self, data: &[u8], size: usize) {
        self.font_data.borrow_mut().push_back((data.to_vec(), size));
    }

    fn take_calls(&self) -> Vec<Call> {
        assert!(self.font_data.borrow().is_empty());
        self.calls.take()
    }
}

impl SystemFontInfo for MockSystemFontInfo {
    fn enum_font_list(&self, _mapper: &mut FontMapper) {
        self.call(Call::EnumFontList);
    }

    fn map_font(
        &self,
        _mapper: &FontMapper,
        weight: i32,
        is_italic: bool,
        charset: Charset,
        pitch_family: u32,
        face: &ByteString,
    ) -> Option<FontHandle> {
        self.call(Call::MapFont(
            weight,
            is_italic,
            charset,
            pitch_family,
            face.clone(),
        ));
        self.mapped_font.get()
    }

    fn get_font(&self, _face: &ByteString) -> Option<FontHandle> {
        self.call(Call::GetFont);
        None
    }

    fn get_font_data(&self, font: FontHandle, table: u32, buffer: &mut [u8]) -> usize {
        assert_eq!(FONT_HANDLE, font);
        self.call(Call::GetFontData(table, buffer.len()));
        let (data, size) = self.font_data.borrow_mut().pop_front().unwrap();
        if !data.is_empty() {
            buffer.copy_from_slice(&data);
        }
        size
    }

    fn get_face_name(&self, _font: FontHandle) -> Option<ByteString> {
        self.call(Call::GetFaceName);
        None
    }

    fn get_font_charset(&self, _font: FontHandle) -> Option<Charset> {
        self.call(Call::GetFontCharset);
        None
    }

    fn delete_font(&self, font: FontHandle) {
        assert_eq!(FONT_HANDLE, font);
        self.call(Call::DeleteFont);
    }
}

/// `CFXFontMapperSystemFontInfoTest::SetUp`
fn set_up() -> (FontMapper, Rc<MockSystemFontInfo>) {
    let mut font_mapper = FontMapper::new();
    let system_font_info = Rc::new(MockSystemFontInfo::default());
    font_mapper.set_system_font_info(system_font_info.clone());
    font_mapper.add_installed_font(&ByteString::from("dummy"), Charset::Ansi);
    (font_mapper, system_font_info)
}

fn noto_sans_sc() -> Vec<u8> {
    std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/resources/NotoSansCJK/NotoSansSC-Regular.subset.otf"
    ))
    .unwrap()
}

#[test]
fn make_tag() {
    use crate::font_util::make_tag;
    assert_eq!(0x61626364, make_tag(b"abcd"));
    assert_eq!(0x00000000, make_tag(b"\0\0\0\0"));
    assert_eq!(0xfffe0a08, make_tag(b"\xff\xfe\n\x08"));
    assert_eq!(0xffffffff, make_tag(b"\xff\xff\xff\xff"));
    assert_eq!(0x6e616d65, make_tag(b"name"));
    assert_eq!(0x4f532f32, make_tag(b"OS/2"));
}

#[test]
fn add_installed_font_basic() {
    let (font_mapper, _) = set_up();
    assert_eq!(1, font_mapper.get_face_size());
    assert_eq!("dummy", *font_mapper.get_face_name(0).unwrap());
    // Ends the process in the original.
    assert_eq!(None, font_mapper.get_face_name(1));
}

fn map_dummy() -> Call {
    Call::MapFont(0, false, Charset::Default, 0, ByteString::from("dummy"))
}

#[test]
fn raw_bytes_for_index() {
    let (font_mapper, font_info) = set_up();
    font_info.mapped_font.set(Some(FONT_HANDLE));
    font_info.answer_font_data(b"", 2);
    font_info.answer_font_data(b"01", 2);

    assert_eq!(b"01".to_vec(), font_mapper.raw_bytes_for_index(0));
    assert_eq!(
        vec![
            map_dummy(),
            Call::GetFontData(TABLE_NONE, 0),
            Call::GetFontData(TABLE_NONE, 2),
            Call::DeleteFont
        ],
        font_info.take_calls()
    );
}

#[test]
fn raw_bytes_for_index_fail_to_map() {
    let (font_mapper, font_info) = set_up();
    assert!(font_mapper.raw_bytes_for_index(0).is_empty());
    assert_eq!(vec![map_dummy()], font_info.take_calls());
}

#[test]
fn raw_bytes_for_index_fail_to_get_data_size() {
    let (font_mapper, font_info) = set_up();
    font_info.mapped_font.set(Some(FONT_HANDLE));
    font_info.answer_font_data(b"", 0);
    assert!(font_mapper.raw_bytes_for_index(0).is_empty());
    assert_eq!(
        vec![
            map_dummy(),
            Call::GetFontData(TABLE_NONE, 0),
            Call::DeleteFont
        ],
        font_info.take_calls()
    );
}

#[test]
fn raw_bytes_for_index_fail_to_get_data() {
    let (font_mapper, font_info) = set_up();
    font_info.mapped_font.set(Some(FONT_HANDLE));
    font_info.answer_font_data(b"", 2);
    font_info.answer_font_data(b"", 0);
    assert!(font_mapper.raw_bytes_for_index(0).is_empty());
    assert_eq!(Some(Call::DeleteFont), font_info.take_calls().pop());
}

/// Regression test for crbug.com/1372234 - should not crash.
#[test]
fn get_cached_ttc_face_fail_to_get_data() {
    let (mut font_mapper, font_info) = set_up();
    font_info.answer_font_data(b"", 0);
    assert!(
        font_mapper
            .get_cached_ttc_face(&*font_info, FONT_HANDLE, 1024, 2)
            .is_none()
    );
}

/// Regression test for crbug.com/565837689 - should not crash.
#[test]
fn get_cached_ttc_face_with_large_ttc() {
    let (mut font_mapper, font_info) = set_up();
    for _ in 0..2 {
        font_info.answer_font_data(&[0; 2048], 2048);
        assert!(
            font_mapper
                .get_cached_ttc_face(&*font_info, FONT_HANDLE, 2048, 2)
                .is_none()
        );
        assert_eq!(
            vec![Call::GetFontData(TABLE_TTCF, 2048)],
            font_info.take_calls()
        );
    }
}

/// Regression test for crbug.com/1372234 - should not crash.
#[test]
fn get_cached_face_fail_to_get_data() {
    let (mut font_mapper, font_info) = set_up();
    font_info.answer_font_data(b"", 0);
    let name = ByteString::from("placeholder_font");
    assert!(
        font_mapper
            .get_cached_face(&*font_info, FONT_HANDLE, &name, 400, false, 2)
            .is_none()
    );
}

#[test]
fn set_subst_font_name_when_get_face_name_fails() {
    let font_data = noto_sans_sc();
    let (mut font_mapper, font_info) = set_up();
    font_info.answer_font_data(b"", 0);
    font_info.answer_font_data(b"", font_data.len());
    font_info.answer_font_data(&font_data, font_data.len());

    let mut subst_font = SubstFont::new();
    let face = font_mapper.use_external_subst(
        &*font_info,
        FONT_HANDLE,
        &ByteString::from("placeholder_font"),
        400,
        false,
        0,
        Charset::Ansi,
        &mut subst_font,
    );
    assert!(face.is_some());
    assert_eq!("Noto Sans SC Regular", *subst_font.get_family());
    assert_eq!(
        vec![
            Call::GetFaceName,
            Call::GetFontData(TABLE_TTCF, 0),
            Call::GetFontData(TABLE_NONE, 0),
            Call::GetFontData(TABLE_NONE, font_data.len()),
            Call::DeleteFont
        ],
        font_info.take_calls()
    );
}

#[test]
fn find_subst_face_for_regular_standard_font_with_bold_weight() {
    let font_data = noto_sans_sc();
    let (mut font_mapper, font_info) = set_up();
    font_info.mapped_font.set(Some(FONT_HANDLE));
    font_info.answer_font_data(b"", 0);
    font_info.answer_font_data(b"", font_data.len());
    font_info.answer_font_data(&font_data, font_data.len());

    let mut subst_font = SubstFont::new();
    let face = font_mapper.find_subst_face(
        &ByteString::from("Arial-ItalicMT"),
        true,
        FONT_USE_EXTERN_ATTR,
        700,
        0,
        CodePage::DefAnsi,
        &mut subst_font,
    );
    assert!(face.is_some());
    assert_eq!("Noto Sans SC Regular", *subst_font.get_family());
    assert_eq!(
        vec![
            Call::EnumFontList,
            // TODO(crbug.com/500640684): Should be 400.
            Call::MapFont(
                700,
                true,
                Charset::Ansi,
                0,
                ByteString::from("Helvetica-Oblique")
            ),
            Call::GetFaceName,
            Call::GetFontData(TABLE_TTCF, 0),
            Call::GetFontData(TABLE_NONE, 0),
            Call::GetFontData(TABLE_NONE, font_data.len()),
            Call::DeleteFont
        ],
        font_info.take_calls()
    );
}

#[test]
fn load_installed_fonts_with_enumeration() {
    let (mut font_mapper, font_info) = set_up();
    // Default behavior: `enum_font_list` should be called
    font_mapper.load_installed_fonts();
    assert_eq!(vec![Call::EnumFontList], font_info.take_calls());
}

#[test]
fn load_installed_fonts_skip_enumeration() {
    let (mut font_mapper, font_info) = set_up();
    font_mapper.set_skip_font_enumeration(true);
    font_mapper.load_installed_fonts();
    assert!(font_info.take_calls().is_empty());
}

#[test]
fn load_installed_fonts_called_only_once() {
    let (mut font_mapper, font_info) = set_up();
    font_mapper.load_installed_fonts();
    font_mapper.load_installed_fonts();
    font_mapper.load_installed_fonts();
    assert_eq!(vec![Call::EnumFontList], font_info.take_calls());
}

/// Not in the original: what comes out for names of all kinds, with an
/// empty list of installed fonts.
#[test]
fn names_that_are_not_installed() {
    let (mut font_mapper, _) = set_up();
    let mut find = |name: &[u8], flags: u32, code_page: CodePage| {
        let mut subst_font = SubstFont::new();
        let face = font_mapper.find_subst_face(
            &ByteString::from(name),
            true,
            flags | FONT_USE_EXTERN_ATTR,
            500,
            -10,
            code_page,
            &mut subst_font,
        );
        (face.unwrap().get_postscript_name(), subst_font)
    };
    // Styles are taken from the name, whatever comes before or after it.
    for name in [
        &b"ABCDEF+Arial,BoldItalic"[..],
        b"Arial-BoldItalicMT",
        b"@Arial-BoldItalicMT",
    ] {
        let (ps_name, _) = find(name, 0, CodePage::DefAnsi);
        assert!(ps_name.contains("Bold"), "{ps_name:?}");
    }
    // A slant that comes after the weight is not understood.
    let (ps_name, _) = find(b"Helvetica,Bold,Italic", 0, CodePage::DefAnsi);
    assert_eq!("ChromeSansMM", ps_name);
    // Symbol fonts are tried again as if they were not.
    let (_, subst_font) = find(b"Unknown", FONT_STYLE_SYMBOLIC, CodePage::DefAnsi);
    assert!(subst_font.is_built_in_generic_font());
    let (_, subst_font) = find(b"Unknown,Bold", 0, CodePage::ShiftJis);
    assert_eq!(700, subst_font.get_effective_weight(true));
    for name in [
        &b""[..],
        b",",
        b"-",
        b"@",
        b"+",
        b"Bold",
        b",,,",
        b"\xff\x80,",
    ] {
        for code_page in [CodePage::DefAnsi, CodePage::ShiftJis, CodePage::Symbol] {
            find(name, u32::MAX, code_page);
            find(name, 0, code_page);
        }
    }
}
