// Copyright 2015 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: fpdfsdk/fpdf_text_embeddertest.cpp

//! PDFium's tests of `fpdf_text.h`, but for `AnnotLinks`, which is about
//! annotations. What they check of buffers and null pointers has no
//! counterpart.
//!
//! PDFium runs them with the fonts of its folder `third_party/test_fonts`,
//! which is not here. The coordinates that come from their glyphs are replaced
//! by those that PDFium returns with nothing but its built-in fonts; these
//! places are marked with "built-in fonts".

use std::f32::consts::PI;
use std::rc::Rc;

use fpdftext::{FindOptions, TextPage, TextPageFind};
use fxcrt::FloatRect;
use fxcrt::stream::ReadOnlySpanStream;
use page::docpagedata::DocPageData;
use page::page::Page;
use page::textstate::TextRenderingMode;
use parser::Document;

const HELLO_GOODBYE_TEXT: &str = "Hello, world!\r\nGoodbye, world!";
const HELLO_WORLD_TEXT: &str = "Hello, world!";

const NONE: FindOptions = FindOptions {
    match_case: false,
    match_whole_word: false,
    consecutive: false,
};

fn load_document(data: Vec<u8>) -> Rc<Document> {
    let doc = Document::new(None, Some(DocPageData::new()));
    doc.load_doc(Rc::new(ReadOnlySpanStream::new(data)), &"".into())
        .expect("a document");
    doc
}

fn open_document(name: &str) -> Rc<Document> {
    let path = format!("{}/tests/resources/{name}", env!("CARGO_MANIFEST_DIR"));
    load_document(std::fs::read(path).expect("a file"))
}

fn load_page(doc: &Rc<Document>, index: i32) -> Page {
    let mut page = Page::load(doc, index).expect("a page");
    page.parse_content();
    page
}

/// The text of the first page.
fn text_page(name: &str) -> TextPage {
    TextPage::load(&load_page(&open_document(name), 0))
}

/// `FPDFText_GetText` of everything.
fn text(page: &TextPage) -> Vec<u16> {
    page.get_text(0, usize::MAX)
}

fn utf16(str: &str) -> Vec<u16> {
    str.encode_utf16().collect()
}

fn unicode(page: &TextPage, index: usize) -> char {
    char::from_u32(page.get_unicode(index).expect("a character")).expect("no surrogate")
}

/// `EXPECT_NEAR_THREE_PLACES`
#[track_caller]
fn assert_near(expected: f32, actual: f32) {
    assert!((expected - actual).abs() < 0.001, "{expected} {actual}");
}

/// `CompareFS_RECTF_Three_Places`: left, top, right and bottom.
#[track_caller]
fn assert_rect(expected: [f32; 4], actual: FloatRect) {
    let sides = [actual.left, actual.top, actual.right, actual.bottom];
    for (expected, actual) in expected.into_iter().zip(sides) {
        assert_near(expected, actual);
    }
}

#[track_caller]
fn assert_size(width: f32, height: f32, actual: FloatRect) {
    assert_near(width, actual.right - actual.left);
    assert_near(height, actual.top - actual.bottom);
}

/// The index and the length of the current match.
fn found(search: &TextPageFind) -> (i32, i32) {
    (search.get_cur_order(), search.get_matched_count())
}

#[test]
fn text_() {
    let page = text_page("hello_world.pdf");

    // Check that edge cases are handled gracefully
    assert_eq!(page.get_text(0, 0), []);
    assert_eq!(page.get_text(1000, 1), []);
    assert_eq!(page.get_text(0, 1), utf16("H"));
    assert_eq!(page.get_text(0, 128), utf16(HELLO_GOODBYE_TEXT));
    assert_eq!(page.get_all_page_text(), HELLO_GOODBYE_TEXT);

    assert_eq!(page.count_chars(), HELLO_GOODBYE_TEXT.len());
    for (i, c) in HELLO_GOODBYE_TEXT.chars().enumerate() {
        assert_eq!(unicode(&page, i), c, "at {i}");
    }
    assert_eq!(page.get_text(0, 5), utf16("Hello"));

    assert_eq!(page.get_font_size(0), Some(12.0));
    assert_eq!(page.get_font_size(15), Some(16.0));

    assert_eq!(page.get_char_box(55), None);
    // Built-in fonts.
    assert_rect(
        [41.012, 55.52, 46.304, 49.892],
        page.get_char_box(4).unwrap(),
    );
    assert_eq!(page.get_loose_char_box(55), None);
    assert_eq!(
        page.get_loose_char_box(4),
        Some(FloatRect::new(40.664, 47.012, 46.664, 60.536))
    );

    let origin = page.get_char_origin(4).unwrap();
    assert_near(40.664, origin.x);
    assert_near(50.0, origin.y);

    let at = |x, y| page.get_char_index_at_pos(x, y, 1.0, 1.0);
    assert_eq!(at(42.0, 50.0), Some(4));
    assert_eq!(at(0.0, 0.0), None);
    assert_eq!(at(199.0, 199.0), None);
    // Test out of range indices.
    assert_eq!(at(42.0, 10_000_000.0), None);
    assert_eq!(at(-1.0, 50.0), None);

    let rects = page.get_rect_array(0, HELLO_GOODBYE_TEXT.len());
    assert_eq!(rects.len(), 2);
    // Built-in fonts.
    assert_rect([20.768, 111.792, 135.04, 96.592], rects[1]);

    // Extract starting at character 4 as above. With the built-in fonts the
    // exclamation mark is just outside.
    assert_eq!(page.get_bounded_text(41.0, 56.0, 82.0, 48.0), "o, world");
    assert_eq!(page.get_bounded_text(41.0, 56.0, 83.0, 48.0), "o, world!");
}

