// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxge/agg/cfx_agg_devicedriver.cpp, cfx_agg_devicedriver.h

//! `CFX_AggDeviceDriver`: the device that draws into a bitmap with
//! Anti-Grain Geometry.
//!
//! Left out: `DrawDeviceText` (it does something on Apple platforms only, see
//! the `RenderDeviceDriver` implementation), `InitPlatform` and
//! `DestroyPlatform` (they do something on Apple platforms only) and
//! `CFX_RenderDevice::AttachAggImpl`, which is with the render device.
//!
//! Where the original reads or writes through a pointer, this goes through
//! slices: a span that does not lie in the bitmap, in the backdrop or in the
//! clip mask (which the original does not check) is not drawn.

use std::rc::Rc;

use agg::{
    ConvDash, ConvStroke, Curve4, FillingRule, Gray8, PathStorage, PixfmtGray8,
    RasterizerScanlineAa, RendererBase, RenderingBuffer, ScanlineU8,
    render_scanlines::{ScanlineRenderer, render_scanlines},
};
use fxcrt::{FloatRect, Matrix, PointF, Rect};

use super::bitmap_composer::AggBitmapComposer;
use super::clip_rgn::AggClipRgn;
use super::image_renderer::AggImageRenderer;
use crate::device::{Continuation, DeviceType, DriverResult, RenderDeviceDriver, StartResult};
use crate::dib::{
    BgrStruct, BitmapRef, BlendMode, DIBBase, DIBitmap, DibFormat, DibSource, ImageStretcher,
    ResampleOptions, alpha_merge, argb_to_bgr_struct, fxargb_a, fxargb_b, fxargb_g, fxargb_r,
    fxargb_tobgrorderdib, fxrgb2gray,
};
use crate::fill_render_options::{FillRenderOptions, FillType};
use crate::graphstate::{GraphStateData, LineCap, LineJoin};
use crate::path::{Path, PathPointType};
use crate::pause::PauseIndicator;

/// `kMaxPos`
const MAX_POS: f32 = 32000.0;

/// `std::clamp(v, -kMaxPos, kMaxPos)`: a NaN stays a NaN.
fn clamp_pos(v: f32) -> f32 {
    v.clamp(-MAX_POS, MAX_POS)
}

/// `HardClip`
fn hard_clip(pos: PointF) -> PointF {
    PointF::new(clamp_pos(pos.x), clamp_pos(pos.y))
}

/// `std::max(a, b)` of two floats: `a` unless it is less than `b`, so that a
/// NaN in `a` stays and one in `b` is dropped.
fn max_f32(a: f32, b: f32) -> f32 {
    if a < b { b } else { a }
}

/// `AlphaMerge` of bytes, cut to a byte as an assignment to `uint8_t` is.
#[inline]
fn merge(backdrop: u8, source: i32, source_alpha: i32) -> u8 {
    alpha_merge(i32::from(backdrop), source, source_alpha) as u8
}

/// The pixels `left..left + width` of a scanline, `size` bytes each: what
/// `GetWritableScanlineAs<T>(row).subspan(left, width)` is. `None` where
/// the original stops in the CHECK of `subspan`.
fn pixels_mut(scan: &mut [u8], size: usize, left: i32, width: i32) -> Option<&mut [u8]> {
    let left = usize::try_from(left).ok()?;
    let width = usize::try_from(width).ok()?;
    let count = scan.len() / size;
    let end = left.checked_add(width)?;
    if end > count {
        return None;
    }
    scan.get_mut(left * size..end * size)
}

/// `RgbByteOrderCompositeRect`
fn rgb_byte_order_composite_rect(
    bitmap: &mut DIBitmap,
    left: i32,
    top: i32,
    width: i32,
    height: i32,
    src_argb: u32,
) {
    let src_alpha = i32::from(fxargb_a(src_argb));
    if src_alpha == 0 {
        return;
    }

    let mut rect = Rect::new(
        left,
        top,
        left.wrapping_add(width),
        top.wrapping_add(height),
    );
    rect.intersect_ltrb(0, 0, bitmap.width(), bitmap.height());
    let width = rect.width();
    let src_r = fxargb_r(src_argb);
    let src_g = fxargb_g(src_argb);
    let src_b = fxargb_b(src_argb);
    let bytes_per_pixel = bitmap.bpp() / 8;
    if src_alpha == 255 {
        if bytes_per_pixel == 4 {
            let src_abgr = fxargb_tobgrorderdib(src_argb).to_le_bytes();
            for row in rect.top..rect.bottom {
                let Some(pixels) = pixels_mut(bitmap.writable_scanline(row), 4, rect.left, width)
                else {
                    return;
                };
                for pixel in pixels.as_chunks_mut::<4>().0 {
                    *pixel = src_abgr;
                }
            }
            return;
        }

        for row in rect.top..rect.bottom {
            let Some(pixels) = pixels_mut(bitmap.writable_scanline(row), 3, rect.left, width)
            else {
                return;
            };
            for rgb in pixels.as_chunks_mut::<3>().0 {
                rgb[0] = src_r;
                rgb[1] = src_g;
                rgb[2] = src_b;
            }
        }
        return;
    }

    let (src_r, src_g, src_b) = (i32::from(src_r), i32::from(src_g), i32::from(src_b));
    if bitmap.is_alpha_format() {
        for row in rect.top..rect.bottom {
            let Some(pixels) = pixels_mut(bitmap.writable_scanline(row), 4, rect.left, width)
            else {
                return;
            };
            for rgba in pixels.as_chunks_mut::<4>().0 {
                if rgba[3] == 0 {
                    rgba[0] = src_r as u8;
                    rgba[1] = src_g as u8;
                    rgba[2] = src_b as u8;
                    rgba[3] = src_alpha as u8;
                    continue;
                }

                // The alpha of the pixel is calculated and not stored, as
                // in the original.
                let alpha = i32::from(rgba[3]);
                let dest_alpha = (alpha + src_alpha - alpha * src_alpha / 255) as u8;
                let alpha_ratio = (src_alpha * 255)
                    .checked_div(i32::from(dest_alpha))
                    .unwrap_or(0);
                rgba[0] = merge(rgba[0], src_r, alpha_ratio);
                rgba[1] = merge(rgba[1], src_g, alpha_ratio);
                rgba[2] = merge(rgba[2], src_b, alpha_ratio);
            }
        }
        return;
    }

    let size = if bytes_per_pixel == 4 { 4 } else { 3 };
    for row in rect.top..rect.bottom {
        let Some(pixels) = pixels_mut(bitmap.writable_scanline(row), size, rect.left, width) else {
            return;
        };
        for rgb in pixels.chunks_exact_mut(size) {
            rgb[0] = merge(rgb[0], src_r, src_alpha);
            rgb[1] = merge(rgb[1], src_g, src_alpha);
            rgb[2] = merge(rgb[2], src_b, src_alpha);
        }
    }
}

/// The rows of `RgbByteOrderTransferBitmap`: copies `width` pixels of
/// `src_size` bytes, blue first, to pixels of `dest_size` bytes, red first.
/// `alpha` is what the fourth byte of a destination pixel becomes; `None`
/// copies that of the source.
#[allow(clippy::too_many_arguments)]
fn transfer_rows(
    bitmap: &mut DIBitmap,
    source: &DIBitmap,
    dest_size: usize,
    src_size: usize,
    alpha: Option<u8>,
    dest_left: i32,
    dest_top: i32,
    width: i32,
    height: i32,
    src_left: i32,
    src_top: i32,
) {
    let (Ok(dest_left), Ok(src_left), Ok(width)) = (
        usize::try_from(dest_left),
        usize::try_from(src_left),
        usize::try_from(width),
    ) else {
        return;
    };
    for row in 0..height {
        let dest_scan = bitmap.writable_scanline(dest_top.wrapping_add(row));
        let Some(dest_scan) = dest_scan.get_mut(dest_left * dest_size..) else {
            return;
        };
        let src_scan = source.scanline(src_top.wrapping_add(row));
        let Some(src_scan) = src_scan.get(src_left * src_size..(src_left + width) * src_size)
        else {
            return;
        };
        for (input, output) in src_scan
            .chunks_exact(src_size)
            .zip(dest_scan.chunks_exact_mut(dest_size))
        {
            output[0] = input[2];
            output[1] = input[1];
            output[2] = input[0];
            if dest_size == 4 {
                output[3] = alpha.unwrap_or_else(|| input.get(3).copied().unwrap_or(255));
            }
        }
    }
}

/// `RgbByteOrderTransferBitmap`: copies `width` by `height` pixels of
/// `source`, from (`src_left`, `src_top`) of it, to the left top corner of
/// `bitmap`, whose pixels have red first.
///
/// The combinations of formats that the original stops at with a CHECK (a
/// source or a destination that is neither kBgr, kBgrx nor kBgra, and kBgra
/// to kBgrx) copy nothing.
fn rgb_byte_order_transfer_bitmap(
    bitmap: &mut DIBitmap,
    mut width: i32,
    mut height: i32,
    source: &DIBitmap,
    mut src_left: i32,
    mut src_top: i32,
) {
    let mut dest_left = 0;
    let mut dest_top = 0;
    if !bitmap.get_overlap_rect(
        &mut dest_left,
        &mut dest_top,
        &mut width,
        &mut height,
        source.width(),
        source.height(),
        &mut src_left,
        &mut src_top,
        None,
    ) {
        return;
    }

    let dest_format = bitmap.format();
    let src_format = source.format();
    let (dest_size, src_size, alpha) = if dest_format == src_format {
        if bitmap.bpp() == 32 {
            (4, 4, None)
        } else if src_format == DibFormat::Bgr {
            (3, 3, None)
        } else {
            return;
        }
    } else if dest_format == DibFormat::Bgr {
        if src_format != DibFormat::Bgrx {
            return;
        }
        (3, 4, None)
    } else if dest_format == DibFormat::Bgra || dest_format == DibFormat::Bgrx {
        if src_format == DibFormat::Bgr {
            (4, 3, Some(255))
        } else if src_format == DibFormat::Bgrx && dest_format == DibFormat::Bgra {
            (4, 4, Some(255))
        } else {
            return;
        }
    } else {
        return;
    };
    transfer_rows(
        bitmap, source, dest_size, src_size, alpha, dest_left, dest_top, width, height, src_left,
        src_top,
    );
}

/// `vcgen_dash::max_dashes`: what agg keeps of a dash pattern.
const MAX_AGG_DASHES: usize = 32;

/// Whether a `length` stays what it is when any of `dashes` is taken from
/// it, as `vcgen_dash` does one dash after the other until nothing is left:
/// it is so long, and every dash so short, that the difference is rounded
/// back to it. A dash of half a unit in its last place counts as one that
/// leaves it: the difference is rounded to it or to the float below, from
/// which it is rounded back.
fn no_dash_shortens(dashes: &[f32], length: f32) -> bool {
    // NaN is not greater than 0, and nothing is taken from it.
    if !(length > 0.0 && length.is_finite()) {
        return false;
    }
    let half_unit = (length - length.next_down()) / 2.0;
    // A dash that is not a number is not less than anything.
    dashes.iter().all(|&dash| dash <= half_unit)
}

