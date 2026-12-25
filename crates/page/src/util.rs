// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! Small helpers shared by the modules of this crate. Not exported.

use std::collections::BTreeSet;
use std::rc::Rc;

use parser::Object;

/// A set of object addresses: what `std::set<const CPDF_Object*>` is in
/// PDFium. An address is only in the set while a handle of the object is
/// held by the caller that put it there.
pub(crate) type AddrSet = BTreeSet<usize>;

/// The address of an `Rc`'s value: the identity of a PDF object.
#[inline]
pub(crate) fn rc_addr<T>(rc: &Rc<T>) -> usize {
    Rc::as_ptr(rc) as usize
}

/// The address of an object: what PDFium compares when it compares
/// `CPDF_Object` pointers.
pub(crate) fn object_addr(obj: &Object) -> usize {
    match obj {
        Object::Boolean(o) => rc_addr(o),
        Object::Number(o) => rc_addr(o),
        Object::String(o) => rc_addr(o),
        Object::Name(o) => rc_addr(o),
        Object::Array(o) => rc_addr(o),
        Object::Dictionary(o) => rc_addr(o),
        Object::Stream(o) => rc_addr(o),
        Object::Null(o) => rc_addr(o),
        Object::Reference(o) => rc_addr(o),
    }
}

/// What `ByteString::GetID` and `FXBSTR_ID` compare: the first four bytes. A
/// shorter string is filled up with NULs there, so NULs at the end do not
/// count.
pub(crate) fn id_bytes(str: &[u8]) -> &[u8] {
    let mut id = &str[..str.len().min(4)];
    while let [rest @ .., 0] = id {
        id = rest;
    }
    id
}

/// `std::min` for floats: unlike `f32::min` it returns `a` if one of the two
/// is a NaN.
#[inline]
pub(crate) fn std_min(a: f32, b: f32) -> f32 {
    if b < a { b } else { a }
}

/// `std::max` for floats. See [`std_min`].
#[inline]
pub(crate) fn std_max(a: f32, b: f32) -> f32 {
    if a < b { b } else { a }
}

/// `std::clamp` for floats. Unlike `f32::clamp` it takes any bounds: PDFium
/// calls it with bounds read from the file, and a NaN among them must not
/// panic. A NaN `v` stays a NaN.
#[inline]
pub(crate) fn clamp(v: f32, lo: f32, hi: f32) -> f32 {
    if v < lo {
        lo
    } else if hi < v {
        hi
    } else {
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids() {
        assert_eq!(id_bytes(b""), b"");
        assert_eq!(id_bytes(b"Tj"), b"Tj");
        assert_eq!(id_bytes(b"Tj\0"), b"Tj");
        assert_eq!(id_bytes(b"SMask"), b"SMas");
        assert_eq!(id_bytes(b"\0a"), b"\0a");
    }

    #[test]
    fn min_and_max_with_nan() {
        assert_eq!(std_min(1.0, f32::NAN), 1.0);
        assert!(std_min(f32::NAN, 1.0).is_nan());
        assert_eq!(std_max(1.0, 2.0), 2.0);
        assert!(std_max(f32::NAN, 1.0).is_nan());
    }

    #[test]
    fn clamp_is_std_clamp() {
        assert_eq!(clamp(0.5, 0.0, 1.0), 0.5);
        assert_eq!(clamp(-0.5, 0.0, 1.0), 0.0);
        assert_eq!(clamp(1.5, 0.0, 1.0), 1.0);
        assert!(clamp(f32::NAN, 0.0, 1.0).is_nan());
        // Bounds that `f32::clamp` would panic on.
        assert_eq!(clamp(0.5, f32::NAN, 1.0), 0.5);
        assert_eq!(clamp(0.5, 1.0, 0.0), 1.0);
    }
}