#[test]
fn text_vertical() {
    let page = text_page("vertical_text.pdf");
    assert_eq!(page.get_font_size(0), Some(12.0));
    assert_eq!(unicode(&page, 1), 'e');
    assert_eq!(unicode(&page, 2), 'l');

    let origin = page.get_char_origin(1).unwrap();
    assert_near(6.664, origin.x);
    assert_near(171.508, origin.y);
    let origin = page.get_char_origin(2).unwrap();
    assert_near(8.668, origin.x);
    assert_near(160.492, origin.y);

    let char_box = |i| page.get_char_box(i).unwrap();
    assert_rect([7.324, 178.156, 12.82, 171.4], char_box(1));
    assert_rect([9.688, 169.744, 10.744, 160.492], char_box(2));

    let loose = |i| page.get_loose_char_box(i).unwrap();
    assert_rect([4.0, 178.984, 16.0, 170.308], loose(1));
    assert_rect([4.0, 170.308, 16.0, 159.292], loose(2));
    assert_eq!(unicode(&page, 15), 'e');
    assert_eq!(unicode(&page, 16), 'l');
    assert_rect([104.0, 177.784, 116.0, 169.108], loose(15));
    assert_rect([104.0, 170.308, 116.0, 159.292], loose(16));
}

#[test]
fn text_hebrew_mirrored() {
    let page = text_page("hebrew_mirrored.pdf");
    assert_eq!(page.count_chars(), 10);
    assert_eq!(
        page.get_all_page_text(),
        "\u{5d1}\u{5e0}\u{5d9}\u{5de}\u{5d9}\u{5df}\r\n\u{5df}\u{5d1}"
    );
}

#[test]
fn text_search() {
    let page = text_page("hello_world.pdf");
    let match_case = FindOptions {
        match_case: true,
        ..NONE
    };
    let match_whole_word = FindOptions {
        match_whole_word: true,
        ..NONE
    };
    {
        // No occurrences of "nope" in test page.
        let mut search = page.find_start("nope", NONE, Some(0));
        assert_eq!(found(&search), (0, 0));

        // Advancing finds nothing.
        assert!(!search.find_next());
        assert_eq!(found(&search), (0, 0));

        // Retreating finds nothing.
        assert!(!search.find_prev());
        assert_eq!(found(&search), (0, 0));
    }
    {
        // Two occurrences of "world" in test page.
        let mut search = page.find_start("world", NONE, Some(2));

        // Remains not found until advanced.
        assert_eq!(found(&search), (0, 0));

        // First occurrence of "world" in this test page.
        assert!(search.find_next());
        assert_eq!(found(&search), (7, 5));

        // Last occurrence of "world" in this test page.
        assert!(search.find_next());
        assert_eq!(found(&search), (24, 5));

        // Found position unchanged when fails to advance.
        assert!(!search.find_next());
        assert_eq!(found(&search), (24, 5));

        // Back to first occurrence.
        assert!(search.find_prev());
        assert_eq!(found(&search), (7, 5));

        // Found position unchanged when fails to retreat.
        assert!(!search.find_prev());
        assert_eq!(found(&search), (7, 5));
    }
    {
        // Exact search unaffected by case sensitiity and whole word flags.
        let options = FindOptions {
            match_whole_word: true,
            ..match_case
        };
        let mut search = page.find_start("world", options, Some(0));
        assert!(search.find_next());
        assert_eq!(found(&search), (7, 5));
    }
    {
        // Default is case-insensitive, so matching agaist caps works.
        let mut search = page.find_start("WORLD", NONE, Some(0));
        assert!(search.find_next());
        assert_eq!(found(&search), (7, 5));
    }
    {
        // But can be made case sensitive, in which case this fails.
        let mut search = page.find_start("WORLD", match_case, Some(0));
        assert!(!search.find_next());
        assert_eq!(found(&search), (0, 0));
    }
    {
        // Default is match anywhere within word, so matching substring works.
        let mut search = page.find_start("orld", NONE, Some(0));
        assert!(search.find_next());
        assert_eq!(found(&search), (8, 4));
    }
    {
        // But can be made to mach word boundaries, in which case this fails.
        let mut search = page.find_start("orld", match_whole_word, Some(0));
        assert!(!search.find_next());
    }
}

#[test]
fn text_search_consecutive() {
    let page = text_page("find_text_consecutive.pdf");
    {
        // Search for "aaaa" yields 2 results in "aaaaaaaaaa".
        let mut search = page.find_start("aaaa", NONE, Some(0));
        assert_eq!(found(&search), (0, 0));
        assert!(search.find_next());
        assert_eq!(found(&search), (0, 4));
        assert!(search.find_next());
        assert_eq!(found(&search), (4, 4));
        assert!(!search.find_next());
        assert_eq!(found(&search), (4, 4));
        assert!(search.find_prev());
        assert_eq!(found(&search), (0, 4));
        assert!(!search.find_prev());
        assert_eq!(found(&search), (0, 4));
    }
    {
        // Search for "aaaa" yields 7 results in "aaaaaaaaaa", when searching
        // with FPDF_CONSECUTIVE.
        let options = FindOptions {
            consecutive: true,
            ..NONE
        };
        let mut search = page.find_start("aaaa", options, Some(0));
        assert_eq!(found(&search), (0, 0));
        for i in 0..7 {
            assert!(search.find_next());
            assert_eq!(found(&search), (i, 4));
        }
        assert!(!search.find_next());
        assert_eq!(found(&search), (6, 4));
        for i in (0..6).rev() {
            assert!(search.find_prev());
            assert_eq!(found(&search), (i, 4));
        }
        assert!(!search.find_prev());
        assert_eq!(found(&search), (0, 4));
    }
}

#[test]
fn text_search_term_at_end() {
    let page = text_page("hello_world.pdf");
    let mut search = page.find_start("world!", NONE, Some(0));
    assert_eq!(found(&search), (0, 0));
    assert!(search.find_next());
    assert_eq!(found(&search), (7, 6));
    assert!(search.find_next());
    assert_eq!(found(&search), (24, 6));
}

