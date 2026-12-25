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
// Ported from PDFium: third_party/agg23/agg_render_scanlines.h

use crate::rasterizer_scanline_aa::{RasterizerScanlineAa, Scanline};

/// The `Rasterizer` concept of `render_scanlines`:
/// `rasterizer_scanline_aa` in PDFium's copy.
pub trait Rasterizer {
    /// `rewind_scanlines`
    fn rewind_scanlines(&mut self) -> bool;
    /// `min_x`
    fn min_x(&self) -> i32;
    /// `max_x`
    fn max_x(&self) -> i32;
    /// `sweep_scanline`
    fn sweep_scanline<Sl: Scanline + ?Sized>(&mut self, sl: &mut Sl, no_smooth: bool) -> bool;
}

impl Rasterizer for RasterizerScanlineAa {
    fn rewind_scanlines(&mut self) -> bool {
        RasterizerScanlineAa::rewind_scanlines(self)
    }

    fn min_x(&self) -> i32 {
        RasterizerScanlineAa::min_x(self)
    }

    fn max_x(&self) -> i32 {
        RasterizerScanlineAa::max_x(self)
    }

    fn sweep_scanline<Sl: Scanline + ?Sized>(&mut self, sl: &mut Sl, no_smooth: bool) -> bool {
        RasterizerScanlineAa::sweep_scanline(self, sl, no_smooth)
    }
}

/// The `Renderer` concept of `render_scanlines`: what is given each scanline
/// that has something on it. In PDFium these are `CFX_AggRenderer` and
/// `RendererScanLineAaOffset` of the device driver, and
/// `renderer_scanline_aa`.
pub trait ScanlineRenderer<Sl: ?Sized> {
    /// `prepare`: called once before the scanlines, with the longest span
    /// there can be.
    fn prepare(&mut self, max_span_len: u32);
    /// `render`
    fn render(&mut self, sl: &Sl);
}

/// `render_scanlines`: sweeps the rasterizer and hands each scanline to the
/// renderer. With `no_smooth` a pixel is either covered or not.
///
/// `render_all_paths` of the same file is left out: it calls
/// `render_scanlines` with three arguments, which PDFium's copy does not
/// have, so it cannot be instantiated there.
pub fn render_scanlines<Ras, Sl, Ren>(ras: &mut Ras, sl: &mut Sl, ren: &mut Ren, no_smooth: bool)
where
    Ras: Rasterizer + ?Sized,
    Sl: Scanline + ?Sized,
    Ren: ScanlineRenderer<Sl> + ?Sized,
{
    if ras.rewind_scanlines() {
        sl.reset(ras.min_x(), ras.max_x());
        ren.prepare(ras.max_x().wrapping_sub(ras.min_x()).wrapping_add(2) as u32);
        while ras.sweep_scanline(sl, no_smooth) {
            ren.render(sl);
        }
    }
}
