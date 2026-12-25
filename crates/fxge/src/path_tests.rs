// Copyright 2021 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fxge/cfx_path_unittest.cpp

//! The tests of `cfx_path_unittest.cpp`.

use fxcrt::{FloatRect, Matrix, PointF};

use super::{Path, PathPointType};

/// `EXPECT_FLOAT_EQ`: equal within 4 units in the last place; NaN is never
/// equal.
#[track_caller]
fn expect_float_eq(expected: f32, actual: f32) {
    fn biased(bits: u32) -> u32 {
        const SIGN: u32 = 0x8000_0000;
        if bits & SIGN != 0 {
            (!bits).wrapping_add(1)
        } else {
            SIGN | bits
        }
    }
    let ok = !expected.is_nan() && !actual.is_nan() && {
        let a = biased(expected.to_bits());
        let b = biased(actual.to_bits());
        a.abs_diff(b) <= 4
    };
    assert!(ok, "expected {expected:?}, got {actual:?}");
}

#[test]
fn basic_test() {
    let mut path = Path::new();
    path.append_rect(
        /*left=*/ 1.0, /*bottom=*/ 2.0, /*right=*/ 3.0, /*top=*/ 5.0,
    );
    assert_eq!(5, path.points().len());
    assert!(path.is_rect());
    assert_eq!(
        Some(FloatRect::new(1.0, 2.0, 3.0, 5.0)),
        path.get_rect(None)
    );
    assert_eq!(FloatRect::new(1.0, 2.0, 3.0, 5.0), path.get_bounding_box());

    const SCALE_MATRIX: Matrix = Matrix::new(1.0, 0.0, 0.0, 2.0, 60.0, 70.0);
    assert_eq!(
        Some(FloatRect::new(61.0, 74.0, 63.0, 80.0)),
        path.get_rect(Some(&SCALE_MATRIX))
    );
    assert_eq!(FloatRect::new(1.0, 2.0, 3.0, 5.0), path.get_bounding_box());

    path.clear();
    assert_eq!(0, path.points().len());
    assert!(!path.is_rect());
    assert_eq!(FloatRect::default(), path.get_bounding_box());

    // 4 points without a closed path does not make a rect.
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Move);
    path.append_point(PointF::new(0.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(1.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(1.0, 0.0), PathPointType::Line);
    assert_eq!(4, path.points().len());
    assert!(!path.is_rect());
    assert!(path.get_rect(None).is_none());
    assert_eq!(FloatRect::new(0.0, 0.0, 1.0, 1.0), path.get_bounding_box());

    // 4 points with a closed path makes a rect.
    path.close_path();
    assert_eq!(4, path.points().len());
    assert!(path.is_rect());
    assert_eq!(
        Some(FloatRect::new(0.0, 0.0, 1.0, 1.0)),
        path.get_rect(None)
    );
    assert_eq!(FloatRect::new(0.0, 0.0, 1.0, 1.0), path.get_bounding_box());

    path.transform(&SCALE_MATRIX);
    assert!(path.is_rect());
    assert_eq!(
        Some(FloatRect::new(60.0, 70.0, 61.0, 72.0)),
        path.get_rect(None)
    );
    assert_eq!(
        FloatRect::new(60.0, 70.0, 61.0, 72.0),
        path.get_bounding_box()
    );

    path.clear();
    path.append_float_rect(&FloatRect::new(1.0, 2.0, 3.0, 5.0));
    assert!(path.is_rect());
    assert_eq!(
        Some(FloatRect::new(1.0, 2.0, 3.0, 5.0)),
        path.get_rect(None)
    );
    assert_eq!(FloatRect::new(1.0, 2.0, 3.0, 5.0), path.get_bounding_box());
}

#[test]
fn shear_transform() {
    let mut path = Path::new();
    path.append_rect(
        /*left=*/ 1.0, /*bottom=*/ 2.0, /*right=*/ 3.0, /*top=*/ 5.0,
    );

    const SHEAR_MATRIX: Matrix = Matrix::new(1.0, 2.0, 0.0, 1.0, 0.0, 0.0);
    assert!(path.is_rect());
    assert!(path.get_rect(Some(&SHEAR_MATRIX)).is_none());
    assert_eq!(FloatRect::new(1.0, 2.0, 3.0, 5.0), path.get_bounding_box());

    path.transform(&SHEAR_MATRIX);
    assert!(!path.is_rect());
    assert!(path.get_rect(None).is_none());
    assert_eq!(FloatRect::new(1.0, 4.0, 3.0, 11.0), path.get_bounding_box());

    let shear_inverse_matrix = SHEAR_MATRIX.get_inverse();
    assert_eq!(
        Some(FloatRect::new(1.0, 2.0, 3.0, 5.0)),
        path.get_rect(Some(&shear_inverse_matrix))
    );
    assert_eq!(FloatRect::new(1.0, 4.0, 3.0, 11.0), path.get_bounding_box());

    path.transform(&shear_inverse_matrix);
    assert!(path.is_rect());
    assert_eq!(
        Some(FloatRect::new(1.0, 2.0, 3.0, 5.0)),
        path.get_rect(None)
    );
    assert_eq!(FloatRect::new(1.0, 2.0, 3.0, 5.0), path.get_bounding_box());
}

#[test]
fn micro_shear_transform_tolerance() {
    let mut path = Path::new();
    path.append_rect(
        /*left=*/ 1.0, /*bottom=*/ 2.0, /*right=*/ 3.0, /*top=*/ 5.0,
    );

    // The digits of the original are kept; they give the same `f32`.
    #[allow(clippy::excessive_precision)]
    const MICRO_DEVIATION_MATRIX: Matrix = Matrix::new(1.0, 0.0, -4.69486423e-08, 1.0, 0.0, 0.0);
    assert!(path.is_rect());
    // Use EXPECT_FLOAT_EQ() instead of EXPECT_EQ() with `CFX_FloatRect` because
    // `CFX_FloatRect` uses exact floating-point equality.
    let rect = path.get_rect(Some(&MICRO_DEVIATION_MATRIX));
    let Some(rect) = rect else {
        panic!("GetRect() has no value");
    };
    expect_float_eq(1.0, rect.left);
    expect_float_eq(2.0, rect.bottom);
    expect_float_eq(3.0, rect.right);
    expect_float_eq(5.0, rect.top);
}

#[test]
fn five_point_rect_fuzzy_endpoints() {
    let mut path = Path::new();
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Move);
    path.append_point(PointF::new(2.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(1e-7, -1e-7), PathPointType::Line);
    assert!(path.is_rect());
    assert_eq!(
        Some(FloatRect::new(0.0, 0.0, 2.0, 1.0)),
        path.get_rect(None)
    );
}

#[test]
fn hexagon() {
    let mut path = Path::new();
    path.append_point(PointF::new(1.0, 0.0), PathPointType::Move);
    path.append_point(PointF::new(2.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(3.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 2.0), PathPointType::Line);
    path.append_point(PointF::new(1.0, 2.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 1.0), PathPointType::Line);
    assert_eq!(6, path.points().len());
    assert_eq!(PathPointType::Line, path.get_type(5));
    assert!(!path.is_closing_figure(5));
    assert!(!path.is_rect());
    assert!(path.get_rect(None).is_none());
    assert_eq!(FloatRect::new(0.0, 0.0, 3.0, 2.0), path.get_bounding_box());

    path.close_path();
    assert_eq!(6, path.points().len());
    assert_eq!(PathPointType::Line, path.get_type(5));
    assert!(path.is_closing_figure(5));
    assert!(!path.is_rect());
    assert!(path.get_rect(None).is_none());

    // Calling ClosePath() repeatedly makes no difference.
    path.close_path();
    assert_eq!(6, path.points().len());
    assert_eq!(PathPointType::Line, path.get_type(5));
    assert!(path.is_closing_figure(5));
    assert!(!path.is_rect());
    assert!(path.get_rect(None).is_none());

    // A hexagon with the same start/end point is still not a rectangle.
    path.clear();
    path.append_point(PointF::new(1.0, 0.0), PathPointType::Move);
    path.append_point(PointF::new(2.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(3.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 2.0), PathPointType::Line);
    path.append_point(PointF::new(1.0, 2.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(1.0, 0.0), PathPointType::Line);
    assert!(!path.is_rect());
    assert!(path.get_rect(None).is_none());
    assert_eq!(FloatRect::new(0.0, 0.0, 3.0, 2.0), path.get_bounding_box());
}

#[test]
fn close_path() {
    // The path starts out open.
    let mut path = Path::new();
    path.append_line(PointF::new(0.0, 0.0), PointF::new(0.0, 1.0));
    path.append_line(PointF::new(0.0, 1.0), PointF::new(1.0, 1.0));
    path.append_line(PointF::new(1.0, 1.0), PointF::new(1.0, 0.0));
    assert_eq!(4, path.points().len());
    assert_eq!(PathPointType::Line, path.get_type(3));
    assert!(!path.is_closing_figure(3));
    assert!(!path.is_rect());
    assert!(path.get_rect(None).is_none());

    const IDENTITY_MATRIX: Matrix = Matrix::new(1.0, 0.0, 0.0, 1.0, 0.0, 0.0);
    assert!(IDENTITY_MATRIX.is_identity());
    assert!(path.get_rect(Some(&IDENTITY_MATRIX)).is_none());

    path.close_path();
    assert_eq!(4, path.points().len());
    assert_eq!(PathPointType::Line, path.get_type(3));
    assert!(path.is_closing_figure(3));
    assert!(path.is_rect());
    assert_eq!(
        Some(FloatRect::new(0.0, 0.0, 1.0, 1.0)),
        path.get_rect(None)
    );

    // Calling ClosePath() repeatedly makes no difference.
    path.close_path();
    assert_eq!(4, path.points().len());
    assert_eq!(PathPointType::Line, path.get_type(3));
    assert!(path.is_closing_figure(3));
    assert!(path.is_rect());
    assert_eq!(
        Some(FloatRect::new(0.0, 0.0, 1.0, 1.0)),
        path.get_rect(None)
    );

    path.append_point(PointF::new(0.0, 0.0), PathPointType::Line);
    path.close_path();
    assert_eq!(5, path.points().len());
    assert_eq!(PathPointType::Line, path.get_type(3));
    assert!(path.is_closing_figure(3));
    assert_eq!(PathPointType::Line, path.get_type(4));
    assert!(path.is_closing_figure(4));
    assert!(path.is_rect());
    assert_eq!(
        Some(FloatRect::new(0.0, 0.0, 1.0, 1.0)),
        path.get_rect(None)
    );
}

#[test]
fn five_point_rect() {
    let mut path = Path::new();
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Move);
    path.append_point(PointF::new(2.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Line);
    assert_eq!(5, path.points().len());
    assert_eq!(PathPointType::Line, path.get_type(4));
    assert!(!path.is_closing_figure(4));
    assert!(path.is_rect());
    assert_eq!(
        Some(FloatRect::new(0.0, 0.0, 2.0, 1.0)),
        path.get_rect(None)
    );

    path.close_path();
    assert_eq!(5, path.points().len());
    assert_eq!(PathPointType::Line, path.get_type(4));
    assert!(path.is_closing_figure(4));
    assert!(path.is_rect());
    assert_eq!(
        Some(FloatRect::new(0.0, 0.0, 2.0, 1.0)),
        path.get_rect(None)
    );

    // 4-point rect with a duplicate point.
    path.clear();
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Move);
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 1.0), PathPointType::Line);
    assert_eq!(5, path.points().len());
    assert!(!path.is_rect());
    assert!(path.get_rect(None).is_none());

    path.close_path();
    assert!(path.is_rect());
    assert_eq!(
        Some(FloatRect::new(0.0, 0.0, 2.0, 1.0)),
        path.get_rect(None)
    );

    // 4-point rect with a collinear point on an edge.
    path.clear();
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Move);
    path.append_point(PointF::new(1.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 1.0), PathPointType::Line);
    path.close_path();
    assert_eq!(5, path.points().len());
    assert!(path.is_rect());
    assert_eq!(
        Some(FloatRect::new(0.0, 0.0, 2.0, 1.0)),
        path.get_rect(None)
    );

    // 4-point rect with a collinear point on the closing edge.
    path.clear();
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Move);
    path.append_point(PointF::new(2.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 0.1), PathPointType::Line);
    path.close_path();
    assert_eq!(5, path.points().len());
    assert!(path.is_rect());
    assert_eq!(
        Some(FloatRect::new(0.0, 0.0, 2.0, 1.0)),
        path.get_rect(None)
    );
    assert_eq!(FloatRect::new(0.0, 0.0, 2.0, 1.0), path.get_bounding_box());
}

