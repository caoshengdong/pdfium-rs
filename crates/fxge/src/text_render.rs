// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxge/cfx_renderdevice.cpp (the text part)

//! `CFX_RenderDevice::DrawNormalText` and `CFX_RenderDevice::DrawTextPath`:
//! text on a render device, from glyph bitmaps or from the outlines of the
//! glyphs.

use fxcrt::system::{fxsys_is_float_zero, fxsys_roundf};
use fxcrt::{Matrix, Point};

use crate::device::render_device::get_create_compatible_bitmap_format;
use crate::device::{DeviceType, RenderDevice};
use crate::dib::{BlendMode, DIBitmap, DibFormat};
use crate::fill_render_options::{FillRenderOptions, FillType};
use crate::font::Font;
use crate::font_util::{FontAntiAliasingMode, get_glyphs_bbox};
use crate::graphstate::GraphStateData;
use crate::path::Path;
use crate::text_char_pos::TextCharPos;
use crate::text_glyph_pos::TextGlyphPos;
use crate::text_render_options::{AliasingType, TextRenderOptions};

/// `AdjustGlyphSpace`: evens out the rounding of the distance between
/// glyphs. The first glyph and the last one stay where they are.
fn adjust_glyph_space(glyphs: &mut [TextGlyphPos]) {
    let (Some(front), Some(back)) = (glyphs.first(), glyphs.last()) else {
        return;
    };
    let is_vertical = back.origin.x == front.origin.x;
    if !is_vertical && back.origin.y != front.origin.y {
        return;
    }

    for i in (2..glyphs.len()).rev() {
        let next = &glyphs[i];
        let (next_origin, next_origin_f) = if is_vertical {
            (next.origin.y, next.device_origin.y)
        } else {
            (next.origin.x, next.device_origin.x)
        };

        let current = &mut glyphs[i - 1];
        let (current_origin, current_origin_f) = if is_vertical {
            (&mut current.origin.y, current.device_origin.y)
        } else {
            (&mut current.origin.x, current.device_origin.x)
        };

        let Some(space) = next_origin.checked_sub(*current_origin) else {
            continue;
        };
        let space_f = next_origin_f - current_origin_f;
        let error = space_f.abs() - (space as f32).abs();
        // Also true for a NaN, as in the original.
        if error <= 0.5 {
            continue;
        }

        if let Some(origin) = current_origin.checked_add(if space > 0 { -1 } else { 1 }) {
            *current_origin = origin;
        }
    }
}

/// `kTextGammaAdjust`
static TEXT_GAMMA_ADJUST: [u8; 256] = [
    0, 2, 3, 4, 6, 7, 8, 10, 11, 12, 13, 15, 16, 17, 18, 19, 21, 22, 23, 24, 25, 26, 27, 29, 30,
    31, 32, 33, 34, 35, 36, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 51, 52, 53, 54, 55, 56,
    57, 58, 59, 60, 61, 62, 63, 64, 65, 66, 67, 68, 69, 71, 72, 73, 74, 75, 76, 77, 78, 79, 80, 81,
    82, 83, 84, 85, 86, 87, 88, 89, 90, 91, 92, 93, 94, 95, 96, 97, 98, 99, 100, 101, 102, 103,
    104, 105, 106, 107, 108, 109, 110, 111, 112, 113, 114, 115, 116, 117, 118, 119, 120, 121, 122,
    123, 124, 125, 126, 127, 128, 129, 129, 130, 131, 132, 133, 134, 135, 136, 137, 138, 139, 140,
    141, 142, 143, 144, 145, 146, 147, 148, 149, 150, 151, 152, 153, 154, 155, 156, 156, 157, 158,
    159, 160, 161, 162, 163, 164, 165, 166, 167, 168, 169, 170, 171, 172, 173, 174, 174, 175, 176,
    177, 178, 179, 180, 181, 182, 183, 184, 185, 186, 187, 188, 189, 190, 190, 191, 192, 193, 194,
    195, 196, 197, 198, 199, 200, 201, 202, 203, 204, 204, 205, 206, 207, 208, 209, 210, 211, 212,
    213, 214, 215, 216, 217, 217, 218, 219, 220, 221, 222, 223, 224, 225, 226, 227, 228, 228, 229,
    230, 231, 232, 233, 234, 235, 236, 237, 238, 239, 239, 240, 241, 242, 243, 244, 245, 246, 247,
    248, 249, 250, 250, 251, 252, 253, 254, 255,
];