#[test]
fn text_search_leading_space() {
    let page = text_page("hello_world.pdf");
    let mut search = page.find_start(" Good", NONE, Some(0));
    assert_eq!(found(&search), (0, 0));
    assert!(search.find_next());
    assert_eq!(found(&search), (14, 5));
    assert!(!search.find_next());
}

#[test]
fn text_search_trailing_space() {
    let page = text_page("hello_world.pdf");
    let mut search = page.find_start("ld! ", NONE, Some(0));
    assert_eq!(found(&search), (0, 0));
    assert!(search.find_next());
    assert_eq!(found(&search), (10, 4));
    assert!(!search.find_next());
}

#[test]
fn text_search_space_in_search_term() {
    let page = text_page("hello_world.pdf");
    let mut search = page.find_start("ld! G", NONE, Some(0));
    assert_eq!(found(&search), (0, 0));
    assert!(search.find_next());
    // Note: Even though the search term contains 5 characters, find_next()
    // matched "\r\n" in the page against the space in the search term.
    assert_eq!(found(&search), (10, 6));
    assert!(!search.find_next());
}

#[test]
fn text_search_latin_extended() {
    let page = text_page("latin_extended.pdf");
    // Upper/lowercase 'a' with breve.
    for needle in ["\u{102}", "\u{103}"] {
        let mut search = page.find_start(needle, NONE, Some(0));
        assert_eq!(found(&search), (0, 0));

        // Should find 2 results at position 21/22, both with length 1.
        assert!(search.find_next());
        assert_eq!(found(&search), (2, 1));
        assert!(search.find_next());
        assert_eq!(found(&search), (3, 1));
        // And no more than 2 results.
        assert!(!search.find_next());
    }
}

/// Test that the page has characters despite a bad stream length.
#[test]
fn stream_length_past_end_of_file() {
    assert_eq!(text_page("bug_57.pdf").count_chars(), 13);
}

#[test]
fn web_links() {
    let links = text_page("weblinks.pdf").load_web_links();
    // Page contains two HTTP-style URLs.
    assert_eq!(links.count_links(), 2);
    assert_eq!(links.get_url(0), Some("http://example.com?q=foo"));
    assert_eq!(links.get_url(1).map(str::len), Some(25));
    assert_eq!(links.get_url(2), None);
    assert_eq!(links.get_url(1400), None);

    // Each link rendered in a single rect in this test page.
    assert_eq!(links.get_rects(0).len(), 1);
    assert_eq!(links.get_rects(1).len(), 1);
    assert_eq!(links.get_rects(2).len(), 0);
    assert_eq!(links.get_rects(10000).len(), 0);
    // Built-in fonts.
    assert_rect([50.78, 108.844, 187.988, 97.528], links.get_rects(0)[0]);
}

#[test]
fn web_links_across_lines() {
    let links = text_page("weblinks_across_lines.pdf").load_web_links();
    let expected_urls = [
        "http://example.com",          // from "http://www.example.com?\r\nfoo"
        "http://example.com/",         // from "http://www.example.com/\r\nfoo"
        "http://example.com/test-foo", // from "http://example.com/test-\r\nfoo"
        "http://abc.com/test-foo",     // from "http://abc.com/test-\r\n\r\nfoo"
        // Next two links from
        // "http://www.example.com/\r\nhttp://www.abc.com/"
        "http://example.com/",
        "http://www.abc.com",
    ];
    let urls: Vec<_> = (0..links.count_links())
        .map(|i| links.get_url(i).unwrap())
        .collect();
    assert_eq!(urls, expected_urls);
}

#[test]
fn web_links_across_lines_bug() {
    let links = text_page("bug_650.pdf").load_web_links();
    assert_eq!(links.count_links(), 2);
    assert_eq!(
        links.get_url(1),
        Some("http://tutorial45.com/learn-autocad-basics-day-166/")
    );
}

#[test]
fn web_links_char_ranges() {
    let links = text_page("weblinks.pdf").load_web_links();
    let range = links.get_text_range(0).unwrap();
    assert_eq!((range.start, range.count), (35, 24));
    assert_eq!(links.get_text_range(6), None);
}

#[test]
fn get_font_size() {
    let page = text_page("hello_world.pdf");
    let sizes: Vec<_> = (0..page.count_chars())
        .map(|i| page.get_font_size(i).unwrap())
        .collect();
    assert_eq!(
        sizes,
        [vec![12.0; 13], vec![1.0; 2], vec![16.0; 15]].concat()
    );
}

#[test]
fn get_font_info() {
    const FONT_STYLE_NON_SYMBOLIC: u32 = 1 << 5;
    let page = text_page("hello_world.pdf");
    for i in 0..page.count_chars() {
        let info = page.get_font_info(i);
        let expected = match i {
            0..13 => "Times-Roman",
            // The two characters of the line break do not have any font
            // information.
            13 | 14 => {
                assert_eq!(info, None);
                continue;
            }
            _ => "Helvetica",
        };
        assert_eq!(info, Some((expected.into(), FONT_STYLE_NON_SYMBOLIC)));
    }
    assert_eq!(page.get_font_info(1000), None);
}

#[test]
fn to_unicode() {
    let page = text_page("bug_583.pdf");
    assert_eq!(page.count_chars(), 1);
    assert_eq!(page.get_unicode(0), Some(0));
}

#[test]
fn is_generated() {
    let page = text_page("hello_world.pdf");
    for (i, c, generated) in [
        (0, 'H', false),
        (6, ' ', false),
        (13, '\r', true),
        (14, '\n', true),
    ] {
        assert_eq!(unicode(&page, i), c);
        assert_eq!(page.is_generated(i), Some(generated));
    }
    assert_eq!(page.is_generated(HELLO_GOODBYE_TEXT.len() + 1), None);
}