#[test]
fn six_plus_point_rect() {
    let mut path = Path::new();
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Move);
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Line);
    assert!(path.is_rect());
    assert_eq!(
        Some(FloatRect::new(0.0, 0.0, 2.0, 1.0)),
        path.get_rect(None)
    );
    assert_eq!(FloatRect::new(0.0, 0.0, 2.0, 1.0), path.get_bounding_box());

    path.clear();
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Move);
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Line);
    assert!(path.is_rect());
    assert_eq!(
        Some(FloatRect::new(0.0, 0.0, 2.0, 1.0)),
        path.get_rect(None)
    );
    assert_eq!(FloatRect::new(0.0, 0.0, 2.0, 1.0), path.get_bounding_box());

    // 4-point rect with duplicate points that does not repeat the start point at
    // the end.
    path.clear();
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Move);
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 1.0), PathPointType::Line);
    path.close_path();
    assert_eq!(6, path.points().len());
    assert!(path.is_rect());
    assert_eq!(
        Some(FloatRect::new(0.0, 0.0, 2.0, 1.0)),
        path.get_rect(None)
    );
    assert_eq!(FloatRect::new(0.0, 0.0, 2.0, 1.0), path.get_bounding_box());
}

#[test]
fn get_rect_opposite_corner() {
    let mut path = Path::new();
    path.append_rect(
        /*left=*/ 1.0, /*bottom=*/ 2.0, /*right=*/ 3.0, /*top=*/ 5.0,
    );
    assert_eq!(Some(PointF::new(3.0, 5.0)), path.get_rect_opposite_corner());

    // A duplicate point makes GetPoints()[2] a point on the first edge.
    path.clear();
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Move);
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Line);
    assert_eq!(PointF::new(2.0, 0.0), path.points()[2].point);
    assert_eq!(Some(PointF::new(2.0, 1.0)), path.get_rect_opposite_corner());

    // So does an extra point in the middle of the first edge.
    path.clear();
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Move);
    path.append_point(PointF::new(1.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Line);
    path.close_path();
    assert_eq!(PointF::new(2.0, 0.0), path.points()[2].point);
    assert_eq!(Some(PointF::new(2.0, 1.0)), path.get_rect_opposite_corner());

    // Same as above, but closed without repeating the first point.
    path.clear();
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Move);
    path.append_point(PointF::new(1.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 1.0), PathPointType::Line);
    path.close_path();
    assert_eq!(PointF::new(2.0, 0.0), path.points()[2].point);
    assert_eq!(Some(PointF::new(2.0, 1.0)), path.get_rect_opposite_corner());

    path.clear();
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Move);
    path.append_point(PointF::new(2.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(3.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 1.0), PathPointType::Line);
    path.close_path();
    assert!(path.get_rect_opposite_corner().is_none());
}