/// `FX_BGRA_STRUCT` of the fill color.
#[derive(Clone, Copy)]
struct Bgra {
    blue: i32,
    green: i32,
    red: i32,
    alpha: i32,
}

impl Bgra {
    /// `ArgbToBGRAStruct`
    fn from_argb(argb: u32) -> Self {
        let [alpha, red, green, blue] = argb.to_be_bytes().map(i32::from);
        Self {
            blue,
            green,
            red,
            alpha,
        }
    }
}

/// `FXDIB_ALPHA_MERGE`
fn alpha_merge(backdrop: u8, source: i32, source_alpha: i32) -> u8 {
    ((i32::from(backdrop) * (255 - source_alpha) + source * source_alpha) / 255) as u8
}

/// `CalcAlpha(TextGammaAdjust(src), alpha)`
fn gamma_alpha(src: u8, alpha: i32) -> i32 {
    i32::from(TEXT_GAMMA_ADJUST[usize::from(src)]) * alpha / 255
}

/// `MergeGammaAdjust`
fn merge_gamma_adjust(src: u8, channel: i32, alpha: i32, dest: &mut u8) {
    *dest = alpha_merge(*dest, channel, gamma_alpha(src, alpha));
}

/// `ApplyAlpha`
fn apply_alpha(dest: &mut [u8], bgra: &Bgra, alpha: i32) {
    for (dest, channel) in dest.iter_mut().zip([bgra.blue, bgra.green, bgra.red]) {
        *dest = alpha_merge(*dest, channel, alpha);
    }
}

/// `NormalizeArgb`, with `ApplyDestAlpha`
fn normalize_argb(bgra: &Bgra, dest: &mut [u8], src_alpha: i32) {
    let back_alpha = i32::from(dest[3]);
    if back_alpha == 0 {
        dest.copy_from_slice(&[
            bgra.blue as u8,
            bgra.green as u8,
            bgra.red as u8,
            src_alpha as u8,
        ]);
    } else if src_alpha != 0 {
        // `CalculateDestAlpha`
        let dest_alpha = back_alpha + src_alpha - back_alpha * src_alpha / 255;
        apply_alpha(dest, bgra, src_alpha * 255 / dest_alpha);
        dest[3] = dest_alpha as u8;
    }
}

/// `NormalizeDest`, and `NormalizeSrc` for the first pixel of a row
/// (`is_first`), which leaves a transparent pixel alone if there is nothing
/// to draw on it.
fn normalize_pixel(has_alpha: bool, is_first: bool, src: u8, bgra: &Bgra, dest: &mut [u8]) {
    let src_alpha = gamma_alpha(src, bgra.alpha);
    if !has_alpha {
        // Without alpha this leaves `dest` as it is.
        apply_alpha(dest, bgra, src_alpha);
    } else if !is_first || src_alpha != 0 {
        normalize_argb(bgra, dest, src_alpha);
    }
}

/// `DrawNormalTextHelper`: draws a glyph with three samples per pixel, moved
/// right by `x_subpixel` samples. With `normalize` a pixel gets their
/// average, otherwise each color its own one.
#[allow(clippy::too_many_arguments)]
fn draw_normal_text_helper(
    bitmap: &mut DIBitmap,
    glyph: &DIBitmap,
    nrows: i32,
    left: i32,
    top: i32,
    start_col: i32,
    end_col: i32,
    normalize: bool,
    x_subpixel: i32,
    bgra: &Bgra,
) {
    let has_alpha = bitmap.is_alpha_format();
    let bytes_per_pixel = if has_alpha {
        4
    } else {
        (bitmap.bpp() / 8) as usize
    };
    if bytes_per_pixel < 3 {
        return;
    }
    // How far the samples of a pixel are before those of the glyph; anything
    // but 0 and 1 is 2, also the negative values left of the device.
    let shift = match x_subpixel {
        0 => 0,
        1 => 1,
        _ => 2,
    };
    // `left` may be so far out that the difference overflows; `start_col`
    // is then not in the glyph.
    let Ok(first_col) = usize::try_from(i64::from(start_col) - i64::from(left)) else {
        return;
    };
    let cols = (end_col - start_col).max(0) as usize;

    for row in 0..nrows {
        let Some(dest_row) = row.checked_add(top) else {
            continue;
        };
        if dest_row < 0 || dest_row >= bitmap.height() {
            continue;
        }

        let src_scan = glyph.scanline(row);
        let dest_scan = bitmap.writable_scanline(dest_row);
        let Some(dest_scan) = dest_scan.get_mut(start_col as usize * bytes_per_pixel..) else {
            continue;
        };
        for (col, dest) in dest_scan
            .chunks_exact_mut(bytes_per_pixel)
            .take(cols)
            .enumerate()
        {
            // The samples left of the glyph do not exist: they count as
            // none in the average, and leave their color as it is.
            let sample = |i: usize| -> Option<u8> {
                let index = ((first_col + col) * 3 + i).checked_sub(shift)?;
                src_scan.get(index).copied()
            };
            let samples = [sample(0), sample(1), sample(2)];
            if normalize {
                // `AverageRgb`
                let sum: i32 = samples.iter().flatten().map(|&s| i32::from(s)).sum();
                let is_first = col == 0 && shift != 0;
                normalize_pixel(has_alpha, is_first, (sum / 3) as u8, bgra, dest);
            } else {
                // `MergeGammaAdjustRgb`
                let channels = [(2, bgra.red), (1, bgra.green), (0, bgra.blue)];
                for (src, (index, channel)) in samples.into_iter().zip(channels) {
                    if let Some(src) = src {
                        merge_gamma_adjust(src, channel, bgra.alpha, &mut dest[index]);
                    }
                }
                // `SetAlpha`
                if has_alpha {
                    dest[3] = 255;
                }
            }
        }
    }
}

