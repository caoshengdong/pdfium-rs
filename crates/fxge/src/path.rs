// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxge/cfx_path.cpp, cfx_path.h

//! `CFX_Path`: the points of a path, with what the renderer asks about them:
//! their bounding box, with and without a stroke, and whether they are a
//! rectangle.
//!
//! `CFX_RetainablePath` is an `Rc<Path>` where one is wanted.

use fxcrt::system::fxsys_is_float_equal;
use fxcrt::{FloatRect, Matrix, PointF};

/// `CFX_Path::Point::Type`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum PathPointType {
    /// `kLine`
    #[default]
    Line,
    /// `kBezier`
    Bezier,
    /// `kMove`
    Move,
}

/// `CFX_Path::Point`
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PathPoint {
    /// `point_`
    pub point: PointF,
    /// `type_`
    pub type_: PathPointType,
    /// `close_figure_`
    pub close_figure: bool,
}

impl PathPoint {
    /// `Point(const CFX_PointF& point, Type type, bool close)`
    pub const fn new(point: PointF, type_: PathPointType, close: bool) -> Self {
        Self {
            point,
            type_,
            close_figure: close,
        }
    }

    /// `IsTypeAndOpen`
    pub fn is_type_and_open(&self, type_: PathPointType) -> bool {
        self.type_ == type_ && !self.close_figure
    }
}

/// `PointsFloatEqual`
fn points_float_equal(p1: PointF, p2: PointF) -> bool {
    fxsys_is_float_equal(p1.x, p2.x) && fxsys_is_float_equal(p1.y, p2.y)
}

/// `IsRectPreTransform`
fn is_rect_pre_transform(points: &[PathPoint]) -> bool {
    if points.len() != 5 && points.len() != 4 {
        return false;
    }

    if points.len() == 4 && !points[3].close_figure {
        return false;
    }

    if points.len() == 5 && !points_float_equal(points[0].point, points[4].point) {
        return false;
    }

    if points_float_equal(points[0].point, points[2].point)
        || points_float_equal(points[1].point, points[3].point)
    {
        return false;
    }

    points[1..].iter().all(|p| p.type_ == PathPointType::Line)
}

/// `XYBothNotEqual`
fn xy_both_not_equal(p1: PointF, p2: PointF) -> bool {
    !fxsys_is_float_equal(p1.x, p2.x) && !fxsys_is_float_equal(p1.y, p2.y)
}

/// `IsRectImpl`
fn is_rect_impl(points: &[PathPoint]) -> bool {
    if !is_rect_pre_transform(points) {
        return false;
    }

    for i in 1..4 {
        if xy_both_not_equal(points[i].point, points[i - 1].point) {
            return false;
        }
    }

    !xy_both_not_equal(points[0].point, points[3].point)
}

/// `CreateRectFromPoints`
fn create_rect_from_points(p1: PointF, p2: PointF) -> FloatRect {
    let mut rect = FloatRect::new(p1.x, p1.y, p2.x, p2.y);
    rect.normalize();
    rect
}

/// `PathPointsNeedNormalization`
fn path_points_need_normalization(points: &[PathPoint]) -> bool {
    points.len() > 5 || (points.len() == 5 && !points_float_equal(points[0].point, points[4].point))
}

/// `IsBetweenOnAxisAlignedLine`: whether `point` lies strictly between
/// `prev` and `next` on a horizontal or vertical line, so dropping it does
/// not change the path shape.
fn is_between_on_axis_aligned_line(prev: PointF, point: PointF, next: PointF) -> bool {
    if fxsys_is_float_equal(prev.y, point.y) && fxsys_is_float_equal(point.y, next.y) {
        return (prev.x < point.x && point.x < next.x) || (prev.x > point.x && point.x > next.x);
    }
    if fxsys_is_float_equal(prev.x, point.x) && fxsys_is_float_equal(point.x, next.x) {
        return (prev.y < point.y && point.y < next.y) || (prev.y > point.y && point.y > next.y);
    }
    false
}

