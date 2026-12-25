// The copyright in this software is being made available under the 2-clauses
// BSD License, included below. This software may be subject to other third
// party and contributor rights, including patent rights, and no such rights
// are granted under this license.
//
// Copyright (c) 2002-2014, Universite catholique de Louvain (UCL), Belgium
// Copyright (c) 2002-2014, Professor Benoit Macq
// Copyright (c) 2001-2003, David Janssens
// Copyright (c) 2002-2003, Yannick Verschueren
// Copyright (c) 2003-2007, Francois-Olivier Devaux
// Copyright (c) 2003-2014, Antonin Descampe
// Copyright (c) 2005, Herve Drolon, FreeImage Team
// Copyright (c) 2008, 2011-2012, Centre National d'Etudes Spatiales (CNES), FR
// Copyright (c) 2012, CS Systemes d'Information, France
// All rights reserved.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions
// are met:
// 1. Redistributions of source code must retain the above copyright
//    notice, this list of conditions and the following disclaimer.
// 2. Redistributions in binary form must reproduce the above copyright
//    notice, this list of conditions and the following disclaimer in the
//    documentation and/or other materials provided with the distribution.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS `AS IS'
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
// ARE DISCLAIMED.  IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE
// LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
// CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
// SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
// INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
// CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
// ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
// POSSIBILITY OF SUCH DAMAGE.
//
// Ported from PDFium: third_party/libopenjpeg/src/cio.c

//! The stream of the C library, as a reader over a slice.

/// `opj_stream_private_t` for reading from memory.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Stream<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Stream<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Stream<'a> {
        Stream { data, pos: 0 }
    }

    /// `opj_stream_read_data`: exactly `size` bytes. When fewer are left, takes them and
    /// returns none, which is what the callers of the C function do with a short read.
    pub(crate) fn read(&mut self, size: usize) -> Option<&'a [u8]> {
        let data = self.read_up_to(size);
        (data.len() == size).then_some(data)
    }

    /// `opj_stream_read_data`: as many of the `size` bytes as there are.
    pub(crate) fn read_up_to(&mut self, size: usize) -> &'a [u8] {
        let rest = self.data.get(self.pos..).unwrap_or(&[]);
        let data = &rest[..size.min(rest.len())];
        self.pos += data.len();
        data
    }

    /// Reads a two byte marker or length.
    pub(crate) fn read_u16(&mut self) -> Option<u32> {
        self.read(2).map(|bytes| read_bytes(bytes, 0, 2))
    }

    /// `opj_stream_skip`: false, at the end of the data, when fewer bytes are left.
    pub(crate) fn skip(&mut self, size: u32) -> bool {
        self.read(size as usize).is_some()
    }

    /// `opj_stream_read_seek`. PDFium's callback stops at the end of the data.
    pub(crate) fn seek(&mut self, pos: u64) {
        self.pos = usize::try_from(pos)
            .unwrap_or(usize::MAX)
            .min(self.data.len());
    }

    /// `opj_stream_tell`.
    pub(crate) fn tell(&self) -> usize {
        self.pos
    }

    /// `opj_stream_get_number_byte_left`.
    pub(crate) fn bytes_left(&self) -> usize {
        self.data.len() - self.pos
    }
}

/// `opj_read_bytes`: `size` big-endian bytes at `at`, zero for the bytes that are missing.
/// The callers have checked the sizes.
pub(crate) fn read_bytes(data: &[u8], at: usize, size: usize) -> u32 {
    (at..at + size).fold(0, |value, i| {
        (value << 8) | u32::from(data.get(i).copied().unwrap_or(0))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_reads_move_to_the_end() {
        let mut stream = Stream::new(&[1, 2, 3]);
        assert_eq!(stream.read_u16(), Some(0x0102));
        assert_eq!(stream.bytes_left(), 1);
        assert_eq!(stream.read_u16(), None);
        assert_eq!(stream.bytes_left(), 0);
        stream.seek(1);
        assert!(stream.skip(2));
        assert!(!stream.skip(1));
        assert!(stream.skip(0));
        stream.seek(99);
        assert_eq!(stream.tell(), 3);
    }

    // The tests below are those of the callbacks that PDFium gives to the library for data in
    // memory, from core/fxcodec/jpx/jpx_unittest.cpp. What they say about null pointers and
    // negative offsets cannot be written here. Skipping past the end stops there, as
    // `opj_stream_read_skip` does, which finds it out from the number of bytes that are left.
    const STREAM_DATA: [u8; 8] = [0x00, 0x01, 0x02, 0x03, 0x84, 0x85, 0x86, 0x87];

    #[test]
    fn decode_data_zero_size() {
        let mut stream = Stream::new(&[]);
        assert!(stream.read_up_to(0).is_empty());
        assert!(stream.read_up_to(16).is_empty());
        assert!(!stream.skip(1));
        stream.seek(1);
        assert_eq!(stream.tell(), 0);
    }

    #[test]
    fn decode_data_read_in_bounds() {
        assert_eq!(Stream::new(&STREAM_DATA).read_up_to(16), STREAM_DATA);
        let mut stream = Stream::new(&STREAM_DATA);
        assert_eq!(stream.read_up_to(2), [0x00, 0x01]);
        assert!(stream.read_up_to(0).is_empty());
        assert_eq!(stream.read_up_to(6), [0x02, 0x03, 0x84, 0x85, 0x86, 0x87]);
        assert!(stream.read_up_to(0).is_empty());
    }

    #[test]
    fn decode_data_read_beyond_bounds() {
        assert_eq!(Stream::new(&STREAM_DATA).read_up_to(17), STREAM_DATA);
        assert_eq!(
            Stream::new(&STREAM_DATA).read_up_to(usize::MAX),
            STREAM_DATA
        );
        let mut stream = Stream::new(&STREAM_DATA);
        assert_eq!(stream.read_up_to(6), &STREAM_DATA[..6]);
        assert_eq!(stream.read_up_to(6), [0x86, 0x87]);
        assert!(stream.read_up_to(6).is_empty());
    }

    #[test]
    fn decode_data_skip() {
        let mut stream = Stream::new(&STREAM_DATA);
        assert!(stream.skip(1));
        assert_eq!(stream.read_up_to(1), [0x01]);
        assert!(stream.skip(0));
        assert_eq!(stream.read_up_to(1), [0x02]);
        assert!(stream.skip(4));
        assert_eq!(stream.read_up_to(1), [0x87]);
        assert!(stream.read_up_to(1).is_empty());
        for size in [8, 9, u32::MAX] {
            let mut stream = Stream::new(&STREAM_DATA);
            assert_eq!(stream.skip(size), size == 8);
            assert!(stream.read_up_to(1).is_empty());
        }
    }

    #[test]
    fn decode_data_seek() {
        let mut stream = Stream::new(&STREAM_DATA);
        for (pos, expected) in [
            (1, &[0x01][..]),
            (8, &[]),
            (0, &[0x00]),
            (16, &[]),
            (4, &[0x84]),
            (u64::MAX, &[]),
        ] {
            stream.seek(pos);
            assert_eq!(stream.read_up_to(1), expected);
        }
    }
}