impl RenderDevice {
    /// `DrawNormalText`: draws glyphs of `font` filled with `fill_color`.
    pub fn draw_normal_text(
        &mut self,
        char_pos: &[TextCharPos],
        font: &Font,
        font_size: f32,
        text2device: &Matrix,
        fill_color: u32,
        options: &TextRenderOptions,
    ) -> bool {
        if fxsys_is_float_zero(font_size) {
            return true;
        }

        let mut anti_alias = FontAntiAliasingMode::Mono;
        let mut normalize = false;
        let is_text_smooth = options.is_smooth();
        if is_text_smooth && self.get_device_type() == DeviceType::Display && self.bpp() > 1 {
            // The original uses `kNormal` here if FreeType was built without
            // hinting; PDFium's own is not.
            if self.render_cap_alpha_output() {
                anti_alias = FontAntiAliasingMode::Lcd;
                normalize = true;
            } else if self.bpp() < 16 {
                anti_alias = FontAntiAliasingMode::Normal;
            } else {
                anti_alias = FontAntiAliasingMode::Lcd;
                normalize = !font.has_face() || options.aliasing_type != AliasingType::Lcd;
            }
        }

        if options.native_text
            && self.get_device_driver_mut().draw_device_text(
                char_pos,
                font,
                text2device,
                font_size,
                fill_color,
                options,
            )
        {
            return true;
        }

        let mut char2device = *text2device;
        char2device.scale(font_size, -font_size);
        if char2device.a.abs() + char2device.b.abs() > 50.0 && font.has_face() {
            let path_options = FillRenderOptions {
                aliased_path: !is_text_smooth,
                ..FillRenderOptions::default()
            };
            return self.draw_text_path(
                char_pos,
                font,
                font_size,
                text2device,
                None,
                None,
                fill_color,
                0,
                None,
                &path_options,
            );
        }

        let anti_alias_is_lcd = anti_alias == FontAntiAliasingMode::Lcd;
        let mut glyphs: Vec<TextGlyphPos> = char_pos
            .iter()
            .map(|charpos| {
                let device_origin = text2device.transform(charpos.origin);
                let x = if anti_alias_is_lcd {
                    device_origin.x.floor() as i32
                } else {
                    fxsys_roundf(device_origin.x)
                };
                let y = fxsys_roundf(device_origin.y);
                let matrix = charpos.get_effective_matrix(&char2device);
                TextGlyphPos {
                    glyph: font.load_glyph_bitmap(
                        charpos.glyph_index,
                        charpos.is_cid_font,
                        &matrix,
                        charpos.font_char_width,
                        anti_alias,
                    ),
                    origin: Point { x, y },
                    device_origin,
                }
            })
            .collect();
        if !anti_alias_is_lcd && glyphs.len() > 1 {
            adjust_glyph_space(&mut glyphs);
        }

        let mut bmp_rect = get_glyphs_bbox(&glyphs, anti_alias_is_lcd);
        bmp_rect.intersect(self.get_clip_box());
        if bmp_rect.is_empty() {
            return true;
        }

        let pixel_width = bmp_rect.width();
        let pixel_height = bmp_rect.height();
        let top_left = Point {
            x: bmp_rect.left,
            y: bmp_rect.top,
        };
        // The glyphs that have a bitmap, and where it goes.
        let placed_glyphs = glyphs.iter().filter_map(|glyph| {
            let point = glyph.get_origin(top_left)?;
            Some((glyph, glyph.glyph.as_ref()?.get_bitmap(), point))
        });

        if anti_alias == FontAntiAliasingMode::Mono {
            let Some(mut bitmap) =
                DIBitmap::with_size(pixel_width, pixel_height, DibFormat::Mask1bpp)
            else {
                return false;
            };
            for (_, glyph_bitmap, point) in placed_glyphs {
                bitmap.composite_one_bpp_mask(
                    point.x,
                    point.y,
                    glyph_bitmap.width(),
                    glyph_bitmap.height(),
                    glyph_bitmap,
                    0,
                    0,
                );
            }
            return self.set_bit_mask(&bitmap, bmp_rect.left, bmp_rect.top, fill_color);
        }

        let format = if self.bpp() == 8 {
            DibFormat::Mask8bpp
        } else {
            get_create_compatible_bitmap_format(
                self.render_cap_bytemask_output(),
                self.render_cap_alpha_output(),
                false,
            )
        };
        let Some(mut bitmap) = DIBitmap::with_size(pixel_width, pixel_height, format) else {
            return false;
        };
        if !bitmap.is_alpha_format() && !bitmap.is_mask_format() {
            bitmap.clear(0xFFFF_FFFF);
            if !self.get_dibits(&mut bitmap, bmp_rect.left, bmp_rect.top) {
                return false;
            }
        }
        let bgra = Bgra::from_argb(fill_color);

        for (glyph, glyph_bitmap, point) in placed_glyphs {
            let mut ncols = glyph_bitmap.width();
            let nrows = glyph_bitmap.height();
            if anti_alias == FontAntiAliasingMode::Normal {
                if !bitmap.composite_mask(
                    point.x,
                    point.y,
                    ncols,
                    nrows,
                    glyph_bitmap,
                    fill_color,
                    0,
                    0,
                    BlendMode::Normal,
                    None,
                    None,
                    false,
                ) {
                    return false;
                }
                continue;
            }
            ncols /= 3;
            let start_col = point.x.max(0);
            let Some(end_col) = point.x.checked_add(ncols) else {
                continue;
            };
            let end_col = end_col.min(pixel_width);
            if start_col >= end_col {
                continue;
            }

            let x_subpixel = (glyph.device_origin.x * 3.0) as i32 % 3;
            draw_normal_text_helper(
                &mut bitmap,
                glyph_bitmap,
                nrows,
                point.x,
                point.y,
                start_col,
                end_col,
                normalize,
                x_subpixel,
                &bgra,
            );
        }

        if bitmap.is_mask_format() {
            self.set_bit_mask(&bitmap, bmp_rect.left, bmp_rect.top, fill_color);
        } else {
            self.set_dibits(&bitmap, bmp_rect.left, bmp_rect.top);
        }
        true
    }

