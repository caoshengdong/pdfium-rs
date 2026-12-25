// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfdoc/cpdf_action.cpp, cpdf_action.h

//! Actions.

use std::rc::Rc;

use fxcrt::{ByteString, widestring};
use parser::utility::validate_dict_optional_type;
use parser::{Dictionary, Document, Object};

use crate::dest::Dest;
use crate::file_spec::FileSpec;

/// `pdfium::stream::kF`
const STREAM_F: &str = "F";

/// `kActionTypeStrings`: the names of the action types, from
/// [`ActionType::GoTo`] on.
const ACTION_TYPE_STRINGS: [&str; 18] = [
    "GoTo",
    "GoToR",
    "GoToE",
    "Launch",
    "Thread",
    "URI",
    "Sound",
    "Movie",
    "Hide",
    "Named",
    "SubmitForm",
    "ResetForm",
    "ImportData",
    "JavaScript",
    "SetOCGState",
    "Rendition",
    "Trans",
    "GoTo3DView",
];

/// `CPDF_Action::Type`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ActionType {
    Unknown = 0,
    GoTo,
    GoToR,
    GoToE,
    Launch,
    Thread,
    Uri,
    Sound,
    Movie,
    Hide,
    Named,
    SubmitForm,
    ResetForm,
    ImportData,
    JavaScript,
    SetOcgState,
    Rendition,
    Trans,
    GoTo3DView,
}

impl ActionType {
    /// `CPDF_Action::Type::kLast`
    pub const LAST: ActionType = ActionType::GoTo3DView;

    /// The types in the order of their values.
    const ALL: [ActionType; 19] = [
        ActionType::Unknown,
        ActionType::GoTo,
        ActionType::GoToR,
        ActionType::GoToE,
        ActionType::Launch,
        ActionType::Thread,
        ActionType::Uri,
        ActionType::Sound,
        ActionType::Movie,
        ActionType::Hide,
        ActionType::Named,
        ActionType::SubmitForm,
        ActionType::ResetForm,
        ActionType::ImportData,
        ActionType::JavaScript,
        ActionType::SetOcgState,
        ActionType::Rendition,
        ActionType::Trans,
        ActionType::GoTo3DView,
    ];
}

/// `CPDF_Action`: an action, which is a dictionary, or nothing.
#[derive(Debug, Clone, Default)]
pub struct Action {
    dict: Option<Rc<Dictionary>>,
}

impl Action {
    /// `CPDF_Action(RetainPtr<const CPDF_Dictionary> dict)`
    pub fn new(dict: Option<Rc<Dictionary>>) -> Self {
        Action { dict }
    }

    /// `CPDF_Action::HasDict`
    pub fn has_dict(&self) -> bool {
        self.dict.is_some()
    }

    /// `CPDF_Action::GetDict`
    pub fn get_dict(&self) -> Option<&Rc<Dictionary>> {
        self.dict.as_ref()
    }

    /// `CPDF_Action::GetType`: the type that /S names. Unknown where /S is
    /// not a name of the dictionary itself, or /Type is there and is not
    /// /Action.
    pub fn get_type(&self) -> ActionType {
        // See ISO 32000-1:2008 spec, table 193.
        if !validate_dict_optional_type(self.dict.as_deref(), b"Action") {
            return ActionType::Unknown;
        }
        let Some(dict) = &self.dict else {
            return ActionType::Unknown;
        };

        let action_type = dict.get_name_for("S");
        if action_type.is_empty() {
            return ActionType::Unknown;
        }

        const _: () = assert!(ACTION_TYPE_STRINGS.len() == ActionType::LAST as usize);
        for (i, name) in ACTION_TYPE_STRINGS.iter().enumerate() {
            if action_type == *name {
                return ActionType::ALL[i + 1];
            }
        }
        ActionType::Unknown
    }

    /// `CPDF_Action::GetDest`: the destination of a GoTo, GoToR or GoToE
    /// action.
    pub fn get_dest(&self, doc: &Document) -> Dest {
        let action_type = self.get_type();
        if action_type != ActionType::GoTo
            && action_type != ActionType::GoToR
            && action_type != ActionType::GoToE
        {
            return Dest::new(None);
        }
        let Some(dict) = &self.dict else {
            return Dest::new(None);
        };
        Dest::create(doc, dict.get_direct_object_for("D"))
    }

