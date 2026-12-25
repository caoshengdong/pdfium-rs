// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcodec/fx_codec.cpp, fx_codec.h, fx_codec_def.h

//! Helpers shared by the codecs and their callers.
//!
//! `RegisterEncoders` and `CFX_DIBAttribute` are left out: the first only does
//! something on Windows, the second is XFA's.

/// `FXCODEC_STATUS`: the state of a decode that can be paused (JBIG2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FxCodecStatus {
    /// `kError`
    Error = -1,
    /// `kFrameReady`
    FrameReady = 0,
    /// `kFrameToBeContinued`
    FrameToBeContinued,
    /// `kDecodeReady`
    DecodeReady,
    /// `kDecodeToBeContinued`
    DecodeToBeContinued,
    /// `kDecodeFinished`
    DecodeFinished,
}

/// `fxcodec::ReverseRGB`: copies `pixels` 3-byte pixels from `src_buf` to
/// `dest_buf` with the first and third byte of each exchanged.
///
/// The C++ also allows both spans to be the same memory; for that use
/// [`reverse_rgb_in_place`]. Where the C++ would `CHECK` because a buffer is
/// shorter than `pixels` pixels, this converts the pixels that fit.
pub fn reverse_rgb(dest_buf: &mut [u8], src_buf: &[u8], pixels: usize) {
    for (dst_pix, src_pix) in dest_buf
        .as_chunks_mut::<3>()
        .0
        .iter_mut()
        .zip(src_buf.as_chunks::<3>().0)
        .take(pixels)
    {
        dst_pix[0] = src_pix[2];
        dst_pix[1] = src_pix[1];
        dst_pix[2] = src_pix[0];
    }
}

/// `fxcodec::ReverseRGB` with the source and the destination the same buffer.
pub fn reverse_rgb_in_place(buf: &mut [u8], pixels: usize) {
    for pix in buf.as_chunks_mut::<3>().0.iter_mut().take(pixels) {
        pix.swap(0, 2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reverse_rgb_copies_swapped() {
        let src = [1, 2, 3, 4, 5, 6, 7, 8, 9];
        let mut dest = [0; 9];
        reverse_rgb(&mut dest, &src, 2);
        assert_eq!(dest, [3, 2, 1, 6, 5, 4, 0, 0, 0]);
        reverse_rgb(&mut dest, &src, 3);
        assert_eq!(dest, [3, 2, 1, 6, 5, 4, 9, 8, 7]);
        // More pixels than there are: no panic.
        let mut short = [0; 4];
        reverse_rgb(&mut short, &src, 3);
        assert_eq!(short, [3, 2, 1, 0]);
    }

    #[test]
    fn reverse_rgb_in_place_swaps() {
        let mut buf = [1, 2, 3, 4, 5, 6, 7];
        reverse_rgb_in_place(&mut buf, 2);
        assert_eq!(buf, [3, 2, 1, 6, 5, 4, 7]);
    }
}