/// `GetNormalizedPoints`
fn get_normalized_points(points: &[PathPoint]) -> Vec<PathPoint> {
    debug_assert!(path_points_need_normalization(points));

    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return Vec::new();
    };
    let expected_size = if points_float_equal(first.point, last.point) {
        5
    } else {
        4
    };
    if expected_size == 4 && !last.close_figure {
        return Vec::new();
    }

    let mut normalized: Vec<PathPoint> = Vec::with_capacity(expected_size);
    normalized.push(*first);

    for it in 1..points.len() {
        // Exactly `expected_size` points left. Stop normalizing and take what
        // is left.
        if normalized.len() + (points.len() - it) == expected_size {
            normalized.extend_from_slice(&points[it..]);
            break;
        }

        let point = points[it];
        let back = normalized[normalized.len() - 1];
        if point.type_ == PathPointType::Line && !back.close_figure {
            let next = points.get(it + 1);
            if !point.close_figure {
                // If the line does not move, skip this point.
                if points_float_equal(point.point, back.point) {
                    continue;
                }

                // If the line continues straight on along the same edge, skip
                // this point. Some PDF generators emit a rectangle with an
                // extra vertex in the middle of an edge.
                if let Some(next) = next
                    && next.type_ == PathPointType::Line
                    && is_between_on_axis_aligned_line(back.point, point.point, next.point)
                {
                    continue;
                }
            } else if next.is_none()
                && (points_float_equal(point.point, back.point)
                    || is_between_on_axis_aligned_line(back.point, point.point, first.point))
            {
                let n = normalized.len();
                normalized[n - 1].close_figure = true;
                continue;
            }
        }

        // Too many points. Not considered as a rectangle.
        if normalized.len() >= expected_size {
            return Vec::new();
        }

        normalized.push(point);
    }

    debug_assert_eq!(expected_size, normalized.len());
    normalized
}

/// `UpdateLineEndPoints`
fn update_line_end_points(rect: &mut FloatRect, start_pos: PointF, end_pos: PointF, hw: f32) {
    if start_pos.x == end_pos.x {
        if start_pos.y == end_pos.y {
            rect.update_rect(end_pos + PointF::new(hw, hw));
            rect.update_rect(end_pos - PointF::new(hw, hw));
            return;
        }

        let point_y = if end_pos.y < start_pos.y {
            end_pos.y - hw
        } else {
            end_pos.y + hw
        };

        rect.update_rect(PointF::new(end_pos.x + hw, point_y));
        rect.update_rect(PointF::new(end_pos.x - hw, point_y));
        return;
    }

    if start_pos.y == end_pos.y {
        let point_x = if end_pos.x < start_pos.x {
            end_pos.x - hw
        } else {
            end_pos.x + hw
        };

        rect.update_rect(PointF::new(point_x, end_pos.y + hw));
        rect.update_rect(PointF::new(point_x, end_pos.y - hw));
        return;
    }

    let diff = end_pos - start_pos;
    let ll = diff.x.hypot(diff.y);
    let mx = end_pos.x + hw * diff.x / ll;
    let my = end_pos.y + hw * diff.y / ll;
    let dx1 = hw * diff.y / ll;
    let dy1 = hw * diff.x / ll;
    rect.update_rect(PointF::new(mx - dx1, my + dy1));
    rect.update_rect(PointF::new(mx + dx1, my - dy1));
}