#[test]
fn six_plus_point_rect_with_collinear_points() {
    // A rectangle with an extra point in the middle of its bottom edge, closed
    // with "h". This is how some PDF generators emit rectangular clip paths.
    let mut path = Path::new();
    path.append_point(PointF::new(0.0, 1.0), PathPointType::Move);
    path.append_point(PointF::new(2.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(1.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 1.0), PathPointType::Line);
    path.close_path();
    assert_eq!(6, path.points().len());
    assert!(path.is_rect());
    assert_eq!(
        Some(FloatRect::new(0.0, 0.0, 2.0, 1.0)),
        path.get_rect(None)
    );

    const SCALE_MATRIX: Matrix = Matrix::new(1.0, 0.0, 0.0, 2.0, 60.0, 70.0);
    assert_eq!(
        Some(FloatRect::new(60.0, 70.0, 62.0, 72.0)),
        path.get_rect(Some(&SCALE_MATRIX))
    );

    // An extra point on a vertical edge.
    path.clear();
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Move);
    path.append_point(PointF::new(2.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 0.5), PathPointType::Line);
    path.append_point(PointF::new(2.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Line);
    path.close_path();
    assert!(path.is_rect());
    assert_eq!(
        Some(FloatRect::new(0.0, 0.0, 2.0, 1.0)),
        path.get_rect(None)
    );

    // Extra points on two edges.
    path.clear();
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Move);
    path.append_point(PointF::new(1.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(1.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Line);
    path.close_path();
    assert_eq!(7, path.points().len());
    assert!(path.is_rect());
    assert_eq!(
        Some(FloatRect::new(60.0, 70.0, 62.0, 72.0)),
        path.get_rect(Some(&SCALE_MATRIX))
    );

    // Same as above, but closed without repeating the first point.
    path.clear();
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Move);
    path.append_point(PointF::new(1.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(1.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 1.0), PathPointType::Line);
    path.close_path();
    assert_eq!(6, path.points().len());
    assert!(path.is_rect());
    assert_eq!(
        Some(FloatRect::new(0.0, 0.0, 2.0, 1.0)),
        path.get_rect(None)
    );
    assert_eq!(
        Some(FloatRect::new(60.0, 70.0, 62.0, 72.0)),
        path.get_rect(Some(&SCALE_MATRIX))
    );

    // A point that goes past the corner and back is not in between its
    // neighbors, so the path is not a rectangle.
    path.clear();
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Move);
    path.append_point(PointF::new(3.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Line);
    path.close_path();
    assert!(!path.is_rect());
    assert!(path.get_rect(None).is_none());

    // Collinear points on a diagonal line are not dropped.
    path.clear();
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Move);
    path.append_point(PointF::new(1.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 2.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 3.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 3.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Line);
    path.close_path();
    assert!(!path.is_rect());
    assert!(path.get_rect(None).is_none());
}

#[test]
fn not_rect() {
    let mut path = Path::new();
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Move);
    path.append_point(PointF::new(2.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 0.1), PathPointType::Line);
    assert!(!path.is_rect());
    assert!(path.get_rect(None).is_none());
    assert_eq!(FloatRect::new(0.0, 0.0, 2.0, 1.0), path.get_bounding_box());

    path.clear();
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Move);
    path.append_point(PointF::new(2.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(3.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 1.0), PathPointType::Line);
    path.close_path();
    assert!(!path.is_rect());
    assert!(path.get_rect(None).is_none());
    assert_eq!(FloatRect::new(0.0, 0.0, 3.0, 1.0), path.get_bounding_box());

    path.clear();
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Move);
    path.append_point(PointF::new(2.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 1.0), PathPointType::Move);
    path.close_path();
    assert!(!path.is_rect());
    assert!(path.get_rect(None).is_none());
    assert_eq!(FloatRect::new(0.0, 0.0, 2.0, 1.0), path.get_bounding_box());

    path.clear();
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Move);
    path.append_point(PointF::new(2.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(3.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 1.0), PathPointType::Line);
    path.close_path();
    assert!(!path.is_rect());
    assert!(path.get_rect(None).is_none());
    assert_eq!(FloatRect::new(0.0, 0.0, 3.0, 1.0), path.get_bounding_box());

    path.clear();
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Move);
    path.append_point(PointF::new(2.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Line);
    assert!(!path.is_rect());
    assert!(path.get_rect(None).is_none());
    assert_eq!(FloatRect::new(0.0, 0.0, 2.0, 1.0), path.get_bounding_box());

    path.clear();
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Move);
    path.append_point(PointF::new(2.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Line);
    assert!(!path.is_rect());
    assert!(path.get_rect(None).is_none());
    assert_eq!(FloatRect::new(0.0, 0.0, 2.0, 1.0), path.get_bounding_box());

    path.clear();
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Move);
    path.append_point(PointF::new(2.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 1.0), PathPointType::Line);
    path.close_path();
    path.append_point(PointF::new(0.0, 1.0), PathPointType::Line);
    assert!(!path.is_rect());
    assert!(path.get_rect(None).is_none());
    assert_eq!(FloatRect::new(0.0, 0.0, 2.0, 1.0), path.get_bounding_box());

    path.clear();
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Move);
    path.append_point(PointF::new(2.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(2.0, 2.0), PathPointType::Line);
    assert!(!path.is_rect());
    assert!(path.get_rect(None).is_none());
    const SCALE_MATRIX: Matrix = Matrix::new(1.0, 0.0, 0.0, 2.0, 60.0, 70.0);
    assert!(path.get_rect(Some(&SCALE_MATRIX)).is_none());
    assert_eq!(FloatRect::new(0.0, 0.0, 2.0, 2.0), path.get_bounding_box());
}

