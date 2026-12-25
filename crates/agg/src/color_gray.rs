//----------------------------------------------------------------------------
// Anti-Grain Geometry - Version 2.3
// Copyright (C) 2002-2005 Maxim Shemanarev (http://www.antigrain.com)
//
// Permission to copy, use, modify, sell and distribute this software
// is granted provided this copyright notice appears in all copies.
// This software is provided "as is" without express or implied
// warranty, and with no claim as to its suitability for any purpose.
//
//----------------------------------------------------------------------------
// Contact: mcseem@antigrain.com
//          mcseemagg@yahoo.com
//          http://www.antigrain.com
//----------------------------------------------------------------------------
//
// Adaptation for high precision colors has been sponsored by
// Liberty Technology Systems, Inc., visit http://lib-sys.com
//
// Liberty Technology Systems, Inc. is the provider of
// PostScript and PDF technology for software developers.
//
//----------------------------------------------------------------------------
//
// color types gray8, gray16
//
//----------------------------------------------------------------------------
//
// Ported from PDFium: third_party/agg23/agg_color_gray.h

/// `gray8`: a gray value and its alpha, 8 bits each.
///
/// `value_type` is `u8`; `calc_type` is `u32` and `long_type` is `i32`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Gray8 {
    pub v: u8,
    pub a: u8,
}

impl Gray8 {
    /// `gray8::base_shift`
    pub const BASE_SHIFT: u32 = 8;
    /// `gray8::base_size`
    pub const BASE_SIZE: u32 = 1 << Self::BASE_SHIFT;
    /// `gray8::base_mask`
    pub const BASE_MASK: u32 = Self::BASE_SIZE - 1;

    /// `gray8::gray8(unsigned v_, unsigned a_)`: both are cut to 8 bits.
    pub const fn new(v: u32, a: u32) -> Self {
        Self {
            v: v as u8,
            a: a as u8,
        }
    }

    /// `gray8::gray8(unsigned v_)`: an opaque gray.
    pub const fn opaque(v: u32) -> Self {
        Self::new(v, Self::BASE_MASK)
    }
}
