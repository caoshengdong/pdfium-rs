// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! PDFium's graphics engine (core/fxge): paths, bitmaps, compositing, fonts, the AGG device.

pub mod agg_driver;
pub mod calculate_pitch;
pub mod color;
pub mod device;
pub mod dib;
pub mod fill_render_options;
pub mod font;
pub mod font_charmap_resolver;
pub mod font_face;
pub mod font_folder_info;
pub mod font_glyph_bitmap;
pub mod font_glyph_cache;
pub mod font_gsub_table;
pub mod font_mapper;
pub mod font_mgr;
pub mod font_name_table;
pub mod font_raster;
pub mod font_standard;
pub mod font_subst;
pub mod font_system_info;
pub mod font_util;
pub mod graphstate;
pub mod path;
pub mod pause;
pub mod text_char_pos;
pub mod text_glyph_pos;
pub mod text_render;
pub mod text_render_options;

pub use face::FontEncoding;
pub use font::Font;
pub use font_face::Face;
pub use font_mgr::FontMgr;
pub use text_char_pos::TextCharPos;
pub use text_render_options::{AliasingType, TextRenderOptions};
