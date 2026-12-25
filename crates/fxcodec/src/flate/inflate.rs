// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! The part of zlib's `z_stream` and `inflate()` that `flatemodule.cpp` uses,
//! on top of `miniz_oxide`'s resumable decompressor.
//!
//! PDFium calls `inflate(Z_SYNC_FLUSH)` with whatever output buffer it has and
//! then reads `total_in`, `total_out` and `avail_out`. What it keeps of a
//! damaged stream follows from how zlib behaves, so this module reproduces
//! that: the zlib header is checked as zlib checks it, output decoded before
//! an error is delivered, a distance that reaches back before the start of
//! the output is an error, and the four bytes of the Adler-32 are consumed
//! when they are there.
//!
//! Differences that remain:
//! - The Adler-32 is not verified. zlib returns `Z_DATA_ERROR` instead of
//!   `Z_STREAM_END` when it is wrong, and PDFium treats both the same.
//! - After a data error, or when the output is full, `total_in` is the
//!   position `miniz_oxide` reports, which can be a few bytes from zlib's:
//!   the two keep different numbers of unread bits.

use miniz_oxide::inflate::TINFLStatus;
use miniz_oxide::inflate::core::inflate_flags::{
    TINFL_FLAG_HAS_MORE_INPUT, TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF,
};
use miniz_oxide::inflate::core::{DecompressorOxide, decompress};

/// The return values of zlib's `inflate()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ZRet {
    /// `Z_OK`: some progress was made.
    Ok,
    /// `Z_STREAM_END`
    StreamEnd,
    /// `Z_NEED_DICT`: the header asks for a preset dictionary.
    NeedDict,
    /// `Z_STREAM_ERROR`: there is no output buffer.
    StreamError,
    /// `Z_DATA_ERROR`
    DataError,
    /// `Z_BUF_ERROR`: no progress was possible.
    BufError,
}

/// zlib's `inflate_mode`, as far as it can be told apart from outside.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Waiting for the two bytes of the zlib header.
    Head,
    /// Waiting for the four bytes of the dictionary id.
    DictId,
    /// A dictionary is needed, and none will come.
    Dict,
    /// Inside the deflate data.
    Body,
    /// Waiting for the four bytes of the Adler-32.
    Check,
    /// After the end of the stream.
    Done,
    /// After a data error.
    Bad,
}

/// The longest distance a deflate stream can reach back.
const WINDOW_SIZE: usize = 32768;

/// The size of the buffer rows are decoded through: the window and as much
/// again, so that the window is moved once every `WINDOW_SIZE` bytes.
const WINDOW_BUF_SIZE: usize = 2 * WINDOW_SIZE;

const DECOMPRESS_FLAGS: u32 = TINFL_FLAG_HAS_MORE_INPUT | TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF;

/// Where a call wants its output.
enum Sink<'a> {
    /// `out[pos..]`. The output goes through the stream's own window buffer.
    Buffer { out: &'a mut [u8], pos: usize },
    /// `buf[pos..]`, where `buf[..pos]` is everything the stream has put out
    /// so far. Decoded in place.
    Contiguous { buf: &'a mut [u8], pos: usize },
}

impl Sink<'_> {
    fn avail_out(&self) -> usize {
        match self {
            Sink::Buffer { out, pos } => out.len() - *pos,
            Sink::Contiguous { buf, pos } => buf.len() - *pos,
        }
    }
}

/// A zlib `z_stream` set up by `inflateInit`. The input is not kept in it: it
/// is passed to every call, and must be the same slice every time.
pub(crate) struct ZStream {
    decomp: Box<DecompressorOxide>,
    mode: Mode,
    /// How many of the bytes `mode` is waiting for have been read.
    have: usize,
    /// The zlib header bytes read so far.
    header: [u8; 2],
    /// `total_in`: also the position in the input.
    total_in: usize,
    /// `total_out`
    total_out: u64,
    /// The last `WINDOW_SIZE` bytes of output and room to decode into; empty
    /// until [`Sink::Buffer`] is first used.
    window: Vec<u8>,
    /// The end of the output in `window`.
    window_pos: usize,
}

impl ZStream {
    /// `inflateInit`
    pub(crate) fn new() -> Self {
        Self {
            decomp: Box::default(),
            mode: Mode::Head,
            have: 0,
            header: [0; 2],
            total_in: 0,
            total_out: 0,
            window: Vec::new(),
            window_pos: 0,
        }
    }

    /// `total_in`
    pub(crate) fn total_in(&self) -> u64 {
        self.total_in as u64
    }

    /// `total_out`
    pub(crate) fn total_out(&self) -> u64 {
        self.total_out
    }

