// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcrt/fx_coordinates.cpp, fx_coordinates.h,
// fx_coordinates_test_support.cpp (as the `Display` implementations)

//! Points, sizes, rectangles and the affine matrix.
//!
//! All float arithmetic is `f32`, evaluated in the order PDFium writes it and
//! without fused multiply-add (Chromium builds PDFium with
//! `-ffp-contract=off`), so results are bit-identical to the C++ except for
//! `sin`/`cos`/`hypot`, which come from Rust's libm.
//!
//! Integer arithmetic that is undefined behaviour in C++ when it overflows
//! (`right - left`, `left += dx`) wraps here, so no input can panic.

use std::fmt;
use std::ops::{Add, AddAssign, Div, DivAssign, Mul, MulAssign, Sub, SubAssign};

use crate::system::fxsys_roundf;

/// `std::min` for floats: returns `a` unless `b < a`. Unlike `f32::min` this
/// keeps C++'s behaviour for NaN (a NaN in `a` stays, a NaN in `b` is ignored).
#[inline]
fn fmin(a: f32, b: f32) -> f32 {
    if b < a { b } else { a }
}

/// `std::max` for floats: returns `a` unless `a < b`.
#[inline]
fn fmax(a: f32, b: f32) -> f32 {
    if a < b { b } else { a }
}

/// `pdfium::saturated_cast<int>`: NaN is 0, out of range clamps. This is what
/// Rust's `as` does; the function only names it.
#[inline]
fn saturated_cast_i32(v: f32) -> i32 {
    v as i32
}

/// `FX_SAFE_INT32 safe = f; safe.IsValid()`: a float is a valid `int32_t` when
/// it is not NaN and truncates into range.
#[inline]
fn checked_i32_from_f32(v: f32) -> Option<i32> {
    // -2^31 is exactly representable; the largest float below 2^31 is
    // 2147483520, so "< 2^31" is the upper bound.
    if v >= -2_147_483_648.0_f32 && v < 2_147_483_648.0_f32 {
        Some(v as i32)
    } else {
        None
    }
}

fn match_float_range(f1: f32, f2: f32) -> (i32, i32) {
    let length = (f2 - f1).ceil();
    let f1_floor = f1.floor();
    let f1_ceil = f1.ceil();
    let error1 = f1 - f1_floor + (f2 - f1_floor - length).abs();
    let error2 = f1_ceil - f1 + (f2 - f1_ceil - length).abs();
    let start = if error1 > error2 { f1_ceil } else { f1_floor };
    match (
        checked_i32_from_f32(start),
        checked_i32_from_f32(start + length),
    ) {
        (Some(i1), Some(i2)) => (i1, i2),
        _ => (0, 0),
    }
}

macro_rules! point_type {
    ($(#[$doc:meta])* $name:ident, $t:ty, $add:expr, $sub:expr) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Default)]
        pub struct $name {
            pub x: $t,
            pub y: $t,
        }

        impl $name {
            #[inline]
            pub const fn new(x: $t, y: $t) -> Self {
                Self { x, y }
            }
        }

        impl Add for $name {
            type Output = Self;
            #[inline]
            fn add(self, other: Self) -> Self {
                Self::new($add(self.x, other.x), $add(self.y, other.y))
            }
        }

        impl Sub for $name {
            type Output = Self;
            #[inline]
            fn sub(self, other: Self) -> Self {
                Self::new($sub(self.x, other.x), $sub(self.y, other.y))
            }
        }

        impl AddAssign for $name {
            #[inline]
            fn add_assign(&mut self, other: Self) {
                *self = *self + other;
            }
        }

        impl SubAssign for $name {
            #[inline]
            fn sub_assign(&mut self, other: Self) {
                *self = *self - other;
            }
        }
    };
}

point_type!(
    /// `CFX_Point16` (`CFX_PTemplate<int16_t>`). Arithmetic wraps.
    Point16,
    i16,
    i16::wrapping_add,
    i16::wrapping_sub
);
point_type!(
    /// `CFX_Point` (`CFX_PTemplate<int32_t>`). Arithmetic wraps.
    Point,
    i32,
    i32::wrapping_add,
    i32::wrapping_sub
);
point_type!(
    /// `CFX_PointF` (`CFX_PTemplate<float>`).
    PointF,
    f32,
    |a: f32, b: f32| a + b,
    |a: f32, b: f32| a - b
);

impl Eq for Point16 {}
impl Eq for Point {}

/// `operator*(float, CFX_PointF)`.
impl Mul<PointF> for f32 {
    type Output = PointF;
    #[inline]
    fn mul(self, p: PointF) -> PointF {
        PointF::new(self * p.x, self * p.y)
    }
}

macro_rules! size_type {
    ($(#[$doc:meta])* $name:ident, $t:ty, $zero:expr, $add:expr, $sub:expr, $mul:expr, $div:expr) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Default)]
        pub struct $name {
            pub width: $t,
            pub height: $t,
        }

        impl $name {
            #[inline]
            pub const fn new(width: $t, height: $t) -> Self {
                Self { width, height }
            }

            /// `clear`
            #[inline]
            pub fn clear(&mut self) {
                self.width = $zero;
                self.height = $zero;
            }
        }

        impl Add for $name {
            type Output = Self;
            #[inline]
            fn add(self, o: Self) -> Self {
                Self::new($add(self.width, o.width), $add(self.height, o.height))
            }
        }

        impl Sub for $name {
            type Output = Self;
            #[inline]
            fn sub(self, o: Self) -> Self {
                Self::new($sub(self.width, o.width), $sub(self.height, o.height))
            }
        }

        impl Mul<$t> for $name {
            type Output = Self;
            #[inline]
            fn mul(self, factor: $t) -> Self {
                Self::new($mul(self.width, factor), $mul(self.height, factor))
            }
        }

        impl Div<$t> for $name {
            type Output = Self;
            #[inline]
            fn div(self, divisor: $t) -> Self {
                Self::new($div(self.width, divisor), $div(self.height, divisor))
            }
        }

        impl AddAssign for $name {
            #[inline]
            fn add_assign(&mut self, o: Self) {
                *self = *self + o;
            }
        }

        impl SubAssign for $name {
            #[inline]
            fn sub_assign(&mut self, o: Self) {
                *self = *self - o;
            }
        }

        impl MulAssign<$t> for $name {
            #[inline]
            fn mul_assign(&mut self, factor: $t) {
                *self = *self * factor;
            }
        }

        impl DivAssign<$t> for $name {
            #[inline]
            fn div_assign(&mut self, divisor: $t) {
                *self = *self / divisor;
            }
        }
    };
}

size_type!(
    /// `CFX_Size` (`CFX_STemplate<int32_t>`). Arithmetic wraps; dividing by
    /// zero, which is undefined in C++, gives 0.
    Size,
    i32,
    0,
    i32::wrapping_add,
    i32::wrapping_sub,
    i32::wrapping_mul,
    |a: i32, b: i32| if b == 0 { 0 } else { a.wrapping_div(b) }
);
size_type!(
    /// `CFX_SizeF` (`CFX_STemplate<float>`).
    SizeF,
    f32,
    0.0,
    |a: f32, b: f32| a + b,
    |a: f32, b: f32| a - b,
    |a: f32, b: f32| a * b,
    |a: f32, b: f32| a / b
);

impl Eq for Size {}

impl Size {
    /// `As<float>`
    #[inline]
    pub fn as_size_f(&self) -> SizeF {
        SizeF::new(self.width as f32, self.height as f32)
    }
}

impl SizeF {
    /// `As<int32_t>`: a `static_cast`, which truncates (and here saturates
    /// where C++ would be undefined).
    #[inline]
    pub fn as_size(&self) -> Size {
        Size::new(self.width as i32, self.height as i32)
    }
}

/// `CFX_VectorF` (`CFX_VTemplate<float>`): a point used as a direction.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct VectorF {
    pub x: f32,
    pub y: f32,
}

impl VectorF {
    #[inline]
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    /// `CFX_VTemplate(point1, point2)`: the vector from `point1` to `point2`.
    #[inline]
    pub fn from_points(point1: PointF, point2: PointF) -> Self {
        Self::new(point2.x - point1.x, point2.y - point1.y)
    }

    /// `Length`
    #[inline]
    pub fn length(&self) -> f32 {
        self.x.hypot(self.y)
    }

    /// `Normalize`: scales to unit length; a vector shorter than 0.0001 is
    /// left alone.
    pub fn normalize(&mut self) {
        let len = self.length();
        if len < 0.0001 {
            return;
        }
        self.x /= len;
        self.y /= len;
    }
}

impl From<PointF> for VectorF {
    #[inline]
    fn from(p: PointF) -> Self {
        Self::new(p.x, p.y)
    }
}

impl From<VectorF> for PointF {
    #[inline]
    fn from(v: VectorF) -> Self {
        Self::new(v.x, v.y)
    }
}

impl Add for VectorF {
    type Output = Self;
    #[inline]
    fn add(self, o: Self) -> Self {
        Self::new(self.x + o.x, self.y + o.y)
    }
}

impl Sub for VectorF {
    type Output = Self;
    #[inline]
    fn sub(self, o: Self) -> Self {
        Self::new(self.x - o.x, self.y - o.y)
    }
}

impl AddAssign for VectorF {
    #[inline]
    fn add_assign(&mut self, o: Self) {
        *self = *self + o;
    }
}

impl SubAssign for VectorF {
    #[inline]
    fn sub_assign(&mut self, o: Self) {
        *self = *self - o;
    }
}

/// `FX_RECT`: an integer rectangle given by left, top, right, bottom, with the
/// y-axis running downwards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    #[inline]
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    /// `Width`
    #[inline]
    pub fn width(&self) -> i32 {
        self.right.wrapping_sub(self.left)
    }

    /// `Height`
    #[inline]
    pub fn height(&self) -> i32 {
        self.bottom.wrapping_sub(self.top)
    }

    /// `IsEmpty`
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.right <= self.left || self.bottom <= self.top
    }

    /// `Valid`: whether width and height can be computed without overflow.
    pub fn valid(&self) -> bool {
        self.right.checked_sub(self.left).is_some() && self.bottom.checked_sub(self.top).is_some()
    }

    /// `Normalize`
    pub fn normalize(&mut self) {
        if self.left > self.right {
            std::mem::swap(&mut self.left, &mut self.right);
        }
        if self.top > self.bottom {
            std::mem::swap(&mut self.top, &mut self.bottom);
        }
    }

    /// `Intersect(const FX_RECT&)`
    pub fn intersect(&mut self, src: &Rect) {
        let mut src_n = *src;
        src_n.normalize();
        self.normalize();
        self.left = self.left.max(src_n.left);
        self.top = self.top.max(src_n.top);
        self.right = self.right.min(src_n.right);
        self.bottom = self.bottom.min(src_n.bottom);
        if self.left > self.right || self.top > self.bottom {
            *self = Rect::default();
        }
    }

    /// `Intersect(int l, int t, int r, int b)`
    #[inline]
    pub fn intersect_ltrb(&mut self, l: i32, t: i32, r: i32, b: i32) {
        self.intersect(&Rect::new(l, t, r, b));
    }

    /// `SwappedClipBox`
    pub fn swapped_clip_box(&self, width: i32, height: i32, flip_x: bool, flip_y: bool) -> Rect {
        let mut rect = Rect::default();
        if flip_y {
            rect.left = height.wrapping_sub(self.top);
            rect.right = height.wrapping_sub(self.bottom);
        } else {
            rect.left = self.top;
            rect.right = self.bottom;
        }
        if flip_x {
            rect.top = width.wrapping_sub(self.left);
            rect.bottom = width.wrapping_sub(self.right);
        } else {
            rect.top = self.left;
            rect.bottom = self.right;
        }
        rect.normalize();
        rect
    }

    /// `Offset`
    pub fn offset(&mut self, dx: i32, dy: i32) {
        self.left = self.left.wrapping_add(dx);
        self.right = self.right.wrapping_add(dx);
        self.top = self.top.wrapping_add(dy);
        self.bottom = self.bottom.wrapping_add(dy);
    }

    /// `Near`
    pub fn near(&self, other: &Rect, tolerance: i32) -> bool {
        let close = |a: i32, b: i32| a.wrapping_sub(b).wrapping_abs() <= tolerance;
        close(self.left, other.left)
            && close(self.top, other.top)
            && close(self.right, other.right)
            && close(self.bottom, other.bottom)
    }

    /// `Contains`
    #[inline]
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
}

