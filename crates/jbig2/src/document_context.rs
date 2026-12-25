// Copyright 2015 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fxcodec/jbig2/jbig2_document_context.cpp,
// jbig2_document_context.h

use std::collections::VecDeque;

use crate::symbol_dict::SymbolDict;

/// `CJBig2_CompoundKey`: the cache is keyed by both the key of a stream and
/// an index within the stream.
pub type CompoundKey = (u64, u32);

/// `CJBig2_CachePair`
pub type CachePair = (CompoundKey, Box<SymbolDict>);

/// The `std::list<CJBig2_CachePair>` of the document context: the freshest
/// entry is at the front.
pub type SymbolDictCache = VecDeque<CachePair>;

/// `JBig2_DocumentContext`: holds per-document JBig2 related data, which is
/// the cache of the symbol dictionaries of global streams.
#[derive(Debug, Default)]
pub struct DocumentContext {
    symbol_dict_cache: SymbolDictCache,
}

impl DocumentContext {
    pub fn new() -> Self {
        Self::default()
    }

    /// `GetSymbolDictCache`
    pub fn get_symbol_dict_cache(&mut self) -> &mut SymbolDictCache {
        &mut self.symbol_dict_cache
    }
}
