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
// Ported from Little CMS 2.19.1 as PDFium carries it: third_party/lcms/src/include/lcms2.h

//! The colour transforms of Little CMS 2.19 as PDFium carries it (third_party/lcms).
//!
//! This is the part of the library that PDFium uses: it opens a profile from
//! memory ([`Profile::open_from_mem`]) and transforms colours from it to sRGB
//! in 8 bits ([`Transform`]), with one of the intents of the ICC and without
//! the absolute colorimetric one. The results are those of the original to the
//! last bit.

mod cnvrt;
mod gamma;
mod intrp;
mod io0;
mod io1;
mod lut;
mod mtrx;
mod opt;
mod pcs;
mod plugin;
mod samp;
mod types;
mod virt;
mod wtpnt;
mod xform;

pub use io0::{ColorSpace, Profile};
pub use pcs::channels_of;
pub use xform::{Intent, Transform};