#[test]
fn is_hyphen() {
    let page = text_page("bug_781804.pdf");
    for (i, c, hyphen) in [
        (0, 'V', false),
        (6, '\u{2}', true),
        (14, 'U', false),
        (18, '\u{2010}', false),
    ] {
        assert_eq!(unicode(&page, i), c);
        assert_eq!(page.is_hyphen(i), Some(hyphen));
    }
    assert_eq!(page.is_hyphen(1000), None);
}

#[test]
fn is_invalid_unicode() {
    let page = text_page("bug_1388_2.pdf");
    assert_eq!(page.count_chars(), 5);
    for (i, c, error) in [(0, 'X', false), (1, ' ', false), (2, '\u{1f}', true)] {
        assert_eq!(unicode(&page, i), c);
        assert_eq!(page.has_unicode_map_error(i), Some(error));
    }
    assert_eq!(page.has_unicode_map_error(5), None);
}

#[test]
fn bug_921() {
    let page = text_page("bug_921.pdf");
    let data = [
        1095, 1077, 1083, 1086, 1074, 1077, 1095, 1077, 1089, 1082, 1086, 1077, 32, 1089, 1090,
        1088, 1072, 1076, 1072, 1085, 1080, 1077, 46, 32,
    ];
    const START_INDEX: usize = 238;
    assert_eq!(page.count_chars(), 268);
    for (i, &c) in data.iter().enumerate() {
        assert_eq!(page.get_unicode(START_INDEX + i), Some(u32::from(c)));
    }
    assert_eq!(page.get_text(START_INDEX, data.len()), data);
}

#[test]
fn get_text_with_hyphen() {
    let page = text_page("bug_781804.pdf");

    // Check that soft hyphens are not included
    // Expecting 'Veritaserum', except there is a \uFFFE where the hyphen was
    // in the original text. This is a weird thing that Adobe does, which we
    // replicate.
    let soft_expected = utf16("Verita\u{fffe}serum");
    assert_eq!(page.get_text(0, soft_expected.len()), soft_expected);

    // Check that hard hyphens are included
    // There is a \r\n between the two.
    let offset = soft_expected.len() + 2;
    let hard_expected = utf16("User\u{2010}\r\ngenerated");
    assert_eq!(page.get_text(offset, hard_expected.len()), hard_expected);
}

#[test]
fn bug_782596() {
    // If there is a regression in this test, it will only fail under ASAN
    text_page("bug_782596.pdf");
}

#[test]
fn control_characters() {
    let page = text_page("control_characters.pdf");
    // Should not include the control characters in the output
    assert_eq!(page.get_text(0, 128), utf16(HELLO_GOODBYE_TEXT));

    // Attempting to get a chunk of text after the control characters
    // Offset is the length of 'Hello, world!\r\n' + 2 control characters in
    // the original stream
    assert_eq!(page.get_text(17, 128), utf16("Goodbye, world!"));
}

/// Testing that hyphen makers (0x0002) are replacing hard hyphens when the
/// word contains non-ASCII characters.
#[test]
fn bug_1029() {
    let page = text_page("bug_1029.pdf");
    const PAGE_RANGE_OFFSET: usize = 171;
    // The original text has a fi ligature, but that is broken up into two
    // characters when the PDF is processed.
    let expected = "METADATA table. When the split has committed, it noti\u{2}fi";
    assert!(PAGE_RANGE_OFFSET + expected.len() < page.count_chars());
    for (i, c) in expected.chars().enumerate() {
        assert_eq!(unicode(&page, PAGE_RANGE_OFFSET + i), c);
    }
}

#[test]
fn count_rects() {
    let page = text_page("hello_world.pdf");
    assert_eq!(text(&page), utf16(HELLO_GOODBYE_TEXT));

    let count = |start, count| page.get_rect_array(start, count).len();
    const HELLO_WORLD_END: usize = HELLO_WORLD_TEXT.len();
    const GOODBYE_WORLD_START: usize = HELLO_WORLD_END + 2; // "\r\n"
    for start in 0..HELLO_WORLD_END {
        // Always grab some part of "hello world" and some part of "goodbye
        // world".
        assert_eq!(count(start, usize::MAX), 2);

        // No characters always means 0 rects.
        assert_eq!(count(start, 0), 0);

        // 1 character stays within "hello world"
        assert_eq!(count(start, 1), 1);

        // When `start` is 0, Having `GOODBYE_WORLD_START` char count does not
        // reach "goodbye world".
        let expected_value = if start != 0 { 2 } else { 1 };
        assert_eq!(count(start, GOODBYE_WORLD_START), expected_value);

        // Extremely large character count will always return 2 rects because
        // `start` starts inside "hello world".
        assert_eq!(count(start, 500), 2);
    }

    // Now test larger start values.
    const EXPECTED_LENGTH: usize = HELLO_GOODBYE_TEXT.len();
    for start in GOODBYE_WORLD_START + 1..EXPECTED_LENGTH {
        assert_eq!(count(start, usize::MAX), 1);
        assert_eq!(count(start, 0), 0);
        assert_eq!(count(start, 1), 1);
        assert_eq!(count(start, 2), 1);
        assert_eq!(count(start, 500), 1);
    }

    // Now test start values that starts beyond the end of the text.
    for start in EXPECTED_LENGTH..100 {
        for n in [usize::MAX, 0, 1, 2, 500] {
            assert_eq!(count(start, n), 0);
        }
    }
}

/// `FPDFTextObj_GetText` for all the objects of a page.
fn texts_of_objects(name: &str) -> Vec<String> {
    let page = load_page(&open_document(name), 0);
    let text_page = TextPage::load(&page);
    page.page_objects()
        .iter()
        .map(|object| text_page.get_text_by_object(object.as_text().expect("a text object")))
        .collect()
}

#[test]
fn get_text() {
    assert_eq!(
        texts_of_objects("hello_world.pdf"),
        [HELLO_WORLD_TEXT, "Goodbye, world!"]
    );
}

#[test]
fn get_text_should_not_get_invisible_spaces() {
    assert_eq!(
        texts_of_objects("hello_world_with_invisible_spaces.pdf"),
        ["", "", "", HELLO_WORLD_TEXT, "Goodbye, world!"]
    );
}