impl fmt::Display for Rect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "rect[w {} x h {} (left {}, top {})]",
            self.width(),
            self.height(),
            self.left,
            self.top
        )
    }
}

/// `CFX_FloatRect`: a rectangle given by left, bottom, right, top, with the
/// y-axis running upwards (PDF user space).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct FloatRect {
    pub left: f32,
    pub bottom: f32,
    pub right: f32,
    pub top: f32,
}

impl FloatRect {
    /// `CFX_FloatRect(float l, float b, float r, float t)`
    #[inline]
    pub const fn new(left: f32, bottom: f32, right: f32, top: f32) -> Self {
        Self {
            left,
            bottom,
            right,
            top,
        }
    }

    /// `CFX_FloatRect(const FX_RECT&)`. The y-axis runs the opposite way in
    /// `Rect`, so its top becomes the bottom here.
    #[inline]
    pub fn from_rect(rect: &Rect) -> Self {
        Self::new(
            rect.left as f32,
            rect.top as f32,
            rect.right as f32,
            rect.bottom as f32,
        )
    }

    /// `CFX_FloatRect(const CFX_PointF&)`: the empty rectangle at a point.
    #[inline]
    pub fn from_point(point: PointF) -> Self {
        Self::new(point.x, point.y, point.x, point.y)
    }

    /// `GetBBox`
    pub fn get_bbox(points: &[PointF]) -> Self {
        let Some((first, rest)) = points.split_first() else {
            return Self::default();
        };
        let mut min_x = first.x;
        let mut max_x = first.x;
        let mut min_y = first.y;
        let mut max_y = first.y;
        for point in rest {
            min_x = fmin(min_x, point.x);
            max_x = fmax(max_x, point.x);
            min_y = fmin(min_y, point.y);
            max_y = fmax(max_y, point.y);
        }
        Self::new(min_x, min_y, max_x, max_y)
    }

    /// `Normalize`
    pub fn normalize(&mut self) {
        if self.left > self.right {
            std::mem::swap(&mut self.left, &mut self.right);
        }
        if self.bottom > self.top {
            std::mem::swap(&mut self.top, &mut self.bottom);
        }
    }