    /// `CPDF_Action::GetFilePath`: the file that a GoToR, GoToE, Launch,
    /// SubmitForm or ImportData action names.
    pub fn get_file_path(&self) -> String {
        let action_type = self.get_type();
        if action_type != ActionType::GoToR
            && action_type != ActionType::GoToE
            && action_type != ActionType::Launch
            && action_type != ActionType::SubmitForm
            && action_type != ActionType::ImportData
        {
            return String::new();
        }
        let Some(dict) = &self.dict else {
            return String::new();
        };

        if let Some(file) = dict.get_direct_object_for(STREAM_F) {
            return FileSpec::new(file).get_file_name();
        }

        if action_type != ActionType::Launch {
            return String::new();
        }

        let Some(win_dict) = dict.get_dict_for("Win") else {
            return String::new();
        };

        widestring::from_def_ansi(win_dict.get_byte_string_for(STREAM_F).as_bytes())
    }

    /// `CPDF_Action::GetURI`: the URI of a URI action, as the bytes that the
    /// file has: a caller cannot count on an encoding. A URI without a
    /// scheme (one with no colon, or with one at its start) comes after the
    /// /Base of the document's /URI dictionary.
    pub fn get_uri(&self, doc: &Document) -> ByteString {
        if self.get_type() != ActionType::Uri {
            return ByteString::new();
        }
        let Some(dict) = &self.dict else {
            return ByteString::new();
        };

        let mut uri = dict.get_byte_string_for("URI");
        // PDFium takes it that the document has a root here.
        let uri_dict = doc.get_root().and_then(|root| root.get_dict_for("URI"));
        if let Some(uri_dict) = uri_dict {
            let result = uri.find(":");
            if result.is_none_or(|position| position == 0) {
                let base = uri_dict.get_direct_object_for("Base");
                if let Some(base) = base
                    && (base.is_string() || base.is_stream())
                {
                    uri = base.get_string() + &uri;
                }
            }
        }
        uri
    }

    /// `CPDF_Action::GetHideStatus`
    pub fn get_hide_status(&self) -> bool {
        // PDFium takes it that there is a dictionary, here and in the next
        // three.
        self.dict
            .as_ref()
            .is_none_or(|dict| dict.get_boolean_for("H", true))
    }

    /// `CPDF_Action::GetNamedAction`
    pub fn get_named_action(&self) -> ByteString {
        self.dict
            .as_ref()
            .map(|dict| dict.get_byte_string_for("N"))
            .unwrap_or_default()
    }

    /// `CPDF_Action::GetFlags`
    pub fn get_flags(&self) -> u32 {
        self.dict
            .as_ref()
            .map_or(0, |dict| dict.get_integer_for("Flags") as u32)
    }

    /// `CPDF_Action::HasFields`
    pub fn has_fields(&self) -> bool {
        self.dict
            .as_ref()
            .is_some_and(|dict| dict.key_exist("Fields"))
    }

    /// `CPDF_Action::GetAllFields`: the fields that the action is about:
    /// the /T of a Hide action, the /Fields of another.
    pub fn get_all_fields(&self) -> Vec<Object> {
        let mut result = Vec::new();
        let Some(dict) = &self.dict else {
            return result;
        };

        let action_type = dict.get_byte_string_for("S");
        let fields = if action_type == "Hide" {
            dict.get_direct_object_for("T")
        } else {
            dict.get_array_for("Fields").map(Object::from)
        };
        let Some(fields) = fields else {
            return result;
        };

        if fields.is_dictionary() || fields.is_string() {
            result.push(fields);
            return result;
        }

        let Some(array) = fields.as_array() else {
            return result;
        };

        for i in 0..array.size() {
            if let Some(obj) = array.get_direct_object_at(i) {
                result.push(obj);
            }
        }
        result
    }

    /// `CPDF_Action::MaybeGetJavaScript`: differentiates between empty JS
    /// entry and no JS entry.
    pub fn maybe_get_javascript(&self) -> Option<String> {
        let object = self.get_javascript_object()?;
        Some(object.get_unicode_text())
    }

    /// `CPDF_Action::GetJavaScript`: returns empty string for empty JS
    /// entry and no JS entry.
    pub fn get_javascript(&self) -> String {
        self.get_javascript_object()
            .map(|object| object.get_unicode_text())
            .unwrap_or_default()
    }

