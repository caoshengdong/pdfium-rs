// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfdoc/cpdf_aaction.cpp, cpdf_aaction.h

//! Additional actions: the actions that events of a page, an annotation, a
//! form field or the document trigger.

use std::rc::Rc;

use parser::Dictionary;

use crate::action::Action;

/// `CPDF_AAction::AActionType`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum AActionType {
    CursorEnter = 0,
    CursorExit,
    ButtonDown,
    ButtonUp,
    GetFocus,
    LoseFocus,
    PageOpen,
    PageClose,
    PageVisible,
    PageInvisible,
    OpenPage,
    ClosePage,
    KeyStroke,
    Format,
    Validate,
    Calculate,
    CloseDocument,
    SaveDocument,
    DocumentSaved,
    PrintDocument,
    DocumentPrinted,
    /// An artificial type, which no key of the dictionary stands for.
    DocumentOpen,
}

impl AActionType {
    /// `CPDF_AAction::kNumberOfActions`
    pub const NUMBER_OF_ACTIONS: usize = 22;
}

/// `kAATypes`: has one less element than [`AActionType`] due to
/// `DocumentOpen`, which is an artificial type.
const AA_TYPES: [&str; AActionType::NUMBER_OF_ACTIONS - 1] = [
    "E",  // CursorEnter
    "X",  // CursorExit
    "D",  // ButtonDown
    "U",  // ButtonUp
    "Fo", // GetFocus
    "Bl", // LoseFocus
    "PO", // PageOpen
    "PC", // PageClose
    "PV", // PageVisible
    "PI", // PageInvisible
    "O",  // OpenPage
    "C",  // ClosePage
    "K",  // KeyStroke
    "F",  // Format
    "V",  // Validate
    "C",  // Calculate
    "WC", // CloseDocument
    "WS", // SaveDocument
    "DS", // DocumentSaved
    "WP", // PrintDocument
    "DP", // DocumentPrinted
];

/// `CPDF_AAction`: an additional-actions dictionary (/AA), or nothing.
#[derive(Debug, Clone, Default)]
pub struct AAction {
    dict: Option<Rc<Dictionary>>,
}

impl AAction {
    /// `CPDF_AAction(RetainPtr<const CPDF_Dictionary> dict)`
    pub fn new(dict: Option<Rc<Dictionary>>) -> Self {
        AAction { dict }
    }

    /// The key of an event. PDFium has none for `DocumentOpen` and must not
    /// be asked for it; here that event has no action.
    fn key(action_type: AActionType) -> Option<&'static str> {
        AA_TYPES.get(action_type as usize).copied()
    }

    /// `CPDF_AAction::ActionExist`
    pub fn action_exist(&self, action_type: AActionType) -> bool {
        match (&self.dict, Self::key(action_type)) {
            (Some(dict), Some(key)) => dict.key_exist(key),
            _ => false,
        }
    }

    /// `CPDF_AAction::GetAction`
    pub fn get_action(&self, action_type: AActionType) -> Action {
        match (&self.dict, Self::key(action_type)) {
            (Some(dict), Some(key)) => Action::new(dict.get_dict_for(key)),
            _ => Action::new(None),
        }
    }

    /// `CPDF_AAction::HasDict`
    pub fn has_dict(&self) -> bool {
        self.dict.is_some()
    }

    /// `CPDF_AAction::IsUserInput`
    pub fn is_user_input(action_type: AActionType) -> bool {
        matches!(
            action_type,
            AActionType::ButtonUp | AActionType::ButtonDown | AActionType::KeyStroke
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::ActionType;
    use parser::Name;

    #[test]
    fn actions_of_a_page() {
        let aa = AAction::new(None);
        assert!(!aa.has_dict());
        assert!(!aa.action_exist(AActionType::OpenPage));
        assert!(!aa.get_action(AActionType::OpenPage).has_dict());

        let dict = Dictionary::new();
        let open = Dictionary::new();
        open.set_for("S", Name::new("JavaScript"));
        dict.set_for("O", open);
        dict.set_for("C", Name::new("NotAnAction"));
        let aa = AAction::new(Some(dict));
        assert!(aa.has_dict());
        assert!(aa.action_exist(AActionType::OpenPage));
        assert_eq!(
            aa.get_action(AActionType::OpenPage).get_type(),
            ActionType::JavaScript
        );
        // The key is there, the action is not.
        assert!(aa.action_exist(AActionType::ClosePage));
        assert!(!aa.get_action(AActionType::ClosePage).has_dict());
        // /C stands for two events.
        assert!(aa.action_exist(AActionType::Calculate));
        assert!(!aa.action_exist(AActionType::KeyStroke));
        assert!(!aa.action_exist(AActionType::DocumentOpen));
        assert!(!aa.get_action(AActionType::DocumentOpen).has_dict());
    }

    #[test]
    fn user_input() {
        assert!(AAction::is_user_input(AActionType::ButtonUp));
        assert!(AAction::is_user_input(AActionType::ButtonDown));
        assert!(AAction::is_user_input(AActionType::KeyStroke));
        assert!(!AAction::is_user_input(AActionType::CursorEnter));
        assert!(!AAction::is_user_input(AActionType::DocumentOpen));
        assert_eq!(
            AActionType::DocumentOpen as usize + 1,
            AActionType::NUMBER_OF_ACTIONS
        );
    }
}
