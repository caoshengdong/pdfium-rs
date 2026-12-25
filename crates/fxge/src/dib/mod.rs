// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! Device independent bitmaps (core/fxge/dib): formats, bitmaps, compositing,
//! stretching and transforming.

pub mod bitmap_storer;
pub mod blend;
pub mod cmyk_to_srgb;
pub mod dibbase;
pub mod dibitmap;
pub mod fx_dib;
pub mod image_stretcher;
pub mod image_transformer;
pub mod scanline_composer;
pub mod scanline_compositor;
pub mod stretch_engine;

pub use bitmap_storer::BitmapStorer;
pub use cmyk_to_srgb::{adobe_cmyk_to_standard_rgb, adobe_cmyk_to_standard_rgb_f};
pub use dibbase::{BitmapRef, DIBBase, DibSource, DibSpan, PaletteSpan, Scanline};
pub use dibitmap::{DIBitmap, PitchAndSize};
pub use fx_dib::*;
pub use image_stretcher::ImageStretcher;
pub use image_transformer::ImageTransformer;
pub use scanline_composer::ScanlineComposer;
pub use scanline_compositor::ScanlineCompositor;
pub use stretch_engine::StretchEngine;
