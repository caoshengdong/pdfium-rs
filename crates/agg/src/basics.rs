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
// Ported from PDFium: third_party/agg23/agg_basics.h

/// `cover_type`: the coverage of one pixel, 0 to 255.
pub type CoverType = u8;

/// `cover_shift` of `cover_scale_e`.
pub const COVER_SHIFT: u32 = 8;
/// `cover_size` of `cover_scale_e`.
pub const COVER_SIZE: u32 = 1 << COVER_SHIFT;
/// `cover_mask` of `cover_scale_e`.
pub const COVER_MASK: u32 = COVER_SIZE - 1;
/// `cover_none` of `cover_scale_e`.
pub const COVER_NONE: u32 = 0;
/// `cover_full` of `cover_scale_e`.
pub const COVER_FULL: u32 = COVER_MASK;

/// `FXSYS_PI` of core/fxcrt/fx_system.h, the float nearest to pi.
pub const FXSYS_PI: f32 = core::f32::consts::PI;

/// `rect_base`: a rectangle of two corners, both inclusive.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RectBase<T> {
    pub x1: T,
    pub y1: T,
    pub x2: T,
    pub y2: T,
}

impl<T: Copy + PartialOrd> RectBase<T> {
    /// `rect_base::rect_base`
    pub const fn new(x1: T, y1: T, x2: T, y2: T) -> Self {
        Self { x1, y1, x2, y2 }
    }

    /// `rect_base::normalize`
    pub fn normalize(&mut self) -> &Self {
        if self.x1 > self.x2 {
            core::mem::swap(&mut self.x1, &mut self.x2);
        }
        if self.y1 > self.y2 {
            core::mem::swap(&mut self.y1, &mut self.y2);
        }
        self
    }

    /// `rect_base::clip`
    pub fn clip(&mut self, r: &Self) -> bool {
        if self.x2 > r.x2 {
            self.x2 = r.x2;
        }
        if self.y2 > r.y2 {
            self.y2 = r.y2;
        }
        if self.x1 < r.x1 {
            self.x1 = r.x1;
        }
        if self.y1 < r.y1 {
            self.y1 = r.y1;
        }
        self.x1 <= self.x2 && self.y1 <= self.y2
    }

    /// `rect_base::is_valid`
    pub fn is_valid(&self) -> bool {
        self.x1 <= self.x2 && self.y1 <= self.y2
    }
}

/// `intersect_rectangles`
pub fn intersect_rectangles<T: Copy + PartialOrd>(
    r1: &RectBase<T>,
    r2: &RectBase<T>,
) -> RectBase<T> {
    let mut r = *r1;
    if r.x2 > r2.x2 {
        r.x2 = r2.x2;
    }
    if r.y2 > r2.y2 {
        r.y2 = r2.y2;
    }
    if r.x1 < r2.x1 {
        r.x1 = r2.x1;
    }
    if r.y1 < r2.y1 {
        r.y1 = r2.y1;
    }
    r
}

/// `unite_rectangles`
pub fn unite_rectangles<T: Copy + PartialOrd>(r1: &RectBase<T>, r2: &RectBase<T>) -> RectBase<T> {
    let mut r = *r1;
    if r.x2 < r2.x2 {
        r.x2 = r2.x2;
    }
    if r.y2 < r2.y2 {
        r.y2 = r2.y2;
    }
    if r.x1 > r2.x1 {
        r.x1 = r2.x1;
    }
    if r.y1 > r2.y1 {
        r.y1 = r2.y1;
    }
    r
}

/// `rect`: `rect_base<int>`.
pub type Rect = RectBase<i32>;
/// `rect_d`: `rect_base<float>` (PDFium narrowed AGG's doubles to floats).
pub type RectD = RectBase<f32>;

/// `path_cmd_stop` of `path_commands_e`.
pub const PATH_CMD_STOP: u32 = 0;
/// `path_cmd_move_to` of `path_commands_e`.
pub const PATH_CMD_MOVE_TO: u32 = 1;
/// `path_cmd_line_to` of `path_commands_e`.
pub const PATH_CMD_LINE_TO: u32 = 2;
/// `path_cmd_curve3` of `path_commands_e`.
pub const PATH_CMD_CURVE3: u32 = 3;
/// `path_cmd_curve4` of `path_commands_e`.
pub const PATH_CMD_CURVE4: u32 = 4;
/// `path_cmd_curveN` of `path_commands_e`.
pub const PATH_CMD_CURVE_N: u32 = 5;
/// `path_cmd_catrom` of `path_commands_e`.
pub const PATH_CMD_CATROM: u32 = 6;
/// `path_cmd_ubspline` of `path_commands_e`.
pub const PATH_CMD_UBSPLINE: u32 = 7;
/// `path_cmd_end_poly` of `path_commands_e`.
pub const PATH_CMD_END_POLY: u32 = 0x0F;
/// `path_cmd_mask` of `path_commands_e`.
pub const PATH_CMD_MASK: u32 = 0x0F;

/// `path_flags_none` of `path_flags_e`.
pub const PATH_FLAGS_NONE: u32 = 0;
/// `path_flags_ccw` of `path_flags_e`.
pub const PATH_FLAGS_CCW: u32 = 0x10;
/// `path_flags_cw` of `path_flags_e`.
pub const PATH_FLAGS_CW: u32 = 0x20;
/// `path_flags_close` of `path_flags_e`.
pub const PATH_FLAGS_CLOSE: u32 = 0x40;
/// `path_flags_jr` of `path_flags_e`: PDFium's mark on a vertex that came out
/// of a curve, which makes the stroker join it with `miter_join_round`.
pub const PATH_FLAGS_JR: u32 = 0x80;
/// `path_flags_mask` of `path_flags_e`.
pub const PATH_FLAGS_MASK: u32 = 0xF0;

