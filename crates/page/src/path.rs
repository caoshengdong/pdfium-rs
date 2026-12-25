// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_path.cpp, cpdf_path.h

//! `CPDF_Path`: the points of a path, shared between copies until one of
//! them is changed.

use std::rc::Rc;

use fxcrt::{FloatRect, Matrix, PointF};
use fxge::path::{Path as FxPath, PathPoint, PathPointType};

/// `CPDF_Path`: a `SharedCopyOnWrite<CFX_RetainablePath>`.
#[derive(Debug, Clone, Default)]
pub struct Path {
    ref_: Option<Rc<FxPath>>,
}

impl Path {
    /// `CPDF_Path()`: a path that has no data yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// `CPDF_Path::Emplace`: new data, without points.
    pub fn emplace(&mut self) {
        self.ref_ = Some(Rc::new(FxPath::new()));
    }

    /// `CPDF_Path::HasRef`
    pub fn has_ref(&self) -> bool {
        self.ref_.is_some()
    }

    fn get_private_copy(&mut self) -> &mut FxPath {
        Rc::make_mut(self.ref_.get_or_insert_with(Default::default))
    }

    /// `CPDF_Path::GetPoints`. Empty without data, which PDFium needs here
    /// and in the other getters.
    pub fn get_points(&self) -> &[PathPoint] {
        self.ref_.as_ref().map_or(&[], |path| path.points())
    }

    /// `CPDF_Path::ClosePath`
    pub fn close_path(&mut self) {
        self.get_private_copy().close_path();
    }

    /// `CPDF_Path::GetPoint`. (0, 0) for a point there is not.
    pub fn get_point(&self, index: usize) -> PointF {
        self.get_points()
            .get(index)
            .map_or_else(PointF::default, |point| point.point)
    }

    /// `CPDF_Path::GetBoundingBox`
    pub fn get_bounding_box(&self) -> FloatRect {
        self.ref_
            .as_ref()
            .map_or_else(FloatRect::default, |path| path.get_bounding_box())
    }

    /// `CPDF_Path::GetBoundingBoxForStrokePath`
    pub fn get_bounding_box_for_stroke_path(&self, line_width: f32, miter_limit: f32) -> FloatRect {
        self.ref_.as_ref().map_or_else(FloatRect::default, |path| {
            path.get_bounding_box_for_stroke_path(line_width, miter_limit)
        })
    }

    /// `CPDF_Path::GetRectOppositeCorner`: the corner opposite to the first
    /// point, if the path is a rectangle.
    pub fn get_rect_opposite_corner(&self) -> Option<PointF> {
        self.ref_.as_ref()?.get_rect_opposite_corner()
    }

    /// `CPDF_Path::Transform`
    pub fn transform(&mut self, matrix: &Matrix) {
        self.get_private_copy().transform(matrix);
    }

    /// `CPDF_Path::Append`
    pub fn append(&mut self, path: &FxPath, matrix: &Matrix) {
        self.get_private_copy().append(path, Some(matrix));
    }

    /// `CPDF_Path::AppendFloatRect`
    pub fn append_float_rect(&mut self, rect: &FloatRect) {
        self.get_private_copy().append_float_rect(rect);
    }

    /// `CPDF_Path::AppendRect`
    pub fn append_rect(&mut self, left: f32, bottom: f32, right: f32, top: f32) {
        self.get_private_copy()
            .append_rect(left, bottom, right, top);
    }

    /// `CPDF_Path::AppendPoint`
    pub fn append_point(&mut self, point: PointF, type_: PathPointType) {
        self.get_private_copy().append_point(point, type_);
    }

    /// `CPDF_Path::AppendPoints`
    pub fn append_points(&mut self, points: &[PathPoint]) {
        self.get_private_copy().append_points(points);
    }

    /// `CPDF_Path::GetObject`: the path that the device draws.
    pub fn get_object(&self) -> Option<&Rc<FxPath>> {
        self.ref_.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_share_until_written() {
        let mut path = Path::new();
        assert!(!path.has_ref());
        assert!(path.get_points().is_empty());
        path.append_rect(0.0, 0.0, 10.0, 20.0);
        let copy = path.clone();
        assert!(Rc::ptr_eq(
            path.get_object().unwrap(),
            copy.get_object().unwrap()
        ));
        path.transform(&Matrix::new(1.0, 0.0, 0.0, 1.0, 5.0, 5.0));
        assert_eq!(copy.get_point(0), PointF::new(0.0, 0.0));
        assert_eq!(path.get_point(0), PointF::new(5.0, 5.0));
        assert_eq!(
            path.get_rect_opposite_corner(),
            Some(PointF::new(15.0, 25.0))
        );
    }
}
