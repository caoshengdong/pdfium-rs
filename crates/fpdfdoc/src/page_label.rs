// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfdoc/cpdf_pagelabel.cpp, cpdf_pagelabel.h

//! Page labels.

use fxcrt::{ByteString, widestring};
use parser::Document;

use crate::number_tree::NumberTree;

/// `pdfium::catalog::kPageLabels`
const CATALOG_PAGE_LABELS: &str = "PageLabels";

/// `MakeRoman`: the number in lower case roman numerals. Nothing for a
/// number below 1; a million and more start again.
fn make_roman(mut num: i32) -> String {
    const ARABIC: [i32; 13] = [1000, 900, 500, 400, 100, 90, 50, 40, 10, 9, 5, 4, 1];
    const ROMAN: [&str; 13] = [
        "m", "cm", "d", "cd", "c", "xc", "l", "xl", "x", "ix", "v", "iv", "i",
    ];
    const MAX_NUM: i32 = 1_000_000;

    num %= MAX_NUM;
    let mut i = 0;
    let mut result = String::with_capacity(10); // Should cover most use cases.
    while num > 0 {
        while num >= ARABIC[i] {
            num -= ARABIC[i];
            result.push_str(ROMAN[i]);
        }
        i += 1;
    }
    result
}

/// `MakeLetters`: the number as letters: a to z, then aa to zz, and so on.
/// Nothing for 0; the count of letters starts again at a thousand.
fn make_letters(mut num: i32) -> String {
    if num == 0 {
        return String::new();
    }

    const MAX_COUNT: i32 = 1000;
    const LETTER_COUNT: i32 = 26;
    // `--num`, which PDFium leaves to overflow for the smallest number.
    num = num.wrapping_sub(1);

    let count = (num / LETTER_COUNT + 1) % MAX_COUNT;
    // For a negative number the remainder is negative and the character is
    // one before 'a', as it is in PDFium.
    let ch = char::from_u32((i32::from(b'a') + num % LETTER_COUNT) as u32).unwrap_or('a');
    // PDFium asks for a buffer of `count` characters, which a negative
    // count makes impossibly large; here such a label has no letters.
    let Ok(count) = usize::try_from(count) else {
        return String::new();
    };
    std::iter::repeat_n(ch, count).collect()
}

/// `GetLabelNumPortion`
fn get_label_num_portion(num: i32, style: &ByteString) -> String {
    if style.is_empty() {
        return String::new();
    }
    if *style == "D" {
        return widestring::format_integer(num);
    }
    if *style == "R" {
        let mut result = make_roman(num);
        widestring::make_upper(&mut result);
        return result;
    }
    if *style == "r" {
        return make_roman(num);
    }
    if *style == "A" {
        let mut result = make_letters(num);
        widestring::make_upper(&mut result);
        return result;
    }
    if *style == "a" {
        return make_letters(num);
    }
    String::new()
}

/// `CPDF_PageLabel`: the labels of the pages of a document (/PageLabels).
#[derive(Clone, Copy)]
pub struct PageLabel<'a> {
    doc: &'a Document,
}

impl<'a> PageLabel<'a> {
    /// `CPDF_PageLabel(CPDF_Document* doc)`
    pub fn new(doc: &'a Document) -> Self {
        PageLabel { doc }
    }

