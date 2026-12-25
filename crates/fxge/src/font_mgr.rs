// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxge/cfx_fontmgr.cpp, cfx_fontmgr.h, cfx_gemodule.cpp, cfx_gemodule.h

//! The font manager: what finds fonts for names, and the fonts it has open.
//!
//! PDFium has one font manager in a global, `CFX_GEModule`. Here it is a
//! value: whoever opens a document makes one, or shares one between
//! documents as an `Rc<FontMgr>`, and hands it to
//! [`Font::load_subst_face`](crate::font::Font::load_subst_face), the only
//! part of a font that needs it. The glyph cache, which PDFium looks up in
//! the font manager, belongs to the face. So nothing is shared between
//! threads, and a thread that has its own font manager needs no locks.

use std::cell::{RefCell, RefMut};
use std::path::PathBuf;
use std::rc::Rc;

use crate::font_folder_info::{FolderFontInfo, FontMapping};
use crate::font_mapper::FontMapper;
use crate::font_system_info::SystemFontInfo;

/// `CFX_FontMgr`
#[derive(Default)]
pub struct FontMgr {
    builtin_mapper: RefCell<FontMapper>,
}

impl FontMgr {
    /// A font manager that knows no fonts but the built-in ones, whatever is
    /// installed on the computer.
    pub fn new() -> Self {
        Self::default()
    }

    /// A font manager with the fonts of `font_info`.
    pub fn with_system_font_info(font_info: Rc<dyn SystemFontInfo>) -> Self {
        let font_mgr = Self::new();
        font_mgr
            .get_builtin_mapper()
            .set_system_font_info(font_info);
        font_mgr
    }

    /// `CFX_GEModule::Create`: a font manager with the fonts in folders of
    /// the computer: those in `user_font_paths`, or the usual ones of the
    /// system if that is `None`. The folders are read when a font is needed
    /// for the first time.
    ///
    /// With an empty list no folder is read, but fonts are still chosen as
    /// if there were some; this is what PDFium does for an empty list.
    pub fn with_system_fonts(user_font_paths: Option<&[PathBuf]>) -> Self {
        let mapping = if cfg!(target_vendor = "apple") {
            FontMapping::Mac
        } else {
            FontMapping::Linux
        };
        Self::with_system_font_info(Rc::new(FolderFontInfo::with_paths(
            mapping,
            user_font_paths,
        )))
    }

    /// `GetBuiltinMapper`. The mapper must not be asked for again before the
    /// returned value is gone.
    pub fn get_builtin_mapper(&self) -> RefMut<'_, FontMapper> {
        self.builtin_mapper.borrow_mut()
    }
}