#[test]
fn cropped_text() {
    let doc = open_document("cropped_text.pdf");
    assert_eq!(doc.get_page_count(), 4);
    for (i, side, expected_text) in [
        (0, 50.0, " world!\r\ndbye, world!"),
        (1, 50.0, " world!\r\ndbye, world!"),
        (2, 60.0, "bye, world!"),
        (3, 60.0, "bye, world!"),
    ] {
        let page = load_page(&doc, i);
        let bbox = *page.get_bbox();
        assert_eq!(bbox, FloatRect::new(side, side, 150.0, 150.0));

        let text_page = TextPage::load(&page);
        assert_eq!(text(&text_page), utf16(HELLO_GOODBYE_TEXT));
        let [left, top, right, bottom] =
            [bbox.left, bbox.top, bbox.right, bbox.bottom].map(f64::from);
        assert_eq!(
            text_page.get_bounded_text(left, top, right, bottom),
            expected_text
        );
    }
}

#[test]
fn bug_1139() {
    let page = text_page("bug_1139.pdf");
    // There is an extra control character at the beginning of the string, but
    // it should not appear in the output nor prevent extracting the text.
    assert_eq!(page.count_chars(), HELLO_GOODBYE_TEXT.len() + 1);
    assert_eq!(text(&page), utf16(HELLO_GOODBYE_TEXT));
}

#[test]
fn bug_642() {
    let page = text_page("bug_642.pdf");
    assert_eq!(page.count_chars(), 4);
    assert_eq!(text(&page), utf16("ABCD"));
}

/// Where the text in each quadrant of rotated_text.pdf begins, with its
/// first character. It has an extra space before "Goodbye".
const ROTATED_TEXT: [(usize, char); 4] = [
    (0, 'H'),
    ("Hello, ".len(), 'w'),
    ("Hello, world!\r\n ".len(), 'G'),
    ("Hello, world!\r\n Goodbye, ".len(), 'w'),
];

#[test]
fn get_char_angle() {
    let page = text_page("rotated_text.pdf");
    assert_eq!(page.count_chars(), HELLO_GOODBYE_TEXT.len() + 1);
    assert_eq!(page.get_char_angle(HELLO_GOODBYE_TEXT.len() + 2), None);
    for ((i, c), quarters) in ROTATED_TEXT.into_iter().zip([1.0, 3.0, 5.0, 7.0]) {
        assert_eq!(unicode(&page, i), c);
        assert_near(quarters * PI / 4.0, page.get_char_angle(i).unwrap());
    }
}

#[test]
fn get_font_weight() {
    let page = text_page("font_weight.pdf");
    assert_eq!(page.count_chars(), 2);
    assert_eq!(page.get_font_weight(314), None);
    // The font used for this text only specifies /StemV (80); the weight value
    // that is returned should be calculated from that (80*5 == 400).
    assert_eq!(page.get_font_weight(0), Some(400));
    // Since the font specifies /FontWeight (400), it should be used instead of
    // estimating from /StemV (82).
    assert_eq!(page.get_font_weight(1), Some(400));
}

#[test]
fn get_text_render_mode() {
    let page = text_page("text_render_mode.pdf");
    assert_eq!(page.count_chars(), 12);
    assert!(page.get_text_object(314).is_none());
    let mode = |i| page.get_text_object(i).unwrap().get_text_render_mode();
    assert_eq!(mode(0), TextRenderingMode::Fill);
    assert_eq!(mode(7), TextRenderingMode::Stroke);
}

#[test]
fn get_fill_color() {
    let page = text_page("text_color.pdf");
    assert_eq!(page.count_chars(), 1);
    assert_eq!(page.get_fill_color(314), None);
    assert_eq!(page.get_fill_color(0), Some([0xff, 0, 0, 0xff]));
}

#[test]
fn get_stroke_color() {
    let page = text_page("text_color.pdf");
    assert_eq!(page.count_chars(), 1);
    assert_eq!(page.get_stroke_color(314), None);
    assert_eq!(page.get_stroke_color(0), Some([0, 0xff, 0, 0xff]));
}

#[test]
fn get_matrix() {
    let page = text_page("font_matrix.pdf");
    assert_eq!(text(&page), utf16("A1\r\nA2\r\nA3"));
    assert_eq!(page.count_chars(), 10);

    let unit = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    let expected_matrices = [
        [12.0, 0.0, 0.0, 10.0, 66.0, 90.0],
        unit,
        [12.0, 0.0, 0.0, 10.0, 38.0, 60.0],
        unit,
        [1.0, 0.0, 0.0, 0.833_333, 60.0, 130.0],
    ];
    for (i, m) in (0..10).map(|i| (i, page.get_matrix(i).unwrap())) {
        // `EXPECT_FLOAT_EQ`
        for (a, b) in expected_matrices[i / 2]
            .into_iter()
            .zip([m.a, m.b, m.c, m.d, m.e, m.f])
        {
            assert!((a - b).abs() <= 1e-6 * f32::abs(a), "{i}: {a} {b}");
        }
    }
    assert_eq!(page.get_matrix(10), None);
}

#[test]
fn char_box() {
    let page = text_page("font_matrix.pdf");
    for i in [0, 4, 8] {
        // For a size 12 letter 'A'.
        assert_eq!(unicode(&page, i), 'A');
        // Built-in fonts.
        assert_size(8.292, 6.74, page.get_char_box(i).unwrap());
        assert_size(8.664, 11.27, page.get_loose_char_box(i).unwrap());
    }
}

#[test]
fn char_box_for_rotated_45_degrees_text() {
    let page = text_page("rotated_text.pdf");
    // Built-in fonts.
    for ((i, c), side) in ROTATED_TEXT
        .into_iter()
        .zip([11.4127, 9.6393, 11.5909, 9.6393])
    {
        assert_eq!(unicode(&page, i), c);
        assert_size(side, side, page.get_char_box(i).unwrap());
        assert_size(15.6893, 15.6893, page.get_loose_char_box(i).unwrap());
    }
}

