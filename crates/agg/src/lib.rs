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
// Ported from PDFium: third_party/agg23

//! Anti-Grain Geometry 2.3 as PDFium carries it (third_party/agg23): the
//! rasterizer PDFium's software renderer draws every path and glyph with.
//!
//! The arithmetic is that of the original, so that the coverage of every
//! pixel is the same: 24.8 fixed point coordinates, `int` cells, single
//! precision floats.
//!
//! How `core/fxge/agg/cfx_agg_devicedriver.cpp` uses it:
//!
//! ```
//! use agg::{
//!     ConvStroke, FillingRule, Gray8, LineCap, LineJoin, PathStorage, PixfmtGray8,
//!     RasterizerScanlineAa, RendererBase, RenderingBuffer, ScanlineU8,
//! };
//!
//! let mut path = PathStorage::new();
//! path.move_to(2.0, 2.0);
//! path.line_to(14.0, 2.0);
//! path.line_to(8.0, 14.0);
//! path.end_poly();
//!
//! // Fill.
//! let mut rasterizer = RasterizerScanlineAa::new();
//! rasterizer.clip_box(0.0, 0.0, 16.0, 16.0);
//! rasterizer.add_path(&mut path, 0);
//! rasterizer.filling_rule(FillingRule::NonZero);
//!
//! // Sweep the scanlines into an 8-bit mask.
//! let mut mask = vec![0u8; 16 * 16];
//! let mut raw_buf = RenderingBuffer::new(&mut mask, 16, 16, 16);
//! let mut pixel_buf = PixfmtGray8::new(&mut raw_buf);
//! let mut base_buf = RendererBase::new(&mut pixel_buf);
//! let mut scanline = ScanlineU8::new();
//! if rasterizer.rewind_scanlines() {
//!     scanline.reset(rasterizer.min_x(), rasterizer.max_x());
//!     while rasterizer.sweep_scanline(&mut scanline, false) {
//!         for span in scanline.begin() {
//!             base_buf.blend_solid_hspan(
//!                 i32::from(span.x),
//!                 scanline.y(),
//!                 i32::from(span.len),
//!                 &Gray8::opaque(255),
//!                 scanline.covers(span),
//!             );
//!         }
//!     }
//! }
//! assert_eq!(mask[5 * 16 + 8], 255);
//!
//! // Stroke.
//! let mut stroke = ConvStroke::<PathStorage>::new(&mut path);
//! stroke.set_line_join(LineJoin::MiterRevert);
//! stroke.set_line_cap(LineCap::Butt);
//! stroke.set_miter_limit(10.0);
//! stroke.set_width(1.5);
//! let mut rasterizer = RasterizerScanlineAa::new();
//! rasterizer.add_path_transformed(&mut stroke, None, 0);
//! assert!(rasterizer.rewind_scanlines());
//! ```

pub mod array;
pub mod basics;
pub mod clip_liang_barsky;
pub mod color_gray;
pub mod conv_adaptor_vcgen;
pub mod conv_dash;
pub mod conv_stroke;
pub mod curves;
pub mod math;
pub mod math_stroke;
pub mod path_storage;
pub mod pixfmt_gray;
pub mod rasterizer_scanline_aa;
pub mod render_scanlines;
pub mod renderer_base;
pub mod renderer_scanline;
pub mod rendering_buffer;
pub mod scanline_u;
pub mod shorten_path;
pub mod vcgen_dash;
pub mod vcgen_stroke;
pub mod vertex_sequence;

pub use array::{PodAllocation, PodAllocator, PodArray, PodDeque};
pub use basics::*;
pub use clip_liang_barsky::{ClipCoord, clip_liang_barsky, clipping_flags};
pub use color_gray::Gray8;
pub use conv_adaptor_vcgen::{ConvAdaptorVcgen, Generator, Markers, NullMarkers};
pub use conv_dash::ConvDash;
pub use conv_stroke::ConvStroke;
pub use curves::{Curve4, Curve4Div, Curve4Points};
pub use math::{
    INTERSECTION_EPSILON, calc_distance, calc_intersection, calc_line_point_distance,
    calc_point_location,
};
pub use math_stroke::{
    InnerJoin, LineCap, LineJoin, STROKE_THETA, VertexConsumer, stroke_calc_arc, stroke_calc_cap,
    stroke_calc_join, stroke_calc_miter,
};
pub use path_storage::{PathStorage, PathStorageVertexSource};
pub use pixfmt_gray::{Blender, BlenderGray, BlenderGray8, PixelFormatsGray, PixfmtGray8};
pub use rasterizer_scanline_aa::{
    CellAa, FillingRule, OutlineAa, POLY_BASE_MASK, POLY_BASE_SHIFT, POLY_BASE_SIZE,
    RasterizerScanlineAa, Scanline, ScanlineHitTest, poly_coord,
};
pub use render_scanlines::{Rasterizer, ScanlineRenderer, render_scanlines};
pub use renderer_base::{PixelFormat, RendererBase};
pub use renderer_scanline::{BaseRenderer, RendererScanlineAa, SpanGenerator};
pub use rendering_buffer::{RenderingBuffer, RowData, SpanData};
pub use scanline_u::{Cover, ScanlineU, ScanlineU8, Span};
pub use shorten_path::shorten_path;
pub use vcgen_dash::VcgenDash;
pub use vcgen_stroke::VcgenStroke;
pub use vertex_sequence::{
    DistVertex, VERTEX_DIST_EPSILON, VertexDist, VertexDistCmd, VertexSequence,
};
