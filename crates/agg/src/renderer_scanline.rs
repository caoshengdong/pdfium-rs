//----------------------------------------------------------------------------
// Anti-Grain Geometry - Version 2.3
// Copyright (C) 2002-2005 Maxim Shemanarev (http://www.antigrain.com)
//
// Permission to copy, use, modify, sell and distribute this software
// is granted provided this copyright notice appears in all copies.
// This software is provided "as is" without express or implied
// warranty, and with no claim as to its suitability for any purpose.
//
//----------------------------------------------------------------------------
// Contact: mcseem@antigrain.com
//          mcseemagg@yahoo.com
//          http://www.antigrain.com
//----------------------------------------------------------------------------
//
// Ported from PDFium: third_party/agg23/agg_renderer_scanline.h

use crate::basics::CoverType;
use crate::render_scanlines::ScanlineRenderer;
use crate::scanline_u::ScanlineU;

/// The `BaseRenderer` concept of `renderer_scanline_aa`. PDFium's
/// `renderer_base` lacks `blend_color_hspan_no_clip` and so is not one;
/// nothing in PDFium instantiates `renderer_scanline_aa`.
pub trait BaseRenderer {
    /// `color_type`
    type ColorType;
    /// `first_clip_box`
    fn first_clip_box(&mut self);
    /// `next_clip_box`
    fn next_clip_box(&mut self) -> bool;
    /// `xmin`
    fn xmin(&self) -> i32;
    /// `ymin`
    fn ymin(&self) -> i32;
    /// `xmax`
    fn xmax(&self) -> i32;
    /// `ymax`
    fn ymax(&self) -> i32;
    /// `blend_color_hspan_no_clip`: `len` pixels from (x, y) to the right,
    /// each with its own color and, where `covers` is given, its own
    /// coverage; without it they all have the coverage `cover`.
    fn blend_color_hspan_no_clip(
        &mut self,
        x: i32,
        y: i32,
        len: u32,
        colors: &[Self::ColorType],
        covers: Option<&[CoverType]>,
        cover: CoverType,
    );
}

/// The `SpanGenerator` concept of `renderer_scanline_aa`.
pub trait SpanGenerator {
    /// `color_type`
    type ColorType;
    /// `prepare`
    fn prepare(&mut self, max_span_len: u32);
    /// `generate`: the colors of `len` pixels from (x, y) to the right.
    fn generate(&mut self, x: i32, y: i32, len: u32) -> &[Self::ColorType];
}

/// `renderer_scanline_aa`: renders scanlines with the colors a span
/// generator makes.
#[derive(Debug)]
pub struct RendererScanlineAa<'a, BR, SG> {
    ren: &'a mut BR,
    span_gen: &'a mut SG,
}

impl<'a, BR, SG> RendererScanlineAa<'a, BR, SG>
where
    BR: BaseRenderer,
    SG: SpanGenerator<ColorType = BR::ColorType>,
{
    /// `renderer_scanline_aa::renderer_scanline_aa(base_ren_type& ren,
    /// span_gen_type& span_gen)`
    pub fn new(ren: &'a mut BR, span_gen: &'a mut SG) -> Self {
        Self { ren, span_gen }
    }

    /// `renderer_scanline_aa::attach`
    pub fn attach(&mut self, ren: &'a mut BR, span_gen: &'a mut SG) {
        self.ren = ren;
        self.span_gen = span_gen;
    }

    /// `renderer_scanline_aa::prepare`
    pub fn prepare(&mut self, max_span_len: u32) {
        self.span_gen.prepare(max_span_len);
    }

    /// `renderer_scanline_aa::render`
    pub fn render(&mut self, sl: &ScanlineU<CoverType>) {
        let y = sl.y();
        self.ren.first_clip_box();
        loop {
            let xmin = self.ren.xmin();
            let xmax = self.ren.xmax();
            if y >= self.ren.ymin() && y <= self.ren.ymax() {
                for span in sl.begin() {
                    let mut x = i32::from(span.x);
                    let mut len = i32::from(span.len);
                    let mut solid = false;
                    let mut covers = sl.covers(span);
                    if len < 0 {
                        solid = true;
                        len = -len;
                    }
                    if x < xmin {
                        len = len.wrapping_sub(xmin.wrapping_sub(x));
                        if !solid {
                            covers = covers
                                .get(xmin.wrapping_sub(x) as u32 as usize..)
                                .unwrap_or(&[]);
                        }
                        x = xmin;
                    }
                    if len > 0 {
                        if x.wrapping_add(len) > xmax {
                            len = xmax.wrapping_sub(x).wrapping_add(1);
                        }
                        if len > 0 {
                            let colors = self.span_gen.generate(x, y, len as u32);
                            self.ren.blend_color_hspan_no_clip(
                                x,
                                y,
                                len as u32,
                                colors,
                                if solid { None } else { Some(covers) },
                                covers.first().copied().unwrap_or(0),
                            );
                        }
                    }
                }
            }
            if !self.ren.next_clip_box() {
                break;
            }
        }
    }
}

impl<BR, SG> ScanlineRenderer<ScanlineU<CoverType>> for RendererScanlineAa<'_, BR, SG>
where
    BR: BaseRenderer,
    SG: SpanGenerator<ColorType = BR::ColorType>,
{
    fn prepare(&mut self, max_span_len: u32) {
        RendererScanlineAa::prepare(self, max_span_len);
    }

    fn render(&mut self, sl: &ScanlineU<CoverType>) {
        RendererScanlineAa::render(self, sl);
    }
}
