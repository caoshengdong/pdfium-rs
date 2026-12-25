// Copyright 2017 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxge/dib/cfx_scanlinecompositor.cpp

//! The row functions of the scanline compositor: the anonymous namespace of
//! `cfx_scanlinecompositor.cpp`, one function for one of the original.
//!
//! Where the original walks raw pointers for `width` pixels, these walk the
//! slices together and stop at the end of the shortest, so a scanline that is
//! too short is composited as far as it goes and nothing is read or written
//! past it.
//!
//! The functions the original has as templates over the pixel struct of the
//! destination (`FX_BGRA_STRUCT` or `FX_RGBA_STRUCT`, `FX_BGR_STRUCT` or
//! `FX_RGB_STRUCT`) take the order as `const RGB: bool` here, and the size of
//! the pixel as `const N: usize` where the original has both sizes.

use crate::dib::blend::blend;
use crate::dib::fx_dib::{
    BgraStruct, BlendMode, RgbStruct, alpha_merge, argb_encode, fxargb_b, fxargb_g, fxargb_r,
    fxrgb2gray,
};

/// `FX_RGB_STRUCT<int>`: a colour in the middle of a computation.
pub(super) type Rgb = RgbStruct<i32>;

/// `CFX_ScanlineCompositor::GrayWithAlpha`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GrayWithAlpha {
    pub gray: u8,
    pub alpha: u8,
}

/// Where green is in every pixel struct.
const GREEN: usize = 1;
/// Where alpha is in `FX_BGRA_STRUCT` and `FX_RGBA_STRUCT`.
const ALPHA: usize = 3;

/// Where blue is in a destination pixel: first in `FX_BGRA_STRUCT` and
/// `FX_BGR_STRUCT`, third in `FX_RGBA_STRUCT` and `FX_RGB_STRUCT`.
#[inline(always)]
const fn blue_at<const RGB: bool>() -> usize {
    if RGB { 2 } else { 0 }
}

/// Where red is in a destination pixel; see [`blue_at`].
#[inline(always)]
const fn red_at<const RGB: bool>() -> usize {
    if RGB { 0 } else { 2 }
}

/// The colour of a pixel whose bytes are blue, green, red: a source pixel
/// (`FX_BGR_STRUCT`, `FX_BGRA_STRUCT`).
#[inline(always)]
fn bgr_color<const N: usize>(pixel: &[u8; N]) -> Rgb {
    Rgb {
        red: i32::from(pixel[2]),
        green: i32::from(pixel[1]),
        blue: i32::from(pixel[0]),
    }
}

/// The colour of a destination pixel.
#[inline(always)]
fn dest_color<const RGB: bool, const N: usize>(pixel: &[u8; N]) -> Rgb {
    Rgb {
        red: i32::from(pixel[red_at::<RGB>()]),
        green: i32::from(pixel[GREEN]),
        blue: i32::from(pixel[blue_at::<RGB>()]),
    }
}

/// The colour of the mask colour.
#[inline(always)]
fn mask_rgb(mask: BgraStruct<u8>) -> Rgb {
    Rgb {
        red: i32::from(mask.red),
        green: i32::from(mask.green),
        blue: i32::from(mask.blue),
    }
}

/// `CopyColorComponents`, into a destination pixel.
#[inline(always)]
fn copy_color_components<const RGB: bool, const N: usize>(
    dest: &mut [u8; N],
    blue: u8,
    green: u8,
    red: u8,
) {
    dest[blue_at::<RGB>()] = blue;
    dest[GREEN] = green;
    dest[red_at::<RGB>()] = red;
}

/// What a row sees of the clip, column by column: its coverage, or `None` in
/// every column when there is no clip. With a clip it ends where the clip
/// ends, which ends the row.
#[inline(always)]
fn clip_iter(clip_span: Option<&[u8]>) -> impl Iterator<Item = Option<u8>> + '_ {
    let mut clip = clip_span.map(|clip| clip.iter());
    core::iter::from_fn(move || match &mut clip {
        None => Some(None),
        Some(clip) => clip.next().map(|&cover| Some(cover)),
    })
}

/// The first `width` whole pixels of `N` bytes of a scanline:
/// `fxcrt::reinterpret_span<...>(scan).first(width)`, except that a scanline
/// with fewer pixels gives those it has.
#[inline(always)]
pub(super) fn first_pixels<const N: usize>(scan: &[u8], width: usize) -> &[[u8; N]] {
    let (pixels, _) = scan.as_chunks::<N>();
    &pixels[..width.min(pixels.len())]
}

/// [`first_pixels`] of a scanline that is written to.
#[inline(always)]
pub(super) fn first_pixels_mut<const N: usize>(scan: &mut [u8], width: usize) -> &mut [[u8; N]] {
    let (pixels, _) = scan.as_chunks_mut::<N>();
    let count = width.min(pixels.len());
    &mut pixels[..count]
}

/// The bit of a 1bpp scanline at `pos`, the highest bit of a byte first:
/// `src_scan[pos / 8] & (1 << (7 - pos % 8))`. `None` past the end.
#[inline(always)]
fn src_bit(src_scan: &[u8], pos: usize) -> Option<bool> {
    let byte = *src_scan.get(pos / 8)?;
    Some(byte & (1 << (7 - pos % 8)) != 0)
}

/// `AlphaUnion`
#[inline(always)]
fn alpha_union(dest: u8, src: u8) -> u8 {
    let (dest, src) = (i32::from(dest), i32::from(src));
    (dest + src - dest * src / 255) as u8
}

/// `Lum`
fn lum(color: Rgb) -> i32 {
    (color.red * 30 + color.green * 59 + color.blue * 11) / 100
}

/// `ClipColor`
///
/// The divisors are not zero for what `SetLum` passes: a colour with a
/// component under 0 or over 255 is not gray (a gray one comes out of
/// `SetLum` as the luminosity asked for, from 0 to 255), so its luminosity,
/// a weighted mean of the three that is cut towards zero, is above the least
/// component where that is negative and under the greatest where that is
/// over 255.
fn clip_color(mut color: Rgb) -> Rgb {
    let l = lum(color);
    let n = color.red.min(color.green.min(color.blue));
    let x = color.red.max(color.green.max(color.blue));
    if n < 0 {
        color.red = l + ((color.red - l) * l / (l - n));
        color.green = l + ((color.green - l) * l / (l - n));
        color.blue = l + ((color.blue - l) * l / (l - n));
    }
    if x > 255 {
        color.red = l + ((color.red - l) * (255 - l) / (x - l));
        color.green = l + ((color.green - l) * (255 - l) / (x - l));
        color.blue = l + ((color.blue - l) * (255 - l) / (x - l));
    }
    color
}

/// `SetLum`
fn set_lum(mut color: Rgb, l: i32) -> Rgb {
    let d = l - lum(color);
    color.red += d;
    color.green += d;
    color.blue += d;
    clip_color(color)
}

/// `Sat`
fn sat(color: Rgb) -> i32 {
    color.red.max(color.green.max(color.blue)) - color.red.min(color.green.min(color.blue))
}

/// `SetSat`
fn set_sat(mut color: Rgb, s: i32) -> Rgb {
    let min = color.red.min(color.green.min(color.blue));
    let max = color.red.max(color.green.max(color.blue));
    if min == max {
        return Rgb::default();
    }

    color.red = (color.red - min) * s / (max - min);
    color.green = (color.green - min) * s / (max - min);
    color.blue = (color.blue - min) * s / (max - min);
    color
}

/// `RgbBlend`: the non-separable blend modes, on the three components
/// together.
///
/// For a separable mode the original returns a struct it never wrote to; no
/// caller asks for one. Here that is black.
pub(super) fn rgb_blend(blend_type: BlendMode, src: Rgb, back: Rgb) -> Rgb {
    match blend_type {
        BlendMode::Hue => set_lum(set_sat(src, sat(back)), lum(back)),
        BlendMode::Saturation => set_lum(set_sat(back, sat(src)), lum(back)),
        BlendMode::Color => set_lum(src, lum(back)),
        BlendMode::Luminosity => set_lum(back, lum(src)),
        _ => Rgb::default(),
    }
}

/// `RGB_Blend`: [`rgb_blend`] of two pixels whose bytes are blue, green, red,
/// with the result in that order as well.
#[inline(always)]
fn rgb_blend_bytes(blend_mode: BlendMode, src_scan: &[u8; 3], dest_scan: &[u8; 3]) -> [i32; 3] {
    let result = rgb_blend(blend_mode, bgr_color(src_scan), bgr_color(dest_scan));
    [result.blue, result.green, result.red]
}

/// `GetAlpha`
#[inline(always)]
fn get_alpha(src_alpha: u8, clip: Option<u8>) -> i32 {
    match clip {
        Some(clip) => i32::from(clip) * i32::from(src_alpha) / 255,
        None => i32::from(src_alpha),
    }
}