/// Whether `vcgen_dash::calc_dash_start` finds where in the pattern
/// `dashes` the phase `ds` is. It takes the whole cycles out of the phase
/// and then takes dash after dash from what is left, until nothing is. A
/// phase that is more cycles than a float counts leaves much more than a
/// cycle, and so much that no dash shortens it: that does not end. The
/// arithmetic is that of agg.
fn dash_start_is_found(dashes: &[f32], ds: f32) -> bool {
    let total_dash_len = dashes.iter().fold(0.0f32, |total, dash| total + dash);
    if total_dash_len.is_nan() || total_dash_len <= 0.0 {
        // Refused by `dash_start` itself.
        return true;
    }
    let mut ds = ds;
    if ds < 0.0 {
        let dash_len_sum = total_dash_len * 2.0;
        ds += (-ds / dash_len_sum).ceil() * dash_len_sum;
    }
    if ds.is_nan() || ds < 0.0 {
        return true;
    }
    let mut cycle_len = total_dash_len;
    if dashes.len() % 2 == 1 {
        cycle_len *= 2.0;
    }
    ds -= (ds / cycle_len).floor() * cycle_len;
    !no_dash_shortens(dashes, ds)
}

/// Whether `vcgen_dash` comes to the end of every line of `path_data` when
/// it takes the dashes of `dashes` from it one after the other. No line is
/// longer than the diagonal of the box around the path.
fn dashes_shorten_lines(path_data: &PathStorage, dashes: &[f32]) -> bool {
    let (mut left, mut top) = (f32::INFINITY, f32::INFINITY);
    let (mut right, mut bottom) = (f32::NEG_INFINITY, f32::NEG_INFINITY);
    for index in 0..path_data.total_vertices() {
        let (mut x, mut y) = (0.0f32, 0.0f32);
        if agg::basics::is_vertex(path_data.vertex_at(index, &mut x, &mut y)) {
            // A coordinate that is not a number is in no box: a line to it
            // has no length, and agg leaves it at once.
            left = left.min(x);
            right = right.max(x);
            top = top.min(y);
            bottom = bottom.max(y);
        }
    }
    if left > right || top > bottom {
        return true;
    }
    let longest_line = agg::math::fxsys_sqrt2(right - left, bottom - top);
    !no_dash_shortens(dashes, longest_line)
}

/// `RasterizeStroke`: adds the outline of the stroke of `path_data` to
/// `rasterizer`. The path is in a space in which the line is
/// `line_width * scale` wide; `object2device` takes the outline from there
/// to the device.
///
/// `bTextMode` of the original is not used by it and left out.
fn rasterize_stroke(
    rasterizer: &mut RasterizerScanlineAa,
    path_data: &mut PathStorage,
    object2device: Option<&Matrix>,
    graph_state: &GraphStateData,
    scale: f32,
) {
    let cap = match graph_state.line_cap() {
        LineCap::Round => agg::LineCap::Round,
        LineCap::Square => agg::LineCap::Square,
        LineCap::Butt => agg::LineCap::Butt,
    };
    let join = match graph_state.line_join() {
        LineJoin::Round => agg::LineJoin::Round,
        LineJoin::Bevel => agg::LineJoin::Bevel,
        LineJoin::Miter => agg::LineJoin::MiterRevert,
    };
    let mut width = graph_state.line_width() * scale;
    let mut unit = 1.0f32;
    if let Some(matrix) = object2device {
        unit = 1.0 / ((matrix.get_x_unit() + matrix.get_y_unit()) / 2.0);
    }
    width = max_f32(width, unit);
    let dash_array = graph_state.dash_array();

    // If the dash pattern cycle is too small (< 0.1 device pixels), render as
    // a solid line instead. This prevents performance issues in AGG while
    // maintaining visual fidelity (such small dashes are invisible anyway).
    let mut should_apply_dash_pattern = !dash_array.is_empty();
    if should_apply_dash_pattern {
        let mut dash_cycle_len = 0.0f32;
        for &val in dash_array {
            // Reject non-finite values (NaN, Infinity) per PDF spec
            if !val.is_finite() {
                should_apply_dash_pattern = false;
                break;
            }
            // Clamp negatives per PDF spec (non-negative expected)
            dash_cycle_len += max_f32(0.0, val);
        }

        // Minimum dash cycle length in device pixels.
        // Based on empirical testing:
        // - At 96 DPI: 0.1px ≈ 0.001 inches (imperceptible to human eye)
        // - At 300 DPI: 0.1px ≈ 0.0003 inches (still imperceptible)
        const MIN_DASH_CYCLE_THRESHOLD: f32 = 0.1;

        // If the dash cycle length is less than this value, the gaps would
        // be nearly invisible, but rendering them would cause significant
        // performance overhead.
        if dash_cycle_len * scale < MIN_DASH_CYCLE_THRESHOLD {
            should_apply_dash_pattern = false;
        }
    }

    // The pattern as agg gets it.
    let agg_dashes: Vec<f32> = dash_array
        .iter()
        .take(MAX_AGG_DASHES)
        .map(|&dash_len| {
            let dash_len = if dash_len <= 0.000001 { 0.1 } else { dash_len };
            (dash_len * scale).abs()
        })
        .collect();
    // Not in the original, which does not come to an end then: a pattern
    // of which agg has nothing but dashes that are too short to shorten the
    // lines of this path is a solid line as well. The cycle above does not
    // tell: it is that of the whole array, of which agg keeps the
    // beginning, and thirty-two dashes of a three-hundredth of a pixel make
    // a cycle of a tenth.
    if should_apply_dash_pattern && !dashes_shorten_lines(path_data, &agg_dashes) {
        should_apply_dash_pattern = false;
    }

    let transform = object2device.map(|matrix| {
        move |x: f32, y: f32| {
            let point = matrix.transform(PointF::new(x, y));
            (point.x, point.y)
        }
    });
    let transform = transform
        .as_ref()
        .map(|f| f as &dyn Fn(f32, f32) -> (f32, f32));

    if should_apply_dash_pattern {
        let mut dash = ConvDash::<PathStorage>::new(path_data);
        for &dash_len in &agg_dashes {
            dash.add_dash(dash_len);
        }
        // Where the original ends the process in a CHECK of
        // `vcgen_dash::dash_start` (a pattern without length or a phase that
        // is not a number, which a `scale` that is not a number gives), the
        // phase stays what it was. So it does where the original does not
        // come to an end (see `dash_start_is_found`).
        let dash_phase = graph_state.dash_phase() * scale;
        if dash_start_is_found(&agg_dashes, dash_phase) {
            dash.dash_start(dash_phase);
        }
        let mut stroke = ConvStroke::<ConvDash<PathStorage>>::new(&mut dash);
        stroke.set_line_join(join);
        stroke.set_line_cap(cap);
        stroke.set_miter_limit(graph_state.miter_limit());
        stroke.set_width(width);
        rasterizer.add_path_transformed(&mut stroke, transform, 0);
        return;
    }
    let mut stroke = ConvStroke::<PathStorage>::new(path_data);
    stroke.set_line_join(join);
    stroke.set_line_cap(cap);
    stroke.set_miter_limit(graph_state.miter_limit());
    stroke.set_width(width);
    rasterizer.add_path_transformed(&mut stroke, transform, 0);
}

/// `GetAlternateOrWindingFillType`
fn get_alternate_or_winding_fill_type(fill_options: &FillRenderOptions) -> FillingRule {
    if fill_options.fill_type == FillType::Winding {
        FillingRule::NonZero
    } else {
        FillingRule::EvenOdd
    }
}

/// `GetClipBoxFromRegion`
fn get_clip_box_from_region(device: &DIBitmap, region: Option<&AggClipRgn>) -> Rect {
    match region {
        Some(region) => *region.get_box(),
        None => Rect::new(0, 0, device.width(), device.height()),
    }
}

/// `CFX_AggRenderer::CompositeSpanFunc`: which of the functions without a
/// backdrop the format of the device takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CompositeSpanFunc {
    Gray,
    Argb,
    Rgb,
}

/// The backdrop of a knockout group.
enum Backdrop<'a> {
    /// A bitmap of its own.
    Bitmap(&'a DIBitmap),
    /// The device bitmap itself. The original then reads and writes the
    /// same bytes through two pointers; here the pixels of a span are copied
    /// before they are drawn, which gives the same, as every pixel is read
    /// before it is written and the spans of a scanline do not overlap.
    Device,
}

/// `GetColStart`
fn get_col_start(span_left: i32, clip_left: i32) -> i32 {
    if span_left < clip_left {
        clip_left - span_left
    } else {
        0
    }
}

/// `GetColEnd`
fn get_col_end(span_left: i32, span_len: i32, clip_right: i32) -> i32 {
    if span_left + span_len < clip_right {
        span_len
    } else {
        clip_right - span_left
    }
}

/// The members of `CFX_AggRenderer` that say what is composited: the colour
/// and how. The functions of `CFX_AggRenderer` that composite a span are
/// here, so that they can be called while the device bitmap is written.
#[derive(Clone, Copy)]
struct SpanSource {
    alpha: i32,
    /// `color_data_` of a device with colours.
    bgr: BgrStruct<u8>,
    /// `color_data_` of a device of 8 bits per pixel.
    gray: i32,
    color: u32,
    full_cover: bool,
    rgb_byte_order: bool,
}

/// `CFX_AggRenderer`: the renderer `agg::render_scanlines` gives the
/// scanlines of a path to. It composites the colour into the device bitmap,
/// through the clip.
struct AggRenderer<'a> {
    source: SpanSource,
    clip_box: Rect,
    backdrop_device: Option<Backdrop<'a>>,
    clip_mask: Option<&'a DIBitmap>,
    device: &'a mut DIBitmap,
    composite_span_func: CompositeSpanFunc,
    /// The pixels of the backdrop of a span, where the backdrop is the
    /// device.
    backdrop_copy: Vec<u8>,
}

impl<'a> AggRenderer<'a> {
    /// `CFX_AggRenderer::CFX_AggRenderer`. The device has 8, 24 or 32 bits
    /// per pixel: the driver sees to it.
    fn new(
        device: &'a mut DIBitmap,
        backdrop_device: Option<Backdrop<'a>>,
        clip_rgn: Option<&'a AggClipRgn>,
        color: u32,
        full_cover: bool,
        rgb_byte_order: bool,
    ) -> Self {
        let composite_span_func = Self::get_composite_span_func(device);
        let mut gray = 0;
        if device.bpp() == 8 {
            gray = if device.is_mask_format() {
                255
            } else {
                fxrgb2gray(
                    i32::from(fxargb_r(color)),
                    i32::from(fxargb_g(color)),
                    i32::from(fxargb_b(color)),
                )
            };
        }
        Self {
            source: SpanSource {
                alpha: i32::from(fxargb_a(color)),
                bgr: argb_to_bgr_struct(color),
                gray,
                color: if rgb_byte_order {
                    fxargb_tobgrorderdib(color)
                } else {
                    color
                },
                full_cover,
                rgb_byte_order,
            },
            clip_box: get_clip_box_from_region(device, clip_rgn),
            backdrop_device,
            clip_mask: clip_rgn.and_then(AggClipRgn::get_mask).map(|mask| &**mask),
            device,
            composite_span_func,
            backdrop_copy: Vec::new(),
        }
    }

    /// `GetCompositeSpanFunc`
    fn get_composite_span_func(device: &DIBitmap) -> CompositeSpanFunc {
        if device.bpp() == 8 {
            return CompositeSpanFunc::Gray;
        }
        if device.format() == DibFormat::Bgra {
            return CompositeSpanFunc::Argb;
        }
        CompositeSpanFunc::Rgb
    }
}

impl SpanSource {
    /// `GetSrcAlpha`
    #[inline]
    fn get_src_alpha(&self, clip_scan: Option<&[u8]>, col: usize) -> i32 {
        match clip_scan {
            Some(clip_scan) => self.alpha * i32::from(clip_scan[col]) / 255,
            None => self.alpha,
        }
    }