    /// `IsEmpty`
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.left >= self.right || self.bottom >= self.top
    }

    /// `Contains(const CFX_PointF&)`
    pub fn contains_point(&self, point: PointF) -> bool {
        let mut n1 = *self;
        n1.normalize();
        point.x <= n1.right && point.x >= n1.left && point.y <= n1.top && point.y >= n1.bottom
    }

    /// `Contains(const CFX_FloatRect&)`
    pub fn contains(&self, other_rect: &FloatRect) -> bool {
        let mut n1 = *self;
        let mut n2 = *other_rect;
        n1.normalize();
        n2.normalize();
        n2.left >= n1.left && n2.right <= n1.right && n2.bottom >= n1.bottom && n2.top <= n1.top
    }

    /// `Intersect`
    pub fn intersect(&mut self, other_rect: &FloatRect) {
        self.normalize();
        let mut other = *other_rect;
        other.normalize();
        self.left = fmax(self.left, other.left);
        self.bottom = fmax(self.bottom, other.bottom);
        self.right = fmin(self.right, other.right);
        self.top = fmin(self.top, other.top);
        if self.left > self.right || self.bottom > self.top {
            *self = FloatRect::default();
        }
    }

    /// `Union`
    pub fn union(&mut self, other_rect: &FloatRect) {
        self.normalize();
        let mut other = *other_rect;
        other.normalize();
        self.left = fmin(self.left, other.left);
        self.bottom = fmin(self.bottom, other.bottom);
        self.right = fmax(self.right, other.right);
        self.top = fmax(self.top, other.top);
    }

    /// `GetInnerRect`: bounds rounded so that the result is contained in the
    /// original.
    pub fn get_inner_rect(&self) -> Rect {
        let mut rect = Rect {
            left: saturated_cast_i32(self.left.ceil()),
            bottom: saturated_cast_i32(self.top.floor()),
            right: saturated_cast_i32(self.right.floor()),
            top: saturated_cast_i32(self.bottom.ceil()),
        };
        rect.normalize();
        rect
    }

    /// `GetOuterRect`: bounds rounded so that the original is contained in the
    /// result.
    pub fn get_outer_rect(&self) -> Rect {
        let mut rect = Rect {
            left: saturated_cast_i32(self.left.floor()),
            bottom: saturated_cast_i32(self.top.ceil()),
            right: saturated_cast_i32(self.right.ceil()),
            top: saturated_cast_i32(self.bottom.floor()),
        };
        rect.normalize();
        rect
    }

    /// `GetClosestRect`: dimensions rounded up, with the sum of the error in
    /// the bounds minimised.
    pub fn get_closest_rect(&self) -> Rect {
        let (left, right) = match_float_range(self.left, self.right);
        let (top, bottom) = match_float_range(self.bottom, self.top);
        let mut rect = Rect::new(left, top, right, bottom);
        rect.normalize();
        rect
    }

    /// `GetCenterSquare`
    pub fn get_center_square(&self) -> FloatRect {
        let width = self.width();
        let height = self.height();
        let half_width = if width > height {
            height / 2.0
        } else {
            width / 2.0
        };

        let center_x = (self.left + self.right) / 2.0;
        let center_y = (self.top + self.bottom) / 2.0;
        FloatRect::new(
            center_x - half_width,
            center_y - half_width,
            center_x + half_width,
            center_y + half_width,
        )
    }

    /// `UpdateRect`: grows the rectangle to include a point.
    pub fn update_rect(&mut self, point: PointF) {
        self.left = fmin(self.left, point.x);
        self.bottom = fmin(self.bottom, point.y);
        self.right = fmax(self.right, point.x);
        self.top = fmax(self.top, point.y);
    }

    /// `Width`
    #[inline]
    pub fn width(&self) -> f32 {
        self.right - self.left
    }

    /// `Height`
    #[inline]
    pub fn height(&self) -> f32 {
        self.top - self.bottom
    }

    /// `Inflate(float x, float y)`
    pub fn inflate(&mut self, x: f32, y: f32) {
        self.inflate_lbrt(x, y, x, y);
    }

    /// `Inflate(float other_left, float other_bottom, float other_right, float other_top)`
    pub fn inflate_lbrt(
        &mut self,
        other_left: f32,
        other_bottom: f32,
        other_right: f32,
        other_top: f32,
    ) {
        self.normalize();
        self.left -= other_left;
        self.bottom -= other_bottom;
        self.right += other_right;
        self.top += other_top;
    }

    /// `Inflate(const CFX_FloatRect&)`
    pub fn inflate_rect(&mut self, rt: &FloatRect) {
        self.inflate_lbrt(rt.left, rt.bottom, rt.right, rt.top);
    }

    /// `Deflate(float x, float y)`
    pub fn deflate(&mut self, x: f32, y: f32) {
        self.deflate_lbrt(x, y, x, y);
    }

    /// `Deflate(float other_left, float other_bottom, float other_right, float other_top)`
    pub fn deflate_lbrt(
        &mut self,
        other_left: f32,
        other_bottom: f32,
        other_right: f32,
        other_top: f32,
    ) {
        self.inflate_lbrt(-other_left, -other_bottom, -other_right, -other_top);
    }

    /// `Deflate(const CFX_FloatRect&)`
    pub fn deflate_rect(&mut self, rt: &FloatRect) {
        self.deflate_lbrt(rt.left, rt.bottom, rt.right, rt.top);
    }

    /// `GetDeflated`
    pub fn get_deflated(&self, x: f32, y: f32) -> FloatRect {
        if self.is_empty() {
            return FloatRect::default();
        }
        let mut that = *self;
        that.deflate(x, y);
        that.normalize();
        that
    }

    /// `Translate`
    pub fn translate(&mut self, e: f32, f: f32) {
        self.left += e;
        self.right += e;
        self.top += f;
        self.bottom += f;
    }

    /// `Scale`
    pub fn scale(&mut self, scale: f32) {
        self.left *= scale;
        self.bottom *= scale;
        self.right *= scale;
        self.top *= scale;
    }

    /// `ScaleFromCenterPoint`
    pub fn scale_from_center_point(&mut self, scale: f32) {
        let half_width = (self.right - self.left) / 2.0;
        let half_height = (self.top - self.bottom) / 2.0;

        let center_x = (self.left + self.right) / 2.0;
        let center_y = (self.top + self.bottom) / 2.0;

        self.left = center_x - half_width * scale;
        self.bottom = center_y - half_height * scale;
        self.right = center_x + half_width * scale;
        self.top = center_y + half_height * scale;
    }

    /// `ToFxRect`: truncates the four values. Note that, as in PDFium, `top`
    /// and `bottom` keep their names, they are not flipped. Values out of the
    /// `i32` range saturate (undefined behaviour in C++).
    pub fn to_fx_rect(&self) -> Rect {
        Rect::new(
            self.left as i32,
            self.top as i32,
            self.right as i32,
            self.bottom as i32,
        )
    }

    /// `ToRoundedFxRect`: rounds the four values, see [`FloatRect::to_fx_rect`].
    pub fn to_rounded_fx_rect(&self) -> Rect {
        Rect::new(
            fxsys_roundf(self.left),
            fxsys_roundf(self.top),
            fxsys_roundf(self.right),
            fxsys_roundf(self.bottom),
        )
    }
}

impl From<Rect> for FloatRect {
    #[inline]
    fn from(rect: Rect) -> Self {
        Self::from_rect(&rect)
    }
}

impl From<PointF> for FloatRect {
    #[inline]
    fn from(point: PointF) -> Self {
        Self::from_point(point)
    }
}

impl fmt::Display for FloatRect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "rect[w {} x h {} (left {}, bot {})]",
            self.width(),
            self.height(),
            self.left,
            self.bottom
        )
    }
}

/// `CFX_RectF`: a rectangle given by left, top, width, height, with the y-axis
/// running downwards.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RectF {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

impl RectF {
    #[inline]
    pub const fn new(left: f32, top: f32, width: f32, height: f32) -> Self {
        Self {
            left,
            top,
            width,
            height,
        }
    }

    /// `CFX_RectF(const PointType& p1, const SizeType& s2)`
    #[inline]
    pub fn from_point_size(p: PointF, size: SizeF) -> Self {
        Self::new(p.x, p.y, size.width, size.height)
    }

    /// `CFX_RectF(const FX_RECT&)`
    #[inline]
    pub fn from_rect(that: &Rect) -> Self {
        Self::new(
            that.left as f32,
            that.top as f32,
            that.width() as f32,
            that.height() as f32,
        )
    }

    /// `right`
    #[inline]
    pub fn right(&self) -> f32 {
        self.left + self.width
    }

    /// `bottom`
    #[inline]
    pub fn bottom(&self) -> f32 {
        self.top + self.height
    }

    /// `Normalize`
    pub fn normalize(&mut self) {
        if self.width < 0.0 {
            self.left += self.width;
            self.width = -self.width;
        }
        if self.height < 0.0 {
            self.top += self.height;
            self.height = -self.height;
        }
    }

    /// `Offset`
    pub fn offset(&mut self, dx: f32, dy: f32) {
        self.left += dx;
        self.top += dy;
    }