/// `GetAlphaWithSrc`. `clip` is the clip at the column, `None` where the
/// clip does not reach: the original asks `col < clip_scan.size()`, so a
/// clip shorter than the row stops clipping where it ends.
#[inline(always)]
fn get_alpha_with_src(src_alpha: u8, clip: Option<u8>, src: u8) -> i32 {
    let mut result = i32::from(src_alpha) * i32::from(src);
    if let Some(clip) = clip {
        result *= i32::from(clip);
        result /= 255;
    }
    result / 255
}

/// `AlphaMergeToDest`
#[inline(always)]
fn alpha_merge_to_dest<const RGB: bool, const N: usize>(
    input: Rgb,
    output: &mut [u8; N],
    alpha: u8,
) {
    let alpha = i32::from(alpha);
    let (blue, red) = (blue_at::<RGB>(), red_at::<RGB>());
    output[blue] = alpha_merge(i32::from(output[blue]), input.blue, alpha) as u8;
    output[GREEN] = alpha_merge(i32::from(output[GREEN]), input.green, alpha) as u8;
    output[red] = alpha_merge(i32::from(output[red]), input.red, alpha) as u8;
}

/// `AlphaMergeToSource`, whose output is a colour in the middle of a
/// computation and is returned.
#[inline(always)]
fn alpha_merge_to_source(input: Rgb, output: Rgb, alpha: u8) -> Rgb {
    let alpha = i32::from(alpha);
    Rgb {
        red: alpha_merge(input.red, output.red, alpha),
        green: alpha_merge(input.green, output.green, alpha),
        blue: alpha_merge(input.blue, output.blue, alpha),
    }
}

/// `Blend` of the three components of a pixel over those of the backdrop.
#[inline(always)]
fn blend_color(blend_type: BlendMode, back: Rgb, src: Rgb) -> Rgb {
    Rgb {
        red: blend(blend_type, back.red, src.red),
        green: blend(blend_type, back.green, src.green),
        blue: blend(blend_type, back.blue, src.blue),
    }
}

/// `CompositePixelBgra2Mask`
#[inline(always)]
fn composite_pixel_bgra2mask(input: &[u8; 4], clip: u8, output: &mut u8) {
    let src_alpha = (i32::from(input[ALPHA]) * i32::from(clip) / 255) as u8;
    if *output == 0 {
        *output = src_alpha;
        return;
    }
    if src_alpha == 0 {
        return;
    }
    *output = alpha_union(*output, src_alpha);
}

/// `CompositeRowBgra2Mask`
///
/// The original hands rows of 128 pixels and more to
/// `CompositeRowBgra2MaskSimd`, which computes the same bytes.
pub(super) fn composite_row_bgra2mask(
    src_span: &[[u8; 4]],
    clip_span: Option<&[u8]>,
    dest_span: &mut [u8],
) {
    for ((input, output), clip) in src_span.iter().zip(dest_span).zip(clip_iter(clip_span)) {
        composite_pixel_bgra2mask(input, clip.unwrap_or(255), output);
    }
}

/// `CompositeRow_Rgb2Mask`
pub(super) fn composite_row_rgb2mask(dest_span: &mut [u8], width: usize, clip_span: Option<&[u8]>) {
    let count = width.min(dest_span.len());
    let dest_sub = &mut dest_span[..count];
    let Some(clip_span) = clip_span else {
        dest_sub.fill(0xff);
        return;
    };
    for (&clip, output) in clip_span.iter().zip(dest_sub) {
        *output = alpha_union(*output, clip);
    }
}

/// `IsNonSeparableBlendMode`
#[inline(always)]
fn is_non_separable_blend_mode(mode: BlendMode) -> bool {
    mode.is_non_separable()
}

/// `GetGrayWithBlend`
#[inline(always)]
fn get_gray_with_blend(input: Rgb, output_value: u8, blend_type: BlendMode) -> u8 {
    let gray = fxrgb2gray(input.red, input.green, input.blue) as u8;
    if is_non_separable_blend_mode(blend_type) {
        return if blend_type == BlendMode::Luminosity {
            gray
        } else {
            output_value
        };
    }
    if blend_type != BlendMode::Normal {
        return blend(blend_type, i32::from(output_value), i32::from(gray)) as u8;
    }
    gray
}

/// `CompositePixelBgra2Gray`
#[inline(always)]
fn composite_pixel_bgra2gray(input: &[u8; 4], clip: u8, output: &mut u8, blend_type: BlendMode) {
    let src_alpha = (i32::from(input[ALPHA]) * i32::from(clip) / 255) as u8;
    if src_alpha == 0 {
        return;
    }

    let gray = get_gray_with_blend(bgr_color(input), *output, blend_type);
    *output = alpha_merge(i32::from(*output), i32::from(gray), i32::from(src_alpha)) as u8;
}

/// `CompositeRowBgra2Gray`
pub(super) fn composite_row_bgra2gray(
    src_span: &[[u8; 4]],
    clip_span: Option<&[u8]>,
    dest_span: &mut [u8],
    blend_type: BlendMode,
) {
    for ((input, output), clip) in src_span.iter().zip(dest_span).zip(clip_iter(clip_span)) {
        composite_pixel_bgra2gray(input, clip.unwrap_or(255), output, blend_type);
    }
}

/// `CompositeRow_Rgb2Gray`
pub(super) fn composite_row_rgb2gray(
    dest_span: &mut [u8],
    src_span: &[u8],
    src_bpp: usize,
    pixel_count: usize,
    blend_type: BlendMode,
    clip_span: Option<&[u8]>,
) {
    let pixels = dest_span.iter_mut().zip(src_span.chunks_exact(src_bpp));
    for ((dest, src), clip) in pixels.zip(clip_iter(clip_span)).take(pixel_count) {
        let Some(src) = src.first_chunk::<3>() else {
            break;
        };
        let gray = get_gray_with_blend(bgr_color(src), *dest, blend_type);
        *dest = match clip {
            Some(clip) if clip < 255 => {
                alpha_merge(i32::from(*dest), i32::from(gray), i32::from(clip)) as u8
            }
            _ => gray,
        };
    }
}

/// `CompositeRow_Bgr2Bgra_Blend_NoClip`
pub(super) fn composite_row_bgr2bgra_blend_no_clip<const RGB: bool>(
    dest_span: &mut [[u8; 4]],
    src_span: &[u8],
    blend_type: BlendMode,
    src_bpp: usize,
) {
    let non_separable_blend = is_non_separable_blend_mode(blend_type);
    for (dest, src) in dest_span.iter_mut().zip(src_span.chunks_exact(src_bpp)) {
        let Some(src) = src.first_chunk::<3>() else {
            break;
        };
        let back_alpha = dest[ALPHA];
        dest[ALPHA] = 255;
        if back_alpha == 0 {
            copy_color_components::<RGB, 4>(dest, src[0], src[1], src[2]);
            continue;
        }
        let src = bgr_color(src);
        let back = dest_color::<RGB, 4>(dest);
        let blended_color = if non_separable_blend {
            rgb_blend(blend_type, src, back)
        } else {
            blend_color(blend_type, back, src)
        };
        let back_alpha = i32::from(back_alpha);
        dest[blue_at::<RGB>()] = alpha_merge(src.blue, blended_color.blue, back_alpha) as u8;
        dest[GREEN] = alpha_merge(src.green, blended_color.green, back_alpha) as u8;
        dest[red_at::<RGB>()] = alpha_merge(src.red, blended_color.red, back_alpha) as u8;
    }
}

/// `CompositeRow_Bgr2Bgra_Blend_Clip`
///
/// As in the original, a destination pixel that is fully transparent takes
/// the colour of the source and keeps its alpha of 0, whatever the clip is.
pub(super) fn composite_row_bgr2bgra_blend_clip(
    dest_span: &mut [u8],
    src_span: &[u8],
    width: usize,
    blend_type: BlendMode,
    src_bpp: usize,
    clip_span: &[u8],
) {
    let non_separable_blend = is_non_separable_blend_mode(blend_type);
    let (dest_pixels, _) = dest_span.as_chunks_mut::<4>();
    let pixels = dest_pixels.iter_mut().zip(src_span.chunks_exact(src_bpp));
    for ((dest, src), &clip) in pixels.zip(clip_span).take(width) {
        let Some(src) = src.first_chunk::<3>() else {
            break;
        };
        let src_alpha = i32::from(clip);
        let back_alpha = dest[3];
        if back_alpha == 0 {
            dest[..3].copy_from_slice(src);
            continue;
        }
        if src_alpha == 0 {
            continue;
        }
        let dest_alpha = alpha_union(back_alpha, clip);
        dest[3] = dest_alpha;
        let alpha_ratio = src_alpha * 255 / i32::from(dest_alpha);
        let blended_colors = if non_separable_blend {
            rgb_blend_bytes(blend_type, src, &[dest[0], dest[1], dest[2]])
        } else {
            [0; 3]
        };
        for color in 0..3 {
            let src_color = i32::from(src[color]);
            let blended = if non_separable_blend {
                blended_colors[color]
            } else {
                blend(blend_type, i32::from(dest[color]), src_color)
            };
            let blended = alpha_merge(src_color, blended, i32::from(back_alpha));
            dest[color] = alpha_merge(i32::from(dest[color]), blended, alpha_ratio) as u8;
        }
    }
}