    /// `GetSourceAlpha`
    #[inline]
    fn get_source_alpha(&self, cover_scan: &[u8], clip_scan: Option<&[u8]>, col: usize) -> i32 {
        match clip_scan {
            Some(clip_scan) => {
                self.alpha * i32::from(cover_scan[col]) * i32::from(clip_scan[col]) / 255 / 255
            }
            None => self.alpha * i32::from(cover_scan[col]) / 255,
        }
    }

    /// `CompositeSpan`: a span of a knockout group, which is composited onto
    /// the backdrop of the group and not onto what is in the device.
    ///
    /// `dest_scan` and `backdrop_scan` are the pixels of the span that are
    /// in the clip box, `cover_scan` and `clip_scan` their coverage and
    /// their clip.
    fn composite_span(
        &self,
        dest_scan: &mut [u8],
        backdrop_scan: &[u8],
        bytes_per_pixel: usize,
        dest_alpha: bool,
        cover_scan: &[u8],
        clip_scan: Option<&[u8]>,
    ) {
        let bgr = self.bgr;
        let (red, green, blue) = (
            i32::from(bgr.red),
            i32::from(bgr.green),
            i32::from(bgr.blue),
        );
        let pixels = dest_scan
            .chunks_exact_mut(bytes_per_pixel)
            .zip(backdrop_scan.chunks_exact(bytes_per_pixel))
            .enumerate();
        if self.rgb_byte_order {
            if bytes_per_pixel == 4 && dest_alpha {
                for (col, (dest, backdrop)) in pixels {
                    let src_alpha = self.get_src_alpha(clip_scan, col);
                    let backdrop_alpha = i32::from(backdrop[3]);
                    let dest_alpha =
                        (backdrop_alpha + src_alpha - backdrop_alpha * src_alpha / 255) as u8;
                    dest[3] = dest_alpha;
                    // The original divides by zero where neither the
                    // backdrop nor the source has any alpha. The ratio is
                    // then 0 here, which is what the division gives on ARM.
                    let alpha_ratio = (src_alpha * 255)
                        .checked_div(i32::from(dest_alpha))
                        .unwrap_or(0);
                    if self.full_cover {
                        dest[0] = merge(backdrop[0], red, alpha_ratio);
                        dest[1] = merge(backdrop[1], green, alpha_ratio);
                        dest[2] = merge(backdrop[2], blue, alpha_ratio);
                    } else {
                        let r = alpha_merge(i32::from(backdrop[0]), red, alpha_ratio);
                        let g = alpha_merge(i32::from(backdrop[1]), green, alpha_ratio);
                        let b = alpha_merge(i32::from(backdrop[2]), blue, alpha_ratio);
                        let cover = i32::from(cover_scan[col]);
                        dest[0] = merge(dest[0], r, cover);
                        dest[1] = merge(dest[1], g, cover);
                        dest[2] = merge(dest[2], b, cover);
                    }
                }
                return;
            }
            if bytes_per_pixel == 3 || bytes_per_pixel == 4 {
                for (col, (dest, backdrop)) in pixels {
                    let src_alpha = self.get_src_alpha(clip_scan, col);
                    let r = alpha_merge(i32::from(backdrop[0]), red, src_alpha);
                    let g = alpha_merge(i32::from(backdrop[1]), green, src_alpha);
                    let b = alpha_merge(i32::from(backdrop[2]), blue, src_alpha);
                    let cover = i32::from(cover_scan[col]);
                    dest[0] = merge(dest[0], r, cover);
                    dest[1] = merge(dest[1], g, cover);
                    dest[2] = merge(dest[2], b, cover);
                }
            }
            return;
        }
        if bytes_per_pixel == 4 && dest_alpha {
            // The backdrop is not looked at.
            for (col, (dest, _)) in pixels {
                let src_alpha = self.get_src_alpha(clip_scan, col);
                let cover = i32::from(cover_scan[col]);
                let src_alpha_covered = src_alpha * cover / 255;
                if src_alpha_covered == 0 {
                    continue;
                }
                if cover == 255 || dest[3] == 0 {
                    dest[3] = src_alpha_covered as u8;
                    dest[0] = bgr.blue;
                    dest[1] = bgr.green;
                    dest[2] = bgr.red;
                    continue;
                }
                dest[3] = merge(dest[3], src_alpha, cover);
                dest[0] = merge(dest[0], blue, cover);
                dest[1] = merge(dest[1], green, cover);
                dest[2] = merge(dest[2], red, cover);
            }
            return;
        }
        if bytes_per_pixel == 3 || bytes_per_pixel == 4 {
            for (col, (dest, backdrop)) in pixels {
                let src_alpha = self.get_src_alpha(clip_scan, col);
                if self.full_cover {
                    dest[0] = merge(backdrop[0], blue, src_alpha);
                    dest[1] = merge(backdrop[1], green, src_alpha);
                    dest[2] = merge(backdrop[2], red, src_alpha);
                    continue;
                }
                let b = alpha_merge(i32::from(backdrop[0]), blue, src_alpha);
                let g = alpha_merge(i32::from(backdrop[1]), green, src_alpha);
                let r = alpha_merge(i32::from(backdrop[2]), red, src_alpha);
                let cover = i32::from(cover_scan[col]);
                dest[0] = merge(dest[0], b, cover);
                dest[1] = merge(dest[1], g, cover);
                dest[2] = merge(dest[2], r, cover);
            }
            return;
        }
        if bytes_per_pixel != 1 {
            // A CHECK in the original.
            return;
        }
        let gray = self.gray;
        for col in 0..cover_scan.len() {
            let src_alpha = self.get_src_alpha(clip_scan, col);
            if self.full_cover {
                // The original does not move on in the destination here:
                // every pixel of the span is written to its first one.
                dest_scan[0] = merge(backdrop_scan[col], gray, src_alpha);
                continue;
            }
            let gray_merged = alpha_merge(i32::from(backdrop_scan[col]), gray, src_alpha);
            // The destination pointer has not moved for the pixels drawn
            // with full cover, which cannot be mixed with others in a span.
            dest_scan[col] = merge(dest_scan[col], gray_merged, i32::from(cover_scan[col]));
        }
    }

    /// `CompositeSpanGray`
    fn composite_span_gray(
        &self,
        dest_scan: &mut [u8],
        cover_scan: &[u8],
        clip_scan: Option<&[u8]>,
    ) {
        let gray = self.gray;
        for (col, dest) in dest_scan.iter_mut().enumerate() {
            let src_alpha = self.get_source_alpha(cover_scan, clip_scan, col);
            if src_alpha != 0 {
                if src_alpha == 255 {
                    *dest = gray as u8;
                } else {
                    *dest = merge(*dest, gray, src_alpha);
                }
            }
        }
    }

    /// `CompositeSpanARGB`
    fn composite_span_argb(
        &self,
        dest_scan: &mut [u8],
        cover_scan: &[u8],
        clip_scan: Option<&[u8]>,
    ) {
        let bgr = self.bgr;
        let (red, green, blue) = (
            i32::from(bgr.red),
            i32::from(bgr.green),
            i32::from(bgr.blue),
        );
        let color = self.color.to_le_bytes();
        for (col, dest) in dest_scan.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let src_alpha = if self.full_cover {
                self.get_src_alpha(clip_scan, col)
            } else {
                self.get_source_alpha(cover_scan, clip_scan, col)
            };
            if src_alpha == 0 {
                continue;
            }
            if src_alpha == 255 {
                *dest = color;
                continue;
            }
            if !self.rgb_byte_order && dest[3] == 0 {
                dest[3] = src_alpha as u8;
                dest[0] = bgr.blue;
                dest[1] = bgr.green;
                dest[2] = bgr.red;
                continue;
            }
            let alpha = i32::from(dest[3]);
            let dest_alpha = (alpha + src_alpha - alpha * src_alpha / 255) as u8;
            dest[3] = dest_alpha;
            let alpha_ratio = (src_alpha * 255)
                .checked_div(i32::from(dest_alpha))
                .unwrap_or(0);
            if self.rgb_byte_order {
                dest[0] = merge(dest[0], red, alpha_ratio);
                dest[1] = merge(dest[1], green, alpha_ratio);
                dest[2] = merge(dest[2], blue, alpha_ratio);
            } else {
                dest[0] = merge(dest[0], blue, alpha_ratio);
                dest[1] = merge(dest[1], green, alpha_ratio);
                dest[2] = merge(dest[2], red, alpha_ratio);
            }
        }
    }

    /// `CompositeSpanRGB`
    fn composite_span_rgb(
        &self,
        dest_scan: &mut [u8],
        bytes_per_pixel: usize,
        cover_scan: &[u8],
        clip_scan: Option<&[u8]>,
    ) {
        let bgr = self.bgr;
        let color = self.color.to_le_bytes();
        // The first, the second and the third byte of a pixel.
        let (first, second, third) = if self.rgb_byte_order {
            (bgr.red, bgr.green, bgr.blue)
        } else {
            (bgr.blue, bgr.green, bgr.red)
        };
        for (col, dest) in dest_scan.chunks_exact_mut(bytes_per_pixel).enumerate() {
            // With the red byte first the original does not look at
            // `full_cover_` here.
            let src_alpha = if self.full_cover && !self.rgb_byte_order {
                self.get_src_alpha(clip_scan, col)
            } else {
                self.get_source_alpha(cover_scan, clip_scan, col)
            };
            if src_alpha == 0 {
                continue;
            }
            if src_alpha == 255 {
                if bytes_per_pixel == 4 {
                    dest.copy_from_slice(&color);
                } else if bytes_per_pixel == 3 {
                    dest[0] = first;
                    dest[1] = second;
                    dest[2] = third;
                }
                continue;
            }
            dest[0] = merge(dest[0], i32::from(first), src_alpha);
            dest[1] = merge(dest[1], i32::from(second), src_alpha);
            dest[2] = merge(dest[2], i32::from(third), src_alpha);
        }
    }
}

