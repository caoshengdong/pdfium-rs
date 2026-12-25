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
// Ported from Little CMS 2.19.1 as PDFium carries it: third_party/lcms/src/src/cmsmtrx.c

//! Vectors of three and matrices of three by three.

/// `MATRIX_DET_TOLERANCE`
pub(crate) const MATRIX_DET_TOLERANCE: f64 = 0.0001;

/// `cmsVEC3`
pub(crate) type Vec3 = [f64; 3];

/// `cmsMAT3`, by rows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Mat3(pub(crate) [Vec3; 3]);

impl Mat3 {
    /// `_cmsMAT3identity`
    pub(crate) const IDENTITY: Mat3 = Mat3([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);

    /// A matrix from nine values, row after row.
    pub(crate) fn from_slice(v: &[f64]) -> Option<Mat3> {
        let v: &[f64; 9] = v.try_into().ok()?;
        Some(Mat3([
            [v[0], v[1], v[2]],
            [v[3], v[4], v[5]],
            [v[6], v[7], v[8]],
        ]))
    }

    /// The nine values, row after row.
    pub(crate) fn values(&self) -> impl Iterator<Item = f64> {
        self.0.into_iter().flatten()
    }

    fn close_to_identity(&self, tolerance: f64) -> bool {
        let mut pairs = self.values().zip(Mat3::IDENTITY.values());
        pairs.all(|(a, b)| (b - a).abs() < tolerance)
    }

    /// `_cmsMAT3isIdentity`
    pub(crate) fn is_identity(&self) -> bool {
        self.close_to_identity(1.0 / 65535.0)
    }

    /// `isFloatMatrixIdentity` of cmsopt.c, whose tolerance is a `float`.
    pub(crate) fn is_float_identity(&self) -> bool {
        self.close_to_identity(f64::from(0.00001f32))
    }

    /// Every value times `factor`.
    pub(crate) fn scaled(&self, factor: f64) -> Mat3 {
        Mat3(self.0.map(|row| row.map(|v| v * factor)))
    }

    /// `_cmsMAT3per`: this matrix times `b`.
    pub(crate) fn per(&self, b: &Mat3) -> Mat3 {
        let (a, b) = (&self.0, &b.0);
        let row_col =
            |i: usize, j: usize| a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
        Mat3([0, 1, 2].map(|i| [0, 1, 2].map(|j| row_col(i, j))))
    }

    /// `_cmsMAT3inverse`; `None` for a singular matrix.
    pub(crate) fn inverse(&self) -> Option<Mat3> {
        let a = &self.0;
        let c0 = a[1][1] * a[2][2] - a[1][2] * a[2][1];
        let c1 = -a[1][0] * a[2][2] + a[1][2] * a[2][0];
        let c2 = a[1][0] * a[2][1] - a[1][1] * a[2][0];
        let det = a[0][0] * c0 + a[0][1] * c1 + a[0][2] * c2;
        if det.abs() < MATRIX_DET_TOLERANCE {
            return None;
        }
        Some(Mat3([
            [
                c0 / det,
                (a[0][2] * a[2][1] - a[0][1] * a[2][2]) / det,
                (a[0][1] * a[1][2] - a[0][2] * a[1][1]) / det,
            ],
            [
                c1 / det,
                (a[0][0] * a[2][2] - a[0][2] * a[2][0]) / det,
                (a[0][2] * a[1][0] - a[0][0] * a[1][2]) / det,
            ],
            [
                c2 / det,
                (a[0][1] * a[2][0] - a[0][0] * a[2][1]) / det,
                (a[0][0] * a[1][1] - a[0][1] * a[1][0]) / det,
            ],
        ]))
    }

    /// `_cmsMAT3eval`: this matrix times the vector `v`.
    pub(crate) fn eval(&self, v: &Vec3) -> Vec3 {
        self.0.map(|r| r[0] * v[0] + r[1] * v[1] + r[2] * v[2])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inverse() {
        let m = Mat3([[2.0, 0.0, 1.0], [0.0, 4.0, 0.0], [1.0, 0.0, 1.0]]);
        let inv = m.inverse().unwrap();
        assert!(m.per(&inv).is_float_identity());
        assert_eq!(m.eval(&[1.0, 2.0, 3.0]), [5.0, 8.0, 4.0]);
        assert_eq!(Mat3([[1.0; 3]; 3]).inverse(), None);
    }
}