/// `UpdateLineJoinPoints`. `miter_limit` is not used, as in the original.
fn update_line_join_points(
    rect: &mut FloatRect,
    start_pos: PointF,
    mid_pos: PointF,
    end_pos: PointF,
    half_width: f32,
    _miter_limit: f32,
) {
    let mut start_k = 0.0f32;
    let mut start_c = 0.0f32;
    let mut end_k = 0.0f32;
    let mut end_c = 0.0f32;
    let mut start_dc = 0.0f32;
    let mut end_dc = 0.0f32;
    let one_twentieth = 1.0f32 / 20.0;
    let start_vert = (start_pos.x - mid_pos.x).abs() < one_twentieth;
    let end_vert = (mid_pos.x - end_pos.x).abs() < one_twentieth;
    if start_vert && end_vert {
        let start_dir = if mid_pos.y > start_pos.y {
            1.0f32
        } else {
            -1.0
        };
        let point_y = mid_pos.y + half_width * start_dir;
        rect.update_rect(PointF::new(mid_pos.x + half_width, point_y));
        rect.update_rect(PointF::new(mid_pos.x - half_width, point_y));
        return;
    }

    if !start_vert {
        let start_to_mid = start_pos - mid_pos;
        start_k = (mid_pos.y - start_pos.y) / (mid_pos.x - start_pos.x);
        start_c = mid_pos.y - (start_k * mid_pos.x);
        let start_len = start_to_mid.x.hypot(start_to_mid.y);
        start_dc = (half_width * start_len / start_to_mid.x).abs();
    }
    if !end_vert {
        let end_to_mid = end_pos - mid_pos;
        end_k = end_to_mid.y / end_to_mid.x;
        end_c = mid_pos.y - (end_k * mid_pos.x);
        let end_len = end_to_mid.x.hypot(end_to_mid.y);
        end_dc = (half_width * end_len / end_to_mid.x).abs();
    }
    if start_vert {
        let mut outside = PointF::new(start_pos.x, 0.0);
        if end_pos.x < start_pos.x {
            outside.x += half_width;
        } else {
            outside.x -= half_width;
        }

        if start_pos.y < (end_k * start_pos.x) + end_c {
            outside.y = (end_k * outside.x) + end_c + end_dc;
        } else {
            outside.y = (end_k * outside.x) + end_c - end_dc;
        }

        rect.update_rect(outside);
        return;
    }

    if end_vert {
        let mut outside = PointF::new(end_pos.x, 0.0);
        if start_pos.x < end_pos.x {
            outside.x += half_width;
        } else {
            outside.x -= half_width;
        }

        if end_pos.y < (start_k * end_pos.x) + start_c {
            outside.y = (start_k * outside.x) + start_c + start_dc;
        } else {
            outside.y = (start_k * outside.x) + start_c - start_dc;
        }

        rect.update_rect(outside);
        return;
    }

    if (start_k - end_k).abs() < one_twentieth {
        let start_dir = if mid_pos.x > start_pos.x { 1 } else { -1 };
        let end_dir = if end_pos.x > mid_pos.x { 1 } else { -1 };
        if start_dir == end_dir {
            update_line_end_points(rect, mid_pos, end_pos, half_width);
        } else {
            update_line_end_points(rect, start_pos, mid_pos, half_width);
        }
        return;
    }

    let mut start_outside_c = start_c;
    if end_pos.y < (start_k * end_pos.x) + start_c {
        start_outside_c += start_dc;
    } else {
        start_outside_c -= start_dc;
    }

    let mut end_outside_c = end_c;
    if start_pos.y < (end_k * start_pos.x) + end_c {
        end_outside_c += end_dc;
    } else {
        end_outside_c -= end_dc;
    }

    let join_x = (end_outside_c - start_outside_c) / (start_k - end_k);
    let join_y = start_k * join_x + start_outside_c;
    rect.update_rect(PointF::new(join_x, join_y));
}

/// `CFX_Path`
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Path {
    points: Vec<PathPoint>,
}

impl Path {
    /// `CFX_Path::CFX_Path`
    pub fn new() -> Self {
        Self::default()
    }

    /// `Clear`
    pub fn clear(&mut self) {
        self.points.clear();
    }