#[test]
fn char_box_for_rotated_90_degrees_text() {
    let page = text_page("rotated_text_90.pdf");
    // Unlike hello_world.pdf, rotated_text_90.pdf has an extra CRLF after
    // "Hello," and an extra space before "Goodbye".
    // Built-in fonts.
    for (before, c, [width, height], [loose_width, loose_height]) in [
        ("", 'H', [8.196, 7.944], [8.664, 13.524]),
        ("Hello,\r\n ", 'w', [5.556, 8.076], [13.524, 8.664]),
        (
            "Hello,\r\n world!\r\n ",
            'G',
            [8.124, 8.268],
            [8.664, 13.524],
        ),
        (
            "Hello,\r\n world!\r\n Goodbye, ",
            'w',
            [5.556, 8.076],
            [13.524, 8.664],
        ),
    ] {
        let i = before.len();
        assert_eq!(unicode(&page, i), c);
        assert_size(width, height, page.get_char_box(i).unwrap());
        assert_size(
            loose_width,
            loose_height,
            page.get_loose_char_box(i).unwrap(),
        );
    }
}

#[test]
fn char_box_for_latin_extended_text() {
    let page = text_page("latin_extended.pdf");
    for (i, c, height, top) in [(0, 'Ā', 10.488, 750.238), (2, 'Ă', 10.74, 750.49)] {
        assert_eq!(unicode(&page, i), c);
        let char_box = page.get_char_box(i).unwrap();
        assert_size(7.512, height, char_box);
        assert_near(top, char_box.top);
        let loose = page.get_loose_char_box(i).unwrap();
        assert_size(7.824, 14.052, loose);
        assert_near(750.874, loose.top);
    }
}

#[test]
fn bug_402562387() {
    let page = text_page("bug_402562387.pdf");
    assert_eq!(page.count_chars(), 4);
    for i in 0..4 {
        let char_box = page.get_char_box(i).unwrap();
        let loose = page.get_loose_char_box(i).unwrap();
        assert!(loose.left <= char_box.left);
        assert!(loose.right >= char_box.right);
        assert!(loose.bottom <= char_box.bottom);
        assert!(loose.top >= char_box.top);
        assert!(loose.right - loose.left >= char_box.right - char_box.left);
        assert!(loose.top - loose.bottom >= char_box.top - char_box.bottom);
    }
}

#[test]
fn bug_399689604() {
    let page = text_page("bug_399689604.pdf");
    assert_eq!(page.is_generated(5), Some(true));
    let char_box = page.get_char_box(5).unwrap();
    assert_eq!(char_box.right - char_box.left, 0.0);
    assert_eq!(char_box.top - char_box.bottom, 0.0);
    assert_near(100.0, char_box.top);
    let loose = page.get_loose_char_box(5).unwrap();
    assert_size(0.0, 0.0, loose);
    assert_near(100.0, loose.top);
}

#[test]
fn bug_488948351() {
    let page = text_page("bug_488948351.pdf");
    assert_eq!(page.count_chars(), 2);
    for i in 0..2 {
        let char_box = page.get_char_box(i).unwrap();
        assert_size(4.944, 7.668, char_box);
        assert_near(107.584, char_box.top);
        let loose = page.get_loose_char_box(i).unwrap();
        assert_size(6.948, 14.064, loose);
        assert_near(111.4, loose.top);
    }
}

#[test]
fn bug_502757960() {
    let page = text_page("text_large_ascent_descent.pdf");
    assert_eq!(page.count_chars(), 2);

    // Built-in fonts, but for the loose boxes.
    let char_box = page.get_char_box(0).unwrap();
    assert_size(3.096, 8.436, char_box);
    assert_near(38.436, char_box.top);
    let loose = page.get_loose_char_box(0).unwrap();
    assert_size(6.672, 14.676, loose);
    assert_near(42.0, loose.top);

    let char_box = page.get_char_box(1).unwrap();
    assert_size(8.328, 7.944, char_box);
    assert_near(37.944, char_box.top);
    let loose = page.get_loose_char_box(1).unwrap();
    assert_size(8.664, 14.376, loose);
    assert_near(40.692, loose.top);
}

#[test]
fn small_type3_glyph() {
    let page = text_page("bug_1591.pdf");
    assert_eq!(page.count_chars(), 5);
    // Left, top, right and bottom.
    for (i, (c, [left, top, right, bottom])) in [
        ('1', [63.44, 61.52, 65.36, 50.0]),
        (' ', [62.008, 50.0, 62.008, 50.0]),
        ('2', [86.0, 50.24, 88.4, 50.0]),
        (' ', [86.01, 50.0, 86.01, 50.0]),
        ('1', [99.44, 61.52, 101.36, 50.0]),
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(unicode(&page, i), c);
        assert_eq!(
            page.get_char_box(i),
            Some(FloatRect::new(left, bottom, right, top))
        );
    }
}

#[test]
fn bigtable_text_extraction() {
    let page = text_page("bigtable_mini.pdf");
    let expected_text = "{fay,jeff,sanjay,wilsonh,kerr,m3b,tushar,\u{2}k es,gruber}@google.com";
    let chars: String = (0..page.count_chars()).map(|i| unicode(&page, i)).collect();
    assert_eq!(chars, expected_text);
}