    /// `inflate(Z_SYNC_FLUSH)` with `next_out` and `avail_out` set to `out`:
    /// decodes as much of `src` as fits. Returns zlib's result and
    /// `avail_out`, the number of bytes at the end of `out` not written.
    pub(crate) fn inflate(&mut self, src: &[u8], out: &mut [u8]) -> (ZRet, usize) {
        if out.is_empty() {
            // PDFium only has an empty span when the vector behind it is
            // empty, and then `next_out` is null.
            return (ZRet::StreamError, 0);
        }
        let mut sink = Sink::Buffer { out, pos: 0 };
        let ret = self.run(src, &mut sink);
        (ret, sink.avail_out())
    }

    /// [`inflate`](Self::inflate) into `buf[pos..]`, for a caller that keeps
    /// all the output so far in `buf[..pos]`: saves copying through the
    /// window. Must not be mixed with `inflate` on the same stream, except
    /// through [`start_window`](Self::start_window).
    pub(crate) fn inflate_contiguous(
        &mut self,
        src: &[u8],
        buf: &mut [u8],
        pos: usize,
    ) -> (ZRet, usize) {
        if pos >= buf.len() {
            return (ZRet::StreamError, 0);
        }
        let mut sink = Sink::Contiguous { buf, pos };
        let ret = self.run(src, &mut sink);
        (ret, sink.avail_out())
    }

    /// Goes from [`inflate_contiguous`](Self::inflate_contiguous) to
    /// [`inflate`](Self::inflate): `output` is all the output so far.
    pub(crate) fn start_window(&mut self, output: &[u8]) {
        let tail = &output[output.len().saturating_sub(WINDOW_SIZE)..];
        self.window = vec![0; WINDOW_BUF_SIZE];
        self.window[..tail.len()].copy_from_slice(tail);
        self.window_pos = tail.len();
    }

    /// Reads up to `count` bytes into the bytes `mode` is waiting for. True
    /// once all of them are there.
    fn need_bytes(&mut self, src: &[u8], count: usize, keep: bool) -> bool {
        while self.have < count {
            let Some(&byte) = src.get(self.total_in) else {
                return false;
            };
            if keep {
                self.header[self.have] = byte;
            }
            self.have += 1;
            self.total_in += 1;
        }
        self.have = 0;
        true
    }

