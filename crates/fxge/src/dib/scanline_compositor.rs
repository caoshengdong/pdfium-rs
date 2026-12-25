// Copyright 2017 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxge/dib/cfx_scanlinecompositor.cpp,
// cfx_scanlinecompositor.h

//! Composites one scanline of a source bitmap, or of a mask with a colour,
//! over one scanline of a destination bitmap, with a blend mode and an
//! optional clip of one coverage byte for every pixel.
//!
//! [`ScanlineCompositor::init`] says what is composited onto what; the four
//! `composite_*_line` functions then do a line each. Which of them to call
//! follows from the format of the source: kBgr, kBgrx and kBgra go to
//! [`composite_rgb_bitmap_line`](ScanlineCompositor::composite_rgb_bitmap_line),
//! k1bppRgb and k8bppRgb to
//! [`composite_pal_bitmap_line`](ScanlineCompositor::composite_pal_bitmap_line),
//! k8bppMask to
//! [`composite_byte_mask_line`](ScanlineCompositor::composite_byte_mask_line)
//! and k1bppMask to
//! [`composite_bit_mask_line`](ScanlineCompositor::composite_bit_mask_line).
//!
//! # What is left out
//!
//! - `PDF_USE_SKIA`: the premultiplied kBgraPremul and the row that draws
//!   through Skia.
//! - The Highway kernels of `cfx_scanlinecompositor_hwy.cpp`
//!   (`CompositeRowBgra2BgraSimd`, `CompositeRowBgra2BgrxForceOpaqueSimd`,
//!   `CompositeRowBgra2MaskSimd`). Each is bit-exact with the scalar code it
//!   stands in for, so the scalar code is what is ported; their unit tests
//!   run against it.
//! - `PDF_USE_LIBYUV`. PDFium's rows without libyuv are ported. With it, one
//!   byte differs: kBgr onto kBgrx with the normal blend mode and no clip
//!   sets the unused 4th byte of every pixel to 0xFF, where the scalar row
//!   does not touch it.
//!
//! # Short scanlines
//!
//! The original reads and writes `width` pixels through raw pointers in most
//! rows and traps on a span that is too short in the others. Here every row
//! stops at the end of the shortest of its scanlines, so that nothing
//! outside them is read or written, and nothing panics. A clip that is given
//! is taken to cover the row; where it is shorter the row ends with it,
//! except for a byte mask, for which the original spells out that the pixels
//! past the end of the clip are not clipped. A 1bpp source that would start
//! before its first bit (a negative `src_left`, which the original indexes
//! with) composites nothing.
//!
//! # Errors of the caller
//!
//! Where the original stops in a hard `CHECK` on its caller, nothing is
//! composited: after an `init` that returned false, through the function
//! that is not the one for the format of the source, or (for the bitmap
//! sources) with a negative width.

mod rows;
#[cfg(test)]
mod tests;

use super::fx_dib::{
    Argb, BgraStruct, BlendMode, DibFormat, argb_encode, argb_to_bgra_struct, fxargb_a, fxargb_b,
    fxargb_g, fxargb_r, fxrgb2gray,
};

pub use rows::GrayWithAlpha;

/// `CFX_ScanlineCompositor::Palette`: the palette of a 1bpp or 8bpp source,
/// as grays for a gray destination and as colours for the others.
#[derive(Clone, Debug, Default)]
enum Palette {
    /// No palette has been made: `width_ == 0`.
    #[default]
    None,
    /// `width_ == 1`
    Gray(Vec<u8>),
    /// `width_ == 4`
    Color(Vec<u32>),
}

impl Palette {
    /// `Reset`
    fn reset(&mut self) {
        *self = Palette::None;
    }

    /// `Make8BitPalette`: a cleared palette of `n_elements` grays.
    fn make_8bit_palette(&mut self, n_elements: usize) -> &mut [u8] {
        *self = Palette::Gray(vec![0; n_elements]);
        match self {
            Palette::Gray(data) => data,
            _ => &mut [],
        }
    }

    /// `Make32BitPalette`: a cleared palette of `n_elements` colours.
    fn make_32bit_palette(&mut self, n_elements: usize) -> &mut [u32] {
        *self = Palette::Color(vec![0; n_elements]);
        match self {
            Palette::Color(data) => data,
            _ => &mut [],
        }
    }