#[test]
fn bigtable_text_rects() {
    // TODO(crbug.com/40448046): The PDF uses fonts [/F2, /F1, /F2, /F1] with a
    // constant size on a single line. FPDFText_CountRects() should merge the
    // text into 4 rects.
    // Built-in fonts.
    let expected_rects = [
        [7.0196, 657.8848, 10.3102, 648.9274],
        [11.0992, 657.284, 14.354, 651.16],
        [14.1264, 655.2845, 22.0348, 649.2143],
        [22.0893, 657.284, 33.7366, 649.2143],
        [33.2725, 657.284, 61.0055, 649.2143],
        [61.0511, 657.284, 97.9567, 649.9047],
        [97.9533, 655.2845, 107.6997, 651.0793],
        [107.8149, 657.284, 149.67, 649.9047],
        [149.6686, 657.284, 158.1777, 649.9047],
        [161.0256, 657.284, 193.9322, 649.2143],
        [194.4254, 657.8848, 197.716, 648.9274],
        [199.3658, 657.284, 248.6451, 649.2143],
    ];
    let page = text_page("bigtable_mini.pdf");
    assert_eq!(page.count_chars(), 65);
    let rects = page.get_rect_array(0, 65);
    assert_eq!(rects.len(), expected_rects.len());
    for (expected, rect) in expected_rects.into_iter().zip(rects) {
        assert_rect(expected, rect);
    }
}

/// The tests that only look at the text of the first page.
#[track_caller]
fn assert_text(name: &str, expected: &str) {
    assert_eq!(text_page(name).get_all_page_text(), expected);
    assert_eq!(text(&text_page(name)), utf16(expected));
}

#[test]
fn bug_1769() {
    // TODO(crbug.com/42270780): Improve text extraction.
    // The first instance of "world" is visible to the human eye and should be
    // extracted as is. The second instance is not, so how it should be
    // extracted is debatable.
    assert_text("bug_1769.pdf", "wo d wo d");
}

#[test]
fn bug_384770169() {
    assert_text("bug_384770169.pdf", "What is my favorite food?");
}

#[test]
fn bug_420508260() {
    assert_text("bug_420508260.pdf", "What is 我的 favorite 食物?");
}

#[test]
fn text_object_set_is_active() {
    let mut page = load_page(&open_document("hello_world.pdf"), 0);
    let mut text_with = |active: bool| {
        let object = Rc::get_mut(&mut page.page_objects_mut()[0]).expect("no other user");
        object.set_is_active(active);
        text(&TextPage::load(&page))
    };
    assert_eq!(text_with(true), utf16(HELLO_GOODBYE_TEXT));
    assert_eq!(text_with(false), utf16("Goodbye, world!"));
    assert_eq!(text_with(true), utf16(HELLO_GOODBYE_TEXT));
}

#[test]
fn bug_425244539() {
    assert_text("bug_425244539.pdf", "hello");
    let page = text_page("bug_425244539.pdf");
    let mut search = page.find_start("hello", NONE, Some(0));
    assert_eq!(found(&search), (22, 0));
    assert!(search.find_next());
    assert_eq!(found(&search), (22, 5));
}

#[test]
fn bug_431824298() {
    // TODO(crbug.com/431824298): 0xfffe should be a dash.
    let expected = "-hello-\r\n-world\u{fffe}\u{501f}\u{6b3e}";
    assert_text("bug_431824298.pdf", expected);
    let page = text_page("bug_431824298.pdf");
    let mut search = page.find_start("-world-", NONE, Some(0));
    assert_eq!(found(&search), (0, 0));
    // TODO(crbug.com/431824298): Once 0xfffe is a dash, this search should
    // succeed.
    assert!(!search.find_next());
    assert_eq!(found(&search), (0, 0));
}

#[test]
fn whitespace_char_count() {
    // TODO(crbug.com/40643656): FPDFText_CountChars() should return 1.
    assert_eq!(text_page("whitespace.pdf").count_chars(), 0);
}

#[test]
fn bug_444176962() {
    // TODO(crbug.com/444176962): Should be "local act".
    assert_text("bug_444176962.pdf", "localact");
}

#[test]
fn bug_491161396() {
    assert_text("bug_491161396.pdf", HELLO_WORLD_TEXT);
}

#[test]
fn bug_491516663() {
    assert_text("bug_491516663.pdf", HELLO_WORLD_TEXT);
}

#[test]
fn bug_554790604() {
    // The document's ToUnicode CMap is a catch-all bfrange followed by
    // overrides for individual codes. Per Adobe TN #5014 the later entries
    // win, so the page reads as accented characters rather than the range's
    // identity mapping.
    assert_text(
        "bug_554790604.pdf",
        "\u{f3}\u{ba}\u{20ac}\u{ed}\u{ba}XAB\u{e9}\u{ea}",
    );
}

/// שלום, in logical order.
const SHALOM: &str = "\u{5e9}\u{5dc}\u{5d5}\u{5dd}";
/// מים, in logical order.
const MAYIM: &str = "\u{5de}\u{5d9}\u{5dd}";

#[test]
fn actual_text_rtl() {
    let lines = [
        format!("Hello is {SHALOM}"),
        format!("Water is water {MAYIM}"),
        // TODO(crbug.com/525087036): Should be {0x05dd, '[', ')'}, since
        // /ActualText should not be modified.
        "Mirrored \u{5dd}](".to_string(),
        // Pure RTL case:
        SHALOM.to_string(),
        // Predominantly RTL case:
        // TODO(crbug.com/525087036): The two RTL segments should trade places.
        format!("{MAYIM} Ha {SHALOM}"),
        // Tie-Breaker case:
        format!("He {SHALOM}"),
        // Pure LTR text in /ActualText case:
        "Pure pdf".to_string(),
        // RTL followed by LTR in /ActualText case:
        format!("Hi {SHALOM} hi"),
        // LTR followed by RTL in /ActualText case:
        format!("Ho ho {SHALOM}"),
        // RTL, LTR, RTL in /ActualText case:
        format!("Hu {SHALOM} Ha {MAYIM}"),
        // LTR, RTL, LTR in /ActualText case:
        format!("Na Hi {SHALOM} Go"),
        // Pure LTR /ActualText mixed with surrounding RTL text segments case:
        format!("{SHALOM} Ne LTR {MAYIM}"),
        // Literal RTL text followed by RTL /ActualText case:
        format!("{SHALOM}\u{5d1}\u{5df}"),
    ];
    assert_text("actual_text_rtl.pdf", &lines.join("\r\n"));
}

