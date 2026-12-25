// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_occontext.cpp, cpdf_occontext.h

//! Optional content: whether what belongs to an optional content group, or
//! to an optional content membership dictionary, is to be seen.
//!
//! In PDFium this is part of core/fpdfapi/page. It is here because it needs
//! nothing of a page but the dictionary of a content mark, and the page
//! crate does not exist yet.
//!
//! Left out is `CheckPageObjectVisible`, which needs `CPDF_PageObject` and
//! its content marks. It is this, for the renderer that adds it: an object
//! is not visible if one of its marks is named "OC", has a properties
//! dictionary as its parameter, and [`OcContext::check_ocg_dict_visible`]
//! is false for that dictionary.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use fxcrt::ByteString;
use parser::{Array, Dictionary, Document, Object};

/// `CPDF_OCContext::UsageType`: what the content is shown for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum UsageType {
    #[default]
    View = 0,
    Design,
    Print,
    Export,
}

/// `HasIntent`
fn has_intent(dict: &Dictionary, element: &str, def: &str) -> bool {
    let Some(intent) = dict.get_direct_object_for("Intent") else {
        return element == def;
    };

    if let Some(array) = intent.as_array() {
        for i in 0..array.size() {
            let intent = array.get_byte_string_at(i);
            if intent == "All" || intent == element {
                return true;
            }
        }
        return false;
    }
    let intent = intent.get_string();
    intent == "All" || intent == element
}

/// `GetConfig`
fn get_config(doc: &Document, ocg_dict: &Object) -> Option<Rc<Dictionary>> {
    // PDFium takes the root for granted.
    let oc_properties = doc.get_root()?.get_dict_for("OCProperties")?;

    let ocgs = oc_properties.get_array_for("OCGs")?;

    if !ocgs.contains(Some(ocg_dict)) {
        return None;
    }

    let config = oc_properties.get_dict_for("D");
    let Some(config_array) = oc_properties.get_array_for("Configs") else {
        return config;
    };

    for i in 0..config_array.size() {
        let Some(find) = config_array.get_dict_at(i) else {
            continue;
        };
        if has_intent(&find, "View", "") {
            return Some(find);
        }
    }
    config
}

/// `GetUsageTypeString`
fn get_usage_type_string(usage_type: UsageType) -> &'static str {
    match usage_type {
        UsageType::Design => "Design",
        UsageType::Print => "Print",
        UsageType::Export => "Export",
        UsageType::View => "View",
    }
}

/// `CPDF_OCContext`: the state of the optional content of a document, for
/// one usage.
pub struct OcContext {
    document: Weak<Document>,
    usage_type: UsageType,
    /// The state of the groups asked for so far, by the address of their
    /// dictionary. The dictionary is kept, so that the address stays its
    /// own.
    ogcstate_cache: RefCell<HashMap<*const Dictionary, (Rc<Dictionary>, bool)>>,
}

impl std::fmt::Debug for OcContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OcContext")
            .field("usage_type", &self.usage_type)
            .finish_non_exhaustive()
    }
}

impl OcContext {
    /// `CPDF_OCContext(CPDF_Document* doc, UsageType eUsageType)`. The
    /// context does not keep the document alive; once the document is gone,
    /// every group counts as one that the document does not list.
    pub fn new(doc: &Rc<Document>, usage_type: UsageType) -> Rc<Self> {
        Rc::new(OcContext {
            document: Rc::downgrade(doc),
            usage_type,
            ogcstate_cache: RefCell::new(HashMap::new()),
        })
    }

    /// The usage that the context was made for.
    pub fn usage_type(&self) -> UsageType {
        self.usage_type
    }

    /// `CPDF_OCContext::LoadOCGStateFromConfig`
    fn load_ocg_state_from_config(&self, config: &str, ocg_dict: &Rc<Dictionary>) -> bool {
        let ocg_object = Object::Dictionary(Rc::clone(ocg_dict));
        let Some(document) = self.document.upgrade() else {
            return true;
        };
        let Some(config_dict) = get_config(&document, &ocg_object) else {
            return true;
        };

        let mut state = config_dict.get_byte_string_for_or("BaseState", "ON") != "OFF";
        let array = config_dict.get_array_for("ON");
        if array.is_some_and(|array| array.contains(Some(&ocg_object))) {
            state = true;
        }

        let array = config_dict.get_array_for("OFF");
        if array.is_some_and(|array| array.contains(Some(&ocg_object))) {
            state = false;
        }

        let Some(array) = config_dict.get_array_for("AS") else {
            return state;
        };

        let find = ByteString::from(config) + "State";
        for i in 0..array.size() {
            let Some(usage) = array.get_dict_at(i) else {
                continue;
            };

            if usage.get_byte_string_for_or("Event", "View") != config {
                continue;
            }

            let Some(ocgs) = usage.get_array_for("OCGs") else {
                continue;
            };

            if !ocgs.contains(Some(&ocg_object)) {
                continue;
            }

            let Some(state_dict) = usage.get_dict_for(config) else {
                continue;
            };

            state = state_dict.get_byte_string_for(&find) != "OFF";
        }
        state
    }