    /// `DrawTextPath`: draws the outlines of glyphs of `font`, and adds them
    /// to `clipping_path`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_text_path(
        &mut self,
        char_pos: &[TextCharPos],
        font: &Font,
        font_size: f32,
        text2user: &Matrix,
        user2device: Option<&Matrix>,
        graph_state: Option<&GraphStateData>,
        fill_color: u32,
        stroke_color: u32,
        mut clipping_path: Option<&mut Path>,
        fill_options: &FillRenderOptions,
    ) -> bool {
        for charpos in char_pos {
            let Some(path) = font.load_glyph_path(charpos.glyph_index, charpos.font_char_width)
            else {
                continue;
            };

            let matrix = Matrix::new(
                font_size,
                0.0,
                0.0,
                font_size,
                charpos.origin.x,
                charpos.origin.y,
            );
            let mut matrix = charpos.get_effective_matrix(&matrix);
            matrix.concat(text2user);

            let mut transformed_path = Path::clone(&path);
            transformed_path.transform(&matrix);
            if fill_color != 0 || stroke_color != 0 {
                let mut options = *fill_options;
                if fill_color != 0 {
                    options.fill_type = FillType::Winding;
                }
                options.text_mode = true;
                if !self.draw_path(
                    &transformed_path,
                    user2device,
                    graph_state,
                    fill_color,
                    stroke_color,
                    &options,
                ) {
                    return false;
                }
            }
            if let Some(clipping_path) = clipping_path.as_deref_mut() {
                clipping_path.append(&transformed_path, user2device);
            }
        }
        true
    }
}

#[cfg(test)]
#[path = "text_render_tests.rs"]
mod tests;