    /// `CPDF_PageLabel::GetLabel`: the label of the page with this index,
    /// from 0. `None` if the document has no page labels or no such page. A
    /// page that the labels do not cover has its number, from 1, as its
    /// label.
    pub fn get_label(&self, page_index: i32) -> Option<String> {
        if page_index < 0 || page_index >= self.doc.get_page_count() {
            return None;
        }

        let root_dict = self.doc.get_root()?;
        let labels_dict = root_dict.get_dict_for(CATALOG_PAGE_LABELS)?;

        let number_tree = NumberTree::new(labels_dict);
        let lower_bound = number_tree.get_lower_bound(page_index);
        let label = lower_bound.and_then(|lower_bound| {
            let label_dict = lower_bound.value?.as_dictionary().cloned()?;
            Some((lower_bound.key, label_dict))
        });
        let Some((key, label_dict)) = label else {
            return Some(widestring::format_integer(page_index + 1));
        };

        let mut label = String::new();
        if label_dict.key_exist("P") {
            label = label_dict.get_unicode_text_for("P");
        }

        let style = label_dict.get_byte_string_for_or("S", "");
        // PDFium leaves this to overflow.
        let label_number = page_index
            .wrapping_sub(key)
            .wrapping_add(label_dict.get_integer_for_or("St", 1));
        label.push_str(&get_label_num_portion(label_number, &style));
        Some(label)
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fpdfdoc/cpdf_pagelabel_unittest.cpp

    use super::*;
    use parser::{Array, Dictionary, Name, Number, PdfString};
    use std::rc::Rc;

    struct NumValue {
        style: Option<&'static str>,
        prefix: Option<&'static str>,
        starting_number: Option<i32>,
    }

    fn add_num_key_value(nums: &Array, key: i32, value: NumValue) {
        nums.append(Number::new_int(key));
        let page_label_dict = Dictionary::new();
        nums.append(&page_label_dict);
        page_label_dict.set_for("Type", Name::new("PageLabel"));
        if let Some(style) = value.style {
            page_label_dict.set_for("S", Name::new(style));
        }
        if let Some(prefix) = value.prefix {
            page_label_dict.set_for("P", PdfString::new(prefix.into()));
        }
        if let Some(starting_number) = value.starting_number {
            page_label_dict.set_for("St", Number::new_int(starting_number));
        }
    }

    fn add_limits_array(node: &Dictionary, least: i32, greatest: i32) {
        let limits = Array::new();
        limits.append(Number::new_int(least));
        limits.append(Number::new_int(greatest));
        node.set_for("Limits", limits);
    }

    /// `SetNewFor<CPDF_Array>` and `AppendNew<CPDF_Dictionary>`.
    fn new_array_for(dict: &Dictionary, key: &str) -> Rc<Array> {
        let array = Array::new();
        dict.set_for(key, &array);
        array
    }

    fn append_new_dict(array: &Array) -> Rc<Dictionary> {
        let dict = Dictionary::new();
        array.append(&dict);
        dict
    }

    fn fill_page_labels_tree_dict(page_labels_root: &Dictionary) {
        const KIDS: &str = "Kids";
        const NUMS: &str = "Nums";

        let page_labels_root_kids = new_array_for(page_labels_root, KIDS);
        let kid1 = append_new_dict(&page_labels_root_kids);

        add_limits_array(&kid1, 0, 8000);
        let kids1_kids = new_array_for(&kid1, KIDS);
        let grand_kid2 = append_new_dict(&kids1_kids);
        let grand_kid3 = append_new_dict(&kids1_kids);

        add_limits_array(&grand_kid2, 0, 5000);
        let grand_kid2_kids = new_array_for(&grand_kid2, KIDS);
        let great_grand_kid4 = append_new_dict(&grand_kid2_kids);
        let great_grand_kid5 = append_new_dict(&grand_kid2_kids);

        add_limits_array(&grand_kid3, 8000, 8000);
        let nums = new_array_for(&grand_kid3, NUMS);
        add_num_key_value(
            &nums,
            8000,
            NumValue {
                style: None,
                prefix: Some("x"),
                starting_number: None,
            },
        );

        add_limits_array(&great_grand_kid4, 0, 900);
        let nums = new_array_for(&great_grand_kid4, NUMS);
        add_num_key_value(
            &nums,
            0,
            NumValue {
                style: Some("R"),
                prefix: None,
                starting_number: None,
            },
        );
        add_num_key_value(
            &nums,
            100,
            NumValue {
                style: Some("A"),
                prefix: Some("abc"),
                starting_number: Some(5),
            },
        );
        add_num_key_value(
            &nums,
            900,
            NumValue {
                style: Some("D"),
                prefix: None,
                starting_number: Some(999),
            },
        );

        add_limits_array(&great_grand_kid5, 3000, 5000);
        let nums = new_array_for(&great_grand_kid5, NUMS);
        add_num_key_value(
            &nums,
            3000,
            NumValue {
                style: Some("r"),
                prefix: None,
                starting_number: None,
            },
        );
        add_num_key_value(
            &nums,
            5000,
            NumValue {
                style: Some("a"),
                prefix: None,
                starting_number: None,
            },
        );
    }

    /// `PageLabelTest::SetUp`. PDFium makes 10001 pages; the labels only ask
    /// for their count.
    fn set_up() -> Rc<Document> {
        let root_dict = Dictionary::new();
        root_dict.set_for("Pages", Dictionary::new());
        let page_labels_dict = Dictionary::new();
        root_dict.set_for("PageLabels", &page_labels_dict);
        fill_page_labels_tree_dict(&page_labels_dict);

        let doc = Document::new(None, None);
        doc.set_root_for_testing(Some(root_dict));
        doc.resize_page_list_for_testing(10001);
        doc
    }

    #[test]
    fn page_label_test_get_label() {
        let doc = set_up();
        let page_label = PageLabel::new(&doc);
        let label = |page_index: i32| page_label.get_label(page_index);
        assert_eq!(label(-1), None);
        assert_eq!(label(0).as_deref(), Some("I"));
        assert_eq!(label(1).as_deref(), Some("II"));
        assert_eq!(label(37).as_deref(), Some("XXXVIII"));
        assert_eq!(label(99).as_deref(), Some("C"));
        assert_eq!(label(100).as_deref(), Some("abcE"));
        assert_eq!(label(101).as_deref(), Some("abcF"));
        assert_eq!(label(525).as_deref(), Some("abcNNNNNNNNNNNNNNNNN"));
        assert_eq!(
            label(899).as_deref(),
            Some("abcXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXX")
        );
        assert_eq!(label(900).as_deref(), Some("999"));
        assert_eq!(label(901).as_deref(), Some("1000"));
        assert_eq!(label(1234).as_deref(), Some("1333"));
        assert_eq!(label(2999).as_deref(), Some("3098"));
        assert_eq!(label(3000).as_deref(), Some("i"));
        assert_eq!(label(3001).as_deref(), Some("ii"));
        assert_eq!(label(3579).as_deref(), Some("dlxxx"));
        assert_eq!(label(4999).as_deref(), Some("mm"));
        assert_eq!(label(5000).as_deref(), Some("a"));
        assert_eq!(label(5001).as_deref(), Some("b"));
        assert_eq!(
            label(7654).as_deref(),
            Some(
                "ccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc\
                 cccccccccccccccccccccccccccccccccccccccccccc"
            )
        );
        assert_eq!(
            label(7999).as_deref(),
            Some(
                "jjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjj\
                 jjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjj"
            )
        );
        assert_eq!(label(8000).as_deref(), Some("x"));
        assert_eq!(label(8001).as_deref(), Some("x"));
        assert_eq!(label(10000).as_deref(), Some("x"));
        assert_eq!(label(10001), None);
    }

    #[test]
    fn page_label_test_get_label_perf() {
        let doc = set_up();
        let page_label = PageLabel::new(&doc);
        for i in 0..10001 {
            page_label.get_label(i);
        }
    }

    #[test]
    fn numbers_out_of_range() {
        assert_eq!(make_roman(0), "");
        assert_eq!(make_roman(-3), "");
        assert_eq!(make_roman(1_000_004), "iv");
        assert_eq!(make_roman(3999), "mmmcmxcix");
        assert_eq!(make_letters(0), "");
        assert_eq!(make_letters(26), "z");
        assert_eq!(make_letters(27), "aa");
        // 1000 letters would be next: the count starts again.
        assert_eq!(make_letters(26 * 999), "z".repeat(999));
        assert_eq!(make_letters(26 * 999 + 1), "");
        // What PDFium gives for a negative number.
        assert_eq!(make_letters(-5), "[");
        assert_eq!(make_letters(-100), "");
        // The smallest number wraps around to the greatest.
        assert_eq!(make_letters(i32::MIN), "x".repeat(525));
        assert_eq!(get_label_num_portion(-7, &"D".into()), "-7");
        assert_eq!(get_label_num_portion(4, &"X".into()), "");
    }

    #[test]
    fn no_labels_and_pages_not_covered() {
        let doc = Document::new(None, None);
        assert_eq!(PageLabel::new(&doc).get_label(0), None);

        let root_dict = Dictionary::new();
        doc.set_root_for_testing(Some(Rc::clone(&root_dict)));
        doc.resize_page_list_for_testing(4);
        assert_eq!(PageLabel::new(&doc).get_label(0), None);

        // The labels start at the third page.
        let page_labels_dict = Dictionary::new();
        let nums = new_array_for(&page_labels_dict, "Nums");
        add_num_key_value(
            &nums,
            2,
            NumValue {
                style: Some("D"),
                prefix: Some("A-"),
                starting_number: None,
            },
        );
        root_dict.set_for("PageLabels", page_labels_dict);
        let page_label = PageLabel::new(&doc);
        assert_eq!(page_label.get_label(0).as_deref(), Some("1"));
        assert_eq!(page_label.get_label(1).as_deref(), Some("2"));
        assert_eq!(page_label.get_label(2).as_deref(), Some("A-1"));
        assert_eq!(page_label.get_label(3).as_deref(), Some("A-2"));
        assert_eq!(page_label.get_label(4), None);
    }
}