    /// `CPDF_OCContext::LoadOCGState`
    fn load_ocg_state(&self, ocg_dict: &Rc<Dictionary>) -> bool {
        if !has_intent(ocg_dict, "View", "View") {
            return true;
        }

        let state = get_usage_type_string(self.usage_type);
        if let Some(usage) = ocg_dict.get_dict_for("Usage") {
            if let Some(state_dict) = usage.get_dict_for(state) {
                let find = ByteString::from(state) + "State";
                if state_dict.key_exist(&find) {
                    return state_dict.get_byte_string_for(&find) != "OFF";
                }
            }
            if state != "View"
                && let Some(state_dict) = usage.get_dict_for("View")
                && state_dict.key_exist("ViewState")
            {
                return state_dict.get_byte_string_for("ViewState") != "OFF";
            }
        }
        self.load_ocg_state_from_config(state, ocg_dict)
    }

    /// `CPDF_OCContext::GetOCGVisible`
    fn get_ocg_visible(&self, ocg_dict: &Rc<Dictionary>) -> bool {
        let key = Rc::as_ptr(ocg_dict);
        if let Some((_, state)) = self.ogcstate_cache.borrow().get(&key) {
            return *state;
        }

        let state = self.load_ocg_state(ocg_dict);
        self.ogcstate_cache
            .borrow_mut()
            .insert(key, (Rc::clone(ocg_dict), state));
        state
    }

    // Left out: `CheckPageObjectVisible`, see the module.

    /// `CPDF_OCContext::GetOCGVE`: a visibility expression.
    fn get_ocg_ve(&self, expression: &Array, level: i32) -> bool {
        if level > 32 {
            return false;
        }

        let operator = expression.get_byte_string_at(0);
        if operator == "Not" {
            let Some(ocg_obj) = expression.get_direct_object_at(1) else {
                return false;
            };
            if let Some(dict) = ocg_obj.as_dictionary() {
                return !self.get_ocg_visible(dict);
            }
            if let Some(array) = ocg_obj.as_array() {
                return !self.get_ocg_ve(array, level + 1);
            }
            return false;
        }

        if operator != "Or" && operator != "And" {
            return false;
        }

        let mut value = false;
        for i in 1..expression.size() {
            let Some(ocg_obj) = expression.get_direct_object_at(i) else {
                continue;
            };

            let mut item = false;
            if let Some(dict) = ocg_obj.as_dictionary() {
                item = self.get_ocg_visible(dict);
            } else if let Some(array) = ocg_obj.as_array() {
                item = self.get_ocg_ve(array, level + 1);
            }

            if i == 1 {
                value = item;
            } else if operator == "Or" {
                value = value || item;
            } else {
                value = value && item;
            }
        }
        value
    }

    /// `CPDF_OCContext::LoadOCMDState`: an optional content membership
    /// dictionary.
    fn load_ocmd_state(&self, ocmd_dict: &Dictionary) -> bool {
        if let Some(ve) = ocmd_dict.get_array_for("VE") {
            return self.get_ocg_ve(&ve, 0);
        }

        let p = ocmd_dict.get_byte_string_for_or("P", "AnyOn");
        let Some(ocg_obj) = ocmd_dict.get_direct_object_for("OCGs") else {
            return true;
        };

        if let Some(dict) = ocg_obj.as_dictionary() {
            return self.get_ocg_visible(dict);
        }

        let Some(array) = ocg_obj.as_array() else {
            return true;
        };

        let state = p == "AllOn" || p == "AllOff";
        // At least one entry of OCGs needs to be a valid dictionary for it to
        // be considered present. See "OCGs" in Table 99 in the ISO
        // 32000-1:2008 spec.
        let mut valid_entry_seen = false;
        for i in 0..array.size() {
            let Some(item_dict) = array.get_dict_at(i) else {
                continue;
            };

            valid_entry_seen = true;
            let item = self.get_ocg_visible(&item_dict);

            if (p == "AnyOn" && item) || (p == "AnyOff" && !item) {
                return true;
            }
            if (p == "AllOn" && !item) || (p == "AllOff" && item) {
                return false;
            }
        }

        !valid_entry_seen || state
    }