    /// `Get8BitPalette`. Hard check on a mismatch between the created and
    /// the requested widths, as in the original; `init` makes the palette
    /// that the destination it is given asks for, so there is none.
    fn get_8bit_palette(&self) -> &[u8] {
        match self {
            Palette::None => &[],
            Palette::Gray(data) => data,
            Palette::Color(_) => panic!("the palette was made with 32-bit entries"),
        }
    }

    /// `Get32BitPalette`; see [`get_8bit_palette`](Self::get_8bit_palette).
    fn get_32bit_palette(&self) -> &[u32] {
        match self {
            Palette::None => &[],
            Palette::Color(data) => data,
            Palette::Gray(_) => panic!("the palette was made with 8-bit entries"),
        }
    }
}

/// `mask_color_`, a `std::variant`: the colour of a mask source in the form
/// the destination takes it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum MaskColor {
    /// For kBgr, kBgrx and kBgra.
    Bgra(BgraStruct<u8>),
    /// For k8bppRgb.
    Gray(GrayWithAlpha),
    /// For k8bppMask.
    Alpha(u8),
}

impl Default for MaskColor {
    /// A default-constructed variant holds its first alternative.
    fn default() -> Self {
        MaskColor::Bgra(BgraStruct {
            blue: 0,
            green: 0,
            red: 0,
            alpha: 0,
        })
    }
}

/// `CFX_ScanlineCompositor`
#[derive(Clone, Debug, Default)]
pub struct ScanlineCompositor {
    src_format: DibFormat,
    dest_format: DibFormat,
    src_palette: Palette,
    mask_color: MaskColor,
    blend_type: BlendMode,
    rgb_byte_order: bool,
    /// Whether the last `init` returned true. Not in the original, in which
    /// compositing without that is an error of the caller that ends in a
    /// CHECK or reads what was never set; here nothing is composited.
    ready: bool,
}

/// `NOTREACHED()` in the dispatch on the format of the destination: `init`
/// has returned false for it.
#[cold]
fn disallowed_by_init() -> ! {
    panic!("the destination format was refused by ScanlineCompositor::init")
}

/// The clip as the rows take it. The original passes an empty span for no
/// clip, so an empty clip is none.
#[inline]
fn non_empty(clip_scan: Option<&[u8]>) -> Option<&[u8]> {
    clip_scan.filter(|clip| !clip.is_empty())
}

impl ScanlineCompositor {
    /// `CFX_ScanlineCompositor::CFX_ScanlineCompositor`. The original leaves
    /// the two formats uninitialised until `Init`; here they are
    /// [`DibFormat::Invalid`].
    pub fn new() -> Self {
        Self::default()
    }

    /// `Init`: says what will be composited. False for a destination that
    /// cannot be composited onto: kInvalid, the two 1bpp formats, and the
    /// two 8bpp formats with `rgb_byte_order`.
    ///
    /// `src_palette` is the palette of a k1bppRgb or k8bppRgb source, empty
    /// for the default one (black and white, or the 256 grays); it is not
    /// looked at for other sources, nor for a k8bppMask destination.
    /// `mask_color` is the colour of a k1bppMask or k8bppMask source.
    /// `rgb_byte_order` says that the destination's bytes are red, green,
    /// blue instead of blue, green, red; the source's never are.
    ///
    /// As in the original, the format of the source is not checked here
    /// (the `composite_*_line` functions check it), and what an earlier
    /// `init` left of palette and mask colour stays where this one has no
    /// use for it.
    ///
    /// A palette that is not empty and has fewer entries than the source
    /// has colours (2 or 256) is a hard `CHECK` in the original. Here it
    /// makes `init` return false.
    pub fn init(
        &mut self,
        dest_format: DibFormat,
        src_format: DibFormat,
        src_palette: &[u32],
        mask_color: u32,
        blend_type: BlendMode,
        rgb_byte_order: bool,
    ) -> bool {
        self.ready = self.init_formats(
            dest_format,
            src_format,
            src_palette,
            mask_color,
            blend_type,
            rgb_byte_order,
        );
        self.ready
    }