impl ScanlineRenderer<ScanlineU8> for AggRenderer<'_> {
    /// `CFX_AggRenderer::prepare`: needed for the agg caller.
    fn prepare(&mut self, _max_span_len: u32) {}

    /// `CFX_AggRenderer::render`
    fn render(&mut self, sl: &ScanlineU8) {
        let source = self.source;
        let y = sl.y();
        if y < self.clip_box.top || y >= self.clip_box.bottom {
            return;
        }
        let Ok(row) = usize::try_from(y) else {
            return;
        };

        let bytes_per_pixel = usize::try_from(self.device.bpp() / 8).unwrap_or(0);
        if bytes_per_pixel == 0 {
            // A CHECK in the original.
            return;
        }
        let dest_alpha = self.device.is_alpha_format() || self.device.is_mask_format();
        let pitch = self.device.pitch() as usize;
        for span in sl.begin() {
            if span.len <= 0 {
                break;
            }

            let x = i32::from(span.x);
            let col_start = get_col_start(x, self.clip_box.left);
            let col_end = get_col_end(x, i32::from(span.len), self.clip_box.right);
            if col_start >= col_end {
                continue;
            }
            // The first pixel that is drawn, and how many there are.
            let Ok(first) = usize::try_from(x + col_start) else {
                continue;
            };
            let count = (col_end - col_start) as usize;
            let Some(cover_scan) = sl.covers(span).get(col_start as usize..col_end as usize) else {
                continue;
            };
            let clip_scan = match self.clip_mask {
                Some(clip_mask) => {
                    let clip_row = (y - self.clip_box.top) as usize;
                    let clip_col = first.wrapping_sub(self.clip_box.left as usize);
                    let clip_scan = clip_row
                        .checked_mul(clip_mask.pitch() as usize)
                        .and_then(|start| start.checked_add(clip_col))
                        .and_then(|start| clip_mask.buffer().get(start..start.checked_add(count)?));
                    let Some(clip_scan) = clip_scan else {
                        continue;
                    };
                    Some(clip_scan)
                }
                None => None,
            };
            let dest_start = row * pitch + first * bytes_per_pixel;
            let dest_len = count * bytes_per_pixel;

            let Some(backdrop_device) = &self.backdrop_device else {
                let Some(dest_scan) = self
                    .device
                    .writable_buffer()
                    .get_mut(dest_start..dest_start + dest_len)
                else {
                    continue;
                };
                match self.composite_span_func {
                    CompositeSpanFunc::Gray => {
                        source.composite_span_gray(dest_scan, cover_scan, clip_scan);
                    }
                    CompositeSpanFunc::Argb => {
                        source.composite_span_argb(dest_scan, cover_scan, clip_scan);
                    }
                    CompositeSpanFunc::Rgb => {
                        source.composite_span_rgb(
                            dest_scan,
                            bytes_per_pixel,
                            cover_scan,
                            clip_scan,
                        );
                    }
                }
                continue;
            };

            let mut backdrop_copy = std::mem::take(&mut self.backdrop_copy);
            let backdrop_scan = match backdrop_device {
                Backdrop::Bitmap(backdrop) => {
                    let backdrop_start = row * backdrop.pitch() as usize + first * bytes_per_pixel;
                    backdrop
                        .buffer()
                        .get(backdrop_start..backdrop_start + dest_len)
                }
                Backdrop::Device => {
                    backdrop_copy.clear();
                    match self.device.buffer().get(dest_start..dest_start + dest_len) {
                        Some(pixels) => {
                            backdrop_copy.extend_from_slice(pixels);
                            Some(&backdrop_copy[..])
                        }
                        None => None,
                    }
                }
            };
            if let Some(backdrop_scan) = backdrop_scan
                && let Some(dest_scan) = self
                    .device
                    .writable_buffer()
                    .get_mut(dest_start..dest_start + dest_len)
            {
                source.composite_span(
                    dest_scan,
                    backdrop_scan,
                    bytes_per_pixel,
                    dest_alpha,
                    cover_scan,
                    clip_scan,
                );
            }
            self.backdrop_copy = backdrop_copy;
        }
    }
}

/// `RendererScanLineAaOffset`: draws the scanlines into a bitmap whose left
/// top corner is at (`left`, `top`) of the device: the mask of a clip.
struct RendererScanLineAaOffset<'r, 'a, 'b> {
    ren: &'r mut RendererBase<'a, PixfmtGray8<'a, 'b>>,
    color: Gray8,
    left: u32,
    top: u32,
}

impl<'r, 'a, 'b> RendererScanLineAaOffset<'r, 'a, 'b> {
    /// `RendererScanLineAaOffset::RendererScanLineAaOffset`
    fn new(ren: &'r mut RendererBase<'a, PixfmtGray8<'a, 'b>>, left: u32, top: u32) -> Self {
        Self {
            ren,
            color: Gray8::default(),
            left,
            top,
        }
    }

    /// `color(const color_type& c)`
    fn set_color(&mut self, c: Gray8) {
        self.color = c;
    }
}

impl ScanlineRenderer<ScanlineU8> for RendererScanLineAaOffset<'_, '_, '_> {
    /// `RendererScanLineAaOffset::prepare`
    fn prepare(&mut self, _max_span_len: u32) {}

    /// `RendererScanLineAaOffset::render`
    fn render(&mut self, sl: &ScanlineU8) {
        // The subtractions are unsigned in the original.
        let y = sl.y().wrapping_sub(self.top as i32);
        for span in sl.begin() {
            let x = i32::from(span.x);
            let len = i32::from(span.len);
            if len > 0 {
                self.ren.blend_solid_hspan(
                    x.wrapping_sub(self.left as i32),
                    y,
                    len,
                    &self.color,
                    sl.covers(span),
                );
            } else {
                let cover = sl.covers(span).first().copied().unwrap_or(0);
                self.ren.blend_hline(
                    x.wrapping_sub(self.left as i32),
                    y,
                    x.wrapping_sub(len).wrapping_sub(1),
                    &self.color,
                    cover,
                );
            }
        }
    }
}

/// `BuildAggPath`: the path as agg has it, in device space. Curves become
/// lines here.
fn build_agg_path(path: &Path, object2device: Option<&Matrix>) -> PathStorage {
    let mut agg_path = PathStorage::new();
    let points = path.points();
    let to_device = |pos: PointF| -> PointF {
        let pos = match object2device {
            Some(matrix) => matrix.transform(pos),
            None => pos,
        };
        hard_clip(pos)
    };
    let mut i = 0;
    while i < points.len() {
        let mut pos = to_device(points[i].point);
        match points[i].type_ {
            PathPointType::Move => agg_path.move_to(pos.x, pos.y),
            PathPointType::Line => {
                // A line of no length that is a figure of its own is made
                // one unit long, so that it is seen.
                if i > 0
                    && points[i - 1].is_type_and_open(PathPointType::Move)
                    && (i + 1 == points.len()
                        || points[i + 1].is_type_and_open(PathPointType::Move))
                    && points[i].point == points[i - 1].point
                {
                    pos.x += 1.0;
                }
                agg_path.line_to(pos.x, pos.y);
            }
            PathPointType::Bezier => {
                if i > 0 && i + 2 < points.len() {
                    let pos0 = to_device(points[i - 1].point);
                    let pos2 = to_device(points[i + 1].point);
                    let pos3 = to_device(points[i + 2].point);
                    let mut curve = Curve4::from_points(
                        pos0.x, pos0.y, pos.x, pos.y, pos2.x, pos2.y, pos3.x, pos3.y,
                    );
                    i += 2;
                    agg_path.add_path(&mut curve, 0, true);
                }
            }
        }
        if points[i].close_figure {
            agg_path.end_poly();
        }
        i += 1;
    }
    agg_path
}

/// `CFX_AggDeviceDriver`
///
/// The device bitmap is shared with whoever made the device, and so is the
/// backdrop. While somebody else holds a borrow of the bitmap that keeps the
/// driver from reading or writing it, the driver draws nothing.
pub struct AggDeviceDriver {
    bitmap: BitmapRef,
    clip_rgn: Option<AggClipRgn>,
    state_stack: Vec<Option<AggClipRgn>>,
    fill_options: FillRenderOptions,
    rgb_byte_order: bool,
    backdrop_bitmap: Option<BitmapRef>,
}

impl AggDeviceDriver {
    /// `CFX_AggDeviceDriver::CFX_AggDeviceDriver`
    ///
    /// The original stops in a CHECK if the bitmap has one bit per pixel:
    /// the device cannot draw into such a bitmap. Here the driver is made,
    /// and draws nothing for as long as the bitmap is one (see
    /// `bitmap_is_empty`).
    pub fn new(
        bitmap: BitmapRef,
        rgb_byte_order: bool,
        backdrop_bitmap: Option<BitmapRef>,
    ) -> Self {
        Self {
            bitmap,
            clip_rgn: None,
            state_stack: Vec::new(),
            fill_options: FillRenderOptions::default(),
            rgb_byte_order,
            backdrop_bitmap,
        }
    }

    /// `bitmap_->GetBuffer().empty()`: there is nothing to draw on. Also
    /// true for a bitmap of one bit per pixel, which the original does not
    /// let a driver have, and for one that somebody else is writing at this
    /// moment.
    fn bitmap_is_empty(&self) -> bool {
        self.bitmap.try_borrow().map_or(true, |bitmap| {
            bitmap.buffer().is_empty() || bitmap.bpp() < 8
        })
    }

    /// `source`, if it can be read while the device bitmap is written;
    /// otherwise a copy of it. It cannot when it is the device bitmap
    /// itself, which the original then reads and writes through two
    /// pointers: a shared bitmap that is being written says that it has no
    /// pixels, of whatever size it was before.
    fn detached(&self, source: &dyn DIBBase) -> Option<DIBitmap> {
        let seen = (source.width(), source.height(), source.format());
        let hidden = {
            let _writing = self.bitmap.try_borrow_mut().ok()?;
            seen != (source.width(), source.height(), source.format())
        };
        if hidden { source.realize() } else { None }
    }

    /// A rasterizer that keeps what is outside the device away:
    /// `rasterizer.clip_box(0.0f, 0.0f, GetPixelWidth(), GetPixelHeight())`.
    fn new_rasterizer(&self) -> RasterizerScanlineAa {
        let mut rasterizer = RasterizerScanlineAa::new();
        rasterizer.clip_box(
            0.0,
            0.0,
            self.get_pixel_width() as f32,
            self.get_pixel_height() as f32,
        );
        rasterizer
    }

    /// The clip region, made if there is none yet.
    fn ensure_clip_rgn(&mut self) {
        if self.clip_rgn.is_none() {
            self.clip_rgn = Some(AggClipRgn::new(
                self.get_pixel_width(),
                self.get_pixel_height(),
            ));
        }
    }

    /// `SetClipMask`: intersects the clip with what is in `rasterizer`.
    fn set_clip_mask(&mut self, rasterizer: &mut RasterizerScanlineAa) {
        let aliased_path = self.fill_options.aliased_path;
        let Some(clip_rgn) = self.clip_rgn.as_mut() else {
            return;
        };
        let mut path_rect = Rect::new(
            rasterizer.min_x(),
            rasterizer.min_y(),
            rasterizer.max_x().wrapping_add(1),
            rasterizer.max_y().wrapping_add(1),
        );
        path_rect.intersect(clip_rgn.get_box());
        let mut this_layer = DIBitmap::new();
        if !path_rect.is_empty() {
            if !this_layer.create(path_rect.width(), path_rect.height(), DibFormat::Mask8bpp) {
                // A CHECK in the original. Nothing is left of the clip.
                clip_rgn.intersect_rect(&Rect::default());
                return;
            }
            let width = this_layer.width() as u32;
            let height = this_layer.height() as u32;
            let pitch = this_layer.pitch() as i32;
            let mut raw_buf =
                RenderingBuffer::new(this_layer.writable_buffer(), width, height, pitch);
            let mut pixel_buf = PixfmtGray8::new(&mut raw_buf);
            let mut base_buf = RendererBase::new(&mut pixel_buf);
            let mut final_render = RendererScanLineAaOffset::new(
                &mut base_buf,
                path_rect.left as u32,
                path_rect.top as u32,
            );
            final_render.set_color(Gray8::opaque(255));
            let mut scanline = ScanlineU8::new();
            render_scanlines(rasterizer, &mut scanline, &mut final_render, aliased_path);
        }
        clip_rgn.intersect_mask(path_rect.left, path_rect.top, Rc::new(this_layer));
    }

    /// `RenderRasterizer`: composites what is in `rasterizer` into the
    /// bitmap, in `color`.
    fn render_rasterizer(
        &mut self,
        rasterizer: &mut RasterizerScanlineAa,
        color: u32,
        full_cover: bool,
        group_knockout: bool,
    ) {
        let backdrop_bitmap = if group_knockout {
            self.backdrop_bitmap.as_ref()
        } else {
            None
        };
        let backdrop_ref;
        let backdrop = match backdrop_bitmap {
            Some(backdrop) if Rc::ptr_eq(backdrop, &self.bitmap) => Some(Backdrop::Device),
            Some(backdrop) => {
                let Ok(backdrop) = backdrop.try_borrow() else {
                    return;
                };
                backdrop_ref = backdrop;
                Some(Backdrop::Bitmap(&backdrop_ref))
            }
            None => None,
        };
        let Ok(mut device) = self.bitmap.try_borrow_mut() else {
            return;
        };
        let mut render = AggRenderer::new(
            &mut device,
            backdrop,
            self.clip_rgn.as_ref(),
            color,
            full_cover,
            self.rgb_byte_order,
        );
        let mut scanline = ScanlineU8::new();
        render_scanlines(
            rasterizer,
            &mut scanline,
            &mut render,
            self.fill_options.aliased_path,
        );
    }

