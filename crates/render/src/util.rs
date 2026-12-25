// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! Small helpers shared by the modules of this crate. Not exported.

use std::cell::RefCell;
use std::rc::Rc;

use fxcrt::system::fxsys_roundf;
use fxge::dib::{BitmapRef, DIBitmap, DibFormat};
use parser::Object;

/// The address of an object: what PDFium compares when it compares
/// `CPDF_Object` pointers.
pub(crate) fn object_addr(obj: &Object) -> usize {
    fn addr<T>(rc: &Rc<T>) -> usize {
        Rc::as_ptr(rc) as usize
    }
    match obj {
        Object::Boolean(o) => addr(o),
        Object::Number(o) => addr(o),
        Object::String(o) => addr(o),
        Object::Name(o) => addr(o),
        Object::Array(o) => addr(o),
        Object::Dictionary(o) => addr(o),
        Object::Stream(o) => addr(o),
        Object::Null(o) => addr(o),
        Object::Reference(o) => addr(o),
    }
}

/// `pdfium::try_cast<int>(float)`: `None` for a value that is not in the
/// range of `int`, or a NaN.
pub(crate) fn try_cast_int(value: f32) -> Option<i32> {
    (-2147483648.0..2147483648.0)
        .contains(&value)
        .then_some(value as i32)
}

/// `std::clamp(FXSYS_roundf(value * 255.0f), 0, 255)`
pub(crate) fn round_to_byte(value: f32) -> u8 {
    fxsys_roundf(value * 255.0).clamp(0, 255) as u8
}

/// `pdfium::MakeRetain<CFX_DIBitmap>()` and `Create`: a bitmap for a device
/// to draw into.
pub(crate) fn new_bitmap(width: i32, height: i32, format: DibFormat) -> Option<BitmapRef> {
    DIBitmap::with_size(width, height, format).map(|bitmap| Rc::new(RefCell::new(bitmap)))
}