#[test]
fn empty_rect() {
    // Document existing behavior where an empty rect is still considered a rect.
    let mut path = Path::new();
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Move);
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 1.0), PathPointType::Line);
    path.append_point(PointF::new(0.0, 0.0), PathPointType::Line);
    assert!(path.is_rect());
    assert_eq!(
        Some(FloatRect::new(0.0, 0.0, 0.0, 1.0)),
        path.get_rect(None)
    );
    assert_eq!(FloatRect::new(0.0, 0.0, 0.0, 1.0), path.get_bounding_box());
}

#[test]
fn append() {
    let mut path = Path::new();
    path.append_point(PointF::new(5.0, 6.0), PathPointType::Move);
    assert_eq!(1, path.points().len());
    assert_eq!(PointF::new(5.0, 6.0), path.get_point(0));

    let empty_path = Path::new();
    path.append(&empty_path, None);
    assert_eq!(1, path.points().len());
    assert_eq!(PointF::new(5.0, 6.0), path.get_point(0));

    // `path.Append(path, nullptr)`: a path cannot be borrowed as the source
    // while it is appended to, so a copy of it is the source.
    let copy = path.clone();
    path.append(&copy, None);
    assert_eq!(2, path.points().len());
    assert_eq!(PointF::new(5.0, 6.0), path.get_point(0));
    assert_eq!(PointF::new(5.0, 6.0), path.get_point(1));

    const SCALE_MATRIX: Matrix = Matrix::new(1.0, 0.0, 0.0, 2.0, 60.0, 70.0);
    let copy = path.clone();
    path.append(&copy, Some(&SCALE_MATRIX));
    assert_eq!(4, path.points().len());
    assert_eq!(PointF::new(5.0, 6.0), path.get_point(0));
    assert_eq!(PointF::new(5.0, 6.0), path.get_point(1));
    assert_eq!(PointF::new(65.0, 82.0), path.get_point(2));
    assert_eq!(PointF::new(65.0, 82.0), path.get_point(3));
}