    /// The clip, as the bitmaps take it: its box and its mask.
    fn clip(&self) -> (Option<&Rect>, Option<&DIBitmap>) {
        match &self.clip_rgn {
            Some(clip_rgn) => (
                Some(clip_rgn.get_box()),
                clip_rgn.get_mask().map(|mask| &**mask),
            ),
            None => (None, None),
        }
    }
}

impl RenderDeviceDriver for AggDeviceDriver {
    /// `GetDeviceType`
    fn get_device_type(&self) -> DeviceType {
        DeviceType::Display
    }

    /// `RenderCapGetBits`
    fn render_cap_get_bits(&self) -> bool {
        true
    }

    /// `RenderCapAlphaImage`
    fn render_cap_alpha_image(&self) -> bool {
        true
    }

    /// `RenderCapBlendMode`
    fn render_cap_blend_mode(&self) -> bool {
        true
    }

    /// `RenderCapSoftClip`
    fn render_cap_soft_clip(&self) -> bool {
        true
    }

    /// `RenderCapAlphaOutput`
    fn render_cap_alpha_output(&self) -> bool {
        self.bitmap
            .try_borrow()
            .is_ok_and(|bitmap| bitmap.is_alpha_format())
    }

    /// `RenderCapByteMaskOutput`
    fn render_cap_byte_mask_output(&self) -> bool {
        self.bitmap
            .try_borrow()
            .is_ok_and(|bitmap| bitmap.is_mask_format())
    }

    /// `GetPixelWidth`
    fn get_pixel_width(&self) -> i32 {
        self.bitmap.try_borrow().map_or(0, |bitmap| bitmap.width())
    }

    /// `GetPixelHeight`
    fn get_pixel_height(&self) -> i32 {
        self.bitmap.try_borrow().map_or(0, |bitmap| bitmap.height())
    }

    /// `GetBitsPerPixel`
    fn get_bits_per_pixel(&self) -> i32 {
        self.bitmap.try_borrow().map_or(0, |bitmap| bitmap.bpp())
    }

    /// `Clear`
    fn clear(&mut self, color: u32) {
        if let Ok(mut bitmap) = self.bitmap.try_borrow_mut() {
            bitmap.clear(color);
        }
    }

    /// `SaveState`
    fn save_state(&mut self) {
        self.state_stack.push(self.clip_rgn.clone());
    }

    /// `RestoreState`
    fn restore_state(&mut self, keep_saved: bool) {
        self.clip_rgn = None;

        if keep_saved {
            if let Some(saved) = self.state_stack.last() {
                self.clip_rgn = saved.clone();
            }
        } else if let Some(saved) = self.state_stack.pop() {
            self.clip_rgn = saved;
        }
    }

    /// `SetClip_PathFill`
    fn set_clip_path_fill(
        &mut self,
        path: &Path,
        object2device: Option<&Matrix>,
        fill_options: &FillRenderOptions,
    ) -> bool {
        // The original has a DCHECK that there is a fill type. Built for
        // release it goes on, and fills by the winding rule: so does this.

        self.fill_options = *fill_options;
        self.ensure_clip_rgn();
        if let Some(mut rectf) = path.get_rect(object2device) {
            rectf.intersect(&FloatRect::new(
                0.0,
                0.0,
                self.get_pixel_width() as f32,
                self.get_pixel_height() as f32,
            ));
            let rect = rectf.get_outer_rect();
            if let Some(clip_rgn) = self.clip_rgn.as_mut() {
                clip_rgn.intersect_rect(&rect);
            }
            return true;
        }
        let mut path_data = build_agg_path(path, object2device);
        path_data.end_poly();
        let mut rasterizer = self.new_rasterizer();
        rasterizer.add_path(&mut path_data, 0);
        rasterizer.filling_rule(get_alternate_or_winding_fill_type(fill_options));
        self.set_clip_mask(&mut rasterizer);
        true
    }

    /// `SetClip_PathStroke`
    ///
    /// Without a graph state, which the original takes for granted, nothing
    /// is done and false returned.
    fn set_clip_path_stroke(
        &mut self,
        path: &Path,
        object2device: Option<&Matrix>,
        graph_state: Option<&GraphStateData>,
    ) -> bool {
        let Some(graph_state) = graph_state else {
            return false;
        };
        self.ensure_clip_rgn();
        let mut path_data = build_agg_path(path, None);
        let mut rasterizer = self.new_rasterizer();
        rasterize_stroke(
            &mut rasterizer,
            &mut path_data,
            object2device,
            graph_state,
            1.0,
        );
        rasterizer.filling_rule(FillingRule::NonZero);
        self.set_clip_mask(&mut rasterizer);
        true
    }

    /// `DrawPath`
    fn draw_path(
        &mut self,
        path: &Path,
        object2device: Option<&Matrix>,
        graph_state: Option<&GraphStateData>,
        fill_color: u32,
        stroke_color: u32,
        group_knockout: bool,
        fill_options: &FillRenderOptions,
    ) -> bool {
        if self.bitmap_is_empty() {
            return true;
        }

        self.fill_options = *fill_options;
        if fill_options.fill_type != FillType::NoFill && fill_color != 0 {
            let mut path_data = build_agg_path(path, object2device);
            let mut rasterizer = self.new_rasterizer();
            rasterizer.add_path(&mut path_data, 0);
            rasterizer.filling_rule(get_alternate_or_winding_fill_type(fill_options));
            self.render_rasterizer(&mut rasterizer, fill_color, fill_options.full_cover, false);
        }
        let stroke_alpha = fxargb_a(stroke_color);
        let Some(graph_state) = graph_state else {
            return true;
        };
        if stroke_alpha == 0 {
            return true;
        }

        if fill_options.zero_area {
            let mut path_data = build_agg_path(path, object2device);
            let mut rasterizer = self.new_rasterizer();
            rasterize_stroke(&mut rasterizer, &mut path_data, None, graph_state, 1.0);
            self.render_rasterizer(
                &mut rasterizer,
                stroke_color,
                fill_options.full_cover,
                group_knockout,
            );
            return true;
        }
        // The path is taken to a space that differs from user space in its
        // scale only (`matrix1`), stroked there, and the outline of the
        // stroke is taken to the device (`matrix2`), so that the line is
        // sheared and turned as the matrix wants it.
        let mut matrix1 = Matrix::default();
        let mut matrix2 = Matrix::default();
        if let Some(object2device) = object2device {
            matrix1.a = max_f32(object2device.a.abs(), object2device.b.abs());
            matrix1.d = matrix1.a;
            matrix2 = Matrix::new(
                object2device.a / matrix1.a,
                object2device.b / matrix1.a,
                object2device.c / matrix1.d,
                object2device.d / matrix1.d,
                0.0,
                0.0,
            );

            matrix1 = *object2device * matrix2.get_inverse();
        }

        let mut path_data = build_agg_path(path, Some(&matrix1));
        let mut rasterizer = self.new_rasterizer();
        rasterize_stroke(
            &mut rasterizer,
            &mut path_data,
            Some(&matrix2),
            graph_state,
            matrix1.a,
        );
        self.render_rasterizer(
            &mut rasterizer,
            stroke_color,
            fill_options.full_cover,
            group_knockout,
        );
        true
    }

    /// `FillRect`
    fn fill_rect(&mut self, rect: &Rect, fill_color: u32) -> bool {
        if self.bitmap_is_empty() {
            return true;
        }

        let clip_rect = self.get_clip_box();
        let mut draw_rect = clip_rect;
        draw_rect.intersect(rect);
        if draw_rect.is_empty() {
            return true;
        }

        let Ok(mut bitmap) = self.bitmap.try_borrow_mut() else {
            return true;
        };
        if let Some(mask) = self.clip_rgn.as_ref().and_then(AggClipRgn::get_mask) {
            bitmap.composite_mask(
                draw_rect.left,
                draw_rect.top,
                draw_rect.width(),
                draw_rect.height(),
                &**mask,
                fill_color,
                draw_rect.left.wrapping_sub(clip_rect.left),
                draw_rect.top.wrapping_sub(clip_rect.top),
                BlendMode::Normal,
                None,
                None,
                self.rgb_byte_order,
            );
        } else if self.rgb_byte_order {
            rgb_byte_order_composite_rect(
                &mut bitmap,
                draw_rect.left,
                draw_rect.top,
                draw_rect.width(),
                draw_rect.height(),
                fill_color,
            );
        } else {
            bitmap.composite_rect(
                draw_rect.left,
                draw_rect.top,
                draw_rect.width(),
                draw_rect.height(),
                fill_color,
            );
        }
        true
    }

    /// `GetClipBox`
    fn get_clip_box(&self) -> Rect {
        match &self.clip_rgn {
            Some(clip_rgn) => *clip_rgn.get_box(),
            None => Rect::new(0, 0, self.get_pixel_width(), self.get_pixel_height()),
        }
    }

    /// `GetDIBits`: copies what is in the device at (`left`, `top`), over
    /// the backdrop if there is one, to `bitmap`.
    fn get_dibits(&self, bitmap: &mut DIBitmap, left: i32, top: i32) -> bool {
        // The device bitmap cannot be read while it is written: when
        // `bitmap` is the device bitmap itself, which then stays as it is.
        let Ok(device) = self.bitmap.try_borrow() else {
            return false;
        };
        if device.buffer().is_empty() {
            return true;
        }

        let rect = Rect::new(
            left,
            top,
            left.wrapping_add(bitmap.width()),
            top.wrapping_add(bitmap.height()),
        );
        let back = match &self.backdrop_bitmap {
            Some(backdrop_bitmap) if Rc::ptr_eq(backdrop_bitmap, &self.bitmap) => {
                let Some(mut back) = device.clip_to(&rect) else {
                    return true;
                };
                let (width, height) = (back.width(), back.height());
                back.composite_bitmap(
                    0,
                    0,
                    width,
                    height,
                    &*device,
                    0,
                    0,
                    BlendMode::Normal,
                    None,
                    None,
                    false,
                );
                back
            }
            Some(backdrop_bitmap) => {
                let Ok(backdrop_bitmap) = backdrop_bitmap.try_borrow() else {
                    return false;
                };
                let Some(mut back) = backdrop_bitmap.clip_to(&rect) else {
                    return true;
                };
                let (width, height) = (back.width(), back.height());
                back.composite_bitmap(
                    0,
                    0,
                    width,
                    height,
                    &*device,
                    0,
                    0,
                    BlendMode::Normal,
                    None,
                    None,
                    false,
                );
                back
            }
            None => {
                let Some(back) = device.clip_to(&rect) else {
                    return true;
                };
                back
            }
        };

        let left = left.min(0);
        let top = top.min(0);
        if self.rgb_byte_order {
            rgb_byte_order_transfer_bitmap(bitmap, rect.width(), rect.height(), &back, left, top);
            return true;
        }
        bitmap.transfer_bitmap(rect.width(), rect.height(), &back, left, top)
    }

    /// `GetBackDrop`
    fn get_back_drop(&self) -> Option<BitmapRef> {
        self.backdrop_bitmap.clone()
    }