/// `CompositeRow_Bgr2Bgra_NoBlend_Clip`
pub(super) fn composite_row_bgr2bgra_no_blend_clip(
    dest_span: &mut [u8],
    src_span: &[u8],
    width: usize,
    src_bpp: usize,
    clip_span: &[u8],
) {
    let (dest_pixels, _) = dest_span.as_chunks_mut::<4>();
    let pixels = dest_pixels.iter_mut().zip(src_span.chunks_exact(src_bpp));
    for ((dest, src), &clip) in pixels.zip(clip_span).take(width) {
        let Some(src) = src.first_chunk::<3>() else {
            break;
        };
        let src_alpha = i32::from(clip);
        if src_alpha == 255 {
            dest[..3].copy_from_slice(src);
            dest[3] = 255;
            continue;
        }
        if src_alpha == 0 {
            continue;
        }
        let back_alpha = dest[3];
        let dest_alpha = alpha_union(back_alpha, clip);
        dest[3] = dest_alpha;
        let alpha_ratio = src_alpha * 255 / i32::from(dest_alpha);
        for color in 0..3 {
            dest[color] =
                alpha_merge(i32::from(dest[color]), i32::from(src[color]), alpha_ratio) as u8;
        }
    }
}

/// `CopyPixelToOpaqueBgra`: copies a source pixel into a BGRA destination,
/// forcing it opaque. The source may carry an alpha channel or not; it is
/// ignored either way.
#[inline(always)]
fn copy_pixel_to_opaque_bgra<const RGB: bool, const M: usize>(
    input: &[u8; M],
    output: &mut [u8; 4],
) {
    copy_color_components::<RGB, 4>(output, input[0], input[1], input[2]);
    output[ALPHA] = 255;
}

/// `CompositeRow_Bgr2Bgra_NoBlend_NoClip`, with the `CopyRowToOpaqueBgra` it
/// is made of: a kBgr source has 3-byte pixels and a kBgrx source 4-byte
/// ones, whose 4th byte is ignored.
///
/// The original gives the 4-byte source with a BGRA destination to
/// `CompositeRowBgra2BgrxForceOpaqueSimd`, which computes the same bytes,
/// and has a hard `CHECK` that a source that is not of 3 bytes is of 4, the
/// only two there are.
pub(super) fn composite_row_bgr2bgra_no_blend_no_clip<const RGB: bool>(
    dest_span: &mut [[u8; 4]],
    src_span: &[u8],
    src_bpp: usize,
) {
    if src_bpp == 3 {
        let (bgr_span, _) = src_span.as_chunks::<3>();
        for (dest, src) in dest_span.iter_mut().zip(bgr_span) {
            copy_pixel_to_opaque_bgra::<RGB, 3>(src, dest);
        }
        return;
    }
    // CHECK_EQ(src_bpp, 4)
    if src_bpp != 4 {
        return;
    }
    let (bgra_src, _) = src_span.as_chunks::<4>();
    for (dest, src) in dest_span.iter_mut().zip(bgra_src) {
        copy_pixel_to_opaque_bgra::<RGB, 4>(src, dest);
    }
}

/// `CompositePixelBgra2BgrNonSeparableBlend`
#[inline(always)]
fn composite_pixel_bgra2bgr_non_separable_blend<const RGB: bool, const N: usize>(
    input: &[u8; 4],
    clip: u8,
    output: &mut [u8; N],
    blend_type: BlendMode,
) {
    let src_alpha = (i32::from(input[ALPHA]) * i32::from(clip) / 255) as u8;
    if src_alpha == 0 {
        return;
    }

    let blended_color = rgb_blend(blend_type, bgr_color(input), dest_color::<RGB, N>(output));
    alpha_merge_to_dest::<RGB, N>(blended_color, output, src_alpha);
}

/// `CompositePixelBgra2BgrBlend`
#[inline(always)]
fn composite_pixel_bgra2bgr_blend<const RGB: bool, const N: usize>(
    input: &[u8; 4],
    clip: u8,
    output: &mut [u8; N],
    blend_type: BlendMode,
) {
    let src_alpha = (i32::from(input[ALPHA]) * i32::from(clip) / 255) as u8;
    if src_alpha == 0 {
        return;
    }

    let blended_color = blend_color(blend_type, dest_color::<RGB, N>(output), bgr_color(input));
    alpha_merge_to_dest::<RGB, N>(blended_color, output, src_alpha);
}

/// `CompositePixelBgra2BgrNoBlend`
#[inline(always)]
fn composite_pixel_bgra2bgr_no_blend<const RGB: bool, const N: usize>(
    input: &[u8; 4],
    clip: u8,
    output: &mut [u8; N],
) {
    let src_alpha = (i32::from(input[ALPHA]) * i32::from(clip) / 255) as u8;
    if src_alpha == 255 {
        copy_color_components::<RGB, N>(output, input[0], input[1], input[2]);
        return;
    }
    if src_alpha == 0 {
        return;
    }
    alpha_merge_to_dest::<RGB, N>(bgr_color(input), output, src_alpha);
}

/// `CompositeRowBgra2Bgr`: a destination without alpha, of 3 bytes (kBgr) or
/// of 4 (kBgrx, whose 4th byte is left as it is).
pub(super) fn composite_row_bgra2bgr<const RGB: bool, const N: usize>(
    src_span: &[[u8; 4]],
    clip_span: Option<&[u8]>,
    dest_span: &mut [[u8; N]],
    blend_type: BlendMode,
) {
    let non_separable_blend = is_non_separable_blend_mode(blend_type);
    let pixels = src_span.iter().zip(dest_span).zip(clip_iter(clip_span));
    if non_separable_blend {
        for ((input, output), clip) in pixels {
            composite_pixel_bgra2bgr_non_separable_blend::<RGB, N>(
                input,
                clip.unwrap_or(255),
                output,
                blend_type,
            );
        }
        return;
    }
    if blend_type != BlendMode::Normal {
        for ((input, output), clip) in pixels {
            composite_pixel_bgra2bgr_blend::<RGB, N>(
                input,
                clip.unwrap_or(255),
                output,
                blend_type,
            );
        }
        return;
    }
    for ((input, output), clip) in pixels {
        composite_pixel_bgra2bgr_no_blend::<RGB, N>(input, clip.unwrap_or(255), output);
    }
}

/// `CompositePixelBgra2BgraCommon`: returns 0 when no further work is
/// required by the caller. Otherwise, returns `src_alpha` and the caller
/// needs to use that to call one of the `composite_pixel_bgra2bgra_*blend`
/// functions.
#[inline(always)]
fn composite_pixel_bgra2bgra_common<const RGB: bool>(
    input: &[u8; 4],
    clip: u8,
    output: &mut [u8; 4],
) -> u8 {
    let src_alpha = (i32::from(input[ALPHA]) * i32::from(clip) / 255) as u8;
    if output[ALPHA] != 0 {
        return src_alpha;
    }

    copy_color_components::<RGB, 4>(output, input[0], input[1], input[2]);
    output[ALPHA] = src_alpha;
    0
}

/// `CompositePixelBgra2BgraNonSeparableBlend`
#[inline(always)]
fn composite_pixel_bgra2bgra_non_separable_blend<const RGB: bool>(
    input: &[u8; 4],
    src_alpha: u8,
    output: &mut [u8; 4],
    blend_type: BlendMode,
) {
    let dest_alpha = alpha_union(output[ALPHA], src_alpha);
    let alpha_ratio = i32::from(src_alpha) * 255 / i32::from(dest_alpha);
    let input = bgr_color(input);
    let blended_color = rgb_blend(blend_type, input, dest_color::<RGB, 4>(output));
    let blended_color = alpha_merge_to_source(input, blended_color, output[ALPHA]);
    alpha_merge_to_dest::<RGB, 4>(blended_color, output, alpha_ratio as u8);
    output[ALPHA] = dest_alpha;
}

/// `CompositePixelBgra2BgraBlend`
#[inline(always)]
fn composite_pixel_bgra2bgra_blend<const RGB: bool>(
    input: &[u8; 4],
    src_alpha: u8,
    output: &mut [u8; 4],
    blend_type: BlendMode,
) {
    let dest_alpha = alpha_union(output[ALPHA], src_alpha);
    let alpha_ratio = i32::from(src_alpha) * 255 / i32::from(dest_alpha);
    let input = bgr_color(input);
    let blended_color = blend_color(blend_type, dest_color::<RGB, 4>(output), input);
    let blended_color = alpha_merge_to_source(input, blended_color, output[ALPHA]);
    alpha_merge_to_dest::<RGB, 4>(blended_color, output, alpha_ratio as u8);
    output[ALPHA] = dest_alpha;
}

/// `CompositePixelBgra2BgraNoBlend`
#[inline(always)]
fn composite_pixel_bgra2bgra_no_blend<const RGB: bool>(
    input: &[u8; 4],
    src_alpha: u8,
    output: &mut [u8; 4],
) {
    let dest_alpha = alpha_union(output[ALPHA], src_alpha);
    let alpha_ratio = i32::from(src_alpha) * 255 / i32::from(dest_alpha);
    alpha_merge_to_dest::<RGB, 4>(bgr_color(input), output, alpha_ratio as u8);
    output[ALPHA] = dest_alpha;
}