    /// The body of `Init`.
    fn init_formats(
        &mut self,
        dest_format: DibFormat,
        src_format: DibFormat,
        src_palette: &[u32],
        mask_color: u32,
        blend_type: BlendMode,
        rgb_byte_order: bool,
    ) -> bool {
        self.src_format = src_format;
        self.dest_format = dest_format;
        self.blend_type = blend_type;
        self.rgb_byte_order = rgb_byte_order;
        if matches!(
            self.dest_format,
            DibFormat::Invalid | DibFormat::Mask1bpp | DibFormat::Rgb1bpp
        ) {
            return false;
        }

        if self.rgb_byte_order
            && matches!(self.dest_format, DibFormat::Mask8bpp | DibFormat::Rgb8bpp)
        {
            return false;
        }

        if matches!(self.src_format, DibFormat::Mask1bpp | DibFormat::Mask8bpp) {
            self.init_source_mask(mask_color);
            return true;
        }
        if matches!(self.src_format, DibFormat::Rgb1bpp | DibFormat::Rgb8bpp)
            && self.dest_format != DibFormat::Mask8bpp
        {
            return self.init_source_palette(src_palette);
        }
        true
    }

    /// `InitSourceMask`
    fn init_source_mask(&mut self, mask_color: Argb) {
        if self.dest_format == DibFormat::Rgb8bpp {
            self.mask_color = MaskColor::Gray(GrayWithAlpha {
                gray: fxrgb2gray(
                    i32::from(fxargb_r(mask_color)),
                    i32::from(fxargb_g(mask_color)),
                    i32::from(fxargb_b(mask_color)),
                ) as u8,
                alpha: fxargb_a(mask_color),
            });
        } else if self.dest_format == DibFormat::Mask8bpp {
            self.mask_color = MaskColor::Alpha(fxargb_a(mask_color));
        } else {
            // The original reinterprets the four bytes of the word as an
            // `FX_BGRA_STRUCT`, which on the little-endian machines PDFium
            // runs on is blue in the low byte. The colour is not reordered
            // for `rgb_byte_order`; the rows place it by component.
            self.mask_color = MaskColor::Bgra(argb_to_bgra_struct(mask_color));
        }
    }

    /// `InitSourcePalette`. False, with no palette, for a palette that is
    /// too short, where the original has a hard `CHECK`.
    fn init_source_palette(&mut self, src_palette: &[u32]) -> bool {
        debug_assert_ne!(self.dest_format, DibFormat::Mask8bpp);

        self.src_palette.reset();
        let is_dest_bpp8 = self.dest_format == DibFormat::Rgb8bpp;
        let pal_count = 1usize << self.src_format.bpp();

        if !src_palette.is_empty() {
            let Some(src_palette) = src_palette.get(..pal_count) else {
                return false;
            };
            if is_dest_bpp8 {
                let gray_pal = self.src_palette.make_8bit_palette(pal_count);
                for (gray, &argb) in gray_pal.iter_mut().zip(src_palette) {
                    *gray = fxrgb2gray(
                        i32::from(fxargb_r(argb)),
                        i32::from(fxargb_g(argb)),
                        i32::from(fxargb_b(argb)),
                    ) as u8;
                }
                return true;
            }
            let palette = self.src_palette.make_32bit_palette(pal_count);
            palette.copy_from_slice(src_palette);
            return true;
        }
        if is_dest_bpp8 {
            let gray_pal = self.src_palette.make_8bit_palette(pal_count);
            if pal_count == 2 {
                gray_pal[0] = 0;
                gray_pal[1] = 255;
            } else {
                for (i, gray) in gray_pal.iter_mut().enumerate() {
                    *gray = i as u8;
                }
            }
            return true;
        }
        let palette = self.src_palette.make_32bit_palette(pal_count);
        if pal_count == 2 {
            palette[0] = 0xff00_0000;
            palette[1] = 0xffff_ffff;
        } else {
            for (i, entry) in palette.iter_mut().enumerate() {
                let v = i as u32;
                *entry = argb_encode(0, v, v, v);
            }
        }
        true
    }