#[test]
fn append_points() {
    let mut src = Path::new();
    src.append_point(PointF::new(1.0, 2.0), PathPointType::Move);
    src.append_point(PointF::new(3.0, 4.0), PathPointType::Bezier);
    src.append_point(PointF::new(5.0, 6.0), PathPointType::Line);
    src.close_path();

    let mut path = Path::new();
    path.append_points(&[]);
    assert!(path.points().is_empty());

    path.append_points(src.points());
    assert_eq!(3, path.points().len());
    assert_eq!(PointF::new(1.0, 2.0), path.get_point(0));
    assert_eq!(PathPointType::Move, path.get_type(0));
    assert!(!path.is_closing_figure(0));
    assert_eq!(PointF::new(3.0, 4.0), path.get_point(1));
    assert_eq!(PathPointType::Bezier, path.get_type(1));
    assert!(!path.is_closing_figure(1));
    assert_eq!(PointF::new(5.0, 6.0), path.get_point(2));
    assert_eq!(PathPointType::Line, path.get_type(2));
    assert!(path.is_closing_figure(2));

    // Appending to a path with points keeps the existing points.
    path.append_points(&src.points()[..1]);
    assert_eq!(4, path.points().len());
    assert_eq!(PointF::new(5.0, 6.0), path.get_point(2));
    assert!(path.is_closing_figure(2));
    assert_eq!(PointF::new(1.0, 2.0), path.get_point(3));
    assert_eq!(PathPointType::Move, path.get_type(3));
    assert!(!path.is_closing_figure(3));

    path.append_points(&[]);
    assert_eq!(4, path.points().len());
}