    /// `Inflate(float x, float y)`
    pub fn inflate(&mut self, x: f32, y: f32) {
        self.left -= x;
        self.width += x * 2.0;
        self.top -= y;
        self.height += y * 2.0;
    }

    /// `Inflate(const PointType&)`
    pub fn inflate_point(&mut self, p: PointF) {
        self.inflate(p.x, p.y);
    }

    /// `Inflate(float off_left, float off_top, float off_right, float off_bottom)`
    pub fn inflate_ltrb(&mut self, off_left: f32, off_top: f32, off_right: f32, off_bottom: f32) {
        self.left -= off_left;
        self.top -= off_top;
        self.width += off_left + off_right;
        self.height += off_top + off_bottom;
    }

    /// `Inflate(const CFX_RectF&)`
    pub fn inflate_rect(&mut self, rt: &RectF) {
        self.inflate_ltrb(rt.left, rt.top, rt.left + rt.width, rt.top + rt.height);
    }

    /// `Deflate(float x, float y)`
    pub fn deflate(&mut self, x: f32, y: f32) {
        self.left += x;
        self.width -= x * 2.0;
        self.top += y;
        self.height -= y * 2.0;
    }

    /// `Deflate(const PointType&)`
    pub fn deflate_point(&mut self, p: PointF) {
        self.deflate(p.x, p.y);
    }

    /// `Deflate(float off_left, float off_top, float off_right, float off_bottom)`
    pub fn deflate_ltrb(&mut self, off_left: f32, off_top: f32, off_right: f32, off_bottom: f32) {
        self.left += off_left;
        self.top += off_top;
        self.width -= off_left + off_right;
        self.height -= off_top + off_bottom;
    }

    /// `Deflate(const CFX_RectF&)`. The third argument is `rt.top + rt.width`
    /// in PDFium (not `rt.left + rt.width`); that is kept.
    pub fn deflate_rect(&mut self, rt: &RectF) {
        self.deflate_ltrb(rt.left, rt.top, rt.top + rt.width, rt.top + rt.height);
    }

    /// `IsEmpty()`
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.width <= 0.0 || self.height <= 0.0
    }

    /// `IsEmpty(float fEpsilon)`
    #[inline]
    pub fn is_empty_eps(&self, epsilon: f32) -> bool {
        self.width <= epsilon || self.height <= epsilon
    }

    /// `Empty`: sets width and height to zero.
    pub fn empty(&mut self) {
        self.width = 0.0;
        self.height = 0.0;
    }

    /// `Contains(const PointType&)`
    pub fn contains_point(&self, p: PointF) -> bool {
        p.x >= self.left
            && p.x < self.left + self.width
            && p.y >= self.top
            && p.y < self.top + self.height
    }

    /// `Contains(const CFX_RectF&)`
    pub fn contains(&self, rt: &RectF) -> bool {
        rt.left >= self.left
            && rt.right() <= self.right()
            && rt.top >= self.top
            && rt.bottom() <= self.bottom()
    }

    /// `Size`
    #[inline]
    pub fn size(&self) -> SizeF {
        SizeF::new(self.width, self.height)
    }

    /// `TopLeft`
    #[inline]
    pub fn top_left(&self) -> PointF {
        PointF::new(self.left, self.top)
    }

    /// `TopRight`
    #[inline]
    pub fn top_right(&self) -> PointF {
        PointF::new(self.left + self.width, self.top)
    }

    /// `BottomLeft`
    #[inline]
    pub fn bottom_left(&self) -> PointF {
        PointF::new(self.left, self.top + self.height)
    }

    /// `BottomRight`
    #[inline]
    pub fn bottom_right(&self) -> PointF {
        PointF::new(self.left + self.width, self.top + self.height)
    }

    /// `Center`
    #[inline]
    pub fn center(&self) -> PointF {
        PointF::new(self.left + self.width / 2.0, self.top + self.height / 2.0)
    }

    /// `Union(float x, float y)`
    pub fn union_xy(&mut self, x: f32, y: f32) {
        let mut r = self.right();
        let mut b = self.bottom();

        self.left = fmin(self.left, x);
        self.top = fmin(self.top, y);
        r = fmax(r, x);
        b = fmax(b, y);

        self.width = r - self.left;
        self.height = b - self.top;
    }

    /// `Union(const PointType&)`
    pub fn union_point(&mut self, p: PointF) {
        self.union_xy(p.x, p.y);
    }

    /// `Union(const CFX_RectF&)`
    pub fn union(&mut self, rt: &RectF) {
        let mut r = self.right();
        let mut b = self.bottom();

        self.left = fmin(self.left, rt.left);
        self.top = fmin(self.top, rt.top);
        r = fmax(r, rt.right());
        b = fmax(b, rt.bottom());

        self.width = r - self.left;
        self.height = b - self.top;
    }

    /// `Intersect`
    pub fn intersect(&mut self, rt: &RectF) {
        let mut r = self.right();
        let mut b = self.bottom();

        self.left = fmax(self.left, rt.left);
        self.top = fmax(self.top, rt.top);
        r = fmin(r, rt.right());
        b = fmin(b, rt.bottom());

        self.width = r - self.left;
        self.height = b - self.top;
    }

    /// `IntersectWith(const CFX_RectF&)`
    pub fn intersect_with(&self, rt: &RectF) -> bool {
        let mut rect = *rt;
        rect.intersect(self);
        !rect.is_empty()
    }

    /// `IntersectWith(const CFX_RectF&, float fEpsilon)`
    pub fn intersect_with_eps(&self, rt: &RectF, epsilon: f32) -> bool {
        let mut rect = *rt;
        rect.intersect(self);
        !rect.is_empty_eps(epsilon)
    }

    /// `ToFloatRect`. Top and bottom are flipped, because `FloatRect` has the
    /// y-axis running in the opposite direction.
    #[inline]
    pub fn to_float_rect(&self) -> FloatRect {
        FloatRect::new(self.left, self.top, self.right(), self.bottom())
    }

    /// `GetOuterRect`: bounds rounded so that the original is contained in the
    /// result. Out-of-range values saturate (undefined behaviour in C++).
    pub fn get_outer_rect(&self) -> Rect {
        Rect::new(
            self.left.floor() as i32,
            self.top.floor() as i32,
            self.right().ceil() as i32,
            self.bottom().ceil() as i32,
        )
    }
}

impl From<Rect> for RectF {
    #[inline]
    fn from(rect: Rect) -> Self {
        Self::from_rect(&rect)
    }
}

impl AddAssign<PointF> for RectF {
    #[inline]
    fn add_assign(&mut self, p: PointF) {
        self.left += p.x;
        self.top += p.y;
    }
}

impl SubAssign<PointF> for RectF {
    #[inline]
    fn sub_assign(&mut self, p: PointF) {
        self.left -= p.x;
        self.top -= p.y;
    }
}

impl fmt::Display for RectF {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "rect[w {} x h {} (left {}, top {})]",
            self.width, self.height, self.left, self.top
        )
    }
}

/// `CFX_Matrix`: the affine transformation
///
/// ```text
/// | a  b  0 |
/// | c  d  0 |
/// | e  f  1 |
/// ```
///
/// of PDF 1.7 section 4.2.3. The default is the identity.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Matrix {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub e: f32,
    pub f: f32,
}