    /// `std::get<FX_BGRA_STRUCT<uint8_t>>(mask_color_)`: `init` with a mask
    /// source and this destination has put it there.
    fn mask_bgra(&self) -> BgraStruct<u8> {
        match self.mask_color {
            MaskColor::Bgra(mask) => mask,
            _ => panic!("the mask colour was not made for a colour destination"),
        }
    }

    /// `std::get<GrayWithAlpha>(mask_color_)`
    fn mask_gray(&self) -> GrayWithAlpha {
        match self.mask_color {
            MaskColor::Gray(mask) => mask,
            _ => panic!("the mask colour was not made for a gray destination"),
        }
    }

    /// `std::get<uint8_t>(mask_color_)`
    fn mask_alpha(&self) -> u8 {
        match self.mask_color {
            MaskColor::Alpha(alpha) => alpha,
            _ => panic!("the mask colour was not made for a mask destination"),
        }
    }

    /// `CompositeRgbBitmapLine`: composites `width` pixels of a kBgr, kBgrx
    /// or kBgra source. `clip_scan` has one coverage byte for every pixel;
    /// `None`, like an empty slice, is no clip.
    pub fn composite_rgb_bitmap_line(
        &self,
        dest_scan: &mut [u8],
        src_scan: &[u8],
        width: i32,
        clip_scan: Option<&[u8]>,
    ) {
        let clip_scan = non_empty(clip_scan);
        // The original stops in a CHECK for a source of another format, for
        // a negative width, and after an `Init` that failed.
        if !self.ready || width < 0 {
            return;
        }
        if matches!(self.src_format, DibFormat::Bgr | DibFormat::Bgrx) {
            self.composite_rgb_bitmap_line_src_bgrx(dest_scan, src_scan, width, clip_scan);
            return;
        }
        if self.src_format != DibFormat::Bgra {
            return;
        }
        self.composite_rgb_bitmap_line_src_bgra(dest_scan, src_scan, width, clip_scan);
    }