#[test]
fn get_bounding_box_for_stroke_path() {
    const LINE_WIDTH: f32 = 1.0;
    const MITER_LIMIT: f32 = 1.0;

    {
        // Test the case that the first/last point is "move" and it closes the
        // paths.
        let mut path = Path::new();
        path.append_point(PointF::new(2.0, 0.0), PathPointType::Move);
        path.close_path();
        assert_eq!(
            FloatRect::new(2.0, 0.0, 2.0, 0.0),
            path.get_bounding_box_for_stroke_path(LINE_WIDTH, MITER_LIMIT)
        );
    }

    {
        // Test on a regular rect path.
        let mut path = Path::new();
        path.append_point(PointF::new(2.0, 0.0), PathPointType::Move);
        path.append_point(PointF::new(2.0, 1.0), PathPointType::Line);
        path.append_point(PointF::new(0.0, 1.0), PathPointType::Line);
        path.append_point(PointF::new(0.0, 0.0), PathPointType::Line);
        path.close_path();
        assert_eq!(
            FloatRect::new(-1.0, -1.0, 3.0, 2.0),
            path.get_bounding_box_for_stroke_path(LINE_WIDTH, MITER_LIMIT)
        );

        // If the final point is "move" and the path remains open, it should not
        // affect the bounding rect.
        path.append_point(PointF::new(20.0, 20.0), PathPointType::Move);
        assert_eq!(
            FloatRect::new(-1.0, -1.0, 3.0, 2.0),
            path.get_bounding_box_for_stroke_path(LINE_WIDTH, MITER_LIMIT)
        );
    }
}