/// `CompositeRowBgra2Bgra`
///
/// The division by the united alpha is safe: the pixel functions that
/// divide are reached with a destination alpha that is not 0 only, and the
/// union of two alphas is never under either.
///
/// The original gives the normal blend without clip into a BGRA destination
/// to `CompositeRowBgra2BgraSimd`, which computes the same bytes as the loop
/// it has for the RGBA destination; that loop does both orders here.
pub(super) fn composite_row_bgra2bgra<const RGB: bool>(
    src_span: &[[u8; 4]],
    clip_span: Option<&[u8]>,
    dest_span: &mut [[u8; 4]],
    blend_type: BlendMode,
) {
    let non_separable_blend = is_non_separable_blend_mode(blend_type);
    let pixels = src_span.iter().zip(dest_span).zip(clip_iter(clip_span));
    if non_separable_blend {
        for ((input, output), clip) in pixels {
            let src_alpha =
                composite_pixel_bgra2bgra_common::<RGB>(input, clip.unwrap_or(255), output);
            if src_alpha != 0 {
                composite_pixel_bgra2bgra_non_separable_blend::<RGB>(
                    input, src_alpha, output, blend_type,
                );
            }
        }
        return;
    }
    if blend_type != BlendMode::Normal {
        for ((input, output), clip) in pixels {
            let src_alpha =
                composite_pixel_bgra2bgra_common::<RGB>(input, clip.unwrap_or(255), output);
            if src_alpha != 0 {
                composite_pixel_bgra2bgra_blend::<RGB>(input, src_alpha, output, blend_type);
            }
        }
        return;
    }
    for ((input, output), clip) in pixels {
        let src_alpha = composite_pixel_bgra2bgra_common::<RGB>(input, clip.unwrap_or(255), output);
        if src_alpha == 255 {
            // Fully opaque source: `composite_pixel_bgra2bgra_no_blend`
            // reduces to a plain copy.
            copy_pixel_to_opaque_bgra::<RGB, 4>(input, output);
        } else if src_alpha != 0 {
            composite_pixel_bgra2bgra_no_blend::<RGB>(input, src_alpha, output);
        }
        // src_alpha == 0: invisible source, or dest already set by
        // `composite_pixel_bgra2bgra_common`. Nothing to do.
    }
}

/// `CompositeRow_Rgb2Rgb_Blend_NoClip`
pub(super) fn composite_row_rgb2rgb_blend_no_clip(
    dest_span: &mut [u8],
    src_span: &[u8],
    width: usize,
    blend_type: BlendMode,
    dest_bpp: usize,
    src_bpp: usize,
) {
    let non_separable_blend = is_non_separable_blend_mode(blend_type);
    let pixels = dest_span
        .chunks_exact_mut(dest_bpp)
        .zip(src_span.chunks_exact(src_bpp));
    for (dest, src) in pixels.take(width) {
        let (Some(dest), Some(src)) = (dest.first_chunk_mut::<3>(), src.first_chunk::<3>()) else {
            break;
        };
        let blended_colors = if non_separable_blend {
            rgb_blend_bytes(blend_type, src, dest)
        } else {
            [0; 3]
        };
        for color in 0..3 {
            let back_color = i32::from(dest[color]);
            let src_color = i32::from(src[color]);
            let blended = if non_separable_blend {
                blended_colors[color]
            } else {
                blend(blend_type, back_color, src_color)
            };
            dest[color] = blended as u8;
        }
    }
}

/// `CompositeRow_Rgb2Rgb_Blend_Clip`
pub(super) fn composite_row_rgb2rgb_blend_clip(
    dest_span: &mut [u8],
    src_span: &[u8],
    width: usize,
    blend_type: BlendMode,
    dest_bpp: usize,
    src_bpp: usize,
    clip_span: &[u8],
) {
    let non_separable_blend = is_non_separable_blend_mode(blend_type);
    let pixels = dest_span
        .chunks_exact_mut(dest_bpp)
        .zip(src_span.chunks_exact(src_bpp));
    for ((dest, src), &src_alpha) in pixels.zip(clip_span).take(width) {
        let (Some(dest), Some(src)) = (dest.first_chunk_mut::<3>(), src.first_chunk::<3>()) else {
            break;
        };
        if src_alpha == 0 {
            continue;
        }
        let blended_colors = if non_separable_blend {
            rgb_blend_bytes(blend_type, src, dest)
        } else {
            [0; 3]
        };
        for color in 0..3 {
            let src_color = i32::from(src[color]);
            let back_color = i32::from(dest[color]);
            let blended = if non_separable_blend {
                blended_colors[color]
            } else {
                blend(blend_type, back_color, src_color)
            };
            dest[color] = alpha_merge(back_color, blended, i32::from(src_alpha)) as u8;
        }
    }
}

/// `CompositeRow_Rgb2Rgb_NoBlend_NoClip`
///
/// This is the row PDFium has without libyuv. A build with `PDF_USE_LIBYUV`,
/// which is how PDFium is built unless told otherwise, expands kBgr into
/// kBgrx with libyuv's `RGB24ToARGBRow`, and that writes 0xFF into the 4th
/// byte of every pixel, where this leaves the byte alone. PDFium's comment on
/// it: the byte is padding, it is not displayed.
pub(super) fn composite_row_rgb2rgb_no_blend_no_clip(
    dest_span: &mut [u8],
    src_span: &[u8],
    width: usize,
    dest_bpp: usize,
    src_bpp: usize,
) {
    if dest_bpp == src_bpp {
        let count = width
            .saturating_mul(dest_bpp)
            .min(dest_span.len())
            .min(src_span.len());
        dest_span[..count].copy_from_slice(&src_span[..count]);
        return;
    }
    let pixels = dest_span
        .chunks_exact_mut(dest_bpp)
        .zip(src_span.chunks_exact(src_bpp));
    for (dest, src) in pixels.take(width) {
        let (Some(dest), Some(src)) = (dest.first_chunk_mut::<3>(), src.first_chunk::<3>()) else {
            break;
        };
        *dest = *src;
    }
}

/// `CompositeRow_Rgb2Rgb_NoBlend_Clip`
pub(super) fn composite_row_rgb2rgb_no_blend_clip(
    dest_span: &mut [u8],
    src_span: &[u8],
    width: usize,
    dest_bpp: usize,
    src_bpp: usize,
    clip_span: &[u8],
) {
    let pixels = dest_span
        .chunks_exact_mut(dest_bpp)
        .zip(src_span.chunks_exact(src_bpp));
    for ((dest, src), &clip) in pixels.zip(clip_span).take(width) {
        let (Some(dest), Some(src)) = (dest.first_chunk_mut::<3>(), src.first_chunk::<3>()) else {
            break;
        };
        let src_alpha = i32::from(clip);
        if src_alpha == 255 {
            *dest = *src;
        } else if src_alpha != 0 {
            for color in 0..3 {
                dest[color] =
                    alpha_merge(i32::from(dest[color]), i32::from(src[color]), src_alpha) as u8;
            }
        }
    }
}

/// The gray written by the palette rows into a gray destination: over the
/// backdrop where the clip covers the pixel in part, in its place otherwise.
#[inline(always)]
fn clipped_gray(dest: u8, gray: u8, clip: Option<u8>) -> u8 {
    match clip {
        Some(clip) if clip < 255 => {
            alpha_merge(i32::from(dest), i32::from(gray), i32::from(clip)) as u8
        }
        _ => gray,
    }
}

/// The gray of the palette rows after the blend mode, which only luminosity
/// lets through of the non-separable ones.
#[inline(always)]
fn blended_gray(blend_type: BlendMode, non_separable_blend: bool, dest: u8, gray: u8) -> u8 {
    if non_separable_blend {
        if blend_type == BlendMode::Luminosity {
            gray
        } else {
            dest
        }
    } else {
        blend(blend_type, i32::from(dest), i32::from(gray)) as u8
    }
}

/// `CompositeRow_8bppPal2Gray`
///
/// The original indexes the palette through a raw pointer; `Init` makes it
/// of 256 entries, so that every index is inside. A palette of another size
/// composites nothing.
pub(super) fn composite_row_8bpp_pal2gray(
    dest_span: &mut [u8],
    src_span: &[u8],
    palette_span: &[u8],
    pixel_count: usize,
    blend_type: BlendMode,
    clip_span: Option<&[u8]>,
) {
    let Ok(palette) = <&[u8; 256]>::try_from(palette_span) else {
        return;
    };
    let pixels = dest_span
        .iter_mut()
        .zip(src_span)
        .zip(clip_iter(clip_span))
        .take(pixel_count);
    if blend_type != BlendMode::Normal {
        let non_separable_blend = is_non_separable_blend_mode(blend_type);
        for ((dest, &src), clip) in pixels {
            let gray = palette[usize::from(src)];
            let gray = blended_gray(blend_type, non_separable_blend, *dest, gray);
            *dest = clipped_gray(*dest, gray, clip);
        }
        return;
    }
    for ((dest, &src), clip) in pixels {
        let gray = palette[usize::from(src)];
        *dest = clipped_gray(*dest, gray, clip);
    }
}