    /// `CompositeRgbBitmapLineSrcBgrx`
    fn composite_rgb_bitmap_line_src_bgrx(
        &self,
        dest_scan: &mut [u8],
        src_scan: &[u8],
        width: i32,
        clip_scan: Option<&[u8]>,
    ) {
        assert!(matches!(self.src_format, DibFormat::Bgr | DibFormat::Bgrx));
        assert!(width >= 0);
        let width = width as usize;

        let src_bpp = self.src_format.comps() as usize;
        let blend_type = self.blend_type;
        match self.dest_format {
            DibFormat::Invalid | DibFormat::Rgb1bpp | DibFormat::Mask1bpp => disallowed_by_init(),
            DibFormat::Rgb8bpp => {
                assert!(!self.rgb_byte_order); // Disallowed by init().
                rows::composite_row_rgb2gray(
                    dest_scan, src_scan, src_bpp, width, blend_type, clip_scan,
                );
            }
            DibFormat::Mask8bpp => {
                assert!(!self.rgb_byte_order); // Disallowed by init().
                rows::composite_row_rgb2mask(dest_scan, width, clip_scan);
            }
            DibFormat::Bgr | DibFormat::Bgrx => {
                let dest_bpp = self.dest_format.comps() as usize;
                if self.rgb_byte_order {
                    if blend_type == BlendMode::Normal {
                        if let Some(clip_scan) = clip_scan {
                            rows::composite_row_rgb2rgb_no_blend_clip_rgb_byte_order(
                                dest_scan, src_scan, width, dest_bpp, src_bpp, clip_scan,
                            );
                            return;
                        }
                        rows::composite_row_rgb2rgb_no_blend_no_clip_rgb_byte_order(
                            dest_scan, src_scan, width, dest_bpp, src_bpp,
                        );
                        return;
                    }
                    if let Some(clip_scan) = clip_scan {
                        rows::composite_row_rgb2rgb_blend_clip_rgb_byte_order(
                            dest_scan, src_scan, width, blend_type, dest_bpp, src_bpp, clip_scan,
                        );
                        return;
                    }
                    rows::composite_row_rgb2rgb_blend_no_clip_rgb_byte_order(
                        dest_scan, src_scan, width, blend_type, dest_bpp, src_bpp,
                    );
                    return;
                }

                if blend_type == BlendMode::Normal {
                    if let Some(clip_scan) = clip_scan {
                        rows::composite_row_rgb2rgb_no_blend_clip(
                            dest_scan, src_scan, width, dest_bpp, src_bpp, clip_scan,
                        );
                        return;
                    }
                    rows::composite_row_rgb2rgb_no_blend_no_clip(
                        dest_scan, src_scan, width, dest_bpp, src_bpp,
                    );
                    return;
                }
                if let Some(clip_scan) = clip_scan {
                    rows::composite_row_rgb2rgb_blend_clip(
                        dest_scan, src_scan, width, blend_type, dest_bpp, src_bpp, clip_scan,
                    );
                    return;
                }
                rows::composite_row_rgb2rgb_blend_no_clip(
                    dest_scan, src_scan, width, blend_type, dest_bpp, src_bpp,
                );
            }
            DibFormat::Bgra => {
                if self.rgb_byte_order {
                    if blend_type == BlendMode::Normal {
                        if let Some(clip_scan) = clip_scan {
                            rows::composite_row_bgr2bgra_no_blend_clip_rgb_byte_order(
                                dest_scan, src_scan, width, src_bpp, clip_scan,
                            );
                            return;
                        }
                        let dest_span = rows::first_pixels_mut::<4>(dest_scan, width);
                        rows::composite_row_bgr2bgra_no_blend_no_clip::<true>(
                            dest_span, src_scan, src_bpp,
                        );
                        return;
                    }
                    if let Some(clip_scan) = clip_scan {
                        rows::composite_row_bgr2bgra_blend_clip_rgb_byte_order(
                            dest_scan, src_scan, width, blend_type, src_bpp, clip_scan,
                        );
                        return;
                    }
                    let dest_span = rows::first_pixels_mut::<4>(dest_scan, width);
                    rows::composite_row_bgr2bgra_blend_no_clip::<true>(
                        dest_span, src_scan, blend_type, src_bpp,
                    );
                    return;
                }

                if blend_type == BlendMode::Normal {
                    if let Some(clip_scan) = clip_scan {
                        rows::composite_row_bgr2bgra_no_blend_clip(
                            dest_scan, src_scan, width, src_bpp, clip_scan,
                        );
                        return;
                    }
                    let dest_span = rows::first_pixels_mut::<4>(dest_scan, width);
                    rows::composite_row_bgr2bgra_no_blend_no_clip::<false>(
                        dest_span, src_scan, src_bpp,
                    );
                    return;
                }
                if let Some(clip_scan) = clip_scan {
                    rows::composite_row_bgr2bgra_blend_clip(
                        dest_scan, src_scan, width, blend_type, src_bpp, clip_scan,
                    );
                    return;
                }
                let dest_span = rows::first_pixels_mut::<4>(dest_scan, width);
                rows::composite_row_bgr2bgra_blend_no_clip::<false>(
                    dest_span, src_scan, blend_type, src_bpp,
                );
            }
        }
    }

    /// `CompositeRgbBitmapLineSrcBgra`
    fn composite_rgb_bitmap_line_src_bgra(
        &self,
        dest_scan: &mut [u8],
        src_scan: &[u8],
        width: i32,
        clip_scan: Option<&[u8]>,
    ) {
        assert_eq!(self.src_format, DibFormat::Bgra);
        // `.first(static_cast<size_t>(width))` of the original traps on a
        // negative width.
        assert!(width >= 0);

        let src_span = rows::first_pixels::<4>(src_scan, width as usize);
        let blend_type = self.blend_type;

        match self.dest_format {
            DibFormat::Invalid | DibFormat::Rgb1bpp | DibFormat::Mask1bpp => disallowed_by_init(),
            DibFormat::Rgb8bpp => {
                assert!(!self.rgb_byte_order); // Disallowed by init().
                rows::composite_row_bgra2gray(src_span, clip_scan, dest_scan, blend_type);
            }
            DibFormat::Mask8bpp => {
                assert!(!self.rgb_byte_order); // Disallowed by init().
                rows::composite_row_bgra2mask(src_span, clip_scan, dest_scan);
            }
            DibFormat::Bgr => {
                let (dest_span, _) = dest_scan.as_chunks_mut::<3>();
                if self.rgb_byte_order {
                    rows::composite_row_bgra2bgr::<true, 3>(
                        src_span, clip_scan, dest_span, blend_type,
                    );
                    return;
                }
                rows::composite_row_bgra2bgr::<false, 3>(
                    src_span, clip_scan, dest_span, blend_type,
                );
            }
            DibFormat::Bgrx => {
                let (dest_span, _) = dest_scan.as_chunks_mut::<4>();
                if self.rgb_byte_order {
                    rows::composite_row_bgra2bgr::<true, 4>(
                        src_span, clip_scan, dest_span, blend_type,
                    );
                    return;
                }
                rows::composite_row_bgra2bgr::<false, 4>(
                    src_span, clip_scan, dest_span, blend_type,
                );
            }
            DibFormat::Bgra => {
                let (dest_span, _) = dest_scan.as_chunks_mut::<4>();
                if self.rgb_byte_order {
                    rows::composite_row_bgra2bgra::<true>(
                        src_span, clip_scan, dest_span, blend_type,
                    );
                    return;
                }
                rows::composite_row_bgra2bgra::<false>(src_span, clip_scan, dest_span, blend_type);
            }
        }
    }