    /// `SetDIBits`
    fn set_dibits(
        &mut self,
        bitmap: &dyn DIBBase,
        color: u32,
        src_rect: &Rect,
        dest_left: i32,
        dest_top: i32,
        blend_type: BlendMode,
    ) -> bool {
        if self.bitmap_is_empty() {
            return true;
        }

        let copy = self.detached(bitmap);
        let bitmap: &dyn DIBBase = match &copy {
            Some(copy) => copy,
            None => bitmap,
        };
        let (clip_rect, clip_mask) = self.clip();
        let Ok(mut device) = self.bitmap.try_borrow_mut() else {
            return true;
        };
        if bitmap.is_mask_format() {
            return device.composite_mask(
                dest_left,
                dest_top,
                src_rect.width(),
                src_rect.height(),
                bitmap,
                color,
                src_rect.left,
                src_rect.top,
                blend_type,
                clip_rect,
                clip_mask,
                self.rgb_byte_order,
            );
        }
        device.composite_bitmap(
            dest_left,
            dest_top,
            src_rect.width(),
            src_rect.height(),
            bitmap,
            src_rect.left,
            src_rect.top,
            blend_type,
            clip_rect,
            clip_mask,
            self.rgb_byte_order,
        )
    }

    /// `StretchDIBits`
    ///
    /// The original takes `clip_rect` for granted; without one what is in
    /// the clip box of the device is drawn.
    fn stretch_dibits(
        &mut self,
        bitmap: &dyn DIBBase,
        color: u32,
        dest_left: i32,
        dest_top: i32,
        dest_width: i32,
        dest_height: i32,
        clip_rect: Option<&Rect>,
        options: &ResampleOptions,
        blend_type: BlendMode,
    ) -> bool {
        if self.bitmap_is_empty() {
            return true;
        }

        let copy = self.detached(bitmap);
        let bitmap: &dyn DIBBase = match &copy {
            Some(copy) => copy,
            None => bitmap,
        };
        if dest_width == bitmap.width() && dest_height == bitmap.height() {
            let rect = Rect::new(0, 0, dest_width, dest_height);
            return self.set_dibits(bitmap, color, &rect, dest_left, dest_top, blend_type);
        }
        let mut dest_rect = Rect::new(
            dest_left,
            dest_top,
            dest_left.wrapping_add(dest_width),
            dest_top.wrapping_add(dest_height),
        );
        dest_rect.normalize();
        let mut dest_clip = dest_rect;
        // Without a clip rectangle, which the original takes for granted,
        // the clip box of the device is the one.
        dest_clip.intersect(clip_rect.unwrap_or(&self.get_clip_box()));
        let mut composer = AggBitmapComposer::new();
        composer.compose(
            &self.bitmap,
            self.clip_rgn.as_ref(),
            1.0,
            color,
            &dest_clip,
            false,
            false,
            false,
            self.rgb_byte_order,
            blend_type,
        );
        dest_clip.offset(dest_rect.left.wrapping_neg(), dest_rect.top.wrapping_neg());
        let mut stretcher =
            ImageStretcher::new(bitmap, dest_width, dest_height, dest_clip, *options);
        if stretcher.start(&mut composer) {
            stretcher.continue_(&mut composer, None);
        }
        true
    }

    /// `StartDIBits`
    fn start_dibits(
        &mut self,
        bitmap: DibSource,
        alpha: f32,
        color: u32,
        matrix: &Matrix,
        options: &ResampleOptions,
        blend_type: BlendMode,
    ) -> StartResult {
        // The original does not look at the blend mode either.
        let _ = blend_type;
        if self.bitmap_is_empty() {
            return StartResult::new(DriverResult::Success, None);
        }

        let bitmap: DibSource = match self.detached(&*bitmap) {
            Some(copy) => Rc::new(copy),
            None => bitmap,
        };
        StartResult::new(
            DriverResult::Success,
            Some(Box::new(AggImageRenderer::new(
                &self.bitmap,
                self.clip_rgn.as_ref(),
                bitmap,
                alpha,
                color,
                matrix,
                options,
                self.rgb_byte_order,
            ))),
        )
    }

    /// `ContinueDIBits`: `continuation` is what `start_dibits` of this
    /// driver returned. One of another kind, which the original takes for
    /// one of its own, is not continued.
    fn continue_dibits(
        &mut self,
        continuation: &mut dyn Continuation,
        pause: Option<&mut dyn PauseIndicator>,
    ) -> bool {
        let Some(handle) = continuation.as_any_mut().downcast_mut::<AggImageRenderer>() else {
            return false;
        };
        self.bitmap_is_empty() || handle.continue_(pause)
    }

    // `DrawDeviceText` returns false, as in the trait: on platforms other
    // than Apple's the original does nothing in it.

    /// `GetDriverType`
    fn get_driver_type(&self) -> i32 {
        1
    }

    /// `MultiplyAlpha`
    fn multiply_alpha(&mut self, alpha: f32) -> bool {
        self.bitmap
            .try_borrow_mut()
            .is_ok_and(|mut bitmap| bitmap.multiply_alpha(alpha))
    }