    /// `CPDF_OCContext::CheckOCGDictVisible`: whether what belongs to an
    /// optional content group, or to an optional content membership
    /// dictionary, is visible. `ocg_dict` is the dictionary of an /OC entry
    /// or of an "OC" content mark; without one everything is visible.
    pub fn check_ocg_dict_visible(&self, ocg_dict: Option<&Rc<Dictionary>>) -> bool {
        let Some(ocg_dict) = ocg_dict else {
            return true;
        };

        let dict_type = ocg_dict.get_byte_string_for_or("Type", "OCG");
        if dict_type == "OCG" {
            return self.get_ocg_visible(ocg_dict);
        }
        self.load_ocmd_state(ocg_dict)
    }
}

#[cfg(test)]
mod tests {
    // PDFium has no unit test of CPDF_OCContext.

    use super::*;
    use parser::{Name, Number, Reference};

    struct Fixture {
        document: Rc<Document>,
        oc_properties: Rc<Dictionary>,
        ocgs: Rc<Array>,
        default_config: Rc<Dictionary>,
    }

    impl Fixture {
        fn new() -> Self {
            let document = Document::new(None, None);
            let root = Dictionary::new();
            let oc_properties = Dictionary::new();
            let ocgs = Array::new();
            let default_config = Dictionary::new();
            oc_properties.set_for("OCGs", &ocgs);
            oc_properties.set_for("D", &default_config);
            root.set_for("OCProperties", &oc_properties);
            document.set_root_for_testing(Some(root));
            Fixture {
                document,
                oc_properties,
                ocgs,
                default_config,
            }
        }

        /// A group that is an indirect object of the document and is
        /// listed in /OCGs.
        fn add_group(&self) -> (Rc<Dictionary>, u32) {
            let group = Dictionary::new();
            group.set_for("Type", Name::new("OCG"));
            let objnum = self.document.add_indirect_object(&group);
            self.ocgs.append(self.reference(objnum));
            (group, objnum)
        }

        fn reference(&self, objnum: u32) -> Rc<Reference> {
            Reference::new(Some(self.document.holder()), objnum)
        }

        fn references(&self, objnums: &[u32]) -> Rc<Array> {
            let array = Array::new();
            for &objnum in objnums {
                array.append(self.reference(objnum));
            }
            array
        }

        fn context(&self, usage_type: UsageType) -> Rc<OcContext> {
            OcContext::new(&self.document, usage_type)
        }

        fn visible(&self, dict: &Rc<Dictionary>) -> bool {
            self.context(UsageType::View)
                .check_ocg_dict_visible(Some(dict))
        }
    }

    #[test]
    fn no_dictionary_is_visible() {
        let fixture = Fixture::new();
        let context = fixture.context(UsageType::View);
        assert!(context.check_ocg_dict_visible(None));
        assert_eq!(context.usage_type(), UsageType::View);
    }

    #[test]
    fn group_that_is_not_listed_is_visible() {
        let fixture = Fixture::new();
        let group = Dictionary::new();
        fixture
            .default_config
            .set_for("BaseState", Name::new("OFF"));
        assert!(fixture.visible(&group));

        // A document without a root, or without optional content.
        let document = Document::new(None, None);
        let context = OcContext::new(&document, UsageType::View);
        assert!(context.check_ocg_dict_visible(Some(&group)));
        document.set_root_for_testing(Some(Dictionary::new()));
        let context = OcContext::new(&document, UsageType::View);
        assert!(context.check_ocg_dict_visible(Some(&group)));

        // A document that is gone.
        let context = {
            let fixture = Fixture::new();
            let (group, _) = fixture.add_group();
            fixture
                .default_config
                .set_for("BaseState", Name::new("OFF"));
            let context = fixture.context(UsageType::View);
            drop(fixture);
            assert!(context.check_ocg_dict_visible(Some(&group)));
            context
        };
        assert!(context.check_ocg_dict_visible(Some(&group)));
    }

