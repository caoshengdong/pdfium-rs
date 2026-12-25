// Copyright 2017 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/font/cpdf_fontglobals.cpp,
// cpdf_fontglobals.h

//! What all fonts share: the predefined CMaps and the CID to Unicode maps.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use cmaps::WordTable;
use fxcrt::ByteString;
use fxcrt::bytestring::AsByteStringView;

use crate::cid_set::CidSet;
use crate::cid2unicode_map::Cid2UnicodeMap;
use crate::cmap::CMap;

static FONT_GLOBALS: FontGlobals = FontGlobals::new();

/// `CPDF_FontGlobals`: the one of the process is
/// [`get_instance`](FontGlobals::get_instance).
///
/// `LoadEmbeddedMaps` and the two setters have nothing to do here: the
/// embedded tables are constants of the `cmaps` crate.
///
/// A CMap does not change once it is made, and this cache outlives and is
/// shared by all documents, whatever thread they are on; so it hands out
/// `Arc`, unlike the rest of this port, where shared objects are `Rc`.
///
/// The stock fonts of each document (`stock_map_`) are not here, as fonts
/// belong to one thread: see
/// [`StockFontArray`](crate::stock_font_array::StockFontArray).
#[derive(Debug)]
pub struct FontGlobals {
    /// `cmaps_`
    cmaps: Mutex<BTreeMap<ByteString, Arc<CMap>>>,
}

impl FontGlobals {
    const fn new() -> Self {
        FontGlobals {
            cmaps: Mutex::new(BTreeMap::new()),
        }
    }

    /// `CPDF_FontGlobals::GetInstance`
    pub fn get_instance() -> &'static FontGlobals {
        &FONT_GLOBALS
    }

    /// `CPDF_FontGlobals::GetEmbeddedCharset`: the CMaps embedded for a
    /// character collection.
    pub fn get_embedded_charset(&self, charset: CidSet) -> &'static [cmaps::CMap] {
        charset.charset().map_or(&[], cmaps::embedded_charset)
    }

    /// `CPDF_FontGlobals::GetEmbeddedToUnicode`: the Unicode value of each
    /// CID of a character collection, `None` where C++ has an empty span.
    pub fn get_embedded_to_unicode(&self, charset: CidSet) -> Option<WordTable> {
        charset.charset().map(cmaps::embedded_to_unicode)
    }

    /// `CPDF_FontGlobals::GetPredefinedCMap`: the CMap with a name that a
    /// font's `/Encoding` may have. A name that PDFium does not know gives a
    /// CMap too, one that [is not loaded](CMap::is_loaded).
    ///
    /// Differs from PDFium, unseen: only CMaps that are loaded are kept, so
    /// that the made-up names of damaged files do not pile up.
    pub fn get_predefined_cmap(&self, name: impl AsByteStringView) -> Arc<CMap> {
        let name = name.as_byte_string_view();
        let mut cmaps = self.cmaps.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(cmap) = cmaps.get(name) {
            return Arc::clone(cmap);
        }

        let cmap = Arc::new(load_predefined_cmap(name));
        if cmap.is_loaded() {
            cmaps.insert(ByteString::from(name), Arc::clone(&cmap));
        }
        cmap
    }

    /// `CPDF_FontGlobals::GetCID2UnicodeMap`
    pub fn get_cid2unicode_map(&self, charset: CidSet) -> Cid2UnicodeMap {
        Cid2UnicodeMap::new(charset)
    }
}

/// `LoadPredefinedCMap`
fn load_predefined_cmap(name: &[u8]) -> CMap {
    CMap::from_predefined_name(name.strip_prefix(b"/").unwrap_or(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn predefined_cmaps_are_kept() {
        let globals = FontGlobals::new();
        let first = globals.get_predefined_cmap("GBK-EUC-H");
        assert!(first.is_loaded());
        assert!(Arc::ptr_eq(
            &first,
            &globals.get_predefined_cmap(ByteString::from("GBK-EUC-H"))
        ));
        // A leading slash is dropped, but is another name to the cache.
        let slash = globals.get_predefined_cmap("/GBK-EUC-H");
        assert!(slash.is_loaded());
        assert!(!Arc::ptr_eq(&first, &slash));
        assert_eq!(slash.get_charset(), CidSet::Gb1);
        assert_eq!(globals.cmaps.lock().unwrap().len(), 2);
    }

    #[test]
    fn unknown_names_are_not_kept() {
        let globals = FontGlobals::new();
        for name in ["", "/", "V", "Nonsense", "CNS-EUC-H"] {
            let cmap = globals.get_predefined_cmap(name);
            assert_eq!(cmap.is_loaded(), name == "V", "{name}");
        }
        assert_eq!(globals.cmaps.lock().unwrap().len(), 1);
    }

    #[test]
    fn embedded_tables() {
        let globals = FontGlobals::get_instance();
        assert_eq!(globals.get_embedded_charset(CidSet::Unknown).len(), 0);
        assert_eq!(globals.get_embedded_charset(CidSet::Unicode).len(), 0);
        assert!(globals.get_embedded_to_unicode(CidSet::Unicode).is_none());
        assert!(!globals.get_embedded_charset(CidSet::Korea1).is_empty());
        assert!(globals.get_embedded_to_unicode(CidSet::Korea1).is_some());
        assert!(globals.get_cid2unicode_map(CidSet::Korea1).is_loaded());
    }
}
