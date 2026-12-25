// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfdoc/cpdf_bookmark.cpp, cpdf_bookmark.h

//! The items of a document's outline.

use std::rc::Rc;

use parser::{Dictionary, Document, to_string};

use crate::action::Action;
use crate::dest::Dest;

/// `FX_RGB_STRUCT<float>`: a colour as `CPDF_Bookmark::GetColor` gives it,
/// the three numbers as the file has them.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RgbColor {
    pub red: f32,
    pub green: f32,
    pub blue: f32,
}

/// `CPDF_Bookmark`: an item of the outline, which is a dictionary. The
/// bookmark without a dictionary is what the items of the top level are the
/// children of.
#[derive(Debug, Clone, Default)]
pub struct Bookmark {
    dict: Option<Rc<Dictionary>>,
}

impl Bookmark {
    /// `CPDF_Bookmark(RetainPtr<const CPDF_Dictionary> dict)`, and
    /// `CPDF_Bookmark()` for `None`.
    pub fn new(dict: Option<Rc<Dictionary>>) -> Self {
        Bookmark { dict }
    }

    /// `CPDF_Bookmark::GetDict`
    pub fn get_dict(&self) -> Option<&Rc<Dictionary>> {
        self.dict.as_ref()
    }

    /// `CPDF_Bookmark::GetTitle`: the title, with its control characters
    /// made spaces.
    pub fn get_title(&self) -> String {
        let Some(dict) = &self.dict else {
            return String::new();
        };

        let Some(string) = to_string(dict.get_direct_object_for("Title")) else {
            return String::new();
        };

        let title = string.get_unicode_text();
        // `std::max(wc, wchar_t{0x20})`
        title.chars().map(|wc| wc.max('\u{20}')).collect()
    }

    /// `CPDF_Bookmark::GetDest`: the destination of the item (/Dest). An
    /// item may have an action instead, see [`get_action`](Self::get_action).
    pub fn get_dest(&self, document: &Document) -> Dest {
        let Some(dict) = &self.dict else {
            return Dest::new(None);
        };
        Dest::create(document, dict.get_direct_object_for("Dest"))
    }

    /// `CPDF_Bookmark::GetAction`: the action of the item (/A).
    pub fn get_action(&self) -> Action {
        Action::new(self.dict.as_ref().and_then(|dict| dict.get_dict_for("A")))
    }

    /// `CPDF_Bookmark::GetColor`: the colour of the title (/C), if it is an
    /// array of three. The numbers are not checked to be in range.
    pub fn get_color(&self) -> Option<RgbColor> {
        let rgb_array = self.dict.as_ref()?.get_array_for("C")?;
        if rgb_array.size() != 3 {
            return None;
        }

        // PDFium takes it that the three elements are numbers; here an
        // array with anything else has no colour.
        let red = rgb_array.get_number_at(0)?.get_number();
        let green = rgb_array.get_number_at(1)?.get_number();
        let blue = rgb_array.get_number_at(2)?.get_number();
        Some(RgbColor { red, green, blue })
    }

    /// `CPDF_Bookmark::GetStyle`: the style of the title (/F): bit 1 is
    /// italic, bit 2 bold.
    pub fn get_style(&self) -> i32 {
        self.dict
            .as_ref()
            .map_or(0, |dict| dict.get_integer_for("F"))
    }

    /// `CPDF_Bookmark::GetCount`: the number of items below this one that
    /// are shown when it is open (/Count), negative when it is closed.
    /// PDFium takes it that there is a dictionary; here the count is 0
    /// without one.
    pub fn get_count(&self) -> i32 {
        self.dict
            .as_ref()
            .map_or(0, |dict| dict.get_integer_for("Count"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::ActionType;
    use fxcrt::ByteString;
    use parser::{Array, Name, Number, PdfString};

    #[test]
    fn no_dictionary() {
        let doc = Document::new(None, None);
        let bookmark = Bookmark::new(None);
        assert!(bookmark.get_dict().is_none());
        assert!(bookmark.get_title().is_empty());
        assert!(bookmark.get_dest(&doc).get_array().is_none());
        assert!(!bookmark.get_action().has_dict());
        assert!(bookmark.get_color().is_none());
        assert_eq!(bookmark.get_style(), 0);
        assert_eq!(bookmark.get_count(), 0);
    }

    #[test]
    fn title_is_cleaned() {
        let dict = Dictionary::new();
        let bookmark = Bookmark::new(Some(Rc::clone(&dict)));
        assert!(bookmark.get_title().is_empty());

        dict.set_for("Title", PdfString::new("A\tb\r\nc".into()));
        assert_eq!(bookmark.get_title(), "A b  c");

        // UTF-16BE with a byte order mark.
        dict.set_for(
            "Title",
            PdfString::new(ByteString::from(
                &[0xFE, 0xFF, 0x00, b'A', 0x00, 0x0A, 0x20, 0xAC][..],
            )),
        );
        assert_eq!(bookmark.get_title(), "A \u{20AC}");

        // A name is no title.
        dict.set_for("Title", Name::new("Chapter"));
        assert!(bookmark.get_title().is_empty());
    }

    #[test]
    fn colour_style_count() {
        let dict = Dictionary::new();
        let bookmark = Bookmark::new(Some(Rc::clone(&dict)));
        assert!(bookmark.get_color().is_none());

        let array = Array::new();
        array.append(Number::new_float(1.0));
        array.append(Number::new_float(0.5));
        dict.set_for("C", &array);
        assert!(bookmark.get_color().is_none());
        array.append(Number::new_int(2));
        assert_eq!(
            bookmark.get_color(),
            Some(RgbColor {
                red: 1.0,
                green: 0.5,
                blue: 2.0
            })
        );
        array.set_at(1, Name::new("x"));
        assert!(bookmark.get_color().is_none());

        dict.set_for("F", Number::new_int(3));
        dict.set_for("Count", Number::new_int(-4));
        assert_eq!(bookmark.get_style(), 3);
        assert_eq!(bookmark.get_count(), -4);
    }

    #[test]
    fn dest_and_action() {
        let doc = Document::new(None, None);
        let dict = Dictionary::new();
        let bookmark = Bookmark::new(Some(Rc::clone(&dict)));

        let dest = Array::new();
        dest.append(Number::new_int(2));
        dict.set_for("Dest", &dest);
        assert_eq!(bookmark.get_dest(&doc).get_dest_page_index(&doc), 2);

        let action = Dictionary::new();
        action.set_for("S", Name::new("URI"));
        dict.set_for("A", action);
        assert_eq!(bookmark.get_action().get_type(), ActionType::Uri);
    }
}