    /// `GetType`. `index` must be less than the number of points; a point
    /// that the path does not have is a default one.
    pub fn get_type(&self, index: usize) -> PathPointType {
        self.points
            .get(index)
            .map_or_else(Default::default, |p| p.type_)
    }

    /// `IsClosingFigure`. `index` must be less than the number of points.
    pub fn is_closing_figure(&self, index: usize) -> bool {
        self.points.get(index).is_some_and(|p| p.close_figure)
    }

    /// `GetPoint`. `index` must be less than the number of points.
    pub fn get_point(&self, index: usize) -> PointF {
        self.points
            .get(index)
            .map_or_else(Default::default, |p| p.point)
    }

    /// `GetPoints() const`
    pub fn points(&self) -> &[PathPoint] {
        &self.points
    }

    /// `GetPoints()`
    pub fn points_mut(&mut self) -> &mut Vec<PathPoint> {
        &mut self.points
    }

    /// `ClosePath`
    pub fn close_path(&mut self) {
        if let Some(last) = self.points.last_mut() {
            last.close_figure = true;
        }
    }

    /// `Append`
    pub fn append(&mut self, src: &Path, matrix: Option<&Matrix>) {
        if src.points.is_empty() {
            return;
        }

        let cur_size = self.points.len();
        self.points.extend_from_slice(&src.points);

        let Some(matrix) = matrix else {
            return;
        };

        for point in &mut self.points[cur_size..] {
            point.point = matrix.transform(point.point);
        }
    }

    /// `AppendPoint`
    pub fn append_point(&mut self, point: PointF, type_: PathPointType) {
        self.points.push(PathPoint::new(point, type_, false));
    }

    /// `AppendPoints`
    pub fn append_points(&mut self, points: &[PathPoint]) {
        self.points.extend_from_slice(points);
    }

    /// `AppendLine`
    pub fn append_line(&mut self, pt1: PointF, pt2: PointF) {
        // The differences are compared with the `double` 0.001.
        let needs_move = match self.points.last() {
            None => true,
            Some(last) => {
                f64::from(last.point.x - pt1.x).abs() > 0.001
                    || f64::from(last.point.y - pt1.y).abs() > 0.001
            }
        };
        if needs_move {
            self.append_point(pt1, PathPointType::Move);
        }
        self.append_point(pt2, PathPointType::Line);
    }

    /// `AppendFloatRect`
    pub fn append_float_rect(&mut self, rect: &FloatRect) {
        self.append_rect(rect.left, rect.bottom, rect.right, rect.top);
    }

    /// `AppendRect`
    pub fn append_rect(&mut self, left: f32, bottom: f32, right: f32, top: f32) {
        let left_bottom = PointF::new(left, bottom);
        let left_top = PointF::new(left, top);
        let right_top = PointF::new(right, top);
        let right_bottom = PointF::new(right, bottom);

        self.append_line(left_bottom, left_top);
        self.append_line(left_top, right_top);
        self.append_line(right_top, right_bottom);
        self.append_line(right_bottom, left_bottom);
        self.close_path();
    }

    /// `GetBoundingBox`
    pub fn get_bounding_box(&self) -> FloatRect {
        let Some(first) = self.points.first() else {
            return FloatRect::default();
        };

        let mut rect = FloatRect::from_point(first.point);
        for point in &self.points[1..] {
            rect.update_rect(point.point);
        }
        rect
    }

