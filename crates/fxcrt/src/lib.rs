// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! PDFium's base library (core/fxcrt): coordinates, strings, numbers, Unicode data.

pub mod bidi;
pub mod binary_buffer;
pub mod bitstream;
pub mod bytestring;
mod category_data;
pub mod code_point_view;
pub mod codepage;
mod codepage_data;
pub mod coordinates;
#[cfg(test)]
mod cxx_reference;
pub mod extension;
mod fast_float;
pub mod number;
pub mod safe_types;
pub mod stream;
pub mod string;
pub mod system;
#[cfg(test)]
mod test_support;
pub mod unicode;
mod unicode_data;
pub mod utf16;
pub mod widestring;

pub use bytestring::ByteString;
pub use coordinates::{
    FloatRect, Matrix, Point, Point16, PointF, Rect, RectF, Size, SizeF, VectorF,
};
pub use number::Number;