    /// `MultiplyAlphaMask`
    fn multiply_alpha_mask(&mut self, mask: &DIBitmap) -> bool {
        self.bitmap
            .try_borrow_mut()
            .is_ok_and(|mut bitmap| bitmap.multiply_alpha_mask(mask))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::device::Continuation;

    fn device(width: i32, height: i32, format: DibFormat) -> BitmapRef {
        Rc::new(RefCell::new(
            DIBitmap::with_size(width, height, format).unwrap(),
        ))
    }

    /// The rectangle with the corners (left, top) and (right, bottom), as
    /// `CFX_Path::AppendRect` makes it.
    fn rect_path(left: f32, top: f32, right: f32, bottom: f32) -> Path {
        let mut path = Path::new();
        path.append_rect(left, bottom, right, top);
        path
    }

    fn triangle() -> Path {
        let mut path = Path::new();
        path.append_point(PointF::new(1.0, 1.0), PathPointType::Move);
        path.append_point(PointF::new(7.0, 1.0), PathPointType::Line);
        path.append_point(PointF::new(1.0, 7.0), PathPointType::Line);
        path.close_path();
        path
    }

    fn vertices(path: &PathStorage) -> Vec<(f32, f32, u32)> {
        (0..path.total_vertices())
            .map(|i| {
                let (mut x, mut y) = (0.0, 0.0);
                let cmd = path.vertex_at(i, &mut x, &mut y);
                (x, y, cmd)
            })
            .collect()
    }

    #[test]
    fn hard_clip_clamps_to_max_pos() {
        assert_eq!(hard_clip(PointF::new(1.5, -2.5)), PointF::new(1.5, -2.5));
        assert_eq!(
            hard_clip(PointF::new(40000.0, -40000.0)),
            PointF::new(32000.0, -32000.0)
        );
        assert_eq!(
            hard_clip(PointF::new(f32::INFINITY, f32::NEG_INFINITY)),
            PointF::new(32000.0, -32000.0)
        );
        let nan = hard_clip(PointF::new(f32::NAN, 3.0));
        assert!(nan.x.is_nan());
        assert_eq!(nan.y, 3.0);
    }

    #[test]
    fn build_agg_path_transforms_and_closes() {
        let matrix = Matrix::new(2.0, 0.0, 0.0, 2.0, 1.0, -1.0);
        let path = build_agg_path(&triangle(), Some(&matrix));
        let vertices = vertices(&path);
        assert_eq!(vertices.len(), 4);
        assert_eq!(vertices[0], (3.0, 1.0, agg::PATH_CMD_MOVE_TO));
        assert_eq!(vertices[1], (15.0, 1.0, agg::PATH_CMD_LINE_TO));
        assert_eq!(vertices[2], (3.0, 13.0, agg::PATH_CMD_LINE_TO));
        assert_eq!(
            vertices[3].2,
            agg::PATH_CMD_END_POLY | agg::PATH_FLAGS_CLOSE
        );
    }

    #[test]
    fn build_agg_path_gives_a_line_of_no_length_one_unit() {
        let mut path = Path::new();
        path.append_point(PointF::new(5.0, 5.0), PathPointType::Move);
        path.append_point(PointF::new(5.0, 5.0), PathPointType::Line);
        assert_eq!(
            vertices(&build_agg_path(&path, None)),
            [
                (5.0, 5.0, agg::PATH_CMD_MOVE_TO),
                (6.0, 5.0, agg::PATH_CMD_LINE_TO)
            ]
        );

        // Not where the figure goes on.
        path.append_point(PointF::new(7.0, 5.0), PathPointType::Line);
        assert_eq!(
            vertices(&build_agg_path(&path, None))[1],
            (5.0, 5.0, agg::PATH_CMD_LINE_TO)
        );
    }

    #[test]
    fn build_agg_path_flattens_curves_and_skips_short_ones() {
        let mut path = Path::new();
        path.append_point(PointF::new(0.0, 0.0), PathPointType::Move);
        path.append_point(PointF::new(0.0, 8.0), PathPointType::Bezier);
        path.append_point(PointF::new(8.0, 8.0), PathPointType::Bezier);
        path.append_point(PointF::new(8.0, 0.0), PathPointType::Bezier);
        let vertices = vertices(&build_agg_path(&path, None));
        assert!(vertices.len() > 4);
        assert_eq!(vertices[0], (0.0, 0.0, agg::PATH_CMD_MOVE_TO));
        // The curve starts where the path is: its first vertex is a line to
        // that point.
        assert_eq!(vertices[1], (0.0, 0.0, agg::PATH_CMD_LINE_TO));
        assert_eq!(*vertices.last().unwrap(), (8.0, 0.0, agg::PATH_CMD_LINE_TO));

        // A curve that lacks a point is left out.
        let mut path = Path::new();
        path.append_point(PointF::new(0.0, 0.0), PathPointType::Move);
        path.append_point(PointF::new(0.0, 8.0), PathPointType::Bezier);
        path.append_point(PointF::new(8.0, 8.0), PathPointType::Bezier);
        assert_eq!(build_agg_path(&path, None).total_vertices(), 1);
    }

    /// The original stops in a CHECK; here nothing is drawn.
    #[test]
    fn nothing_is_drawn_with_one_bit_per_pixel() {
        for format in [DibFormat::Mask1bpp, DibFormat::Rgb1bpp] {
            let bitmap = device(4, 4, format);
            let mut driver = AggDeviceDriver::new(Rc::clone(&bitmap), false, None);
            assert!(driver.fill_rect(&Rect::new(0, 0, 4, 4), 0xffffffff));
            let mut path = Path::new();
            path.append_rect(0.0, 0.0, 4.0, 4.0);
            assert!(driver.draw_path(
                &path,
                None,
                None,
                0xffffffff,
                0,
                false,
                &FillRenderOptions::winding_options(),
            ));
            assert!(bitmap.borrow().buffer().iter().all(|&byte| byte == 0));
        }
    }

    /// A line from one end of what `hard_clip` lets through to the other,
    /// stroked in white with `graph_state`: the pixels of a device of ten by
    /// ten pixels.
    fn stroke_long_line(graph_state: &GraphStateData) -> Vec<u8> {
        let bitmap = device(10, 10, DibFormat::Bgra);
        let mut driver = AggDeviceDriver::new(Rc::clone(&bitmap), false, None);
        let mut path = Path::new();
        path.append_point(PointF::new(-32000.0, -32000.0), PathPointType::Move);
        path.append_point(PointF::new(32000.0, 32000.0), PathPointType::Line);
        assert!(driver.draw_path(
            &path,
            None,
            Some(graph_state),
            0,
            0xffffffff,
            false,
            &FillRenderOptions::default(),
        ));
        let pixels = bitmap.borrow().buffer().to_vec();
        assert!(pixels.iter().any(|&byte| byte != 0));
        pixels
    }

    /// The original does not come back from `vcgen_dash::calc_dash_start`
    /// with a phase of more cycles than a float counts; here the pattern
    /// starts where it starts without a phase.
    #[test]
    fn dash_phase_of_too_many_cycles() {
        assert!(dash_start_is_found(&[3.0, 3.0], 0.0));
        assert!(dash_start_is_found(&[3.0, 3.0], 100.0));
        assert!(dash_start_is_found(&[3.0, 3.0], -100.0));
        assert!(dash_start_is_found(&[3.0, 1.0, 2.0], 16_777_216.0));
        assert!(dash_start_is_found(&[3.0, 3.0], f32::NAN));
        assert!(dash_start_is_found(&[3.0, 3.0], f32::INFINITY));
        assert!(dash_start_is_found(&[0.0, 0.0], 1.0e30));
        // Whole cycles, as far as a float tells.
        assert!(dash_start_is_found(&[3.0, 4.0], 1.0e30));
        // 2^26 is left, from which 3 can be taken, 22 million times.
        assert!(dash_start_is_found(&[3.0, 3.0], 1.0e15));
        // 2^45 is left.
        assert!(!dash_start_is_found(&[3.0, 3.0], 5.0e20));
        assert!(!dash_start_is_found(&[3.0, 1.0, 2.0], 5.0e20));
        assert!(!dash_start_is_found(&[0.1, 0.1], 9.0e18));

        assert!(no_dash_shortens(&[3.0, 4.0], 134_217_728.0));
        assert!(!no_dash_shortens(&[3.0, 4.0], 67_108_864.0));
        assert!(!no_dash_shortens(&[3.0, 4.0, 1.0e9], 134_217_728.0));
        assert!(!no_dash_shortens(&[3.0, f32::NAN], 134_217_728.0));
        assert!(!no_dash_shortens(&[3.0], 0.0));
        assert!(!no_dash_shortens(&[3.0], f32::NAN));
        assert!(!no_dash_shortens(&[3.0], f32::INFINITY));
        assert!(no_dash_shortens(&[], 1.0));

        let mut graph_state = GraphStateData::new();
        graph_state.set_line_width(2.0);
        graph_state.set_dash_array(vec![3.0, 3.0]);
        let without_phase = stroke_long_line(&graph_state);
        graph_state.set_dash_phase(5.0e20);
        assert_eq!(stroke_long_line(&graph_state), without_phase);
    }

    /// The original does not come to the end of a line of 90000 pixels in
    /// dashes of a three-hundredth of a pixel, of which thirty-two are a
    /// cycle of the tenth of a pixel that it asks for; here the line is
    /// solid.
    #[test]
    fn dashes_too_short_for_the_line() {
        let mut graph_state = GraphStateData::new();
        graph_state.set_line_width(2.0);
        let solid = stroke_long_line(&graph_state);
        graph_state.set_dash_array(vec![0.0032; 32]);
        assert_eq!(stroke_long_line(&graph_state), solid);

        let mut long_line = PathStorage::new();
        long_line.move_to(-32000.0, -32000.0);
        long_line.line_to(32000.0, 32000.0);
        assert!(!dashes_shorten_lines(&long_line, &[0.0032; 32]));
        assert!(!dashes_shorten_lines(&long_line, &[0.0]));
        assert!(!dashes_shorten_lines(&long_line, &[0.0032, 0.0039]));
        assert!(dashes_shorten_lines(&long_line, &[0.0032, 0.004]));
        assert!(dashes_shorten_lines(&long_line, &[3.0, 3.0]));
        assert!(dashes_shorten_lines(&long_line, &[f32::NAN]));
        assert!(dashes_shorten_lines(&long_line, &[f32::INFINITY]));

        // The same dashes shorten a line of the length of a page.
        let mut short_line = PathStorage::new();
        short_line.move_to(0.0, 0.0);
        short_line.line_to(600.0, 800.0);
        assert!(dashes_shorten_lines(&short_line, &[0.0032; 32]));
        assert!(dashes_shorten_lines(&short_line, &[0.0001]));
        assert!(!dashes_shorten_lines(&short_line, &[0.00003]));
        // To a point that has no place there is no line.
        short_line.line_to(f32::NAN, f32::NAN);
        assert!(!dashes_shorten_lines(&short_line, &[0.00003]));
        // A path without a line.
        assert!(dashes_shorten_lines(&PathStorage::new(), &[0.0]));
    }

    #[test]
    fn capabilities() {
        let bitmap = device(5, 3, DibFormat::Bgra);
        let driver = AggDeviceDriver::new(Rc::clone(&bitmap), false, Some(Rc::clone(&bitmap)));
        assert_eq!(driver.get_device_type(), DeviceType::Display);
        assert!(driver.render_cap_get_bits());
        assert!(driver.render_cap_alpha_image());
        assert!(driver.render_cap_blend_mode());
        assert!(driver.render_cap_soft_clip());
        assert!(driver.render_cap_alpha_output());
        assert!(!driver.render_cap_byte_mask_output());
        assert_eq!(driver.get_pixel_width(), 5);
        assert_eq!(driver.get_pixel_height(), 3);
        assert_eq!(driver.get_bits_per_pixel(), 32);
        assert_eq!(driver.get_driver_type(), 1);
        assert!(Rc::ptr_eq(&driver.get_back_drop().unwrap(), &bitmap));
        assert_eq!(driver.get_clip_box(), Rect::new(0, 0, 5, 3));

        let mask = AggDeviceDriver::new(device(2, 2, DibFormat::Mask8bpp), false, None);
        assert!(!mask.render_cap_alpha_output());
        assert!(mask.render_cap_byte_mask_output());
        assert!(mask.get_back_drop().is_none());
    }

    #[test]
    fn draw_path_fills_whole_pixels() {
        let bitmap = device(4, 3, DibFormat::Bgra);
        let mut driver = AggDeviceDriver::new(Rc::clone(&bitmap), false, None);
        assert!(driver.draw_path(
            &rect_path(1.0, 1.0, 3.0, 2.0),
            None,
            None,
            0xff102030,
            0,
            false,
            &FillRenderOptions::winding_options(),
        ));
        let bitmap = bitmap.borrow();
        for y in 0..3 {
            for x in 0..4usize {
                let pixel = &bitmap.scanline(y)[x * 4..x * 4 + 4];
                if y == 1 && (1..3).contains(&x) {
                    assert_eq!(pixel, [0x30, 0x20, 0x10, 0xff], "({x}, {y})");
                } else {
                    assert_eq!(pixel, [0, 0, 0, 0], "({x}, {y})");
                }
            }
        }
    }

    #[test]
    fn draw_path_with_the_red_byte_first() {
        let bitmap = device(2, 1, DibFormat::Bgr);
        let mut driver = AggDeviceDriver::new(Rc::clone(&bitmap), true, None);
        assert!(driver.draw_path(
            &rect_path(0.0, 0.0, 1.0, 1.0),
            None,
            None,
            0xff102030,
            0,
            false,
            &FillRenderOptions::winding_options(),
        ));
        assert_eq!(
            &bitmap.borrow().scanline(0)[..6],
            [0x10, 0x20, 0x30, 0, 0, 0]
        );
    }

    #[test]
    fn draw_path_blends_half_covered_pixels() {
        let bitmap = device(2, 1, DibFormat::Mask8bpp);
        let mut driver = AggDeviceDriver::new(Rc::clone(&bitmap), false, None);
        // The left pixel is covered to a half, the right one fully.
        assert!(driver.draw_path(
            &rect_path(0.5, 0.0, 2.0, 1.0),
            None,
            None,
            0xff000000,
            0,
            false,
            &FillRenderOptions::winding_options(),
        ));
        assert_eq!(&bitmap.borrow().scanline(0)[..2], [0x80, 0xff]);
    }

    #[test]
    fn draw_path_without_fill_or_stroke_draws_nothing() {
        let bitmap = device(4, 4, DibFormat::Bgrx);
        let mut driver = AggDeviceDriver::new(Rc::clone(&bitmap), false, None);
        let graph_state = GraphStateData::new();
        // No fill type, a fill colour of zero, no graph state, a stroke
        // without alpha.
        assert!(driver.draw_path(
            &triangle(),
            None,
            None,
            0xffffffff,
            0xffffffff,
            false,
            &FillRenderOptions::new(FillType::NoFill),
        ));
        assert!(driver.draw_path(
            &triangle(),
            None,
            Some(&graph_state),
            0,
            0x00ffffff,
            false,
            &FillRenderOptions::winding_options(),
        ));
        assert!(bitmap.borrow().buffer().iter().all(|&byte| byte == 0));
    }

    #[test]
    fn stroke_is_at_least_a_pixel_wide() {
        let bitmap = device(6, 3, DibFormat::Mask8bpp);
        let mut driver = AggDeviceDriver::new(Rc::clone(&bitmap), false, None);
        let mut path = Path::new();
        path.append_point(PointF::new(1.0, 1.5), PathPointType::Move);
        path.append_point(PointF::new(5.0, 1.5), PathPointType::Line);
        let mut graph_state = GraphStateData::new();
        graph_state.set_line_width(0.0);
        assert!(driver.draw_path(
            &path,
            None,
            Some(&graph_state),
            0,
            0xff000000,
            false,
            &FillRenderOptions::new(FillType::NoFill),
        ));
        let bitmap = bitmap.borrow();
        assert_eq!(&bitmap.scanline(0)[..6], [0; 6]);
        assert_eq!(&bitmap.scanline(1)[..6], [0, 0xff, 0xff, 0xff, 0xff, 0]);
        assert_eq!(&bitmap.scanline(2)[..6], [0; 6]);
    }

    #[test]
    fn clip_of_a_rectangle_is_a_box() {
        let bitmap = device(8, 8, DibFormat::Bgr);
        let mut driver = AggDeviceDriver::new(Rc::clone(&bitmap), false, None);
        assert!(driver.set_clip_path_fill(
            &rect_path(1.5, 2.0, 5.25, 9.0),
            None,
            &FillRenderOptions::winding_options(),
        ));
        assert_eq!(driver.get_clip_box(), Rect::new(1, 2, 6, 8));
        assert!(driver.clip_rgn.as_ref().unwrap().get_mask().is_none());

        assert!(driver.fill_rect(&Rect::new(0, 0, 8, 8), 0xffff0000));
        let bitmap = bitmap.borrow();
        assert_eq!(&bitmap.scanline(1)[..24], [0; 24]);
        assert_eq!(&bitmap.scanline(2)[..6], [0, 0, 0, 0, 0, 0xff]);
        assert_eq!(&bitmap.scanline(7)[15..21], [0, 0, 0xff, 0, 0, 0]);
    }

    #[test]
    fn clip_of_a_path_is_a_mask() {
        let bitmap = device(8, 8, DibFormat::Mask8bpp);
        let mut driver = AggDeviceDriver::new(Rc::clone(&bitmap), false, None);
        assert!(driver.set_clip_path_fill(
            &triangle(),
            None,
            &FillRenderOptions::winding_options(),
        ));
        // The box is that of the cells of the rasterizer, which has cells
        // without any cover where the outline runs along pixel borders.
        assert_eq!(driver.get_clip_box(), Rect::new(1, 1, 8, 8));
        let mask = Rc::clone(driver.clip_rgn.as_ref().unwrap().get_mask().unwrap());
        assert_eq!((mask.width(), mask.height()), (7, 7));
        assert_eq!(
            &mask.scanline(0)[..7],
            [0xff, 0xff, 0xff, 0xff, 0xff, 0x7f, 0]
        );
        assert_eq!(&mask.scanline(5)[..7], [0x7f, 0, 0, 0, 0, 0, 0]);
        assert_eq!(&mask.scanline(6)[..7], [0; 7]);

        // What is drawn goes through the mask.
        assert!(driver.fill_rect(&Rect::new(0, 0, 8, 8), 0xff000000));
        let bitmap = bitmap.borrow();
        assert_eq!(&bitmap.scanline(0)[..8], [0; 8]);
        assert_eq!(
            &bitmap.scanline(1)[..8],
            [0, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f, 0]
        );
        assert_eq!(&bitmap.scanline(6)[..8], [0, 0x7f, 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn clip_of_a_stroke_wants_a_graph_state() {
        let mut driver = AggDeviceDriver::new(device(8, 8, DibFormat::Mask8bpp), false, None);
        assert!(!driver.set_clip_path_stroke(&triangle(), None, None));
        assert!(driver.clip_rgn.is_none());

        let mut graph_state = GraphStateData::new();
        graph_state.set_line_width(2.0);
        let mut path = Path::new();
        path.append_point(PointF::new(1.0, 4.0), PathPointType::Move);
        path.append_point(PointF::new(7.0, 4.0), PathPointType::Line);
        assert!(driver.set_clip_path_stroke(&path, None, Some(&graph_state)));
        assert_eq!(driver.get_clip_box(), Rect::new(1, 3, 8, 6));
        let mask = Rc::clone(driver.clip_rgn.as_ref().unwrap().get_mask().unwrap());
        assert_eq!(
            &mask.scanline(0)[..7],
            [0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0]
        );
        assert_eq!(
            &mask.scanline(1)[..7],
            [0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0]
        );
        assert_eq!(&mask.scanline(2)[..7], [0; 7]);
    }

    #[test]
    fn save_and_restore_state() {
        let mut driver = AggDeviceDriver::new(device(8, 8, DibFormat::Bgr), false, None);
        let whole = Rect::new(0, 0, 8, 8);
        let options = FillRenderOptions::winding_options();

        // Nothing saved: the clip is dropped.
        driver.set_clip_path_fill(&rect_path(1.0, 1.0, 7.0, 7.0), None, &options);
        driver.restore_state(false);
        assert_eq!(driver.get_clip_box(), whole);

        driver.set_clip_path_fill(&rect_path(1.0, 1.0, 7.0, 7.0), None, &options);
        driver.save_state();
        driver.set_clip_path_fill(&rect_path(2.0, 3.0, 4.0, 5.0), None, &options);
        assert_eq!(driver.get_clip_box(), Rect::new(2, 3, 4, 5));
        driver.restore_state(true);
        assert_eq!(driver.get_clip_box(), Rect::new(1, 1, 7, 7));
        driver.set_clip_path_fill(&rect_path(2.0, 3.0, 4.0, 5.0), None, &options);
        driver.restore_state(false);
        assert_eq!(driver.get_clip_box(), Rect::new(1, 1, 7, 7));
        assert!(driver.state_stack.is_empty());
        driver.restore_state(true);
        assert_eq!(driver.get_clip_box(), whole);
    }

    #[test]
    fn fill_rect_with_the_red_byte_first() {
        let bitmap = device(3, 2, DibFormat::Bgra);
        let mut driver = AggDeviceDriver::new(Rc::clone(&bitmap), true, None);
        assert!(driver.fill_rect(&Rect::new(1, 0, 5, 1), 0xff102030));
        assert!(driver.fill_rect(&Rect::new(0, 1, 2, 2), 0x80102030));
        let bitmap = bitmap.borrow();
        assert_eq!(
            &bitmap.scanline(0)[..12],
            [0, 0, 0, 0, 0x10, 0x20, 0x30, 0xff, 0x10, 0x20, 0x30, 0xff]
        );
        // Onto a pixel without alpha the colour is copied with its alpha.
        assert_eq!(
            &bitmap.scanline(1)[..12],
            [0x10, 0x20, 0x30, 0x80, 0x10, 0x20, 0x30, 0x80, 0, 0, 0, 0]
        );
    }

    #[test]
    fn get_dibits_copies_the_device() {
        let bitmap = device(3, 2, DibFormat::Bgr);
        for (i, byte) in bitmap.borrow_mut().writable_buffer().iter_mut().enumerate() {
            *byte = i as u8;
        }
        let pitch = bitmap.borrow().pitch() as usize;
        let driver = AggDeviceDriver::new(Rc::clone(&bitmap), false, None);
        let mut dest = DIBitmap::with_size(2, 2, DibFormat::Bgra).unwrap();
        assert!(driver.get_dibits(&mut dest, 1, 0));
        // `TransferBitmap` leaves the alpha of the destination as it is.
        assert_eq!(&dest.scanline(0)[..8], [3, 4, 5, 0, 6, 7, 8, 0]);
        let row = pitch as u8;
        assert_eq!(
            &dest.scanline(1)[..8],
            [row + 3, row + 4, row + 5, 0, row + 6, row + 7, row + 8, 0]
        );

        // With the red byte first in the device, the bytes change places.
        let driver = AggDeviceDriver::new(Rc::clone(&bitmap), true, None);
        let mut dest = DIBitmap::with_size(2, 1, DibFormat::Bgra).unwrap();
        assert!(driver.get_dibits(&mut dest, 0, 0));
        assert_eq!(&dest.scanline(0)[..8], [2, 1, 0, 0xff, 5, 4, 3, 0xff]);
    }

    #[test]
    fn knockout_composites_onto_the_backdrop() {
        let bitmap = device(2, 1, DibFormat::Bgr);
        bitmap.borrow_mut().clear(0xff000000);
        let backdrop = device(2, 1, DibFormat::Bgr);
        backdrop.borrow_mut().clear(0xffffffff);
        let mut driver = AggDeviceDriver::new(Rc::clone(&bitmap), false, Some(backdrop));
        let mut path = Path::new();
        path.append_point(PointF::new(0.0, 0.5), PathPointType::Move);
        path.append_point(PointF::new(2.0, 0.5), PathPointType::Line);
        let graph_state = GraphStateData::new();
        // Half red over the white backdrop, not over the black device.
        assert!(driver.draw_path(
            &path,
            None,
            Some(&graph_state),
            0,
            0x80ff0000,
            true,
            &FillRenderOptions::new(FillType::NoFill),
        ));
        assert_eq!(
            &bitmap.borrow().scanline(0)[..6],
            [0x7f, 0x7f, 0xff, 0x7f, 0x7f, 0xff]
        );

        // Without the knockout the device is what is drawn over.
        bitmap.borrow_mut().clear(0xff000000);
        assert!(driver.draw_path(
            &path,
            None,
            Some(&graph_state),
            0,
            0x80ff0000,
            false,
            &FillRenderOptions::new(FillType::NoFill),
        ));
        assert_eq!(&bitmap.borrow().scanline(0)[..6], [0, 0, 0x80, 0, 0, 0x80]);
    }

    #[test]
    fn set_dibits_goes_through_the_clip() {
        let bitmap = device(4, 1, DibFormat::Bgr);
        let mut driver = AggDeviceDriver::new(Rc::clone(&bitmap), false, None);
        driver.set_clip_path_fill(
            &rect_path(1.0, 0.0, 3.0, 1.0),
            None,
            &FillRenderOptions::winding_options(),
        );
        let mut source = DIBitmap::with_size(4, 1, DibFormat::Bgr).unwrap();
        source.clear(0xff112233);
        assert!(driver.set_dibits(&source, 0, &Rect::new(0, 0, 4, 1), 0, 0, BlendMode::Normal));
        assert_eq!(
            &bitmap.borrow().scanline(0)[..12],
            [0, 0, 0, 0x33, 0x22, 0x11, 0x33, 0x22, 0x11, 0, 0, 0]
        );
    }

    #[test]
    fn stretch_dibits_stretches_into_the_clip_rect() {
        let bitmap = device(4, 2, DibFormat::Bgr);
        let mut driver = AggDeviceDriver::new(Rc::clone(&bitmap), false, None);
        let mut source = DIBitmap::with_size(1, 1, DibFormat::Bgr).unwrap();
        source.clear(0xff112233);
        assert!(driver.stretch_dibits(
            &source,
            0,
            0,
            0,
            4,
            2,
            Some(&Rect::new(1, 0, 3, 1)),
            &ResampleOptions::new(),
            BlendMode::Normal,
        ));
        let bitmap = bitmap.borrow();
        assert_eq!(
            &bitmap.scanline(0)[..12],
            [0, 0, 0, 0x33, 0x22, 0x11, 0x33, 0x22, 0x11, 0, 0, 0]
        );
        assert_eq!(&bitmap.scanline(1)[..12], [0; 12]);
    }

    #[test]
    fn start_and_continue_dibits() {
        let bitmap = device(2, 2, DibFormat::Bgr);
        let mut driver = AggDeviceDriver::new(Rc::clone(&bitmap), false, None);
        let mut source = DIBitmap::with_size(2, 2, DibFormat::Bgr).unwrap();
        source.writable_scanline(0)[..6].copy_from_slice(&[1, 2, 3, 4, 5, 6]);
        source.writable_scanline(1)[..6].copy_from_slice(&[7, 8, 9, 10, 11, 12]);
        // The image, upright: its top row is at the top of the device.
        let mut result = driver.start_dibits(
            Rc::new(source),
            1.0,
            0,
            &Matrix::new(2.0, 0.0, 0.0, -2.0, 0.0, 2.0),
            &ResampleOptions::new(),
            BlendMode::Normal,
        );
        assert_eq!(result.result, DriverResult::Success);
        let continuation = result.continuation.as_deref_mut().unwrap();
        assert!(!driver.continue_dibits(continuation, None));
        let bitmap = bitmap.borrow();
        assert_eq!(&bitmap.scanline(0)[..6], [1, 2, 3, 4, 5, 6]);
        assert_eq!(&bitmap.scanline(1)[..6], [7, 8, 9, 10, 11, 12]);
    }

    #[test]
    fn continue_dibits_refuses_a_continuation_of_another_kind() {
        struct Other;
        impl Continuation for Other {
            fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
                self
            }
        }
        let mut driver = AggDeviceDriver::new(device(2, 2, DibFormat::Bgr), false, None);
        assert!(!driver.continue_dibits(&mut Other, None));
    }

    #[test]
    fn a_device_without_pixels_draws_nothing() {
        let bitmap: BitmapRef = Rc::new(RefCell::new(DIBitmap::new()));
        let mut driver = AggDeviceDriver::new(Rc::clone(&bitmap), false, None);
        assert!(driver.draw_path(
            &triangle(),
            None,
            None,
            0xffffffff,
            0,
            false,
            &FillRenderOptions::winding_options(),
        ));
        assert!(driver.fill_rect(&Rect::new(0, 0, 4, 4), 0xffffffff));
        let mut dest = DIBitmap::with_size(2, 2, DibFormat::Bgr).unwrap();
        assert!(driver.get_dibits(&mut dest, 0, 0));
        let source = DIBitmap::with_size(2, 2, DibFormat::Bgr).unwrap();
        assert!(driver.set_dibits(&source, 0, &Rect::new(0, 0, 2, 2), 0, 0, BlendMode::Normal));
        let result = driver.start_dibits(
            Rc::new(source),
            1.0,
            0,
            &Matrix::default(),
            &ResampleOptions::new(),
            BlendMode::Normal,
        );
        assert_eq!(result.result, DriverResult::Success);
        assert!(result.continuation.is_none());
    }
}