    /// `CompositePalBitmapLine`: composites `width` pixels of a k1bppRgb or
    /// k8bppRgb source through its palette; the blend mode only applies to a
    /// gray destination. `src_left` is the bit the line starts at in a 1bpp
    /// source; an 8bpp source starts at its first byte whatever it is.
    pub fn composite_pal_bitmap_line(
        &self,
        dest_scan: &mut [u8],
        src_scan: &[u8],
        src_left: i32,
        width: i32,
        clip_scan: Option<&[u8]>,
    ) {
        let clip_scan = non_empty(clip_scan);
        // The original stops in a CHECK for a source of another format, for
        // a negative width, and after an `Init` that failed.
        if !self.ready || width < 0 {
            return;
        }
        if self.src_format == DibFormat::Rgb1bpp {
            self.composite_pal_bitmap_line_src_bpp1(
                dest_scan, src_scan, src_left, width, clip_scan,
            );
            return;
        }
        if self.src_format != DibFormat::Rgb8bpp {
            return;
        }
        self.composite_pal_bitmap_line_src_bpp8(dest_scan, src_scan, src_left, width, clip_scan);
    }

    /// `CompositePalBitmapLineSrcBpp1`
    fn composite_pal_bitmap_line_src_bpp1(
        &self,
        dest_scan: &mut [u8],
        src_scan: &[u8],
        src_left: i32,
        width: i32,
        clip_scan: Option<&[u8]>,
    ) {
        assert_eq!(self.src_format, DibFormat::Rgb1bpp);
        assert!(width >= 0);
        let width = width as usize;

        match self.dest_format {
            DibFormat::Invalid | DibFormat::Rgb1bpp | DibFormat::Mask1bpp => disallowed_by_init(),
            DibFormat::Rgb8bpp => {
                assert!(!self.rgb_byte_order); // Disallowed by init().
                rows::composite_row_1bpp_pal2gray(
                    dest_scan,
                    src_scan,
                    src_left,
                    self.src_palette.get_8bit_palette(),
                    width,
                    self.blend_type,
                    clip_scan,
                );
            }
            DibFormat::Mask8bpp => {
                assert!(!self.rgb_byte_order); // Disallowed by init().
                rows::composite_row_rgb2mask(dest_scan, width, clip_scan);
            }
            DibFormat::Bgr | DibFormat::Bgrx => {
                let dest_bpp = self.dest_format.comps() as usize;
                if self.rgb_byte_order {
                    rows::composite_row_1bpp_rgb2rgb_no_blend_rgb_byte_order(
                        dest_scan,
                        src_scan,
                        src_left,
                        self.src_palette.get_32bit_palette(),
                        width,
                        dest_bpp,
                        clip_scan,
                    );
                    return;
                }
                rows::composite_row_1bpp_rgb2rgb_no_blend(
                    dest_scan,
                    src_scan,
                    src_left,
                    self.src_palette.get_32bit_palette(),
                    width,
                    dest_bpp,
                    clip_scan,
                );
            }
            DibFormat::Bgra => {
                if self.rgb_byte_order {
                    rows::composite_row_1bpp_bgr2bgra_no_blend_rgb_byte_order(
                        dest_scan,
                        src_scan,
                        src_left,
                        width,
                        self.src_palette.get_32bit_palette(),
                        clip_scan,
                    );
                    return;
                }
                rows::composite_row_1bpp_bgr2bgra_no_blend(
                    dest_scan,
                    src_scan,
                    src_left,
                    width,
                    self.src_palette.get_32bit_palette(),
                    clip_scan,
                );
            }
        }
    }