    /// `CPDF_Action::GetSubActionsCount`: the number of actions in /Next.
    pub fn get_sub_actions_count(&self) -> usize {
        let Some(dict) = &self.dict else {
            return 0;
        };
        if !dict.key_exist("Next") {
            return 0;
        }

        let Some(next) = dict.get_direct_object_for("Next") else {
            return 0;
        };
        if next.is_dictionary() {
            return 1;
        }
        next.as_array().map_or(0, |array| array.size())
    }

    /// `CPDF_Action::GetSubAction`
    pub fn get_sub_action(&self, index: usize) -> Action {
        let Some(dict) = &self.dict else {
            return Action::new(None);
        };
        if !dict.key_exist("Next") {
            return Action::new(None);
        }

        let Some(next) = dict.get_direct_object_for("Next") else {
            return Action::new(None);
        };

        if let Some(array) = next.as_array() {
            return Action::new(array.get_dict_at(index));
        }

        if let Some(dict) = next.as_dictionary()
            && index == 0
        {
            return Action::new(Some(Rc::clone(dict)));
        }

        Action::new(None)
    }

    /// `CPDF_Action::GetJavaScriptObject`
    fn get_javascript_object(&self) -> Option<Object> {
        let js = self.dict.as_ref()?.get_direct_object_for("JS")?;
        (js.is_string() || js.is_stream()).then_some(js)
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fpdfdoc/cpdf_action_unittest.cpp

    use super::*;
    use parser::{Array, Boolean, Name, Number, PdfString, Stream};

    fn create_action_dict_with_type(action_type: &str) -> Rc<Dictionary> {
        let dict = Dictionary::new();
        dict.set_for("Type", Name::new("Action"));
        dict.set_for("S", Name::new(action_type));
        dict
    }

    fn create_action_dict_without_type(action_type: &str) -> Rc<Dictionary> {
        let dict = Dictionary::new();
        dict.set_for("S", Name::new(action_type));
        dict
    }

    fn create_action_dict_with_invalid_type(action_type: &str) -> Rc<Dictionary> {
        let dict = Dictionary::new();
        dict.set_for("Type", Name::new("Lights"));
        dict.set_for("S", Name::new(action_type));
        dict
    }

    fn create_invalid_action_dict_with_type(action_type: &str) -> Rc<Dictionary> {
        let dict = Dictionary::new();
        dict.set_for("Type", Name::new("Action"));
        dict.set_for("S", PdfString::new(action_type.into()));
        dict
    }

    fn create_invalid_action_dict_without_type(action_type: &str) -> Rc<Dictionary> {
        let dict = Dictionary::new();
        dict.set_for("S", PdfString::new(action_type.into()));
        dict
    }

    #[test]
    fn cpdf_action_test_get_type() {
        const VALID_TEST_CASES: [(&str, ActionType); 18] = [
            ("GoTo", ActionType::GoTo),
            ("GoToR", ActionType::GoToR),
            ("GoToE", ActionType::GoToE),
            ("Launch", ActionType::Launch),
            ("Thread", ActionType::Thread),
            ("URI", ActionType::Uri),
            ("Sound", ActionType::Sound),
            ("Movie", ActionType::Movie),
            ("Hide", ActionType::Hide),
            ("Named", ActionType::Named),
            ("SubmitForm", ActionType::SubmitForm),
            ("ResetForm", ActionType::ResetForm),
            ("ImportData", ActionType::ImportData),
            ("JavaScript", ActionType::JavaScript),
            ("SetOCGState", ActionType::SetOcgState),
            ("Rendition", ActionType::Rendition),
            ("Trans", ActionType::Trans),
            ("GoTo3DView", ActionType::GoTo3DView),
        ];

        // Test correctly constructed actions.
        for (action_type, expected_type) in VALID_TEST_CASES {
            {
                // Type is present.
                let action = Action::new(Some(create_action_dict_with_type(action_type)));
                assert_eq!(action.get_type(), expected_type);
            }
            {
                // Type is optional, so omitting it is ok.
                let action = Action::new(Some(create_action_dict_without_type(action_type)));
                assert_eq!(action.get_type(), expected_type);
            }
        }

        // Test incorrectly constructed actions.
        for (action_type, _) in VALID_TEST_CASES {
            {
                // Type is optional, but must be valid if present.
                let action = Action::new(Some(create_action_dict_with_invalid_type(action_type)));
                assert_eq!(action.get_type(), ActionType::Unknown);
            }
            {
                // The action type (/S) must be a name.
                let action = Action::new(Some(create_invalid_action_dict_with_type(action_type)));
                assert_eq!(action.get_type(), ActionType::Unknown);
            }
            {
                // The action type (/S) must be a name.
                let action =
                    Action::new(Some(create_invalid_action_dict_without_type(action_type)));
                assert_eq!(action.get_type(), ActionType::Unknown);
            }
        }

        const INVALID_TEST_CASES: [&str; 3] = ["Camera", "Javascript", "Unknown"];

        // Test invalid actions.
        for test_case in INVALID_TEST_CASES {
            let action = Action::new(Some(create_action_dict_with_type(test_case)));
            assert_eq!(action.get_type(), ActionType::Unknown);
        }
    }

    #[test]
    fn action_type_values() {
        assert_eq!(ActionType::Unknown as u8, 0);
        assert_eq!(ActionType::Uri as u8, 6);
        assert_eq!(ActionType::LAST as u8, 18);
        for (value, action_type) in ActionType::ALL.iter().enumerate() {
            assert_eq!(*action_type as usize, value);
        }
    }

    #[test]
    fn no_dictionary() {
        let doc = Document::new(None, None);
        let action = Action::new(None);
        assert!(!action.has_dict());
        assert_eq!(action.get_type(), ActionType::Unknown);
        assert!(action.get_dest(&doc).get_array().is_none());
        assert!(action.get_file_path().is_empty());
        assert!(action.get_uri(&doc).is_empty());
        assert!(action.get_hide_status());
        assert!(action.get_named_action().is_empty());
        assert_eq!(action.get_flags(), 0);
        assert!(!action.has_fields());
        assert!(action.get_all_fields().is_empty());
        assert!(action.maybe_get_javascript().is_none());
        assert_eq!(action.get_sub_actions_count(), 0);
        assert!(!action.get_sub_action(0).has_dict());
    }

    #[test]
    fn uri_and_its_base() {
        let doc = Document::new(None, None);
        let root = Dictionary::new();
        doc.set_root_for_testing(Some(Rc::clone(&root)));

        let dict = create_action_dict_with_type("URI");
        dict.set_for("URI", PdfString::new("page.html".into()));
        let action = Action::new(Some(Rc::clone(&dict)));
        assert_eq!(action.get_uri(&doc), "page.html");

        // A document without a root has no base.
        let empty_doc = Document::new(None, None);
        assert_eq!(action.get_uri(&empty_doc), "page.html");

        let uri_dict = Dictionary::new();
        uri_dict.set_for("Base", PdfString::new("http://example.com/".into()));
        root.set_for("URI", &uri_dict);
        assert_eq!(action.get_uri(&doc), "http://example.com/page.html");

        // A colon that is not at the start: the URI has a scheme.
        dict.set_for("URI", PdfString::new("mailto:a@example.com".into()));
        assert_eq!(action.get_uri(&doc), "mailto:a@example.com");

        // A colon at the start does not count as one.
        dict.set_for("URI", PdfString::new(":8080/x".into()));
        assert_eq!(action.get_uri(&doc), "http://example.com/:8080/x");

        // A base that is a name is not used.
        uri_dict.set_for("Base", Name::new("http://example.com/"));
        dict.set_for("URI", PdfString::new("page.html".into()));
        assert_eq!(action.get_uri(&doc), "page.html");

        // The bytes are passed on as they are.
        dict.set_for(
            "URI",
            PdfString::new(ByteString::from(&b"\xfe\xff\x00a"[..])),
        );
        assert_eq!(
            action.get_uri(&doc),
            ByteString::from(&b"\xfe\xff\x00a"[..])
        );

        // Another type of action has no URI.
        dict.set_for("S", Name::new("GoTo"));
        assert!(action.get_uri(&doc).is_empty());
    }

    #[test]
    fn dest_of_goto_actions() {
        let doc = Document::new(None, None);
        let array = Array::new();
        array.append(Number::new_int(4));
        for (action_type, has_dest) in [
            ("GoTo", true),
            ("GoToR", true),
            ("GoToE", true),
            ("Launch", false),
            ("URI", false),
        ] {
            let dict = create_action_dict_without_type(action_type);
            dict.set_for("D", &array);
            let dest = Action::new(Some(dict)).get_dest(&doc);
            assert_eq!(dest.get_array().is_some(), has_dest, "{action_type}");
            if has_dest {
                assert_eq!(dest.get_dest_page_index(&doc), 4);
            }
        }
    }

    #[test]
    fn file_path() {
        let dict = create_action_dict_without_type("GoToR");
        let action = Action::new(Some(Rc::clone(&dict)));
        assert!(action.get_file_path().is_empty());
        dict.set_for("F", PdfString::new("other.pdf".into()));
        assert_eq!(action.get_file_path(), "other.pdf");

        // Not for an action that opens no file.
        dict.set_for("S", Name::new("GoTo"));
        assert!(action.get_file_path().is_empty());

        // A Launch action may name the file for Windows only.
        let dict = create_action_dict_without_type("Launch");
        let action = Action::new(Some(Rc::clone(&dict)));
        let win = Dictionary::new();
        win.set_for("F", PdfString::new("tool.exe".into()));
        dict.set_for("Win", win);
        assert_eq!(action.get_file_path(), "tool.exe");
        dict.set_for("S", Name::new("GoToR"));
        assert!(action.get_file_path().is_empty());
    }

    #[test]
    fn other_accessors() {
        let dict = create_action_dict_without_type("Hide");
        let action = Action::new(Some(Rc::clone(&dict)));
        assert!(action.get_hide_status());
        dict.set_for("H", Boolean::new(false));
        assert!(!action.get_hide_status());

        dict.set_for("N", Name::new("NextPage"));
        assert_eq!(action.get_named_action(), "NextPage");
        dict.set_for("Flags", Number::new_int(5));
        assert_eq!(action.get_flags(), 5);

        // The fields of a Hide action are in /T.
        assert!(!action.has_fields());
        assert!(action.get_all_fields().is_empty());
        dict.set_for("T", PdfString::new("field".into()));
        assert_eq!(action.get_all_fields().len(), 1);
        let fields = Array::new();
        fields.append(PdfString::new("a".into()));
        fields.append(PdfString::new("b".into()));
        dict.set_for("T", &fields);
        assert_eq!(action.get_all_fields().len(), 2);

        // Those of another action in /Fields, which must be an array.
        dict.set_for("S", Name::new("ResetForm"));
        assert!(action.get_all_fields().is_empty());
        dict.set_for("Fields", &fields);
        assert!(action.has_fields());
        assert_eq!(action.get_all_fields().len(), 2);
    }

    #[test]
    fn javascript() {
        let dict = create_action_dict_without_type("JavaScript");
        let action = Action::new(Some(Rc::clone(&dict)));
        assert!(action.maybe_get_javascript().is_none());
        assert!(action.get_javascript().is_empty());

        dict.set_for("JS", PdfString::new(ByteString::new()));
        assert_eq!(action.maybe_get_javascript().as_deref(), Some(""));

        dict.set_for("JS", PdfString::new("app.alert(1)".into()));
        assert_eq!(action.get_javascript(), "app.alert(1)");

        // A name is no script.
        dict.set_for("JS", Name::new("app.alert(1)"));
        assert!(action.maybe_get_javascript().is_none());

        // A stream is one.
        let holder = parser::IndirectObjectHolder::new();
        let stream = Stream::from_span(b"app.alert(2)");
        let objnum = holder.add_indirect_object(&stream);
        dict.set_for("JS", parser::Reference::new(Some(&holder), objnum));
        assert_eq!(action.get_javascript(), "app.alert(2)");
    }

    #[test]
    fn sub_actions() {
        let dict = create_action_dict_without_type("GoTo");
        let action = Action::new(Some(Rc::clone(&dict)));
        assert_eq!(action.get_sub_actions_count(), 0);
        assert!(!action.get_sub_action(0).has_dict());

        let next = create_action_dict_without_type("URI");
        dict.set_for("Next", &next);
        assert_eq!(action.get_sub_actions_count(), 1);
        assert_eq!(action.get_sub_action(0).get_type(), ActionType::Uri);
        assert!(!action.get_sub_action(1).has_dict());

        let array = Array::new();
        array.append(create_action_dict_without_type("Named"));
        array.append(Number::new_int(1));
        array.append(create_action_dict_without_type("Hide"));
        dict.set_for("Next", array);
        assert_eq!(action.get_sub_actions_count(), 3);
        assert_eq!(action.get_sub_action(0).get_type(), ActionType::Named);
        assert!(!action.get_sub_action(1).has_dict());
        assert_eq!(action.get_sub_action(2).get_type(), ActionType::Hide);
        assert!(!action.get_sub_action(3).has_dict());

        dict.set_for("Next", Number::new_int(1));
        assert_eq!(action.get_sub_actions_count(), 0);
    }
}