/// `is_vertex`
pub const fn is_vertex(c: u32) -> bool {
    let c = c & !PATH_FLAGS_JR;
    c >= PATH_CMD_MOVE_TO && c < PATH_CMD_END_POLY
}

/// `is_drawing`
pub const fn is_drawing(c: u32) -> bool {
    let c = c & !PATH_FLAGS_JR;
    c >= PATH_CMD_LINE_TO && c < PATH_CMD_END_POLY
}

/// `is_stop`
pub const fn is_stop(c: u32) -> bool {
    let c = c & !PATH_FLAGS_JR;
    c == PATH_CMD_STOP
}

/// `is_move_to`
pub const fn is_move_to(c: u32) -> bool {
    let c = c & !PATH_FLAGS_JR;
    c == PATH_CMD_MOVE_TO
}

/// `is_line_to`
pub const fn is_line_to(c: u32) -> bool {
    let c = c & !PATH_FLAGS_JR;
    c == PATH_CMD_LINE_TO
}

/// `is_curve`
pub const fn is_curve(c: u32) -> bool {
    let c = c & !PATH_FLAGS_JR;
    c == PATH_CMD_CURVE3 || c == PATH_CMD_CURVE4
}

/// `is_curve3`
pub const fn is_curve3(c: u32) -> bool {
    let c = c & !PATH_FLAGS_JR;
    c == PATH_CMD_CURVE3
}

/// `is_curve4`
pub const fn is_curve4(c: u32) -> bool {
    let c = c & !PATH_FLAGS_JR;
    c == PATH_CMD_CURVE4
}

/// `is_end_poly`
pub const fn is_end_poly(c: u32) -> bool {
    let c = c & !PATH_FLAGS_JR;
    (c & PATH_CMD_MASK) == PATH_CMD_END_POLY
}

/// `is_close`
pub const fn is_close(c: u32) -> bool {
    let c = c & !PATH_FLAGS_JR;
    (c & !(PATH_FLAGS_CW | PATH_FLAGS_CCW)) == (PATH_CMD_END_POLY | PATH_FLAGS_CLOSE)
}

/// `is_next_poly`
pub const fn is_next_poly(c: u32) -> bool {
    let c = c & !PATH_FLAGS_JR;
    is_stop(c) || is_move_to(c) || is_end_poly(c)
}

/// `is_cw`
pub const fn is_cw(c: u32) -> bool {
    let c = c & !PATH_FLAGS_JR;
    (c & PATH_FLAGS_CW) != 0
}

/// `is_ccw`
pub const fn is_ccw(c: u32) -> bool {
    let c = c & !PATH_FLAGS_JR;
    (c & PATH_FLAGS_CCW) != 0
}

/// `is_oriented`
pub const fn is_oriented(c: u32) -> bool {
    let c = c & !PATH_FLAGS_JR;
    (c & (PATH_FLAGS_CW | PATH_FLAGS_CCW)) != 0
}

/// `is_closed`
pub const fn is_closed(c: u32) -> bool {
    let c = c & !PATH_FLAGS_JR;
    (c & PATH_FLAGS_CLOSE) != 0
}

/// `get_close_flag`
pub const fn get_close_flag(c: u32) -> u32 {
    let c = c & !PATH_FLAGS_JR;
    c & PATH_FLAGS_CLOSE
}

/// `clear_orientation`
pub const fn clear_orientation(c: u32) -> u32 {
    let c = c & !PATH_FLAGS_JR;
    c & !(PATH_FLAGS_CW | PATH_FLAGS_CCW)
}

/// `get_orientation`
pub const fn get_orientation(c: u32) -> u32 {
    let c = c & !PATH_FLAGS_JR;
    c & (PATH_FLAGS_CW | PATH_FLAGS_CCW)
}

/// `set_orientation`
pub const fn set_orientation(c: u32, o: u32) -> u32 {
    let c = c & !PATH_FLAGS_JR;
    clear_orientation(c) | o
}

/// `point_type`
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PointType {
    pub x: f32,
    pub y: f32,
    pub flag: u32,
}

impl PointType {
    /// `point_type::point_type`
    pub const fn new(x: f32, y: f32, flag: u32) -> Self {
        Self { x, y, flag }
    }
}

/// `vertex_type`
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct VertexType {
    pub x: f32,
    pub y: f32,
    pub cmd: u32,
}

impl VertexType {
    /// `vertex_type::vertex_type`
    pub const fn new(x: f32, y: f32, cmd: u32) -> Self {
        Self { x, y, cmd }
    }
}

/// The `VertexSource` concept of AGG's templates: anything with `rewind` and
/// `vertex`, such as `path_storage`, `curve4`, `conv_stroke` and `conv_dash`.
pub trait VertexSource {
    /// `rewind`: starts over at the path `path_id`.
    fn rewind(&mut self, path_id: u32);

    /// `vertex`: writes the next vertex to `x` and `y` and returns its path
    /// command. As in the original, a source may leave `x` and `y` as they
    /// were when it returns a command that is not a vertex.
    fn vertex(&mut self, x: &mut f32, y: &mut f32) -> u32;
}

impl<V: VertexSource + ?Sized> VertexSource for &mut V {
    fn rewind(&mut self, path_id: u32) {
        (**self).rewind(path_id);
    }

    fn vertex(&mut self, x: &mut f32, y: &mut f32) -> u32 {
        (**self).vertex(x, y)
    }
}