    /// `CompositePalBitmapLineSrcBpp8`. `src_left` is not used, as in the
    /// original.
    fn composite_pal_bitmap_line_src_bpp8(
        &self,
        dest_scan: &mut [u8],
        src_scan: &[u8],
        _src_left: i32,
        width: i32,
        clip_scan: Option<&[u8]>,
    ) {
        assert_eq!(self.src_format, DibFormat::Rgb8bpp);
        assert!(width >= 0);
        let width = width as usize;

        match self.dest_format {
            DibFormat::Invalid | DibFormat::Rgb1bpp | DibFormat::Mask1bpp => disallowed_by_init(),
            DibFormat::Rgb8bpp => {
                assert!(!self.rgb_byte_order); // Disallowed by init().
                rows::composite_row_8bpp_pal2gray(
                    dest_scan,
                    src_scan,
                    self.src_palette.get_8bit_palette(),
                    width,
                    self.blend_type,
                    clip_scan,
                );
            }
            DibFormat::Mask8bpp => {
                assert!(!self.rgb_byte_order); // Disallowed by init().
                rows::composite_row_rgb2mask(dest_scan, width, clip_scan);
            }
            DibFormat::Bgr | DibFormat::Bgrx => {
                let dest_bpp = self.dest_format.comps() as usize;
                if self.rgb_byte_order {
                    rows::composite_row_8bpp_rgb2rgb_no_blend_rgb_byte_order(
                        dest_scan,
                        src_scan,
                        self.src_palette.get_32bit_palette(),
                        width,
                        dest_bpp,
                        clip_scan,
                    );
                    return;
                }
                rows::composite_row_8bpp_rgb2rgb_no_blend(
                    dest_scan,
                    src_scan,
                    self.src_palette.get_32bit_palette(),
                    width,
                    dest_bpp,
                    clip_scan,
                );
            }
            DibFormat::Bgra => {
                if self.rgb_byte_order {
                    rows::composite_row_8bpp_bgr2bgra_no_blend_rgb_byte_order(
                        dest_scan,
                        src_scan,
                        width,
                        self.src_palette.get_32bit_palette(),
                        clip_scan,
                    );
                    return;
                }
                rows::composite_row_8bpp_bgr2bgra_no_blend(
                    dest_scan,
                    src_scan,
                    width,
                    self.src_palette.get_32bit_palette(),
                    clip_scan,
                );
            }
        }
    }

