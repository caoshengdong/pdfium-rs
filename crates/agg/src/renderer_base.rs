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
// Ported from PDFium: third_party/agg23/agg_renderer_base.h

use crate::basics::{CoverType, Rect};

/// The `PixelFormat` concept of `renderer_base`: `pixel_formats_gray` in
/// PDFium's copy.
pub trait PixelFormat {
    /// `color_type`
    type ColorType;
    /// `width`
    fn width(&self) -> u32;
    /// `height`
    fn height(&self) -> u32;
    /// `blend_hline`: `len` pixels from (x, y) to the right, all with the
    /// coverage `cover`.
    fn blend_hline(&mut self, x: i32, y: i32, len: u32, c: &Self::ColorType, cover: CoverType);
    /// `blend_solid_hspan`: `len` pixels from (x, y) to the right, each with
    /// its own coverage.
    fn blend_solid_hspan(
        &mut self,
        x: i32,
        y: i32,
        len: u32,
        c: &Self::ColorType,
        covers: &[CoverType],
    );
}

/// `renderer_base`: clips what is drawn to the bounds of a pixel format.
#[derive(Debug)]
pub struct RendererBase<'a, PF> {
    ren: &'a mut PF,
    clip_box: Rect,
}

impl<'a, PF: PixelFormat> RendererBase<'a, PF> {
    /// `renderer_base::renderer_base(pixfmt_type& ren)`
    pub fn new(ren: &'a mut PF) -> Self {
        let clip_box = Self::bounds(ren);
        Self { ren, clip_box }
    }

    /// `rect(0, 0, ren.width() - 1, ren.height() - 1)`, the subtractions
    /// being unsigned.
    fn bounds(ren: &PF) -> Rect {
        Rect::new(
            0,
            0,
            ren.width().wrapping_sub(1) as i32,
            ren.height().wrapping_sub(1) as i32,
        )
    }

    /// `renderer_base::attach`
    pub fn attach(&mut self, ren: &'a mut PF) {
        self.clip_box = Self::bounds(ren);
        self.ren = ren;
    }

    /// `renderer_base::ren`
    pub fn ren(&self) -> &PF {
        self.ren
    }

    /// `renderer_base::ren`
    pub fn ren_mut(&mut self) -> &mut PF {
        self.ren
    }

    /// `renderer_base::width`
    pub fn width(&self) -> u32 {
        self.ren.width()
    }

    /// `renderer_base::height`
    pub fn height(&self) -> u32 {
        self.ren.height()
    }

    /// `renderer_base::first_clip_box`
    pub fn first_clip_box(&mut self) {}

    /// `renderer_base::next_clip_box`
    pub fn next_clip_box(&mut self) -> bool {
        false
    }

    /// `renderer_base::clip_box`
    pub fn clip_box(&self) -> &Rect {
        &self.clip_box
    }

    /// `renderer_base::xmin`
    pub fn xmin(&self) -> i32 {
        self.clip_box.x1
    }

    /// `renderer_base::ymin`
    pub fn ymin(&self) -> i32 {
        self.clip_box.y1
    }

    /// `renderer_base::xmax`
    pub fn xmax(&self) -> i32 {
        self.clip_box.x2
    }

    /// `renderer_base::ymax`
    pub fn ymax(&self) -> i32 {
        self.clip_box.y2
    }

    /// `renderer_base::bounding_clip_box`
    pub fn bounding_clip_box(&self) -> &Rect {
        &self.clip_box
    }

    /// `renderer_base::bounding_xmin`
    pub fn bounding_xmin(&self) -> i32 {
        self.clip_box.x1
    }

    /// `renderer_base::bounding_ymin`
    pub fn bounding_ymin(&self) -> i32 {
        self.clip_box.y1
    }

    /// `renderer_base::bounding_xmax`
    pub fn bounding_xmax(&self) -> i32 {
        self.clip_box.x2
    }

    /// `renderer_base::bounding_ymax`
    pub fn bounding_ymax(&self) -> i32 {
        self.clip_box.y2
    }

    /// `renderer_base::blend_hline`: the pixels `x1..=x2` of the row `y`,
    /// all with the coverage `cover`.
    pub fn blend_hline(&mut self, x1: i32, y: i32, x2: i32, c: &PF::ColorType, cover: CoverType) {
        let mut x1 = x1;
        let mut x2 = x2;
        if x1 > x2 {
            core::mem::swap(&mut x1, &mut x2);
        }
        if y > self.ymax() {
            return;
        }
        if y < self.ymin() {
            return;
        }
        if x1 > self.xmax() {
            return;
        }
        if x2 < self.xmin() {
            return;
        }
        if x1 < self.xmin() {
            x1 = self.xmin();
        }
        if x2 > self.xmax() {
            x2 = self.xmax();
        }
        self.ren
            .blend_hline(x1, y, x2.wrapping_sub(x1).wrapping_add(1) as u32, c, cover);
    }

    /// `renderer_base::blend_solid_hspan`: `len` pixels from (x, y) to the
    /// right, each with its own coverage.
    pub fn blend_solid_hspan(
        &mut self,
        x: i32,
        y: i32,
        len: i32,
        c: &PF::ColorType,
        covers: &[CoverType],
    ) {
        let mut x = x;
        let mut len = len;
        let mut covers = covers;
        if y > self.ymax() {
            return;
        }
        if y < self.ymin() {
            return;
        }
        if x < self.xmin() {
            let skip = self.xmin().wrapping_sub(x);
            len = len.wrapping_sub(skip);
            if len <= 0 {
                return;
            }
            covers = covers.get(skip as u32 as usize..).unwrap_or(&[]);
            x = self.xmin();
        }
        if x.wrapping_add(len) > self.xmax() {
            len = self.xmax().wrapping_sub(x).wrapping_add(1);
            if len <= 0 {
                return;
            }
        }
        self.ren.blend_solid_hspan(x, y, len as u32, c, covers);
    }
}
