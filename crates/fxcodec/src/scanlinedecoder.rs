// Copyright 2017 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcodec/scanlinedecoder.cpp, scanlinedecoder.h

//! The interface image loading drives every row decoder through.
//!
//! In C++ `ScanlineDecoder` is a base class: the subclasses supply `Rewind`
//! and `GetNextLine`, the base keeps the line counter and hands out the last
//! line again when it is asked for twice. Here the base's fields are
//! [`ScanlineDecoderBase`], the subclass hooks are the required methods of the
//! [`ScanlineDecoder`] trait, and the base's methods are its provided ones.
//!
//! `GetNextLine` returns a span into the subclass's buffer, and the base keeps
//! that span as `last_scanline_`. A trait cannot keep a borrow of its
//! implementor, so the hook is split in two: [`ScanlineDecoder::get_next_line`]
//! decodes and says whether there is a line (`false` is the C++ empty span),
//! and [`ScanlineDecoder::line`] is the buffer that span covers.

/// The fields of the C++ `ScanlineDecoder` base class.
#[derive(Debug, Clone)]
pub struct ScanlineDecoderBase {
    /// `orig_width_`
    pub orig_width: i32,
    /// `orig_height_`
    pub orig_height: i32,
    /// `output_width_`
    pub output_width: i32,
    /// `output_height_`
    pub output_height: i32,
    /// `comps_`
    pub comps: i32,
    /// `bpc_`
    pub bpc: i32,
    /// `pitch_`
    pub pitch: u32,
    /// `scanlines_are_bgr_`
    pub scanlines_are_bgr: bool,
    /// `next_line_`
    next_line: i32,
    /// Whether `last_scanline_` is a line (true) or the empty span (false).
    has_last_scanline: bool,
}

impl Default for ScanlineDecoderBase {
    /// `ScanlineDecoder::ScanlineDecoder()`
    fn default() -> Self {
        Self::new(0, 0, 0, 0, 0, 0, 0)
    }
}

impl ScanlineDecoderBase {
    /// `ScanlineDecoder::ScanlineDecoder(nOrigWidth, nOrigHeight, nOutputWidth,
    /// nOutputHeight, nComps, nBpc, nPitch)`
    pub fn new(
        orig_width: i32,
        orig_height: i32,
        output_width: i32,
        output_height: i32,
        comps: i32,
        bpc: i32,
        pitch: u32,
    ) -> Self {
        Self {
            orig_width,
            orig_height,
            output_width,
            output_height,
            comps,
            bpc,
            pitch,
            scanlines_are_bgr: false,
            next_line: -1,
            has_last_scanline: false,
        }
    }
}

/// `fxcodec::ScanlineDecoder`: decodes an image one row at a time, from the
/// top.
///
/// Callers use [`get_scanline`](Self::get_scanline),
/// [`skip_to_scanline`](Self::skip_to_scanline) and the getters. `rewind`,
/// `get_next_line` and `line` are the hooks a decoder implements (protected
/// virtuals in C++); they are not meant to be called from outside.
pub trait ScanlineDecoder {
    /// The base class fields.
    fn base(&self) -> &ScanlineDecoderBase;

    /// The base class fields.
    fn base_mut(&mut self) -> &mut ScanlineDecoderBase;

    /// `GetSrcOffset`: how many bytes of the source have been consumed.
    fn get_src_offset(&mut self) -> u32;

    /// `Rewind`: go back to before the first line. False if that failed.
    fn rewind(&mut self) -> bool;

    /// `GetNextLine`: decode the next line into the buffer [`line`](Self::line)
    /// returns. False where the C++ returns an empty span.
    fn get_next_line(&mut self) -> bool;

    /// The line the last successful [`get_next_line`](Self::get_next_line)
    /// decoded: the span the C++ `GetNextLine` returns.
    fn line(&self) -> &[u8];

    /// `GetScanline`: the row `line`, empty if it cannot be decoded.
    ///
    /// Rows are decoded in order; asking for an earlier row than the last one
    /// rewinds the decoder and decodes again from the top.
    fn get_scanline(&mut self, line: i32) -> &[u8] {
        if self.base().next_line == line.wrapping_add(1) {
            return last_scanline(self);
        }

        if self.base().next_line < 0 || self.base().next_line > line {
            if !self.rewind() {
                let base = self.base_mut();
                base.next_line = -1;
                base.has_last_scanline = false;
                return &[];
            }
            self.base_mut().next_line = 0;
        }
        while self.base().next_line < line {
            self.get_next_line();
            self.base_mut().next_line += 1;
        }
        let has_line = self.get_next_line();
        let base = self.base_mut();
        base.has_last_scanline = has_line;
        base.next_line = base.next_line.wrapping_add(1);
        last_scanline(self)
    }

    /// `SkipToScanline`: decode and drop the rows before `line`. Returns true
    /// if `pause` asked to stop before `line` was reached.
    ///
    /// `pause` is `PauseIndicatorIface::NeedToPauseNow`; it is a closure here
    /// so that this crate does not need the `fxcrt` type.
    fn skip_to_scanline(&mut self, line: i32, mut pause: Option<&mut dyn FnMut() -> bool>) -> bool {
        if self.base().next_line == line || self.base().next_line == line.wrapping_add(1) {
            return false;
        }

        if self.base().next_line < 0 || self.base().next_line > line {
            if !self.rewind() {
                let base = self.base_mut();
                base.next_line = -1;
                base.has_last_scanline = false;
                return false;
            }
            self.base_mut().next_line = 0;
        }
        self.base_mut().has_last_scanline = false;
        while self.base().next_line < line {
            let has_line = self.get_next_line();
            let base = self.base_mut();
            base.has_last_scanline = has_line;
            base.next_line += 1;
            if let Some(need_to_pause_now) = pause.as_mut()
                && need_to_pause_now()
            {
                return true;
            }
        }
        false
    }