/// `CompositeRow_1bppPal2Gray`
pub(super) fn composite_row_1bpp_pal2gray(
    dest_span: &mut [u8],
    src_span: &[u8],
    src_left: i32,
    src_palette: &[u8],
    pixel_count: usize,
    blend_type: BlendMode,
    clip_span: Option<&[u8]>,
) {
    let (Some(&reset_gray), Some(&set_gray)) = (src_palette.first(), src_palette.get(1)) else {
        return;
    };
    let Ok(src_left) = usize::try_from(src_left) else {
        return;
    };
    let pixels = dest_span
        .iter_mut()
        .zip(clip_iter(clip_span))
        .take(pixel_count)
        .enumerate();
    if blend_type != BlendMode::Normal {
        let non_separable_blend = is_non_separable_blend_mode(blend_type);
        for (col, (dest, clip)) in pixels {
            let Some(bit) = src_bit(src_span, col + src_left) else {
                break;
            };
            let gray = if bit { set_gray } else { reset_gray };
            let gray = blended_gray(blend_type, non_separable_blend, *dest, gray);
            *dest = clipped_gray(*dest, gray, clip);
        }
        return;
    }
    for (col, (dest, clip)) in pixels {
        let Some(bit) = src_bit(src_span, col + src_left) else {
            break;
        };
        let gray = if bit { set_gray } else { reset_gray };
        *dest = clipped_gray(*dest, gray, clip);
    }
}

/// The blue, green and red of a palette entry, in the order of the bytes of
/// a BGR pixel.
#[inline(always)]
fn argb_to_bgr_bytes(argb: u32) -> [u8; 3] {
    [fxargb_b(argb), fxargb_g(argb), fxargb_r(argb)]
}

/// What the palette rows do to a destination without alpha whose bytes are
/// blue, green, red: the colour over the backdrop where the clip covers the
/// pixel in part, in its place otherwise.
#[inline(always)]
fn put_clipped_bgr(dest: &mut [u8; 3], src: [u8; 3], clip: Option<u8>) {
    match clip {
        Some(clip) if clip < 255 => {
            let clip = i32::from(clip);
            for color in 0..3 {
                dest[color] =
                    alpha_merge(i32::from(dest[color]), i32::from(src[color]), clip) as u8;
            }
        }
        _ => *dest = src,
    }
}

/// What the palette rows do to a destination with alpha, with `src` in the
/// order of the destination's bytes: the colour, opaque, where there is no
/// clip or the clip covers the pixel in full, nothing where it covers none
/// of it, and the colour over the backdrop in between.
#[inline(always)]
fn put_clipped_bgra(dest: &mut [u8; 4], src: [u8; 3], clip: Option<u8>) {
    let src_alpha = match clip {
        Some(clip) if clip != 255 => clip,
        _ => {
            dest[..3].copy_from_slice(&src);
            dest[3] = 255;
            return;
        }
    };
    if src_alpha == 0 {
        return;
    }
    let back_alpha = dest[3];
    let dest_alpha = alpha_union(back_alpha, src_alpha);
    dest[3] = dest_alpha;
    let alpha_ratio = i32::from(src_alpha) * 255 / i32::from(dest_alpha);
    for color in 0..3 {
        dest[color] = alpha_merge(i32::from(dest[color]), i32::from(src[color]), alpha_ratio) as u8;
    }
}

/// `CompositeRow_8bppRgb2Rgb_NoBlend`
///
/// As for `CompositeRow_8bppPal2Gray`, the palette is of 256 entries.
pub(super) fn composite_row_8bpp_rgb2rgb_no_blend(
    dest_span: &mut [u8],
    src_span: &[u8],
    palette_span: &[u32],
    pixel_count: usize,
    dest_bpp: usize,
    clip_span: Option<&[u8]>,
) {
    let Ok(palette) = <&[u32; 256]>::try_from(palette_span) else {
        return;
    };
    let pixels = dest_span
        .chunks_exact_mut(dest_bpp)
        .zip(src_span)
        .zip(clip_iter(clip_span));
    for ((dest, &src), clip) in pixels.take(pixel_count) {
        let Some(dest) = dest.first_chunk_mut::<3>() else {
            break;
        };
        put_clipped_bgr(dest, argb_to_bgr_bytes(palette[usize::from(src)]), clip);
    }
}

/// `CompositeRow_1bppRgb2Rgb_NoBlend`
pub(super) fn composite_row_1bpp_rgb2rgb_no_blend(
    dest_span: &mut [u8],
    src_span: &[u8],
    src_left: i32,
    src_palette: &[u32],
    pixel_count: usize,
    dest_bpp: usize,
    clip_span: Option<&[u8]>,
) {
    let (Some(&reset), Some(&set)) = (src_palette.first(), src_palette.get(1)) else {
        return;
    };
    let (reset, set) = (argb_to_bgr_bytes(reset), argb_to_bgr_bytes(set));
    let Ok(src_left) = usize::try_from(src_left) else {
        return;
    };
    let pixels = dest_span
        .chunks_exact_mut(dest_bpp)
        .zip(clip_iter(clip_span));
    for (col, (dest, clip)) in pixels.take(pixel_count).enumerate() {
        let Some(dest) = dest.first_chunk_mut::<3>() else {
            break;
        };
        let Some(bit) = src_bit(src_span, col + src_left) else {
            break;
        };
        put_clipped_bgr(dest, if bit { set } else { reset }, clip);
    }
}

/// `CompositeRow_8bppBgr2Bgra_NoBlend`
pub(super) fn composite_row_8bpp_bgr2bgra_no_blend(
    dest_span: &mut [u8],
    src_span: &[u8],
    width: usize,
    palette_span: &[u32],
    clip_span: Option<&[u8]>,
) {
    let Ok(palette) = <&[u32; 256]>::try_from(palette_span) else {
        return;
    };
    let (dest_pixels, _) = dest_span.as_chunks_mut::<4>();
    let pixels = dest_pixels
        .iter_mut()
        .zip(src_span)
        .zip(clip_iter(clip_span));
    for ((dest, &src), clip) in pixels.take(width) {
        put_clipped_bgra(dest, argb_to_bgr_bytes(palette[usize::from(src)]), clip);
    }
}

/// `CompositeRow_1bppBgr2Bgra_NoBlend`
pub(super) fn composite_row_1bpp_bgr2bgra_no_blend(
    dest_span: &mut [u8],
    src_span: &[u8],
    src_left: i32,
    width: usize,
    src_palette: &[u32],
    clip_span: Option<&[u8]>,
) {
    let (Some(&reset), Some(&set)) = (src_palette.first(), src_palette.get(1)) else {
        return;
    };
    let (reset, set) = (argb_to_bgr_bytes(reset), argb_to_bgr_bytes(set));
    let Ok(src_left) = usize::try_from(src_left) else {
        return;
    };
    let (dest_pixels, _) = dest_span.as_chunks_mut::<4>();
    let pixels = dest_pixels.iter_mut().zip(clip_iter(clip_span));
    for (col, (dest, clip)) in pixels.take(width).enumerate() {
        let Some(bit) = src_bit(src_span, col + src_left) else {
            break;
        };
        put_clipped_bgra(dest, if bit { set } else { reset }, clip);
    }
}

/// `CompositeRow_ByteMask2Bgra`
///
/// As in the original, the non-separable modes blend the mask colour with
/// the backdrop without then weighing the result by the backdrop's alpha,
/// which the separable modes do.
pub(super) fn composite_row_byte_mask2bgra<const RGB: bool>(
    dest_span: &mut [[u8; 4]],
    src_span: &[u8],
    mask: BgraStruct<u8>,
    pixel_count: usize,
    blend_type: BlendMode,
    clip_span: Option<&[u8]>,
) {
    let clip_span = clip_span.unwrap_or(&[]);
    let mask_color = mask_rgb(mask);
    for (col, (dest, &src)) in dest_span
        .iter_mut()
        .zip(src_span)
        .take(pixel_count)
        .enumerate()
    {
        let src_alpha = get_alpha_with_src(mask.alpha, clip_span.get(col).copied(), src);
        let back_alpha = dest[ALPHA];
        if back_alpha == 0 {
            copy_color_components::<RGB, 4>(dest, mask.blue, mask.green, mask.red);
            dest[ALPHA] = src_alpha as u8;
            continue;
        }
        if src_alpha == 0 {
            continue;
        }
        let dest_alpha = alpha_union(back_alpha, src_alpha as u8);
        let alpha_ratio = src_alpha * 255 / i32::from(dest_alpha);
        dest[ALPHA] = dest_alpha;
        if is_non_separable_blend_mode(blend_type) {
            let blended_colors = rgb_blend(blend_type, mask_color, dest_color::<RGB, 4>(dest));
            alpha_merge_to_dest::<RGB, 4>(blended_colors, dest, alpha_ratio as u8);
        } else if blend_type != BlendMode::Normal {
            let blended = blend_color(blend_type, dest_color::<RGB, 4>(dest), mask_color);
            let blended = alpha_merge_to_source(mask_color, blended, back_alpha);
            alpha_merge_to_dest::<RGB, 4>(blended, dest, alpha_ratio as u8);
        } else {
            alpha_merge_to_dest::<RGB, 4>(mask_color, dest, alpha_ratio as u8);
        }
    }
}