    #[test]
    fn base_state_on_and_off() {
        let fixture = Fixture::new();
        let (a, a_num) = fixture.add_group();
        let (b, b_num) = fixture.add_group();
        assert!(fixture.visible(&a));

        fixture
            .default_config
            .set_for("BaseState", Name::new("OFF"));
        assert!(!fixture.visible(&a));
        assert!(!fixture.visible(&b));

        fixture
            .default_config
            .set_for("ON", fixture.references(&[a_num]));
        assert!(fixture.visible(&a));
        assert!(!fixture.visible(&b));

        // /OFF after /ON.
        fixture.default_config.set_for("BaseState", Name::new("ON"));
        fixture
            .default_config
            .set_for("OFF", fixture.references(&[a_num, b_num]));
        assert!(!fixture.visible(&a));
        assert!(!fixture.visible(&b));
    }

    #[test]
    fn state_is_cached() {
        let fixture = Fixture::new();
        let (a, a_num) = fixture.add_group();
        let context = fixture.context(UsageType::View);
        assert!(context.check_ocg_dict_visible(Some(&a)));
        fixture
            .default_config
            .set_for("OFF", fixture.references(&[a_num]));
        // What was asked once is not looked up again.
        assert!(context.check_ocg_dict_visible(Some(&a)));
        assert!(!fixture.visible(&a));
    }

    #[test]
    fn intent() {
        let fixture = Fixture::new();
        let (a, a_num) = fixture.add_group();
        fixture
            .default_config
            .set_for("OFF", fixture.references(&[a_num]));
        assert!(!fixture.visible(&a));

        // A group that is not for viewing is always visible.
        a.set_for("Intent", Name::new("Design"));
        assert!(fixture.visible(&a));
        a.set_for("Intent", Name::new("All"));
        assert!(!fixture.visible(&a));
        let intents = Array::new();
        intents.append(Name::new("Design"));
        a.set_for("Intent", &intents);
        assert!(fixture.visible(&a));
        intents.append(Name::new("View"));
        assert!(!fixture.visible(&a));
    }

    #[test]
    fn configs_with_view_intent() {
        let fixture = Fixture::new();
        let (a, a_num) = fixture.add_group();
        fixture
            .default_config
            .set_for("OFF", fixture.references(&[a_num]));

        // A config without an intent is not taken: its default is "".
        let configs = Array::new();
        let other = Dictionary::new();
        configs.append(Number::new_int(3));
        configs.append(&other);
        fixture.oc_properties.set_for("Configs", &configs);
        assert!(!fixture.visible(&a));

        // One for viewing is, before the default one.
        other.set_for("Intent", Name::new("View"));
        assert!(fixture.visible(&a));
    }

    #[test]
    fn usage_of_the_group() {
        let fixture = Fixture::new();
        let (a, _) = fixture.add_group();
        let usage = Dictionary::new();
        let print = Dictionary::new();
        print.set_for("PrintState", Name::new("OFF"));
        usage.set_for("Print", &print);
        a.set_for("Usage", &usage);

        let visible = |usage_type| fixture.context(usage_type).check_ocg_dict_visible(Some(&a));
        assert!(visible(UsageType::View));
        assert!(!visible(UsageType::Print));
        assert!(visible(UsageType::Export));
        assert!(visible(UsageType::Design));

        // Without a state of its own, a usage takes that of viewing.
        let view = Dictionary::new();
        view.set_for("ViewState", Name::new("OFF"));
        usage.set_for("View", &view);
        assert!(!visible(UsageType::View));
        assert!(!visible(UsageType::Export));
        print.set_for("PrintState", Name::new("ON"));
        assert!(visible(UsageType::Print));
    }

    #[test]
    fn automatic_state_of_the_config() {
        let fixture = Fixture::new();
        let (a, a_num) = fixture.add_group();
        let (b, _) = fixture.add_group();

        let automatic = Array::new();
        let entry = Dictionary::new();
        entry.set_for("Event", Name::new("Print"));
        entry.set_for("OCGs", fixture.references(&[a_num]));
        let print = Dictionary::new();
        print.set_for("PrintState", Name::new("OFF"));
        entry.set_for("Print", &print);
        automatic.append(Number::new_int(1));
        automatic.append(&entry);
        fixture.default_config.set_for("AS", &automatic);

        let visible = |usage_type, group: &Rc<Dictionary>| {
            fixture
                .context(usage_type)
                .check_ocg_dict_visible(Some(group))
        };
        assert!(visible(UsageType::View, &a));
        assert!(!visible(UsageType::Print, &a));
        assert!(visible(UsageType::Print, &b));

        // An entry without /Event is for viewing.
        entry.remove_for("Event");
        assert!(visible(UsageType::Print, &a));
        let view = Dictionary::new();
        view.set_for("ViewState", Name::new("OFF"));
        entry.set_for("View", &view);
        assert!(!visible(UsageType::View, &a));
    }