    /// `GetBoundingBoxForStrokePath`. Where the original stops in a CHECK (a
    /// path that does not start with a move, Béziers that are not in sets of
    /// three), what has been found so far is returned.
    pub fn get_bounding_box_for_stroke_path(&self, line_width: f32, miter_limit: f32) -> FloatRect {
        let points = &self.points;
        let mut rect = FloatRect::new(100000.0, 100000.0, -100000.0, -100000.0);
        let mut i_point = 0usize;
        let half_width = line_width;
        let mut i_start_point;
        let mut i_end_point;
        let mut i_middle_point = 0usize;
        let mut join;
        while i_point < points.len() {
            if points[i_point].type_ == PathPointType::Move {
                if i_point + 1 == points.len() {
                    if points[i_point].close_figure {
                        // Update `rect` right away since this is the final
                        // point to be drawn.
                        rect.update_rect(points[i_point].point);
                    }
                    break;
                }

                i_start_point = i_point + 1;
                i_end_point = i_point;
                join = false;
            } else {
                if points[i_point].is_type_and_open(PathPointType::Bezier) {
                    // Callers are responsible for adding Beziers in sets of 3.
                    if i_point + 2 >= points.len() {
                        return rect;
                    }
                    rect.update_rect(points[i_point].point);
                    rect.update_rect(points[i_point + 1].point);
                    i_point += 2;
                }

                let Some(previous) = i_point.checked_sub(1) else {
                    return rect;
                };
                if i_point + 1 == points.len() || points[i_point + 1].type_ == PathPointType::Move {
                    i_start_point = previous;
                    i_end_point = i_point;
                    join = false;
                } else {
                    i_start_point = previous;
                    i_middle_point = i_point;
                    i_end_point = i_point + 1;
                    join = true;
                }
            }

            if i_start_point >= points.len() || i_end_point >= points.len() {
                return rect;
            }
            if join {
                update_line_join_points(
                    &mut rect,
                    points[i_start_point].point,
                    points[i_middle_point].point,
                    points[i_end_point].point,
                    half_width,
                    miter_limit,
                );
            } else {
                update_line_end_points(
                    &mut rect,
                    points[i_start_point].point,
                    points[i_end_point].point,
                    half_width,
                );
            }
            i_point += 1;
        }
        rect
    }

    /// `Transform`
    pub fn transform(&mut self, matrix: &Matrix) {
        for point in &mut self.points {
            point.point = matrix.transform(point.point);
        }
    }

    /// `IsRect`
    pub fn is_rect(&self) -> bool {
        if path_points_need_normalization(&self.points) {
            return is_rect_impl(&get_normalized_points(&self.points));
        }
        is_rect_impl(&self.points)
    }

    /// `GetRectOppositeCorner`: if `is_rect()`, the corner diagonally
    /// opposite to the first point. This is not always the third point,
    /// because a rectangle can have points that do not change its shape.
    pub fn get_rect_opposite_corner(&self) -> Option<PointF> {
        let normalized;
        let path_points: &[PathPoint] = if path_points_need_normalization(&self.points) {
            normalized = get_normalized_points(&self.points);
            &normalized
        } else {
            &self.points
        };

        if !is_rect_impl(path_points) {
            return None;
        }

        // GetNormalizedPoints() keeps the first point, so this is also the
        // opposite corner of the first point of the path.
        Some(path_points[2].point)
    }

    /// `GetRect`
    pub fn get_rect(&self, matrix: Option<&Matrix>) -> Option<FloatRect> {
        let normalized;
        let path_points: &[PathPoint] = if path_points_need_normalization(&self.points) {
            normalized = get_normalized_points(&self.points);
            &normalized
        } else {
            &self.points
        };

        let Some(matrix) = matrix else {
            if !is_rect_impl(path_points) {
                return None;
            }

            return Some(create_rect_from_points(
                path_points[0].point,
                path_points[2].point,
            ));
        };

        if !is_rect_pre_transform(path_points) {
            return None;
        }

        let mut points = [PointF::default(); 5];
        for (i, path_point) in path_points.iter().enumerate().take(5) {
            points[i] = matrix.transform(path_point.point);

            if i == 0 {
                continue;
            }

            if xy_both_not_equal(points[i], points[i - 1]) {
                return None;
            }
        }

        if xy_both_not_equal(points[0], points[3]) {
            return None;
        }

        Some(create_rect_from_points(points[0], points[2]))
    }
}

#[cfg(test)]
#[path = "path_tests.rs"]
mod tests;