/// What the mask rows do to a destination without alpha whose bytes are
/// blue, green, red: the mask colour, blended, over the backdrop with
/// `src_alpha`.
#[inline(always)]
fn put_mask_bgr(dest: &mut [u8; 3], mask: BgraStruct<u8>, blend_type: BlendMode, src_alpha: i32) {
    let mask_bytes = [mask.blue, mask.green, mask.red];
    if is_non_separable_blend_mode(blend_type) {
        let blended_colors = rgb_blend_bytes(blend_type, &mask_bytes, dest);
        for color in 0..3 {
            dest[color] =
                alpha_merge(i32::from(dest[color]), blended_colors[color], src_alpha) as u8;
        }
    } else if blend_type != BlendMode::Normal {
        for color in 0..3 {
            let back_color = i32::from(dest[color]);
            let blended = blend(blend_type, back_color, i32::from(mask_bytes[color]));
            dest[color] = alpha_merge(back_color, blended, src_alpha) as u8;
        }
    } else {
        for color in 0..3 {
            dest[color] = alpha_merge(
                i32::from(dest[color]),
                i32::from(mask_bytes[color]),
                src_alpha,
            ) as u8;
        }
    }
}

/// [`put_mask_bgr`] for a destination whose bytes are red, green, blue: the
/// same with the bytes of the destination taken in reverse.
#[inline(always)]
fn put_mask_rgb(dest: &mut [u8; 3], mask: BgraStruct<u8>, blend_type: BlendMode, src_alpha: i32) {
    let mask_bytes = [mask.blue, mask.green, mask.red];
    if is_non_separable_blend_mode(blend_type) {
        let dest_scan_o = [dest[2], dest[1], dest[0]];
        let blended_colors = rgb_blend_bytes(blend_type, &mask_bytes, &dest_scan_o);
        for (color, &blended) in blended_colors.iter().enumerate() {
            let index = 2 - color;
            dest[index] = alpha_merge(i32::from(dest[index]), blended, src_alpha) as u8;
        }
    } else if blend_type != BlendMode::Normal {
        for (color, &mask_color) in mask_bytes.iter().enumerate() {
            let index = 2 - color;
            let back_color = i32::from(dest[index]);
            let blended = blend(blend_type, back_color, i32::from(mask_color));
            dest[index] = alpha_merge(back_color, blended, src_alpha) as u8;
        }
    } else {
        for (color, &mask_color) in mask_bytes.iter().enumerate() {
            let index = 2 - color;
            dest[index] =
                alpha_merge(i32::from(dest[index]), i32::from(mask_color), src_alpha) as u8;
        }
    }
}

/// `CompositeRow_ByteMask2Rgb`
pub(super) fn composite_row_byte_mask2rgb(
    dest_span: &mut [u8],
    src_span: &[u8],
    mask: BgraStruct<u8>,
    pixel_count: usize,
    blend_type: BlendMode,
    bpp: usize,
    clip_span: Option<&[u8]>,
) {
    let clip_span = clip_span.unwrap_or(&[]);
    let pixels = dest_span
        .chunks_exact_mut(bpp)
        .zip(src_span)
        .take(pixel_count);
    for (col, (dest, &src)) in pixels.enumerate() {
        let Some(dest) = dest.first_chunk_mut::<3>() else {
            break;
        };
        let src_alpha = get_alpha_with_src(mask.alpha, clip_span.get(col).copied(), src);
        if src_alpha == 0 {
            continue;
        }
        put_mask_bgr(dest, mask, blend_type, src_alpha);
    }
}

/// `CompositeRow_ByteMask2Mask`
pub(super) fn composite_row_byte_mask2mask(
    dest_span: &mut [u8],
    src_span: &[u8],
    mask_alpha: u8,
    pixel_count: usize,
    clip_span: Option<&[u8]>,
) {
    let clip_span = clip_span.unwrap_or(&[]);
    for (col, (dest, &src)) in dest_span
        .iter_mut()
        .zip(src_span)
        .take(pixel_count)
        .enumerate()
    {
        let src_alpha = get_alpha_with_src(mask_alpha, clip_span.get(col).copied(), src);
        let back_alpha = *dest;
        if back_alpha == 0 {
            *dest = src_alpha as u8;
        } else if src_alpha != 0 {
            *dest = alpha_union(back_alpha, src_alpha as u8);
        }
    }
}

/// `CompositeRow_ByteMask2Gray`
pub(super) fn composite_row_byte_mask2gray(
    dest_span: &mut [u8],
    src_span: &[u8],
    mask: GrayWithAlpha,
    pixel_count: usize,
    clip_span: Option<&[u8]>,
) {
    let clip_span = clip_span.unwrap_or(&[]);
    for (col, (dest, &src)) in dest_span
        .iter_mut()
        .zip(src_span)
        .take(pixel_count)
        .enumerate()
    {
        let src_alpha = get_alpha_with_src(mask.alpha, clip_span.get(col).copied(), src);
        if src_alpha != 0 {
            *dest = alpha_merge(i32::from(*dest), i32::from(mask.gray), src_alpha) as u8;
        }
    }
}

/// `CompositeRow_BitMask2Bgra`
///
/// As in `CompositeRow_ByteMask2Bgra`, the non-separable modes leave the
/// backdrop's alpha out of the blend. Unlike there, a pixel whose alpha
/// comes to 0 under the clip is not skipped; it goes through the arithmetic
/// with a ratio of 0, which changes nothing.
pub(super) fn composite_row_bit_mask2bgra<const RGB: bool>(
    dest_span: &mut [[u8; 4]],
    src_span: &[u8],
    mask: BgraStruct<u8>,
    src_left: i32,
    pixel_count: usize,
    blend_type: BlendMode,
    clip_span: Option<&[u8]>,
) {
    let Ok(src_left) = usize::try_from(src_left) else {
        return;
    };
    if blend_type == BlendMode::Normal && clip_span.is_none() && mask.alpha == 255 {
        for (col, dest) in dest_span.iter_mut().take(pixel_count).enumerate() {
            let Some(bit) = src_bit(src_span, src_left + col) else {
                break;
            };
            if bit {
                copy_color_components::<RGB, 4>(dest, mask.blue, mask.green, mask.red);
                dest[ALPHA] = 255;
            }
        }
        return;
    }
    let mask_color = mask_rgb(mask);
    let pixels = dest_span
        .iter_mut()
        .zip(clip_iter(clip_span))
        .take(pixel_count);
    for (col, (dest, clip)) in pixels.enumerate() {
        let Some(bit) = src_bit(src_span, src_left + col) else {
            break;
        };
        if !bit {
            continue;
        }
        let src_alpha = get_alpha(mask.alpha, clip);
        let back_alpha = dest[ALPHA];
        if back_alpha == 0 {
            copy_color_components::<RGB, 4>(dest, mask.blue, mask.green, mask.red);
            dest[ALPHA] = src_alpha as u8;
            continue;
        }
        let dest_alpha = alpha_union(back_alpha, src_alpha as u8);
        dest[ALPHA] = dest_alpha;
        let alpha_ratio = src_alpha * 255 / i32::from(dest_alpha);
        if is_non_separable_blend_mode(blend_type) {
            let blended = rgb_blend(blend_type, mask_color, dest_color::<RGB, 4>(dest));
            alpha_merge_to_dest::<RGB, 4>(blended, dest, alpha_ratio as u8);
        } else if blend_type != BlendMode::Normal {
            let blended = blend_color(blend_type, dest_color::<RGB, 4>(dest), mask_color);
            let blended = alpha_merge_to_source(mask_color, blended, back_alpha);
            alpha_merge_to_dest::<RGB, 4>(blended, dest, alpha_ratio as u8);
        } else {
            alpha_merge_to_dest::<RGB, 4>(mask_color, dest, alpha_ratio as u8);
        }
    }
}

/// `CompositeRow_BitMask2Rgb`
#[allow(clippy::too_many_arguments)] // The parameters of the original.
pub(super) fn composite_row_bit_mask2rgb(
    dest_span: &mut [u8],
    src_span: &[u8],
    mask: BgraStruct<u8>,
    src_left: i32,
    pixel_count: usize,
    blend_type: BlendMode,
    bpp: usize,
    clip_span: Option<&[u8]>,
) {
    let Ok(src_left) = usize::try_from(src_left) else {
        return;
    };
    if blend_type == BlendMode::Normal && clip_span.is_none() && mask.alpha == 255 {
        for (col, dest) in dest_span
            .chunks_exact_mut(bpp)
            .take(pixel_count)
            .enumerate()
        {
            let Some(dest) = dest.first_chunk_mut::<3>() else {
                break;
            };
            let Some(bit) = src_bit(src_span, src_left + col) else {
                break;
            };
            if bit {
                *dest = [mask.blue, mask.green, mask.red];
            }
        }
        return;
    }
    let pixels = dest_span
        .chunks_exact_mut(bpp)
        .zip(clip_iter(clip_span))
        .take(pixel_count);
    for (col, (dest, clip)) in pixels.enumerate() {
        let Some(dest) = dest.first_chunk_mut::<3>() else {
            break;
        };
        let Some(bit) = src_bit(src_span, src_left + col) else {
            break;
        };
        if !bit {
            continue;
        }
        let src_alpha = get_alpha(mask.alpha, clip);
        if src_alpha == 0 {
            continue;
        }
        put_mask_bgr(dest, mask, blend_type, src_alpha);
    }
}