    /// The state machine of `inflate()`.
    fn run(&mut self, src: &[u8], sink: &mut Sink) -> ZRet {
        let in_before = self.total_in;
        let out_before = self.total_out;
        let ret = loop {
            match self.mode {
                Mode::Head => {
                    if !self.need_bytes(src, 2, true) {
                        break ZRet::Ok;
                    }
                    let [cmf, flg] = self.header;
                    self.mode = if ((u32::from(cmf) << 8) + u32::from(flg)) % 31 != 0 {
                        // "incorrect header check"
                        Mode::Bad
                    } else if cmf & 0x0f != 8 {
                        // "unknown compression method"
                        Mode::Bad
                    } else if (cmf >> 4) + 8 > 15 {
                        // "invalid window size"
                        Mode::Bad
                    } else if flg & 0x20 != 0 {
                        Mode::DictId
                    } else {
                        Mode::Body
                    };
                }
                Mode::DictId => {
                    if !self.need_bytes(src, 4, false) {
                        break ZRet::Ok;
                    }
                    self.mode = Mode::Dict;
                }
                Mode::Dict => break ZRet::NeedDict,
                Mode::Body => {
                    let input = src.get(self.total_in..).unwrap_or(&[]);
                    let (status, consumed, written) = match sink {
                        Sink::Contiguous { buf, pos } => {
                            let result =
                                decompress(&mut self.decomp, input, buf, *pos, DECOMPRESS_FLAGS);
                            *pos += result.2;
                            result
                        }
                        Sink::Buffer { out, pos } => {
                            if self.window.is_empty() {
                                self.window = vec![0; WINDOW_BUF_SIZE];
                                self.window_pos = 0;
                            }
                            if self.window_pos == self.window.len() {
                                // Keep the last `WINDOW_SIZE` bytes, which is
                                // as far back as a distance can reach.
                                self.window.copy_within(WINDOW_BUF_SIZE - WINDOW_SIZE.., 0);
                                self.window_pos = WINDOW_SIZE;
                            }
                            // Decode no more than was asked for: `total_in`
                            // then is what it took to produce it, as in zlib.
                            let limit =
                                (self.window_pos + (out.len() - *pos)).min(self.window.len());
                            let result = decompress(
                                &mut self.decomp,
                                input,
                                &mut self.window[..limit],
                                self.window_pos,
                                DECOMPRESS_FLAGS,
                            );
                            let written = result.2;
                            out[*pos..*pos + written].copy_from_slice(
                                &self.window[self.window_pos..self.window_pos + written],
                            );
                            *pos += written;
                            self.window_pos += written;
                            result
                        }
                    };
                    self.total_in += consumed;
                    self.total_out += written as u64;
                    match status {
                        TINFLStatus::Done => {
                            self.mode = Mode::Check;
                            self.have = 0;
                        }
                        TINFLStatus::NeedsMoreInput => break ZRet::Ok,
                        TINFLStatus::HasMoreOutput => {
                            if sink.avail_out() == 0 {
                                break ZRet::Ok;
                            }
                            // The window is full, not the output: go around
                            // to move it.
                        }
                        _ => self.mode = Mode::Bad,
                    }
                }
                Mode::Check => {
                    if !self.need_bytes(src, 4, false) {
                        break ZRet::Ok;
                    }
                    self.mode = Mode::Done;
                }
                Mode::Done => break ZRet::StreamEnd,
                Mode::Bad => break ZRet::DataError,
            }
        };
        if ret == ZRet::Ok && self.total_in == in_before && self.total_out == out_before {
            return ZRet::BufError;
        }
        ret
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // "123" as zlib.compress() makes it.
    const STREAM_123: &[u8] = b"\x78\x9c\x33\x34\x32\x06\x00\x01\x2d\x00\x97";

    #[test]
    fn whole_stream() {
        let mut z = ZStream::new();
        let mut out = [0xaa; 8];
        assert_eq!(z.inflate(STREAM_123, &mut out), (ZRet::StreamEnd, 5));
        assert_eq!(&out[..3], b"123");
        assert_eq!(z.total_in(), 11);
        assert_eq!(z.total_out(), 3);
        // And it stays at the end.
        assert_eq!(z.inflate(STREAM_123, &mut out), (ZRet::StreamEnd, 8));
    }

    #[test]
    fn output_one_byte_at_a_time() {
        let mut z = ZStream::new();
        let mut out = [0];
        assert_eq!(z.inflate(STREAM_123, &mut out), (ZRet::Ok, 0));
        assert_eq!(out, [b'1']);
        assert_eq!(z.inflate(STREAM_123, &mut out), (ZRet::Ok, 0));
        assert_eq!(out, [b'2']);
        let (ret, avail_out) = z.inflate(STREAM_123, &mut out);
        assert_eq!(avail_out, 0);
        assert_eq!(out, [b'3']);
        // Whether the end is seen with the last byte or on the next call
        // depends on the decompressor; PDFium does not tell the two apart.
        if ret == ZRet::Ok {
            assert_eq!(z.inflate(STREAM_123, &mut out), (ZRet::StreamEnd, 1));
        } else {
            assert_eq!(ret, ZRet::StreamEnd);
        }
        assert_eq!(z.total_in(), 11);
    }

    #[test]
    fn no_output_buffer() {
        let mut z = ZStream::new();
        assert_eq!(z.inflate(STREAM_123, &mut []), (ZRet::StreamError, 0));
        assert_eq!(
            z.inflate_contiguous(STREAM_123, &mut [0; 4], 4),
            (ZRet::StreamError, 0)
        );
        assert_eq!(z.total_in(), 0);
    }

    #[test]
    fn header() {
        let mut out = [0; 8];

        // Nothing at all.
        let mut z = ZStream::new();
        assert_eq!(z.inflate(&[], &mut out), (ZRet::BufError, 8));

        // Half a header is progress, once.
        let mut z = ZStream::new();
        assert_eq!(z.inflate(&[0x78], &mut out), (ZRet::Ok, 8));
        assert_eq!(z.inflate(&[0x78], &mut out), (ZRet::BufError, 8));
        assert_eq!(z.total_in(), 1);

        // Incorrect header check.
        let mut z = ZStream::new();
        assert_eq!(z.inflate(b"preposterous", &mut out), (ZRet::DataError, 8));
        assert_eq!(z.total_in(), 2);
        assert_eq!(z.inflate(b"preposterous", &mut out), (ZRet::DataError, 8));
        assert_eq!(z.total_in(), 2);

        // Unknown compression method: 0x79 0x18 passes the check.
        let mut z = ZStream::new();
        assert_eq!(
            z.inflate(&[0x79, 0x18, 0, 0], &mut out),
            (ZRet::DataError, 8)
        );

        // Invalid window size: 0x88 0x1c passes the check.
        let mut z = ZStream::new();
        assert_eq!(
            z.inflate(&[0x88, 0x1c, 0, 0], &mut out),
            (ZRet::DataError, 8)
        );

        // A preset dictionary: 0x78 0xbb has FDICT set.
        let mut z = ZStream::new();
        let src = [0x78, 0xbb, 1, 2, 3, 4, 5, 6];
        assert_eq!(z.inflate(&src, &mut out), (ZRet::NeedDict, 8));
        assert_eq!(z.total_in(), 6);
        assert_eq!(z.inflate(&src, &mut out), (ZRet::NeedDict, 8));
    }

    #[test]
    fn missing_check_bytes() {
        let mut z = ZStream::new();
        let mut out = [0; 8];
        let src = &STREAM_123[..9];
        assert_eq!(z.inflate(src, &mut out), (ZRet::Ok, 5));
        assert_eq!(&out[..3], b"123");
        assert_eq!(z.total_in(), 9);
        assert_eq!(z.inflate(src, &mut out), (ZRet::BufError, 8));
    }

    #[test]
    fn distance_before_start_is_an_error() {
        // A fixed-Huffman block: the literal 'a', then a match of length 3 at
        // distance 2, which is one byte before the start.
        // Bits: 1 (final) 01 (fixed); 'a' = 0x61 -> code 0x91 (8 bits);
        // length 3 -> code 257 = 0000001 (7 bits); distance 2 -> code 1
        // (5 bits).
        let mut bits = Vec::new();
        bits.push(1);
        bits.extend([1, 0]);
        bits.extend((0..8).rev().map(|i| (0x91u32 >> i) & 1));
        bits.extend((0..7).rev().map(|i| (0x01u32 >> i) & 1));
        bits.extend((0..5).rev().map(|i| (0x01u32 >> i) & 1));
        let mut src = vec![0x78, 0x9c];
        for chunk in bits.chunks(8) {
            let mut byte = 0u8;
            for (i, bit) in chunk.iter().enumerate() {
                byte |= (*bit as u8) << i;
            }
            src.push(byte);
        }
        src.extend([0; 8]);

        let mut z = ZStream::new();
        let mut out = [0; 16];
        let (ret, avail_out) = z.inflate(&src, &mut out);
        assert_eq!(ret, ZRet::DataError);
        assert_eq!(avail_out, 15);
        assert_eq!(out[0], b'a');

        let mut z = ZStream::new();
        let mut buf = [0; 16];
        let (ret, avail_out) = z.inflate_contiguous(&src, &mut buf, 0);
        assert_eq!(ret, ZRet::DataError);
        assert_eq!(avail_out, 15);
        assert_eq!(buf[0], b'a');
    }

    #[test]
    fn long_stream_through_the_window() {
        // Enough output to move the window many times, with matches reaching
        // back the whole window.
        let mut data = Vec::new();
        let mut seed = 12345u32;
        while data.len() < 400_000 {
            seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
            let run = (seed >> 16) % 50 + 1;
            if (seed >> 8).is_multiple_of(3) && data.len() > 40_000 {
                let start = data.len() - 32768 + (seed as usize % 100);
                for i in 0..run as usize * 20 {
                    data.push(data[start + i]);
                }
            } else {
                for i in 0..run {
                    data.push((seed >> (i % 24)) as u8);
                }
            }
        }
        let src = miniz_oxide::deflate::compress_to_vec_zlib(&data, 6);

        for chunk_size in [1usize, 7, 4096, 32768, 65536, 100_000, 500_000] {
            let mut z = ZStream::new();
            let mut result = Vec::new();
            let mut chunk = vec![0; chunk_size];
            loop {
                let (ret, avail_out) = z.inflate(&src, &mut chunk);
                result.extend_from_slice(&chunk[..chunk_size - avail_out]);
                if ret != ZRet::Ok {
                    assert_eq!(ret, ZRet::StreamEnd, "chunk size {chunk_size}");
                    break;
                }
            }
            assert!(result == data, "chunk size {chunk_size}");
            assert_eq!(z.total_in(), src.len() as u64);
            assert_eq!(z.total_out(), data.len() as u64);
        }

        // In place, growing the buffer, then through the window for the rest.
        let mut z = ZStream::new();
        let mut result = vec![0; 1000];
        let mut pos = 0;
        while result.len() < 200_000 {
            let (ret, avail_out) = z.inflate_contiguous(&src, &mut result, pos);
            assert_eq!((ret, avail_out), (ZRet::Ok, 0));
            pos = result.len();
            result.resize(pos + 1000, 0);
        }
        result.truncate(pos);
        z.start_window(&result);
        let mut chunk = vec![0; 3000];
        loop {
            let (ret, avail_out) = z.inflate(&src, &mut chunk);
            result.extend_from_slice(&chunk[..3000 - avail_out]);
            if ret != ZRet::Ok {
                assert_eq!(ret, ZRet::StreamEnd);
                break;
            }
        }
        assert!(result == data);
    }
}
