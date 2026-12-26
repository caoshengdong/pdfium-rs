// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! PDFium's document level (core/fpdfdoc): outline, destinations, links, page labels, annotations, forms.

pub mod aaction;
pub mod action;
pub mod annot;
pub mod annot_list;
pub mod bookmark;
pub mod bookmark_tree;
pub mod default_appearance;
pub mod dest;
pub mod file_spec;
pub mod font_map;
pub mod generate_ap;
pub mod link;
pub mod link_list;
pub mod metadata;
pub mod name_tree;
pub mod number_tree;
pub mod oc_context;
pub mod page_label;
pub mod variable_text;
pub mod viewer_preferences;
pub mod xml;

pub use aaction::{AAction, AActionType};
pub use action::{Action, ActionType};
pub use annot::{
    Annot, AnnotSubtype, AppearanceMode, annotation_flags, get_annot_ap, get_annot_ap_no_fallback,
};
pub use annot_list::AnnotList;
pub use bookmark::{Bookmark, RgbColor};
pub use bookmark_tree::BookmarkTree;
pub use dest::{Dest, DestXyz};
pub use file_spec::FileSpec;
pub use link::{Link, QuadPoints};
pub use link_list::LinkList;
pub use metadata::{Metadata, UnsupportedFeature};
pub use name_tree::NameTree;
pub use number_tree::{KeyValue, NumberTree};
pub use oc_context::{OcContext, UsageType};
pub use page_label::PageLabel;
pub use viewer_preferences::ViewerPreferences;