/// `CompositeRow_BitMask2Mask`
pub(super) fn composite_row_bit_mask2mask(
    dest_span: &mut [u8],
    src_span: &[u8],
    mask_alpha: u8,
    src_left: i32,
    pixel_count: usize,
    clip_span: Option<&[u8]>,
) {
    let Ok(src_left) = usize::try_from(src_left) else {
        return;
    };
    let pixels = dest_span
        .iter_mut()
        .zip(clip_iter(clip_span))
        .take(pixel_count);
    for (col, (dest, clip)) in pixels.enumerate() {
        let Some(bit) = src_bit(src_span, src_left + col) else {
            break;
        };
        if !bit {
            continue;
        }
        let src_alpha = get_alpha(mask_alpha, clip);
        let back_alpha = *dest;
        if back_alpha == 0 {
            *dest = src_alpha as u8;
        } else if src_alpha != 0 {
            *dest = alpha_union(back_alpha, src_alpha as u8);
        }
    }
}

/// `CompositeRow_BitMask2Gray`
pub(super) fn composite_row_bit_mask2gray(
    dest_span: &mut [u8],
    src_span: &[u8],
    mask: GrayWithAlpha,
    src_left: i32,
    pixel_count: usize,
    clip_span: Option<&[u8]>,
) {
    let Ok(src_left) = usize::try_from(src_left) else {
        return;
    };
    let pixels = dest_span
        .iter_mut()
        .zip(clip_iter(clip_span))
        .take(pixel_count);
    for (col, (dest, clip)) in pixels.enumerate() {
        let Some(bit) = src_bit(src_span, src_left + col) else {
            break;
        };
        if !bit {
            continue;
        }
        let src_alpha = get_alpha(mask.alpha, clip);
        if src_alpha != 0 {
            *dest = alpha_merge(i32::from(*dest), i32::from(mask.gray), src_alpha) as u8;
        }
    }
}

/// `CompositeRow_Rgb2Rgb_Blend_NoClip_RgbByteOrder`
pub(super) fn composite_row_rgb2rgb_blend_no_clip_rgb_byte_order(
    dest_span: &mut [u8],
    src_span: &[u8],
    width: usize,
    blend_type: BlendMode,
    dest_bpp: usize,
    src_bpp: usize,
) {
    let non_separable_blend = is_non_separable_blend_mode(blend_type);
    let pixels = dest_span
        .chunks_exact_mut(dest_bpp)
        .zip(src_span.chunks_exact(src_bpp));
    for (dest, src) in pixels.take(width) {
        let (Some(dest), Some(src)) = (dest.first_chunk_mut::<3>(), src.first_chunk::<3>()) else {
            break;
        };
        let blended_colors = if non_separable_blend {
            let dest_scan_o = [dest[2], dest[1], dest[0]];
            rgb_blend_bytes(blend_type, src, &dest_scan_o)
        } else {
            [0; 3]
        };
        for color in 0..3 {
            let index = 2 - color;
            let back_color = i32::from(dest[index]);
            let src_color = i32::from(src[color]);
            let blended = if non_separable_blend {
                blended_colors[color]
            } else {
                blend(blend_type, back_color, src_color)
            };
            dest[index] = blended as u8;
        }
    }
}

/// `CompositeRow_Rgb2Rgb_NoBlend_NoClip_RgbByteOrder`
pub(super) fn composite_row_rgb2rgb_no_blend_no_clip_rgb_byte_order(
    dest_span: &mut [u8],
    src_span: &[u8],
    width: usize,
    dest_bpp: usize,
    src_bpp: usize,
) {
    let pixels = dest_span
        .chunks_exact_mut(dest_bpp)
        .zip(src_span.chunks_exact(src_bpp));
    for (dest, src) in pixels.take(width) {
        let (Some(dest), Some(src)) = (dest.first_chunk_mut::<3>(), src.first_chunk::<3>()) else {
            break;
        };
        *dest = [src[2], src[1], src[0]];
    }
}

/// `CompositeRow_Bgr2Bgra_Blend_Clip_RgbByteOrder`
///
/// As in `CompositeRow_Bgr2Bgra_Blend_Clip`, a destination pixel that is
/// fully transparent takes the colour of the source and keeps its alpha of 0.
pub(super) fn composite_row_bgr2bgra_blend_clip_rgb_byte_order(
    dest_span: &mut [u8],
    src_span: &[u8],
    width: usize,
    blend_type: BlendMode,
    src_bpp: usize,
    clip_span: &[u8],
) {
    let non_separable_blend = is_non_separable_blend_mode(blend_type);
    let (dest_pixels, _) = dest_span.as_chunks_mut::<4>();
    let pixels = dest_pixels.iter_mut().zip(src_span.chunks_exact(src_bpp));
    for ((dest, src), &clip) in pixels.zip(clip_span).take(width) {
        let Some(src) = src.first_chunk::<3>() else {
            break;
        };
        let src_alpha = i32::from(clip);
        let back_alpha = dest[3];
        if back_alpha == 0 {
            dest[..3].copy_from_slice(&[src[2], src[1], src[0]]);
            continue;
        }
        if src_alpha == 0 {
            continue;
        }
        let dest_alpha = alpha_union(back_alpha, clip);
        dest[3] = dest_alpha;
        let alpha_ratio = src_alpha * 255 / i32::from(dest_alpha);
        let blended_colors = if non_separable_blend {
            let dest_scan_o = [dest[2], dest[1], dest[0]];
            rgb_blend_bytes(blend_type, src, &dest_scan_o)
        } else {
            [0; 3]
        };
        for color in 0..3 {
            let index = 2 - color;
            let src_color = i32::from(src[color]);
            let blended = if non_separable_blend {
                blended_colors[color]
            } else {
                blend(blend_type, i32::from(dest[index]), src_color)
            };
            let blended = alpha_merge(src_color, blended, i32::from(back_alpha));
            dest[index] = alpha_merge(i32::from(dest[index]), blended, alpha_ratio) as u8;
        }
    }
}

/// `CompositeRow_Rgb2Rgb_Blend_Clip_RgbByteOrder`
pub(super) fn composite_row_rgb2rgb_blend_clip_rgb_byte_order(
    dest_span: &mut [u8],
    src_span: &[u8],
    width: usize,
    blend_type: BlendMode,
    dest_bpp: usize,
    src_bpp: usize,
    clip_span: &[u8],
) {
    let non_separable_blend = is_non_separable_blend_mode(blend_type);
    let pixels = dest_span
        .chunks_exact_mut(dest_bpp)
        .zip(src_span.chunks_exact(src_bpp));
    for ((dest, src), &src_alpha) in pixels.zip(clip_span).take(width) {
        let (Some(dest), Some(src)) = (dest.first_chunk_mut::<3>(), src.first_chunk::<3>()) else {
            break;
        };
        if src_alpha == 0 {
            continue;
        }
        let blended_colors = if non_separable_blend {
            let dest_scan_o = [dest[2], dest[1], dest[0]];
            rgb_blend_bytes(blend_type, src, &dest_scan_o)
        } else {
            [0; 3]
        };
        for color in 0..3 {
            let index = 2 - color;
            let src_color = i32::from(src[color]);
            let back_color = i32::from(dest[index]);
            let blended = if non_separable_blend {
                blended_colors[color]
            } else {
                blend(blend_type, back_color, src_color)
            };
            dest[index] = alpha_merge(back_color, blended, i32::from(src_alpha)) as u8;
        }
    }
}

/// `CompositeRow_Bgr2Bgra_NoBlend_Clip_RgbByteOrder`
pub(super) fn composite_row_bgr2bgra_no_blend_clip_rgb_byte_order(
    dest_span: &mut [u8],
    src_span: &[u8],
    width: usize,
    src_bpp: usize,
    clip_span: &[u8],
) {
    let (dest_pixels, _) = dest_span.as_chunks_mut::<4>();
    let pixels = dest_pixels.iter_mut().zip(src_span.chunks_exact(src_bpp));
    for ((dest, src), &clip) in pixels.zip(clip_span).take(width) {
        let Some(src) = src.first_chunk::<3>() else {
            break;
        };
        let src_alpha = i32::from(clip);
        if src_alpha == 255 {
            dest[..3].copy_from_slice(&[src[2], src[1], src[0]]);
            dest[3] = 255;
            continue;
        }
        if src_alpha == 0 {
            continue;
        }
        let back_alpha = dest[3];
        let dest_alpha = alpha_union(back_alpha, clip);
        dest[3] = dest_alpha;
        let alpha_ratio = src_alpha * 255 / i32::from(dest_alpha);
        for (color, &src_color) in src.iter().enumerate() {
            let index = 2 - color;
            dest[index] =
                alpha_merge(i32::from(dest[index]), i32::from(src_color), alpha_ratio) as u8;
        }
    }
}