impl Default for Matrix {
    #[inline]
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Matrix {
    /// `CFX_Matrix()`: the identity.
    pub const IDENTITY: Matrix = Matrix::new(1.0, 0.0, 0.0, 1.0, 0.0, 0.0);

    #[inline]
    pub const fn new(a: f32, b: f32, c: f32, d: f32, e: f32, f: f32) -> Self {
        Self { a, b, c, d, e, f }
    }

    /// `IsIdentity`
    #[inline]
    pub fn is_identity(&self) -> bool {
        *self == Matrix::IDENTITY
    }

    /// `GetInverse`: the inverse, or the identity when the determinant is
    /// exactly zero.
    pub fn get_inverse(&self) -> Matrix {
        let mut inverse = Matrix::IDENTITY;
        let i = self.a * self.d - self.b * self.c;
        if i.abs() == 0.0 {
            return inverse;
        }

        let j = -i;
        inverse.a = self.d / i;
        inverse.b = self.b / j;
        inverse.c = self.c / j;
        inverse.d = self.a / i;
        inverse.e = (self.c * self.f - self.d * self.e) / i;
        inverse.f = (self.a * self.f - self.b * self.e) / j;
        inverse
    }

    /// `Is90Rotated`
    pub fn is_90_rotated(&self) -> bool {
        (self.a * 1000.0).abs() < self.b.abs() && (self.d * 1000.0).abs() < self.c.abs()
    }

    /// `IsScaled`
    pub fn is_scaled(&self) -> bool {
        (self.b * 1000.0).abs() < self.a.abs() && (self.c * 1000.0).abs() < self.d.abs()
    }

    /// `WillScale`
    #[inline]
    pub fn will_scale(&self) -> bool {
        self.a != 1.0 || self.b != 0.0 || self.c != 0.0 || self.d != 1.0
    }

    /// `Concat`: `*this = *this * right`.
    #[inline]
    pub fn concat(&mut self, right: &Matrix) {
        *self = *self * *right;
    }

    /// `Translate`. The `int32_t` overload converts with `as f32`.
    pub fn translate(&mut self, x: f32, y: f32) {
        self.e += x;
        self.f += y;
    }

    /// `TranslatePrepend`. The `int32_t` overload converts with `as f32`.
    pub fn translate_prepend(&mut self, x: f32, y: f32) {
        self.e += x * self.a + y * self.c;
        self.f += y * self.d + x * self.b;
    }

    /// `Scale`
    pub fn scale(&mut self, sx: f32, sy: f32) {
        self.a *= sx;
        self.b *= sy;
        self.c *= sx;
        self.d *= sy;
        self.e *= sx;
        self.f *= sy;
    }

    /// `Rotate`
    pub fn rotate(&mut self, radian: f32) {
        let cos_value = radian.cos();
        let sin_value = radian.sin();
        self.concat(&Matrix::new(
            cos_value, sin_value, -sin_value, cos_value, 0.0, 0.0,
        ));
    }

    /// `MatchRect`: sets the matrix that maps `src` onto `dest`.
    pub fn match_rect(&mut self, dest: &FloatRect, src: &FloatRect) {
        let mut diff = src.left - src.right;
        self.a = if diff.abs() < 0.001 {
            1.0
        } else {
            (dest.left - dest.right) / diff
        };

        diff = src.bottom - src.top;
        self.d = if diff.abs() < 0.001 {
            1.0
        } else {
            (dest.bottom - dest.top) / diff
        };
        self.e = dest.left - src.left * self.a;
        self.f = dest.bottom - src.bottom * self.d;
        self.b = 0.0;
        self.c = 0.0;
    }

    /// `GetXUnit`
    pub fn get_x_unit(&self) -> f32 {
        if self.b == 0.0 {
            return if self.a > 0.0 { self.a } else { -self.a };
        }
        if self.a == 0.0 {
            return if self.b > 0.0 { self.b } else { -self.b };
        }
        self.a.hypot(self.b)
    }

    /// `GetYUnit`
    pub fn get_y_unit(&self) -> f32 {
        if self.c == 0.0 {
            return if self.d > 0.0 { self.d } else { -self.d };
        }
        if self.d == 0.0 {
            return if self.c > 0.0 { self.c } else { -self.c };
        }
        self.c.hypot(self.d)
    }

    /// `GetUnitRect`
    pub fn get_unit_rect(&self) -> FloatRect {
        self.transform_rect(&FloatRect::new(0.0, 0.0, 1.0, 1.0))
    }

    /// `TransformXDistance`
    pub fn transform_x_distance(&self, dx: f32) -> f32 {
        let fx = self.a * dx;
        let fy = self.b * dx;
        fx.hypot(fy)
    }

    /// `TransformDistance`
    pub fn transform_distance(&self, distance: f32) -> f32 {
        distance * (self.get_x_unit() + self.get_y_unit()) / 2.0
    }

    /// `Transform`
    #[inline]
    pub fn transform(&self, point: PointF) -> PointF {
        PointF::new(
            self.a * point.x + self.c * point.y + self.e,
            self.b * point.x + self.d * point.y + self.f,
        )
    }

    /// `TransformRect(const CFX_RectF&)`
    pub fn transform_rect_f(&self, rect: &RectF) -> RectF {
        let result_rect = self.transform_rect(&rect.to_float_rect());
        RectF::new(
            result_rect.left,
            result_rect.bottom,
            result_rect.width(),
            result_rect.height(),
        )
    }

    /// `TransformRect(const CFX_FloatRect&)`: the bounding box of the four
    /// transformed corners.
    pub fn transform_rect(&self, rect: &FloatRect) -> FloatRect {
        let points = [
            self.transform(PointF::new(rect.left, rect.top)),
            self.transform(PointF::new(rect.left, rect.bottom)),
            self.transform(PointF::new(rect.right, rect.top)),
            self.transform(PointF::new(rect.right, rect.bottom)),
        ];
        let mut new_right = points[0].x;
        let mut new_left = points[0].x;
        let mut new_top = points[0].y;
        let mut new_bottom = points[0].y;
        for point in &points[1..] {
            new_right = fmax(new_right, point.x);
            new_left = fmin(new_left, point.x);
            new_top = fmax(new_top, point.y);
            new_bottom = fmin(new_bottom, point.y);
        }

        FloatRect::new(new_left, new_bottom, new_right, new_top)
    }
}

/// `CFX_Matrix::operator*`
impl Mul for Matrix {
    type Output = Matrix;
    #[inline]
    fn mul(self, right: Matrix) -> Matrix {
        Matrix::new(
            self.a * right.a + self.b * right.c,
            self.a * right.b + self.b * right.d,
            self.c * right.a + self.d * right.c,
            self.c * right.b + self.d * right.d,
            self.e * right.a + self.f * right.c + right.e,
            self.e * right.b + self.f * right.d + right.f,
        )
    }
}

/// `CFX_Matrix::operator*=`
impl MulAssign for Matrix {
    #[inline]
    fn mul_assign(&mut self, other: Matrix) {
        *self = *self * other;
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fxcrt/fx_coordinates_unittest.cpp

    use super::*;
    use crate::system::FXSYS_PI;
    use crate::test_support::{assert_float_eq, assert_near};

    const MIN_FLOAT: f32 = f32::MIN_POSITIVE;
    const MAX_INT: i32 = i32::MAX;
    const MIN_INT: i32 = i32::MIN;
    const MIN_INT_AS_FLOAT: f32 = MIN_INT as f32;
    const MAX_INT_AS_FLOAT: f32 = MAX_INT as f32;

    fn verify_float_rect_exact(left: f32, bottom: f32, right: f32, top: f32, rect: &FloatRect) {
        assert_float_eq(left, rect.left);
        assert_float_eq(bottom, rect.bottom);
        assert_float_eq(top, rect.top);
        assert_float_eq(right, rect.right);
    }

    fn verify_float_rect_near(left: f32, bottom: f32, right: f32, top: f32, rect: &FloatRect) {
        assert_near(left as f64, rect.left as f64, 1e-5);
        assert_near(bottom as f64, rect.bottom as f64, 1e-5);
        assert_near(top as f64, rect.top as f64, 1e-5);
        assert_near(right as f64, rect.right as f64, 1e-5);
    }

    fn verify_matrix_exact(expected: &Matrix, actual: &Matrix) {
        assert_float_eq(expected.a, actual.a);
        assert_float_eq(expected.b, actual.b);
        assert_float_eq(expected.c, actual.c);
        assert_float_eq(expected.d, actual.d);
        assert_float_eq(expected.e, actual.e);
        assert_float_eq(expected.f, actual.f);
    }

    fn verify_matrix_near(expected: &Matrix, actual: &Matrix) {
        assert_near(expected.a as f64, actual.a as f64, 1e-5);
        assert_near(expected.b as f64, actual.b as f64, 1e-5);
        assert_near(expected.c as f64, actual.c as f64, 1e-5);
        assert_near(expected.d as f64, actual.d as f64, 1e-5);
        assert_near(expected.e as f64, actual.e as f64, 1e-5);
        assert_near(expected.f as f64, actual.f as f64, 1e-5);
    }

    fn verify_point_coordinates(x: f32, y: f32, point: PointF) {
        assert_float_eq(x, point.x);
        assert_float_eq(y, point.y);
    }

    #[test]
    fn cfx_float_rect_test_from_fx_rect() {
        let downwards = Rect::new(10, 20, 30, 40);
        let rect = FloatRect::from_rect(&downwards);
        verify_float_rect_exact(10.0, 20.0, 30.0, 40.0, &rect);
    }

    #[test]
    fn cfx_float_rect_test_get_bbox() {
        let mut rect = FloatRect::get_bbox(&[]);
        verify_float_rect_exact(0.0, 0.0, 0.0, 0.0, &rect);

        let mut data = vec![PointF::new(0.0, 0.0)];
        rect = FloatRect::get_bbox(&data[..0]);
        verify_float_rect_exact(0.0, 0.0, 0.0, 0.0, &rect);
        rect = FloatRect::get_bbox(&data);
        verify_float_rect_exact(0.0, 0.0, 0.0, 0.0, &rect);

        data.push(PointF::new(2.5, 6.2));
        data.push(PointF::new(1.5, 6.2));
        rect = FloatRect::get_bbox(&data[..2]);
        verify_float_rect_exact(0.0, 0.0, 2.5, 6.2, &rect);

        rect = FloatRect::get_bbox(&data);
        verify_float_rect_exact(0.0, 0.0, 2.5, 6.2, &rect);

        data.push(PointF::new(2.5, 6.3));
        rect = FloatRect::get_bbox(&data);
        verify_float_rect_exact(0.0, 0.0, 2.5, 6.3, &rect);

        data.push(PointF::new(-3.0, 6.3));
        rect = FloatRect::get_bbox(&data);
        verify_float_rect_exact(-3.0, 0.0, 2.5, 6.3, &rect);

        data.push(PointF::new(4.0, -8.0));
        rect = FloatRect::get_bbox(&data);
        verify_float_rect_exact(-3.0, -8.0, 4.0, 6.3, &rect);
    }

    #[test]
    fn cfx_float_rect_test_get_inner_rect() {
        let mut rect = FloatRect::default();

        let mut inner_rect = rect.get_inner_rect();
        assert_eq!(Rect::new(0, 0, 0, 0), inner_rect);

        // Function converts from float to int using floor() for top and right,
        // and ceil() for left and bottom.
        rect = FloatRect::new(-1.1, 3.6, 4.4, -5.7);
        inner_rect = rect.get_inner_rect();
        assert_eq!(Rect::new(-1, -6, 4, 4), inner_rect);

        rect = FloatRect::new(MIN_FLOAT, MIN_FLOAT, MIN_FLOAT, MIN_FLOAT);
        inner_rect = rect.get_inner_rect();
        assert_eq!(Rect::new(0, 0, 1, 1), inner_rect);

        rect = FloatRect::new(-MIN_FLOAT, -MIN_FLOAT, -MIN_FLOAT, -MIN_FLOAT);
        inner_rect = rect.get_inner_rect();
        assert_eq!(Rect::new(-1, -1, 0, 0), inner_rect);

        // Check at limits of integer range.
        rect = FloatRect::new(
            MIN_INT_AS_FLOAT,
            MIN_INT_AS_FLOAT,
            MAX_INT_AS_FLOAT,
            MAX_INT_AS_FLOAT,
        );
        inner_rect = rect.get_inner_rect();
        assert_eq!(Rect::new(MIN_INT, MIN_INT, MAX_INT, MAX_INT), inner_rect);

        rect = FloatRect::new(
            MIN_INT_AS_FLOAT - 1.0,
            MIN_INT_AS_FLOAT - 1.0,
            MAX_INT_AS_FLOAT + 1.0,
            MAX_INT_AS_FLOAT + 1.0,
        );
        inner_rect = rect.get_inner_rect();
        assert_eq!(Rect::new(MIN_INT, MIN_INT, MAX_INT, MAX_INT), inner_rect);
    }

    #[test]
    fn cfx_float_rect_test_get_outer_rect() {
        let mut rect = FloatRect::default();

        let mut outer_rect = rect.get_outer_rect();
        assert_eq!(Rect::new(0, 0, 0, 0), outer_rect);

        // Function converts from float to int using floor() for left and
        // bottom, and ceil() for right and top.
        rect = FloatRect::new(-1.1, 3.6, 4.4, -5.7);
        outer_rect = rect.get_outer_rect();
        assert_eq!(Rect::new(-2, -5, 5, 3), outer_rect);

        rect = FloatRect::new(MIN_FLOAT, MIN_FLOAT, MIN_FLOAT, MIN_FLOAT);
        outer_rect = rect.get_outer_rect();
        assert_eq!(Rect::new(0, 0, 1, 1), outer_rect);

        rect = FloatRect::new(-MIN_FLOAT, -MIN_FLOAT, -MIN_FLOAT, -MIN_FLOAT);
        outer_rect = rect.get_outer_rect();
        assert_eq!(Rect::new(-1, -1, 0, 0), outer_rect);

        // Check at limits of integer range.
        rect = FloatRect::new(
            MIN_INT_AS_FLOAT,
            MIN_INT_AS_FLOAT,
            MAX_INT_AS_FLOAT,
            MAX_INT_AS_FLOAT,
        );
        outer_rect = rect.get_outer_rect();
        assert_eq!(Rect::new(MIN_INT, MIN_INT, MAX_INT, MAX_INT), outer_rect);

        rect = FloatRect::new(
            MIN_INT_AS_FLOAT - 1.0,
            MIN_INT_AS_FLOAT - 1.0,
            MAX_INT_AS_FLOAT + 1.0,
            MAX_INT_AS_FLOAT + 1.0,
        );
        outer_rect = rect.get_outer_rect();
        assert_eq!(Rect::new(MIN_INT, MIN_INT, MAX_INT, MAX_INT), outer_rect);
    }

    #[test]
    fn cfx_float_rect_test_normalize() {
        let mut rect = FloatRect::default();
        rect.normalize();
        verify_float_rect_exact(0.0, 0.0, 0.0, 0.0, &rect);

        rect = FloatRect::new(-1.0, -3.0, 4.5, 3.2);
        rect.normalize();
        verify_float_rect_exact(-1.0, -3.0, 4.5, 3.2, &rect);
        rect.scale(-1.0);
        rect.normalize();
        verify_float_rect_exact(-4.5, -3.2, 1.0, 3.0, &rect);
    }

    #[test]
    fn cfx_float_rect_test_scale() {
        let mut rect = FloatRect::new(-1.0, -3.0, 4.5, 3.2);
        rect.scale(1.0);
        verify_float_rect_exact(-1.0, -3.0, 4.5, 3.2, &rect);
        rect.scale(0.5);
        verify_float_rect_exact(-0.5, -1.5, 2.25, 1.6, &rect);
        rect.scale(2.0);
        verify_float_rect_exact(-1.0, -3.0, 4.5, 3.2, &rect);
        rect.scale(-1.0);
        verify_float_rect_exact(1.0, 3.0, -4.5, -3.2, &rect);
        rect.scale(0.0);
        verify_float_rect_exact(0.0, 0.0, 0.0, 0.0, &rect);
    }

    #[test]
    fn cfx_float_rect_test_scale_empty() {
        let mut rect = FloatRect::default();
        rect.scale(1.0);
        verify_float_rect_exact(0.0, 0.0, 0.0, 0.0, &rect);
        rect.scale(0.5);
        verify_float_rect_exact(0.0, 0.0, 0.0, 0.0, &rect);
        rect.scale(2.0);
        verify_float_rect_exact(0.0, 0.0, 0.0, 0.0, &rect);
        rect.scale(0.0);
        verify_float_rect_exact(0.0, 0.0, 0.0, 0.0, &rect);
    }

    #[test]
    fn cfx_float_rect_test_scale_from_center_point() {
        let mut rect = FloatRect::new(-1.0, -3.0, 4.5, 3.2);
        rect.scale_from_center_point(1.0);
        verify_float_rect_exact(-1.0, -3.0, 4.5, 3.2, &rect);
        rect.scale_from_center_point(0.5);
        verify_float_rect_exact(0.375, -1.45, 3.125, 1.65, &rect);
        rect.scale_from_center_point(2.0);
        verify_float_rect_exact(-1.0, -3.0, 4.5, 3.2, &rect);
        rect.scale_from_center_point(-1.0);
        verify_float_rect_exact(4.5, 3.2, -1.0, -3.0, &rect);
        rect.scale_from_center_point(0.0);
        assert_float_eq(1.75, rect.left);
        assert_near(0.1_f32 as f64, rect.bottom as f64, 0.001_f32 as f64);
        assert_float_eq(1.75, rect.right);
        assert_near(0.1_f32 as f64, rect.top as f64, 0.001_f32 as f64);
    }

    #[test]
    fn cfx_float_rect_test_scale_from_center_point_empty() {
        let mut rect = FloatRect::default();
        rect.scale_from_center_point(1.0);
        verify_float_rect_exact(0.0, 0.0, 0.0, 0.0, &rect);
        rect.scale_from_center_point(0.5);
        verify_float_rect_exact(0.0, 0.0, 0.0, 0.0, &rect);
        rect.scale_from_center_point(2.0);
        verify_float_rect_exact(0.0, 0.0, 0.0, 0.0, &rect);
        rect.scale_from_center_point(0.0);
        verify_float_rect_exact(0.0, 0.0, 0.0, 0.0, &rect);
    }

    #[test]
    fn cfx_float_rect_test_print() {
        let mut rect = FloatRect::default();
        assert_eq!("rect[w 0 x h 0 (left 0, bot 0)]", rect.to_string());

        rect = FloatRect::new(10.0, 20.0, 14.0, 23.0);
        assert_eq!("rect[w 4 x h 3 (left 10, bot 20)]", rect.to_string());

        rect = FloatRect::new(10.5, 20.5, 14.75, 23.75);
        assert_eq!(
            "rect[w 4.25 x h 3.25 (left 10.5, bot 20.5)]",
            rect.to_string()
        );
    }

    #[test]
    fn cfx_rect_f_test_print() {
        let mut rect = RectF::default();
        assert_eq!("rect[w 0 x h 0 (left 0, top 0)]", rect.to_string());

        rect = RectF::new(10.0, 20.0, 4.0, 3.0);
        assert_eq!("rect[w 4 x h 3 (left 10, top 20)]", rect.to_string());

        rect = RectF::new(10.5, 20.5, 4.25, 3.25);
        assert_eq!(
            "rect[w 4.25 x h 3.25 (left 10.5, top 20.5)]",
            rect.to_string()
        );
    }

    #[test]
    fn fx_rect_test_print() {
        let mut rect = Rect::default();
        assert_eq!("rect[w 0 x h 0 (left 0, top 0)]", rect.to_string());

        rect = Rect::new(10, 20, 14, 23);
        assert_eq!("rect[w 4 x h 3 (left 10, top 20)]", rect.to_string());
    }

    #[test]
    fn cfx_matrix_test_reverse_identity() {
        let rev = Matrix::default().get_inverse();
        verify_matrix_exact(&Matrix::new(1.0, 0.0, 0.0, 1.0, 0.0, 0.0), &rev);

        let expected = PointF::new(2.0, 3.0);
        let result = rev.transform(Matrix::default().transform(PointF::new(2.0, 3.0)));
        assert_float_eq(expected.x, result.x);
        assert_float_eq(expected.y, result.y);
    }

    #[test]
    fn cfx_matrix_test_set_identity() {
        let mut m = Matrix::default();
        verify_matrix_exact(&Matrix::new(1.0, 0.0, 0.0, 1.0, 0.0, 0.0), &m);
        assert!(m.is_identity());

        m.a = -1.0;
        assert!(!m.is_identity());

        m = Matrix::default();
        verify_matrix_exact(&Matrix::new(1.0, 0.0, 0.0, 1.0, 0.0, 0.0), &m);
        assert!(m.is_identity());
    }

    #[test]
    fn cfx_matrix_test_get_inverse() {
        const M: Matrix = Matrix::new(3.0, 0.0, 2.0, 3.0, 1.0, 4.0);
        let rev = M.get_inverse();

        verify_matrix_exact(
            &Matrix::new(
                0.33333334,
                0.0,
                -0.22222222,
                0.33333334,
                0.55555556,
                -1.3333334,
            ),
            &rev,
        );

        let expected = PointF::new(2.0, 3.0);
        let result = rev.transform(M.transform(PointF::new(2.0, 3.0)));
        assert_float_eq(expected.x, result.x);
        assert_float_eq(expected.y, result.y);
    }

    // Note, I think these are a bug and the matrix should be the identity.
    #[test]
    fn cfx_matrix_test_get_inverse_cr702041() {
        // The determinate is < std::numeric_limits<float>::epsilon()
        const M: Matrix = Matrix::new(
            0.947368443,
            -0.108947366,
            -0.923076928,
            0.106153846,
            18.0,
            787.929993,
        );
        let rev = M.get_inverse();

        verify_matrix_exact(
            &Matrix::new(
                14247728.0,
                14622668.0,
                1.2389329e+08,
                1.2715364e+08,
                -9.7875698e+10,
                -1.0045138e+11,
            ),
            &rev,
        );

        // Should be 2, 3
        let expected = PointF::new(0.0, 0.0);
        let result = rev.transform(M.transform(PointF::new(2.0, 3.0)));
        assert_float_eq(expected.x, result.x);
        assert_float_eq(expected.y, result.y);
    }

    #[test]
    fn cfx_matrix_test_get_inverse_cr714187() {
        // The determinate is < std::numeric_limits<float>::epsilon()
        const M: Matrix = Matrix::new(0.000037, 0.0, 0.0, -0.000037, 182.413101, 136.977646);
        let rev = M.get_inverse();

        verify_matrix_exact(
            &Matrix::new(27027.025, 0.0, 0.0, -27027.025, -4930083.5, 3702098.2),
            &rev,
        );

        // Should be 3 ....
        let expected = PointF::new(2.0, 2.75);
        let result = rev.transform(M.transform(PointF::new(2.0, 3.0)));
        assert_float_eq(expected.x, result.x);
        assert_float_eq(expected.y, result.y);
    }

    #[test]
    fn cfx_matrix_test_compose_transformations() {
        // sin(FXSYS_PI/2) and cos(FXSYS_PI/2) have a tiny error and are not
        // exactly 1.0f and 0.0f. The rotation matrix is thus not perfect.

        let mut rotate_90 = Matrix::default();
        rotate_90.rotate(FXSYS_PI / 2.0);
        verify_matrix_near(&Matrix::new(0.0, 1.0, -1.0, 0.0, 0.0, 0.0), &rotate_90);

        let mut translate_23_11 = Matrix::default();
        translate_23_11.translate(23.0, 11.0);
        verify_matrix_exact(
            &Matrix::new(1.0, 0.0, 0.0, 1.0, 23.0, 11.0),
            &translate_23_11,
        );

        let mut scale_5_13 = Matrix::default();
        scale_5_13.scale(5.0, 13.0);
        verify_matrix_exact(&Matrix::new(5.0, 0.0, 0.0, 13.0, 0.0, 0.0), &scale_5_13);

        // Apply the transforms to points step by step.
        let mut origin_transformed = PointF::new(0.0, 0.0);
        let mut p_10_20_transformed = PointF::new(10.0, 20.0);

        origin_transformed = rotate_90.transform(origin_transformed);
        verify_point_coordinates(0.0, 0.0, origin_transformed);
        p_10_20_transformed = rotate_90.transform(p_10_20_transformed);
        verify_point_coordinates(-20.0, 10.0, p_10_20_transformed);

        origin_transformed = translate_23_11.transform(origin_transformed);
        verify_point_coordinates(23.0, 11.0, origin_transformed);
        p_10_20_transformed = translate_23_11.transform(p_10_20_transformed);
        verify_point_coordinates(3.0, 21.0, p_10_20_transformed);

        origin_transformed = scale_5_13.transform(origin_transformed);
        verify_point_coordinates(115.0, 143.0, origin_transformed);
        p_10_20_transformed = scale_5_13.transform(p_10_20_transformed);
        verify_point_coordinates(15.0, 273.0, p_10_20_transformed);

        // Apply the transforms to points in the reverse order.
        origin_transformed = PointF::new(0.0, 0.0);
        p_10_20_transformed = PointF::new(10.0, 20.0);

        origin_transformed = scale_5_13.transform(origin_transformed);
        verify_point_coordinates(0.0, 0.0, origin_transformed);
        p_10_20_transformed = scale_5_13.transform(p_10_20_transformed);
        verify_point_coordinates(50.0, 260.0, p_10_20_transformed);

        origin_transformed = translate_23_11.transform(origin_transformed);
        verify_point_coordinates(23.0, 11.0, origin_transformed);
        p_10_20_transformed = translate_23_11.transform(p_10_20_transformed);
        verify_point_coordinates(73.0, 271.0, p_10_20_transformed);

        origin_transformed = rotate_90.transform(origin_transformed);
        verify_point_coordinates(-11.0, 23.0, origin_transformed);
        p_10_20_transformed = rotate_90.transform(p_10_20_transformed);
        verify_point_coordinates(-271.0, 73.0, p_10_20_transformed);

        // Compose all transforms.
        let mut m = Matrix::default();
        m.concat(&rotate_90);
        m.concat(&translate_23_11);
        m.concat(&scale_5_13);
        verify_matrix_near(&Matrix::new(0.0, 13.0, -5.0, 0.0, 115.0, 143.0), &m);

        // Note how the results using the combined matrix are equal to the
        // results when applying the three original matrices step-by-step.
        origin_transformed = m.transform(PointF::new(0.0, 0.0));
        verify_point_coordinates(115.0, 143.0, origin_transformed);

        p_10_20_transformed = m.transform(PointF::new(10.0, 20.0));
        verify_point_coordinates(15.0, 273.0, p_10_20_transformed);

        // Now compose all transforms prepending.
        m = Matrix::default();
        m = rotate_90 * m;
        m = translate_23_11 * m;
        m = scale_5_13 * m;
        verify_matrix_near(&Matrix::new(0.0, 5.0, -13.0, 0.0, -11.0, 23.0), &m);

        // Note how the results using the combined matrix are equal to the
        // results when applying the three original matrices step-by-step in
        // the reverse order.
        origin_transformed = m.transform(PointF::new(0.0, 0.0));
        verify_point_coordinates(-11.0, 23.0, origin_transformed);

        p_10_20_transformed = m.transform(PointF::new(10.0, 20.0));
        verify_point_coordinates(-271.0, 73.0, p_10_20_transformed);
    }

    #[test]
    fn cfx_matrix_test_transform_rect_for_rect_f() {
        let mut rotate_90 = Matrix::default();
        rotate_90.rotate(FXSYS_PI / 2.0);

        let mut scale_5_13 = Matrix::default();
        scale_5_13.scale(5.0, 13.0);

        let mut rect = RectF::new(10.5, 20.5, 4.25, 3.25);
        rect = rotate_90.transform_rect_f(&rect);
        assert_float_eq(-23.75, rect.left);
        assert_float_eq(10.5, rect.top);
        assert_float_eq(3.25, rect.width);
        assert_float_eq(4.25, rect.height);

        rect = scale_5_13.transform_rect_f(&rect);
        assert_float_eq(-118.75, rect.left);
        assert_float_eq(136.5, rect.top);
        assert_float_eq(16.25, rect.width);
        assert_float_eq(55.25, rect.height);
    }

    #[test]
    fn cfx_matrix_test_transform_rect_for_float_rect() {
        let mut rotate_90 = Matrix::default();
        rotate_90.rotate(FXSYS_PI / 2.0);

        let mut scale_5_13 = Matrix::default();
        scale_5_13.scale(5.0, 13.0);

        let mut rect = FloatRect::new(5.5, 0.0, 12.25, 2.7);
        rect = rotate_90.transform_rect(&rect);
        verify_float_rect_near(-2.7, 5.5, 0.0, 12.25, &rect);

        rect = scale_5_13.transform_rect(&rect);
        verify_float_rect_near(-13.5, 71.5, 0.0, 159.25, &rect);
    }

    // Not in PDFium: the operators and helpers the C++ gets from templates.
    #[test]
    fn point_and_size_operators() {
        let mut p = Point::new(1, 2) + Point::new(3, 4);
        assert_eq!(Point::new(4, 6), p);
        p -= Point::new(1, 1);
        assert_eq!(Point::new(3, 5), p);
        assert_eq!(
            Point::new(i32::MIN, 0),
            Point::new(i32::MAX, 0) + Point::new(1, 0)
        );
        assert_eq!(PointF::new(2.0, 4.0), 2.0 * PointF::new(1.0, 2.0));

        let mut s = Size::new(4, 6) / 2;
        assert_eq!(Size::new(2, 3), s);
        s *= 3;
        assert_eq!(Size::new(6, 9), s);
        assert_eq!(Size::new(0, 0), s / 0);
        assert_eq!(SizeF::new(6.0, 9.0), s.as_size_f());
        assert_eq!(Size::new(1, -1), SizeF::new(1.9, -1.9).as_size());

        let mut v = VectorF::from_points(PointF::new(1.0, 1.0), PointF::new(4.0, 5.0));
        assert_eq!(5.0, v.length());
        v.normalize();
        assert_float_eq(0.6, v.x);
        assert_float_eq(0.8, v.y);
    }

    #[test]
    fn rect_operations() {
        let mut r = Rect::new(10, 20, 0, 0);
        assert!(r.is_empty());
        r.normalize();
        assert_eq!(Rect::new(0, 0, 10, 20), r);
        r.intersect_ltrb(5, 30, 20, 10);
        assert_eq!(Rect::new(5, 10, 10, 20), r);
        r.intersect(&Rect::new(100, 100, 200, 200));
        assert_eq!(Rect::default(), r);
        assert!(!Rect::new(i32::MIN, 0, i32::MAX, 0).valid());
        assert!(Rect::new(0, 0, i32::MAX, i32::MAX).valid());
        assert!(Rect::new(0, 0, 2, 2).contains(1, 1));
        assert!(!Rect::new(0, 0, 2, 2).contains(2, 1));
        assert!(Rect::new(0, 0, 2, 2).near(&Rect::new(1, -1, 3, 2), 1));
        assert_eq!(
            Rect::new(2, 1, 4, 3),
            Rect::new(1, 2, 3, 4).swapped_clip_box(10, 10, false, false)
        );
        assert_eq!(
            Rect::new(6, 7, 8, 9),
            Rect::new(1, 2, 3, 4).swapped_clip_box(10, 10, true, true)
        );
        assert_eq!(
            Rect::new(0, 0, 3, 4),
            FloatRect::new(0.2, 0.2, 2.9, 3.9).get_closest_rect()
        );
        assert_eq!(
            Rect::default(),
            FloatRect::new(0.0, 0.0, 4e9, f32::NAN).get_closest_rect()
        );
    }
}
