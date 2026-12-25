//---------------------------------------------------------------------------------
//
//  Little Color Management System
//  Copyright (c) 1998-2026 Marti Maria Saguer
//
// Permission is hereby granted, free of charge, to any person obtaining
// a copy of this software and associated documentation files (the "Software"),
// to deal in the Software without restriction, including without limitation
// the rights to use, copy, modify, merge, publish, distribute, sublicense,
// and/or sell copies of the Software, and to permit persons to whom the Software
// is furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in
// all copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
// EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO
// THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
// NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE
// LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
// OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION
// WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
//
//---------------------------------------------------------------------------------
//
// Ported from Little CMS 2.19.1 as PDFium carries it: third_party/lcms/src/src/cmswtpnt.c

//! White points: chromatic adaptation and the matrix of an RGB space.

use crate::mtrx::{MATRIX_DET_TOLERANCE, Mat3};
use crate::pcs::{CieXyy, CieXyz, D50_XYZ};

/// `ComputeChromaticAdaptation`: the adaptation from one white point to
/// another with `chad` as cone matrix.
fn compute_chromatic_adaptation(
    source_white_point: &CieXyz,
    dest_white_point: &CieXyz,
    chad: &Mat3,
) -> Option<Mat3> {
    let chad_inv = chad.inverse()?;
    let cone_source = chad.eval(&[
        source_white_point.x,
        source_white_point.y,
        source_white_point.z,
    ]);
    let cone_dest = chad.eval(&[dest_white_point.x, dest_white_point.y, dest_white_point.z]);
    if cone_source.iter().any(|v| v.abs() < MATRIX_DET_TOLERANCE) {
        return None;
    }

    // Build matrix
    let cone = Mat3([
        [cone_dest[0] / cone_source[0], 0.0, 0.0],
        [0.0, cone_dest[1] / cone_source[1], 0.0],
        [0.0, 0.0, cone_dest[2] / cone_source[2]],
    ]);

    // Normalize
    Some(chad_inv.per(&cone.per(chad)))
}

/// `_cmsAdaptationMatrix`, with the cone matrix of Bradford.
fn adaptation_matrix(from_ill: &CieXyz, to_ill: &CieXyz) -> Option<Mat3> {
    const LAM_RIGG: Mat3 = Mat3([
        [0.8951, 0.2664, -0.1614],
        [-0.7502, 1.7135, 0.0367],
        [0.0389, -0.0685, 1.0296],
    ]);
    compute_chromatic_adaptation(from_ill, to_ill, &LAM_RIGG)
}

/// `_cmsBuildRGB2XYZtransferMatrix`: the matrix from linear RGB, given its
/// white point and the red, green and blue primaries, to XYZ under D50.
pub(crate) fn build_rgb_to_xyz_transfer_matrix(
    white_pt: &CieXyy,
    primaries: &[(f64, f64); 3],
) -> Option<Mat3> {
    let (xn, yn) = (white_pt.x, white_pt.y);
    let [(xr, yr), (xg, yg), (xb, yb)] = *primaries;

    // Build Primaries matrix
    let matrix = Mat3([
        [xr, xg, xb],
        [yr, yg, yb],
        [1.0 - xr - yr, 1.0 - xg - yg, 1.0 - xb - yb],
    ]);

    // Result = Primaries ^ (-1) inverse matrix
    let result = matrix.inverse()?;
    let white_point = [xn / yn, 1.0, (1.0 - xn - yn) / yn];

    // Across inverse primaries ...
    let coef = result.eval(&white_point);

    // Give us the Coefs, then I build transformation matrix
    let r = Mat3([
        [coef[0] * xr, coef[1] * xg, coef[2] * xb],
        [coef[0] * yr, coef[1] * yg, coef[2] * yb],
        [
            coef[0] * (1.0 - xr - yr),
            coef[1] * (1.0 - xg - yg),
            coef[2] * (1.0 - xb - yb),
        ],
    ]);

    // `_cmsAdaptMatrixToD50`
    let bradford = adaptation_matrix(&white_pt.to_xyz(), &D50_XYZ)?;
    Some(bradford.per(&r))
}
