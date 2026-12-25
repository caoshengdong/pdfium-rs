// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! The fonts and glyph names PDFium embeds (core/fxge/fontdata, core/fxge/freetype).
//!
//! - [`standard_font_data`], [`generic_sans_font_data`] and
//!   [`generic_serif_font_data`] hand out the font files PDFium carries for
//!   the standard 14 fonts and for substitution: fourteen bare CFF font
//!   programs and two Type 1 multiple master fonts in PFB form. See
//!   [`chromefontdata`].
//! - [`fxft_unicode_from_adobe_name`] and [`fxft_adobe_name_from_unicode`]
//!   translate between glyph names and Unicode, with the Adobe Glyph List
//!   as FreeType compresses it ([`FT_ADOBE_GLYPH_LIST`]).
//!
//! The data is in `data/`, written by `tools/gen_fontdata.py` from a PDFium
//! checkout and compiled in with `include_bytes!`. `data/manifest.txt` has
//! the length and a checksum of each file, which the tests recompute;
//! `data/cxx_reference.txt` has what PDFium's own C++ gives for the data and
//! for the glyph name functions, made by `tools/verify_data_cxx.py`.

pub mod chromefontdata;
mod fx_freetype;
mod pstables;

pub use chromefontdata::{
    FOXIT_FONTS, NUM_STANDARD_FONTS, generic_sans_font_data, generic_serif_font_data,
    standard_font_data,
};
pub use fx_freetype::{VARIANT_BIT, fxft_adobe_name_from_unicode, fxft_unicode_from_adobe_name};
pub use pstables::{FT_ADOBE_GLYPH_LIST, ft_get_adobe_glyph_index};
