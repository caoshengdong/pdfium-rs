// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/render/cpdf_textrenderer.cpp, cpdf_textrenderer.h

//! `CPDF_TextRenderer`: draws text of a PDF font, but not of a Type 3 font.

use font::Font;
use fxcrt::Matrix;
use fxge::device::RenderDevice;
use fxge::dib::Argb;
use fxge::fill_render_options::FillRenderOptions;
use fxge::graphstate::GraphStateData;
use fxge::path::Path;
use fxge::{AliasingType, TextCharPos, TextRenderOptions};

use crate::renderoptions::RenderOptions;

/// `GetFont`: `None` for a fallback font that there is not.
fn get_font(font: &Font, position: i32) -> Option<&fxge::Font> {
    if position == -1 {
        Some(font.get_font())
    } else {
        font.get_font_fallback(position)
    }
}

/// `GetTextRenderOptionsHelper`
fn get_text_render_options(font: &Font, options: &RenderOptions) -> TextRenderOptions {
    let options = options.get_options();
    let mut text_options = TextRenderOptions::default();
    if font.is_cid_font() {
        text_options.font_is_cid = true;
    }
    if options.no_text_smooth {
        text_options.aliasing_type = AliasingType::Aliasing;
    } else if options.clear_type {
        text_options.aliasing_type = AliasingType::Lcd;
    }
    if options.no_native_text {
        text_options.native_text = false;
    }
    text_options
}

/// Calls `draw` for each run of glyphs that are of the same font: what the
/// loops of `DrawTextPath` and `DrawNormalText` do. False if one failed.
fn for_each_run(
    font: &Font,
    pos: &[TextCharPos],
    mut draw: impl FnMut(&[TextCharPos], &fxge::Font) -> bool,
) -> bool {
    let mut all_drawn = true;
    for run in pos.chunk_by(|a, b| a.fallback_font_position == b.fallback_font_position) {
        let Some(font) = get_font(font, run[0].fallback_font_position) else {
            continue;
        };
        all_drawn &= draw(run, font);
    }
    all_drawn
}

/// `CPDF_TextRenderer::DrawTextPath`: draws the outlines of the glyphs, and
/// adds them to `clipping_path`.
#[allow(clippy::too_many_arguments)]
pub fn draw_text_path(
    device: &mut RenderDevice,
    char_codes: &[u32],
    char_pos: &[f32],
    font: &Font,
    font_size: f32,
    text2user: &Matrix,
    user2device: Option<&Matrix>,
    graph_state: Option<&GraphStateData>,
    fill_argb: Argb,
    stroke_argb: Argb,
    mut clipping_path: Option<&mut Path>,
    fill_options: &FillRenderOptions,
) -> bool {
    let pos = font.get_char_pos_list(char_codes, char_pos, font_size);
    for_each_run(font, &pos, |run, font| {
        device.draw_text_path(
            run,
            font,
            font_size,
            text2user,
            user2device,
            graph_state,
            fill_argb,
            stroke_argb,
            clipping_path.as_deref_mut(),
            fill_options,
        )
    })
}

/// `CPDF_TextRenderer::DrawTextString`: draws a string at (`origin_x`,
/// `origin_y`) of the device.
#[allow(clippy::too_many_arguments)]
pub fn draw_text_string(
    device: &mut RenderDevice,
    origin_x: f32,
    origin_y: f32,
    font: &Font,
    font_size: f32,
    matrix: &Matrix,
    string: &[u8],
    fill_argb: Argb,
    options: &RenderOptions,
) {
    if font.is_type3_font() {
        return;
    }

    let char_count = font.count_char(string);
    let mut offset = 0;
    let mut codes = Vec::with_capacity(char_count);
    let mut positions = Vec::with_capacity(char_count);
    let mut cur_pos = 0.0_f32;
    for _ in 0..char_count {
        let code = font.get_next_char(string, &mut offset);
        codes.push(code);
        positions.push(cur_pos);
        cur_pos += font.get_char_width(code) as f32 * font_size / 1000.0;
    }
    let new_matrix = Matrix {
        e: origin_x,
        f: origin_y,
        ..*matrix
    };
    draw_normal_text(
        device,
        &codes,
        &positions,
        font,
        font_size,
        &new_matrix,
        fill_argb,
        options,
    );
}

/// `CPDF_TextRenderer::DrawNormalText`: draws the glyphs filled.
#[allow(clippy::too_many_arguments)]
pub fn draw_normal_text(
    device: &mut RenderDevice,
    char_codes: &[u32],
    char_pos: &[f32],
    font: &Font,
    font_size: f32,
    text2device: &Matrix,
    fill_argb: Argb,
    options: &RenderOptions,
) -> bool {
    let pos = font.get_char_pos_list(char_codes, char_pos, font_size);
    let text_options = get_text_render_options(font, options);
    for_each_run(font, &pos, |run, font| {
        device.draw_normal_text(run, font, font_size, text2device, fill_argb, &text_options)
    })
}