/// Like `actual_text_rtl`, but the /ActualText spans mark RTL glyphs instead
/// of Latin ones, which takes different code paths in `TextPage`, and the
/// /ActualText also contains numbers and punctuation.
#[test]
fn actual_text_on_rtl_glyphs_with_numbers_and_punctuation() {
    let lines = [
        // בין (literal text):
        "\u{5d1}\u{5d9}\u{5df}",
        // TODO(crbug.com/525087036): Should be {0x05d1, 0x05d9, 0x05df}.
        "\u{5df}\u{5d9}\u{5d1}",
        // TODO(crbug.com/525087036): Should be
        // {0x05d1, '\'', 0x05d9, 0x05df, '.'}.
        "\u{5d1}'\u{5df}\u{5d9}.",
        // TODO(crbug.com/525087036): Should be
        // {0x05d1, 0x05d9, 0x05df, '1', '2', '3'}.
        "\u{5df}\u{5d9}\u{5d1}321",
        // TODO(crbug.com/525087036): Should be {'H', 'e', 'l', 'l', 'o', ' ',
        // 'w', 'o', 'r', 'l', 'd', ' ', 0x05d1, 0x05d9, 0x05df, '.'}.
        "Hello world .\u{5df}\u{5d9}\u{5d1}",
        // TODO(crbug.com/525087036): Should be
        // {'1', '-', ' ', 0x05d1, 0x05d9, 0x05df}.
        "-1 \u{5df}\u{5d9}\u{5d1}",
    ];
    assert_text("actual_text_rtl_glyphs.pdf", &lines.join("\r\n"));
}

#[test]
fn arabic() {
    assert_text(
        "arabic.pdf",
        "\u{627}\u{644}\u{628}\u{62d}\u{631} \u{627}\u{644}\u{623}\u{632}\u{631}\u{642}",
    );
}

#[test]
fn arabic_actual_text_ordering() {
    // The 4 pages represent 4 PDF variants containing the Arabic word "بِسْمِ",
    // testing combinations of visual vs logical span order and diacritic vs
    // base character stream order within each span. All 4 should have the exact
    // same extracted text.
    //
    // Variant 2 (visual order of spans, base character first within span)
    // is the only one that extracts correctly.
    //
    // TODO(crbug.com/525093248): Text extraction for the remaining variants
    // currently produces differing results with unintended linebreaks/spaces
    // and reversed characters within spans.
    let expected_pages = [
        "\u{650}\u{645}\r\n\u{628}\u{650}\u{633}\u{652}",
        "\u{628}\u{650}\u{633}\u{652}\u{645}\u{650}",
        "\u{628}\u{650}\u{633}\u{652} \u{650}\u{628}\r\n\u{645}\u{650}",
        "\u{628}\u{650}\u{633}\u{652} \u{628}\u{650}\r\n\u{633}\u{652}\u{645}\u{650}\r\n\
         \u{650}\u{645}",
    ];
    let doc = open_document("arabic_actual_text_ordering.pdf");
    for (i, expected) in (0..).zip(expected_pages) {
        let page = TextPage::load(&load_page(&doc, i));
        assert_eq!(page.get_all_page_text(), expected, "page {i}");
    }
}

#[test]
fn rtl_multi_char_glyph() {
    assert_text(
        "rtl_multi_char_glyph.pdf",
        // TODO(crbug.com/575985355): Should be سلام کلاس لاله, with lam and
        // alef in ToUnicode order.
        "\u{633}\u{627}\u{644}\u{645} \u{6a9}\u{627}\u{644}\u{633} \
         \u{627}\u{644}\u{644}\u{647}\r\n\
         \u{633}\u{644}\u{627}\u{645} \u{6a9}\u{644}\u{627}\u{633} \
         \u{644}\u{627}\u{644}\u{647}",
    );
}

/// The text of a new document with one text object, where PDFium's tests make
/// one with the functions for editing.
fn text_of_new_page(width: f64, height: f64, matrix: &str, text: &str) -> TextPage {
    let content = format!("BT /F1 12 Tf {matrix} Tm ({text}) Tj ET");
    let objects = [
        "<</Type/Catalog/Pages 2 0 R>>".to_string(),
        "<</Type/Pages/Kids[3 0 R]/Count 1>>".to_string(),
        format!(
            "<</Type/Page/Parent 2 0 R/MediaBox[0 0 {width} {height}]/Contents 4 0 R\
             /Resources<</Font<</F1<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>>>>>>>"
        ),
        format!("<</Length {}>>stream\n{content}\nendstream", content.len()),
    ];
    let mut file = "%PDF-1.7\n".to_string();
    let mut xref = "xref\n0 5\n0000000000 65535 f \n".to_string();
    for (number, object) in (1..).zip(objects) {
        xref += &format!("{:010} 00000 n \n", file.len());
        file += &format!("{number} 0 obj\n{object}\nendobj\n");
    }
    let start = file.len();
    file += &format!("{xref}trailer<</Size 5/Root 1 0 R>>\nstartxref\n{start}\n%%EOF\n");
    TextPage::load(&load_page(&load_document(file.into_bytes()), 0))
}

#[test]
fn overflowing_line_height() {
    let page = text_of_new_page(500.0, 750.0, "1 0 0 200000000 100 100", "X");
    assert_eq!(text(&page), utf16("X"));
}

#[test]
fn overflowing_page_dimensions() {
    for (width, height) in [(3_000_000_000.0, 750.0), (500.0, 3_000_000_000.0)] {
        let page = text_of_new_page(width, height, "1 0 0 1 100 300", "Hello");
        assert_eq!(text(&page), utf16("Hello"));
    }
}

#[test]
fn bug_588752146() {
    // TODO(crbug.com/588752146): FPDFText_GetText() should extract
    // "Foo Bar Qux".
    assert_text("bug_588752146.pdf", "Foo Qux");
}