    /// `CompositeByteMaskLine`: composites the mask colour through `width`
    /// bytes of a k8bppMask source. A width that is not positive composites
    /// nothing.
    pub fn composite_byte_mask_line(
        &self,
        dest_scan: &mut [u8],
        src_scan: &[u8],
        width: i32,
        clip_scan: Option<&[u8]>,
    ) {
        let clip_scan = non_empty(clip_scan);
        // CHECK_EQ(src_format_, FXDIB_Format::k8bppMask), and what the
        // original does after an `Init` that failed.
        if !self.ready || self.src_format != DibFormat::Mask8bpp {
            return;
        }
        let width = usize::try_from(width).unwrap_or(0);
        let blend_type = self.blend_type;

        match self.dest_format {
            DibFormat::Invalid | DibFormat::Rgb1bpp | DibFormat::Mask1bpp => disallowed_by_init(),
            DibFormat::Rgb8bpp => {
                assert!(!self.rgb_byte_order); // Disallowed by init().
                rows::composite_row_byte_mask2gray(
                    dest_scan,
                    src_scan,
                    self.mask_gray(),
                    width,
                    clip_scan,
                );
            }
            DibFormat::Mask8bpp => {
                assert!(!self.rgb_byte_order); // Disallowed by init().
                rows::composite_row_byte_mask2mask(
                    dest_scan,
                    src_scan,
                    self.mask_alpha(),
                    width,
                    clip_scan,
                );
            }
            DibFormat::Bgr | DibFormat::Bgrx => {
                let bpp = self.dest_format.comps() as usize;
                if self.rgb_byte_order {
                    rows::composite_row_byte_mask2rgb_rgb_byte_order(
                        dest_scan,
                        src_scan,
                        self.mask_bgra(),
                        width,
                        blend_type,
                        bpp,
                        clip_scan,
                    );
                    return;
                }
                rows::composite_row_byte_mask2rgb(
                    dest_scan,
                    src_scan,
                    self.mask_bgra(),
                    width,
                    blend_type,
                    bpp,
                    clip_scan,
                );
            }
            DibFormat::Bgra => {
                let (dest_span, _) = dest_scan.as_chunks_mut::<4>();
                if self.rgb_byte_order {
                    rows::composite_row_byte_mask2bgra::<true>(
                        dest_span,
                        src_scan,
                        self.mask_bgra(),
                        width,
                        blend_type,
                        clip_scan,
                    );
                    return;
                }
                rows::composite_row_byte_mask2bgra::<false>(
                    dest_span,
                    src_scan,
                    self.mask_bgra(),
                    width,
                    blend_type,
                    clip_scan,
                );
            }
        }
    }

    /// `CompositeBitMaskLine`: composites the mask colour where the bits of
    /// a k1bppMask source are set, for `width` bits from `src_left`. A width
    /// that is not positive composites nothing.
    pub fn composite_bit_mask_line(
        &self,
        dest_scan: &mut [u8],
        src_scan: &[u8],
        src_left: i32,
        width: i32,
        clip_scan: Option<&[u8]>,
    ) {
        let clip_scan = non_empty(clip_scan);
        // CHECK_EQ(src_format_, FXDIB_Format::k1bppMask), and what the
        // original does after an `Init` that failed.
        if !self.ready || self.src_format != DibFormat::Mask1bpp {
            return;
        }
        let width = usize::try_from(width).unwrap_or(0);
        let blend_type = self.blend_type;

        match self.dest_format {
            DibFormat::Invalid | DibFormat::Rgb1bpp | DibFormat::Mask1bpp => disallowed_by_init(),
            DibFormat::Rgb8bpp => {
                assert!(!self.rgb_byte_order); // Disallowed by init().
                rows::composite_row_bit_mask2gray(
                    dest_scan,
                    src_scan,
                    self.mask_gray(),
                    src_left,
                    width,
                    clip_scan,
                );
            }
            DibFormat::Mask8bpp => {
                assert!(!self.rgb_byte_order); // Disallowed by init().
                rows::composite_row_bit_mask2mask(
                    dest_scan,
                    src_scan,
                    self.mask_alpha(),
                    src_left,
                    width,
                    clip_scan,
                );
            }
            DibFormat::Bgr | DibFormat::Bgrx => {
                let bpp = self.dest_format.comps() as usize;
                if self.rgb_byte_order {
                    rows::composite_row_bit_mask2rgb_rgb_byte_order(
                        dest_scan,
                        src_scan,
                        self.mask_bgra(),
                        src_left,
                        width,
                        blend_type,
                        bpp,
                        clip_scan,
                    );
                    return;
                }
                rows::composite_row_bit_mask2rgb(
                    dest_scan,
                    src_scan,
                    self.mask_bgra(),
                    src_left,
                    width,
                    blend_type,
                    bpp,
                    clip_scan,
                );
            }
            DibFormat::Bgra => {
                let (dest_span, _) = dest_scan.as_chunks_mut::<4>();
                if self.rgb_byte_order {
                    rows::composite_row_bit_mask2bgra::<true>(
                        dest_span,
                        src_scan,
                        self.mask_bgra(),
                        src_left,
                        width,
                        blend_type,
                        clip_scan,
                    );
                    return;
                }
                rows::composite_row_bit_mask2bgra::<false>(
                    dest_span,
                    src_scan,
                    self.mask_bgra(),
                    src_left,
                    width,
                    blend_type,
                    clip_scan,
                );
            }
        }
    }
}