/// `CompositeRow_Rgb2Rgb_NoBlend_Clip_RgbByteOrder`
pub(super) fn composite_row_rgb2rgb_no_blend_clip_rgb_byte_order(
    dest_span: &mut [u8],
    src_span: &[u8],
    width: usize,
    dest_bpp: usize,
    src_bpp: usize,
    clip_span: &[u8],
) {
    let pixels = dest_span
        .chunks_exact_mut(dest_bpp)
        .zip(src_span.chunks_exact(src_bpp));
    for ((dest, src), &clip) in pixels.zip(clip_span).take(width) {
        let (Some(dest), Some(src)) = (dest.first_chunk_mut::<3>(), src.first_chunk::<3>()) else {
            break;
        };
        let src_alpha = i32::from(clip);
        if src_alpha == 255 {
            *dest = [src[2], src[1], src[0]];
        } else if src_alpha != 0 {
            for (color, &src_color) in src.iter().enumerate() {
                let index = 2 - color;
                dest[index] =
                    alpha_merge(i32::from(dest[index]), i32::from(src_color), src_alpha) as u8;
            }
        }
    }
}

/// The palette entry of an 8bpp pixel for the rows of the RGB byte order,
/// which the original lets run without a palette, on grays. `None` where
/// the palette is there and does not have the entry.
#[inline(always)]
fn palette_or_gray(palette: &[u32], src: u8) -> Option<u32> {
    if palette.is_empty() {
        let gray = u32::from(src);
        return Some(argb_encode(0, gray, gray, gray));
    }
    palette.get(usize::from(src)).copied()
}

/// The two colours of a 1bpp source for the rows of the RGB byte order,
/// which the original lets run without a palette, on black and white.
/// `None` for a palette of one entry.
#[inline(always)]
fn palette_or_black_and_white(src_palette: &[u32]) -> Option<(u32, u32)> {
    if src_palette.is_empty() {
        return Some((argb_encode(0, 0, 0, 0), argb_encode(0, 255, 255, 255)));
    }
    Some((*src_palette.first()?, *src_palette.get(1)?))
}

/// The red, green and blue of a palette entry, in the order of the bytes of
/// an RGB pixel.
#[inline(always)]
fn argb_to_rgb_bytes(argb: u32) -> [u8; 3] {
    [fxargb_r(argb), fxargb_g(argb), fxargb_b(argb)]
}

/// `CompositeRow_8bppRgb2Rgb_NoBlend_RgbByteOrder`
pub(super) fn composite_row_8bpp_rgb2rgb_no_blend_rgb_byte_order(
    dest_span: &mut [u8],
    src_span: &[u8],
    palette: &[u32],
    pixel_count: usize,
    dest_bpp: usize,
    clip_span: Option<&[u8]>,
) {
    let pixels = dest_span
        .chunks_exact_mut(dest_bpp)
        .zip(src_span)
        .zip(clip_iter(clip_span));
    for ((dest, &src), clip) in pixels.take(pixel_count) {
        let Some(dest) = dest.first_chunk_mut::<3>() else {
            break;
        };
        let Some(argb) = palette_or_gray(palette, src) else {
            break;
        };
        // The arithmetic on the three bytes is that of the BGR row; only
        // where each goes differs.
        put_clipped_bgr(dest, argb_to_rgb_bytes(argb), clip);
    }
}

/// `CompositeRow_1bppRgb2Rgb_NoBlend_RgbByteOrder`
pub(super) fn composite_row_1bpp_rgb2rgb_no_blend_rgb_byte_order(
    dest_span: &mut [u8],
    src_span: &[u8],
    src_left: i32,
    src_palette: &[u32],
    pixel_count: usize,
    dest_bpp: usize,
    clip_span: Option<&[u8]>,
) {
    let Some((reset, set)) = palette_or_black_and_white(src_palette) else {
        return;
    };
    let (reset, set) = (argb_to_rgb_bytes(reset), argb_to_rgb_bytes(set));
    let Ok(src_left) = usize::try_from(src_left) else {
        return;
    };
    let pixels = dest_span
        .chunks_exact_mut(dest_bpp)
        .zip(clip_iter(clip_span));
    for (col, (dest, clip)) in pixels.take(pixel_count).enumerate() {
        let Some(dest) = dest.first_chunk_mut::<3>() else {
            break;
        };
        let Some(bit) = src_bit(src_span, col + src_left) else {
            break;
        };
        put_clipped_bgr(dest, if bit { set } else { reset }, clip);
    }
}

/// `CompositeRow_8bppBgr2Bgra_NoBlend_RgbByteOrder`
pub(super) fn composite_row_8bpp_bgr2bgra_no_blend_rgb_byte_order(
    dest_span: &mut [u8],
    src_span: &[u8],
    width: usize,
    palette: &[u32],
    clip_span: Option<&[u8]>,
) {
    let (dest_pixels, _) = dest_span.as_chunks_mut::<4>();
    let pixels = dest_pixels
        .iter_mut()
        .zip(src_span)
        .zip(clip_iter(clip_span));
    for ((dest, &src), clip) in pixels.take(width) {
        let Some(argb) = palette_or_gray(palette, src) else {
            break;
        };
        put_clipped_bgra(dest, argb_to_rgb_bytes(argb), clip);
    }
}

/// `CompositeRow_1bppBgr2Bgra_NoBlend_RgbByteOrder`
pub(super) fn composite_row_1bpp_bgr2bgra_no_blend_rgb_byte_order(
    dest_span: &mut [u8],
    src_span: &[u8],
    src_left: i32,
    width: usize,
    src_palette: &[u32],
    clip_span: Option<&[u8]>,
) {
    let Some((reset, set)) = palette_or_black_and_white(src_palette) else {
        return;
    };
    let (reset, set) = (argb_to_rgb_bytes(reset), argb_to_rgb_bytes(set));
    let Ok(src_left) = usize::try_from(src_left) else {
        return;
    };
    let (dest_pixels, _) = dest_span.as_chunks_mut::<4>();
    let pixels = dest_pixels.iter_mut().zip(clip_iter(clip_span));
    for (col, (dest, clip)) in pixels.take(width).enumerate() {
        let Some(bit) = src_bit(src_span, col + src_left) else {
            break;
        };
        put_clipped_bgra(dest, if bit { set } else { reset }, clip);
    }
}

/// `CompositeRow_ByteMask2Rgb_RgbByteOrder`
pub(super) fn composite_row_byte_mask2rgb_rgb_byte_order(
    dest_span: &mut [u8],
    src_span: &[u8],
    mask: BgraStruct<u8>,
    pixel_count: usize,
    blend_type: BlendMode,
    bpp: usize,
    clip_span: Option<&[u8]>,
) {
    let clip_span = clip_span.unwrap_or(&[]);
    let pixels = dest_span
        .chunks_exact_mut(bpp)
        .zip(src_span)
        .take(pixel_count);
    for (col, (dest, &src)) in pixels.enumerate() {
        let Some(dest) = dest.first_chunk_mut::<3>() else {
            break;
        };
        let src_alpha = get_alpha_with_src(mask.alpha, clip_span.get(col).copied(), src);
        if src_alpha == 0 {
            continue;
        }
        put_mask_rgb(dest, mask, blend_type, src_alpha);
    }
}

/// `CompositeRow_BitMask2Rgb_RgbByteOrder`
#[allow(clippy::too_many_arguments)] // The parameters of the original.
pub(super) fn composite_row_bit_mask2rgb_rgb_byte_order(
    dest_span: &mut [u8],
    src_span: &[u8],
    mask: BgraStruct<u8>,
    src_left: i32,
    pixel_count: usize,
    blend_type: BlendMode,
    bpp: usize,
    clip_span: Option<&[u8]>,
) {
    let Ok(src_left) = usize::try_from(src_left) else {
        return;
    };
    if blend_type == BlendMode::Normal && clip_span.is_none() && mask.alpha == 255 {
        for (col, dest) in dest_span
            .chunks_exact_mut(bpp)
            .take(pixel_count)
            .enumerate()
        {
            let Some(dest) = dest.first_chunk_mut::<3>() else {
                break;
            };
            let Some(bit) = src_bit(src_span, src_left + col) else {
                break;
            };
            if bit {
                *dest = [mask.red, mask.green, mask.blue];
            }
        }
        return;
    }
    let pixels = dest_span
        .chunks_exact_mut(bpp)
        .zip(clip_iter(clip_span))
        .take(pixel_count);
    for (col, (dest, clip)) in pixels.enumerate() {
        let Some(dest) = dest.first_chunk_mut::<3>() else {
            break;
        };
        let Some(bit) = src_bit(src_span, src_left + col) else {
            break;
        };
        if !bit {
            continue;
        }
        let src_alpha = get_alpha(mask.alpha, clip);
        if src_alpha == 0 {
            continue;
        }
        put_mask_rgb(dest, mask, blend_type, src_alpha);
    }
}