    #[test]
    fn membership_dictionary() {
        let fixture = Fixture::new();
        let (_, on_num) = fixture.add_group();
        let (_, off_num) = fixture.add_group();
        fixture
            .default_config
            .set_for("OFF", fixture.references(&[off_num]));

        let ocmd = Dictionary::new();
        ocmd.set_for("Type", Name::new("OCMD"));
        // Without groups.
        assert!(fixture.visible(&ocmd));

        // One group.
        ocmd.set_for("OCGs", fixture.reference(on_num));
        assert!(fixture.visible(&ocmd));
        ocmd.set_for("OCGs", fixture.reference(off_num));
        assert!(!fixture.visible(&ocmd));
        // Neither a dictionary nor an array.
        ocmd.set_for("OCGs", Number::new_int(1));
        assert!(fixture.visible(&ocmd));

        let check = |groups: &[u32], policy: Option<&str>| {
            ocmd.set_for("OCGs", fixture.references(groups));
            match policy {
                Some(policy) => ocmd.set_for("P", Name::new(policy)),
                None => {
                    ocmd.remove_for("P");
                }
            }
            fixture.visible(&ocmd)
        };
        // The default is AnyOn.
        assert!(check(&[on_num, off_num], None));
        assert!(!check(&[off_num], None));
        assert!(check(&[on_num, off_num], Some("AnyOn")));
        assert!(!check(&[off_num, off_num], Some("AnyOn")));
        assert!(check(&[on_num, off_num], Some("AnyOff")));
        assert!(!check(&[on_num], Some("AnyOff")));
        assert!(check(&[on_num, on_num], Some("AllOn")));
        assert!(!check(&[on_num, off_num], Some("AllOn")));
        assert!(check(&[off_num], Some("AllOff")));
        assert!(!check(&[off_num, on_num], Some("AllOff")));
        // An unknown policy.
        assert!(!check(&[on_num], Some("Nonsense")));
        // No valid entry: as if there were no groups.
        assert!(check(&[], Some("AnyOn")));
        assert!(check(&[9999], Some("AnyOn")));
    }

    #[test]
    fn visibility_expression() {
        let fixture = Fixture::new();
        let (_, on_num) = fixture.add_group();
        let (_, off_num) = fixture.add_group();
        fixture
            .default_config
            .set_for("OFF", fixture.references(&[off_num]));

        let ocmd = Dictionary::new();
        ocmd.set_for("Type", Name::new("OCMD"));
        // The expression goes before /OCGs.
        ocmd.set_for("OCGs", fixture.reference(off_num));

        let expression = |operator: &str, groups: &[u32]| {
            let array = Array::new();
            array.append(Name::new(operator));
            for &objnum in groups {
                array.append(fixture.reference(objnum));
            }
            array
        };
        let check = |ve: &Rc<Array>| {
            ocmd.set_for("VE", ve);
            fixture.visible(&ocmd)
        };

        assert!(check(&expression("Or", &[off_num, on_num])));
        assert!(!check(&expression("Or", &[off_num, off_num])));
        assert!(check(&expression("And", &[on_num, on_num])));
        assert!(!check(&expression("And", &[on_num, off_num])));
        assert!(check(&expression("Not", &[off_num])));
        assert!(!check(&expression("Not", &[on_num])));
        // Nothing to negate, an unknown operator, an empty expression.
        assert!(!check(&expression("Not", &[])));
        assert!(!check(&expression("Xor", &[on_num])));
        assert!(!check(&expression("Or", &[])));
        assert!(!check(&Array::new()));

        // Nested.
        let nested = Array::new();
        nested.append(Name::new("And"));
        nested.append(fixture.reference(on_num));
        nested.append(expression("Not", &[off_num]));
        assert!(check(&nested));
        let negated = Array::new();
        negated.append(Name::new("Not"));
        negated.append(&nested);
        assert!(!check(&negated));

        // Too deep: false at the bottom, and so on upwards.
        let mut deep = expression("Not", &[off_num]);
        for _ in 0..40 {
            let outer = Array::new();
            outer.append(Name::new("And"));
            outer.append(&deep);
            deep = outer;
        }
        assert!(!check(&deep));

        // An expression that contains itself ends.
        let cyclic = Array::new();
        let objnum = fixture.document.add_indirect_object(&cyclic);
        cyclic.append(Name::new("Not"));
        cyclic.append(fixture.reference(objnum));
        ocmd.set_for("VE", fixture.reference(objnum));
        // Not, 33 times over, of the false that the depth limit gives.
        assert!(fixture.visible(&ocmd));
    }
}
