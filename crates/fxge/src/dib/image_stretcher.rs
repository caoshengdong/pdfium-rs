// Copyright 2017 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxge/dib/cfx_imagestretcher.cpp, cfx_imagestretcher.h

//! `CFX_ImageStretcher`: stretches a bitmap and gives the scanlines of the
//! result to a [`ScanlineComposer`], which is first told what it will get.
//!
//! # What differs from the original
//!
//! - The composer is not kept: it is passed to [`ImageStretcher::start`] and
//!   [`ImageStretcher::continue_`], and has to be the same one in both.
//! - The stretch engine, which owns the source, is made with the stretcher
//!   and not in `Start`. An engine that has not been started does nothing
//!   when it is continued, as the missing engine of the original.
//! - `BuildPaletteFrom1BppSource` CHECKs that both colours of the palette
//!   are opaque; here the alpha of the two colours is ignored.

use fxcrt::Rect;

use super::dibbase::{DIBBase, PALETTE_SIZE};
use super::fx_dib::{DibFormat, ResampleOptions, argb_encode, argb_to_bgra_struct};
use super::scanline_composer::ScanlineComposer;
use super::stretch_engine::StretchEngine;
use crate::pause::PauseIndicator;

/// `kMaxProgressiveStretchPixels`
const MAX_PROGRESSIVE_STRETCH_PIXELS: i32 = 1_000_000;

/// `SourceSizeWithinLimit`
fn source_size_within_limit(width: i32, height: i32) -> bool {
    height == 0 || width < MAX_PROGRESSIVE_STRETCH_PIXELS.wrapping_div(height)
}

/// `GetStretchedFormat`
fn get_stretched_format(src: &dyn DIBBase) -> DibFormat {
    let format = src.format();
    if format == DibFormat::Mask1bpp {
        return DibFormat::Mask8bpp;
    }
    if format == DibFormat::Rgb1bpp {
        return DibFormat::Rgb8bpp;
    }
    if format == DibFormat::Rgb8bpp && src.has_palette() {
        return DibFormat::Bgr;
    }
    format
}

/// `BuildPaletteFrom1BppSource`: builds a new palette with a size of
/// `CFX_DIBBase::kPaletteSize` from the existing palette in `source`.
fn build_palette_from_1bpp_source(source: &dyn DIBBase) -> Vec<u32> {
    debug_assert_eq!(DibFormat::Rgb1bpp, source.format());
    debug_assert!(source.has_palette());

    let bgra0 = argb_to_bgra_struct(source.palette_argb(0));
    let bgra1 = argb_to_bgra_struct(source.palette_argb(1));

    (0..PALETTE_SIZE as i32)
        .map(|i| {
            let r = i32::from(bgra0.red) + (i32::from(bgra1.red) - i32::from(bgra0.red)) * i / 255;
            let g = i32::from(bgra0.green)
                + (i32::from(bgra1.green) - i32::from(bgra0.green)) * i / 255;
            let b =
                i32::from(bgra0.blue) + (i32::from(bgra1.blue) - i32::from(bgra0.blue)) * i / 255;
            argb_encode(255, r as u32, g as u32, b as u32)
        })
        .collect()
}

/// `CFX_ImageStretcher`
pub struct ImageStretcher<S: DIBBase> {
    /// `stretch_engine_`, which holds `source_`.
    stretch_engine: StretchEngine<S>,
    dest_width: i32,
    dest_height: i32,
    clip_rect: Rect,
    dest_format: DibFormat,
}

impl<S: DIBBase> ImageStretcher<S> {
    /// `CFX_ImageStretcher::CFX_ImageStretcher`: a stretcher of `source` to
    /// `dest_width` by `dest_height` pixels (a negative size mirrors), of
    /// which the pixels in `bitmap_rect` are made.
    pub fn new(
        source: S,
        dest_width: i32,
        dest_height: i32,
        bitmap_rect: Rect,
        options: ResampleOptions,
    ) -> Self {
        let dest_format = get_stretched_format(&source);
        Self {
            stretch_engine: StretchEngine::new(
                dest_format,
                dest_width,
                dest_height,
                &bitmap_rect,
                source,
                &options,
            ),
            dest_width,
            dest_height,
            clip_rect: bitmap_rect,
            dest_format,
        }
    }

    /// `Start`: tells `dest` the size, the format and the palette of what it
    /// will get, and stretches a source of less than a million pixels at
    /// once. Returns true if there is work left for `continue_`.
    pub fn start(&mut self, dest: &mut dyn ScanlineComposer) -> bool {
        if self.dest_width == 0 || self.dest_height == 0 {
            return false;
        }

        // DCHECK(clip_rect_.Valid()) in the constructor of the original: a
        // rectangle whose width or height overflows is stretched to nothing.
        if !self.clip_rect.valid() {
            return false;
        }

        let source = self.stretch_engine.source();
        let palette = if source.format() == DibFormat::Rgb1bpp && source.has_palette() {
            build_palette_from_1bpp_source(source)
        } else {
            Vec::new()
        };
        if !dest.set_info(
            self.clip_rect.width(),
            self.clip_rect.height(),
            self.dest_format,
            palette,
        ) {
            return false;
        }
        self.start_stretch(dest)
    }

    /// `Continue`: returns true if `pause` stopped the work.
    pub fn continue_(
        &mut self,
        dest: &mut dyn ScanlineComposer,
        pause: Option<&mut dyn PauseIndicator>,
    ) -> bool {
        self.continue_stretch(dest, pause)
    }

    /// `source`
    pub fn source(&self) -> &S {
        self.stretch_engine.source()
    }

    /// `StartStretch`
    fn start_stretch(&mut self, dest: &mut dyn ScanlineComposer) -> bool {
        self.stretch_engine.start_stretch_horz();
        let source = self.stretch_engine.source();
        if source_size_within_limit(source.width(), source.height()) {
            self.stretch_engine.continue_(dest, None);
            return false;
        }
        true
    }

    /// `ContinueStretch`
    fn continue_stretch(
        &mut self,
        dest: &mut dyn ScanlineComposer,
        pause: Option<&mut dyn PauseIndicator>,
    ) -> bool {
        self.stretch_engine.continue_(dest, pause)
    }
}