    /// `GetWidth`
    fn get_width(&self) -> i32 {
        self.base().output_width
    }

    /// `GetHeight`
    fn get_height(&self) -> i32 {
        self.base().output_height
    }

    /// `CountComps`
    fn count_comps(&self) -> i32 {
        self.base().comps
    }

    /// `GetBPC`
    fn get_bpc(&self) -> i32 {
        self.base().bpc
    }

    /// The bytes in one row, `pitch_`. (Not public in C++; image loading
    /// derives the same number from the other getters.)
    fn get_pitch(&self) -> u32 {
        self.base().pitch
    }

    /// `ScanlinesAreBgr`: true when 3-component scanlines are returned in
    /// B,G,R sample order instead of the natural R,G,B order. Only the JPEG
    /// decoder ever sets this, and only when it was asked to and could comply.
    fn scanlines_are_bgr(&self) -> bool {
        self.base().scanlines_are_bgr
    }
}

/// `last_scanline_`
fn last_scanline<D: ScanlineDecoder + ?Sized>(decoder: &D) -> &[u8] {
    if decoder.base().has_last_scanline {
        decoder.line()
    } else {
        &[]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rows of two bytes: the row number and the number of rewinds so far.
    struct Counting {
        base: ScanlineDecoderBase,
        rows: i32,
        next: i32,
        rewinds: u8,
        can_rewind: bool,
        buf: [u8; 2],
    }

    impl Counting {
        fn new(rows: i32) -> Self {
            Self {
                base: ScanlineDecoderBase::new(2, rows, 2, rows, 1, 8, 2),
                rows,
                next: 0,
                rewinds: 0,
                can_rewind: true,
                buf: [0; 2],
            }
        }
    }

    impl ScanlineDecoder for Counting {
        fn base(&self) -> &ScanlineDecoderBase {
            &self.base
        }
        fn base_mut(&mut self) -> &mut ScanlineDecoderBase {
            &mut self.base
        }
        fn get_src_offset(&mut self) -> u32 {
            self.next as u32
        }
        fn rewind(&mut self) -> bool {
            if !self.can_rewind {
                return false;
            }
            self.next = 0;
            self.rewinds += 1;
            true
        }
        fn get_next_line(&mut self) -> bool {
            if self.next >= self.rows {
                return false;
            }
            self.buf = [self.next as u8, self.rewinds];
            self.next += 1;
            true
        }
        fn line(&self) -> &[u8] {
            &self.buf
        }
    }

    #[test]
    fn getters() {
        let decoder = Counting::new(4);
        assert_eq!(decoder.get_width(), 2);
        assert_eq!(decoder.get_height(), 4);
        assert_eq!(decoder.count_comps(), 1);
        assert_eq!(decoder.get_bpc(), 8);
        assert_eq!(decoder.get_pitch(), 2);
        assert!(!decoder.scanlines_are_bgr());
    }

    #[test]
    fn get_scanline_in_order_and_again() {
        let mut decoder = Counting::new(4);
        assert_eq!(decoder.get_scanline(0), [0, 1]);
        // The same line again does not decode again.
        assert_eq!(decoder.get_scanline(0), [0, 1]);
        assert_eq!(decoder.get_scanline(1), [1, 1]);
        // Skipping ahead decodes the lines between.
        assert_eq!(decoder.get_scanline(3), [3, 1]);
        // Going back rewinds.
        assert_eq!(decoder.get_scanline(2), [2, 2]);
        // Past the end there is nothing, and it stays that way.
        assert!(decoder.get_scanline(4).is_empty());
        assert!(decoder.get_scanline(4).is_empty());
        assert_eq!(decoder.get_scanline(0), [0, 3]);
    }

    #[test]
    fn rewind_failure() {
        let mut decoder = Counting::new(4);
        decoder.can_rewind = false;
        assert!(decoder.get_scanline(0).is_empty());
        assert!(!decoder.skip_to_scanline(2, None));
        decoder.can_rewind = true;
        assert_eq!(decoder.get_scanline(1), [1, 1]);
    }

    #[test]
    fn skip_to_scanline() {
        let mut decoder = Counting::new(8);
        assert!(!decoder.skip_to_scanline(3, None));
        assert_eq!(decoder.get_scanline(3), [3, 1]);
        // Already there, or just past it: nothing to do.
        assert!(!decoder.skip_to_scanline(3, None));
        assert!(!decoder.skip_to_scanline(4, None));
        assert_eq!(decoder.get_scanline(3), [3, 1]);

        // A pause stops after one line.
        let mut calls = 0;
        let mut pause = || {
            calls += 1;
            true
        };
        assert!(decoder.skip_to_scanline(7, Some(&mut pause)));
        assert_eq!(calls, 1);
        // Line 4 was decoded by the paused skip and is the last line.
        assert_eq!(decoder.get_scanline(4), [4, 1]);
        let mut never = || false;
        assert!(!decoder.skip_to_scanline(7, Some(&mut never)));
        assert_eq!(decoder.get_scanline(7), [7, 1]);
    }

    #[test]
    fn works_as_trait_object() {
        let mut decoder: Box<dyn ScanlineDecoder> = Box::new(Counting::new(2));
        assert_eq!(decoder.get_scanline(1), [1, 1]);
        assert_eq!(decoder.get_src_offset(), 2);
    }
}
