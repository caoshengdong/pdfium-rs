// Copyright 2017 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcrt/binary_buffer.cpp, binary_buffer.h

//! A growable buffer of bytes.

use crate::bytestring::ByteString;

/// `fxcrt::BinaryBuffer`: bytes that are appended to. The buffer grows in
/// steps, so its allocated size is usually larger than what it holds.
///
/// Moving out of a buffer with `std::mem::take` leaves it empty, as a C++
/// move does.
#[derive(Debug, Default)]
pub struct BinaryBuffer {
    alloc_step: usize,
    data_size: usize,
    buffer: Vec<u8>,
}

impl BinaryBuffer {
    /// `BinaryBuffer()`
    pub fn new() -> Self {
        Self::default()
    }

    /// `GetMutableSpan`: the bytes held.
    pub fn get_mutable_span(&mut self) -> &mut [u8] {
        &mut self.buffer[..self.data_size]
    }

    /// `GetSpan`: the bytes held.
    pub fn get_span(&self) -> &[u8] {
        &self.buffer[..self.data_size]
    }

    /// `IsEmpty`
    pub fn is_empty(&self) -> bool {
        self.get_length() == 0
    }

    /// `GetSize`: the number of bytes held.
    pub fn get_size(&self) -> usize {
        self.data_size
    }

    /// `GetLength`: the same as [`get_size`](Self::get_size). In PDFium a
    /// subclass (`WideTextBuffer`) counts in its own units.
    pub fn get_length(&self) -> usize {
        self.get_size()
    }

    /// `Clear`: forgets the bytes and keeps the allocation.
    pub fn clear(&mut self) {
        self.data_size = 0;
    }

    /// `SetAllocStep`: the step the buffer grows by; 0 for a quarter of its
    /// size. The step is never less than 128 bytes.
    pub fn set_alloc_step(&mut self, step: usize) {
        self.alloc_step = step;
    }

    /// `EstimateSize`: allocates for `size` bytes ahead of time.
    pub fn estimate_size(&mut self, size: usize) {
        if self.buffer.len() < size {
            self.expand_buf(size - self.get_size());
        }
    }

    /// `AppendSpan`
    pub fn append_span(&mut self, span: &[u8]) {
        if span.is_empty() {
            return;
        }
        self.expand_buf(span.len());
        let start = self.data_size;
        self.buffer[start..start + span.len()].copy_from_slice(span);
        self.data_size += span.len();
    }

    /// `AppendString`
    pub fn append_string(&mut self, str: &ByteString) {
        self.append_span(str.as_bytes());
    }

    /// `AppendUint8`
    pub fn append_uint8(&mut self, value: u8) {
        self.append_span(&[value]);
    }

    /// `AppendUint16`: in the byte order of the machine.
    pub fn append_uint16(&mut self, value: u16) {
        self.append_span(&value.to_ne_bytes());
    }

    /// `AppendUint32`: in the byte order of the machine.
    pub fn append_uint32(&mut self, value: u32) {
        self.append_span(&value.to_ne_bytes());
    }

    /// `AppendDouble`: in the byte order of the machine.
    pub fn append_double(&mut self, value: f64) {
        self.append_span(&value.to_ne_bytes());
    }

    /// `DetachBuffer`: gives up the bytes held and leaves the buffer empty.
    pub fn detach_buffer(&mut self) -> Vec<u8> {
        self.buffer.truncate(self.data_size);
        self.data_size = 0;
        std::mem::take(&mut self.buffer)
    }

    /// `ExpandBuf`: makes room for `add_size` more bytes.
    ///
    /// PDFium stops the process when the new size overflows `size_t`. Here
    /// the size saturates, and the allocation of that size fails in the same
    /// way.
    pub fn expand_buf(&mut self, add_size: usize) {
        let mut new_size = self.get_size().saturating_add(add_size);
        if self.buffer.len() >= new_size {
            return;
        }

        let alloc_step = if self.alloc_step != 0 {
            self.alloc_step
        } else {
            self.buffer.len() / 4
        }
        .max(128);
        // Quantize, don't combine these lines.
        new_size = new_size.saturating_add(alloc_step - 1);
        new_size /= alloc_step;
        new_size = new_size.saturating_mul(alloc_step);
        self.buffer.resize(new_size, 0);
    }

    /// `DeleteBuf`: removes `count` bytes at `start_index`. A range that is
    /// not all inside the bytes held changes nothing.
    pub fn delete_buf(&mut self, start_index: usize, count: usize) {
        if self.buffer.is_empty()
            || count > self.get_size()
            || start_index > self.get_size() - count
        {
            return;
        }
        let size = self.data_size;
        self.buffer
            .copy_within(start_index + count..size, start_index);
        self.data_size -= count;
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fxcrt/binary_buffer_unittest.cpp

    use super::*;

    #[test]
    fn binary_buffer_empty() {
        let buffer = BinaryBuffer::new();
        assert!(buffer.is_empty());
        assert_eq!(0, buffer.get_size());
        assert_eq!(0, buffer.get_length());
        assert!(buffer.get_span().is_empty());
    }

    #[test]
    fn binary_buffer_move_construct() {
        let mut buffer = BinaryBuffer::new();
        buffer.append_uint8(65);

        let buffer2 = std::mem::take(&mut buffer);

        assert!(buffer.is_empty());
        assert_eq!(0, buffer.get_size());
        assert_eq!(0, buffer.get_length());
        assert!(buffer.get_span().is_empty());

        assert!(!buffer2.is_empty());
        assert_eq!(1, buffer2.get_size());
        assert_eq!(1, buffer2.get_length());
        assert_eq!(65, buffer2.get_span()[0]);
    }

    #[test]
    fn binary_buffer_move_assign() {
        let mut buffer = BinaryBuffer::new();
        let mut buffer2 = BinaryBuffer::new();
        buffer2.append_uint8(1);
        buffer.append_uint8(65);
        buffer2 = std::mem::take(&mut buffer);

        assert!(buffer.is_empty());
        assert_eq!(0, buffer.get_size());
        assert_eq!(0, buffer.get_length());
        assert!(buffer.get_span().is_empty());

        assert!(!buffer2.is_empty());
        assert_eq!(1, buffer2.get_size());
        assert_eq!(1, buffer2.get_length());
        assert_eq!(65, buffer2.get_span()[0]);
    }

    #[test]
    fn binary_buffer_clear() {
        let mut buffer = BinaryBuffer::new();
        buffer.append_uint8(65);
        buffer.clear();
        assert!(buffer.is_empty());
        assert_eq!(0, buffer.get_size());
        assert_eq!(0, buffer.get_length());
        assert!(buffer.get_span().is_empty());
    }

    // Covers `AppendSpans` and `AppendBlocks`, which are the same test.
    #[test]
    fn binary_buffer_append_spans() {
        let mut buffer = BinaryBuffer::new();
        let aaa = vec![65u8; 3];
        let bbb = vec![66u8; 3];
        buffer.append_span(&aaa);
        buffer.append_span(&bbb);
        assert!(!buffer.is_empty());
        assert_eq!(6, buffer.get_size());
        assert_eq!(6, buffer.get_length());
        assert_eq!(65, buffer.get_span()[0]);
        assert_eq!(65, buffer.get_span()[1]);
        assert_eq!(65, buffer.get_span()[2]);
        assert_eq!(66, buffer.get_span()[3]);
        assert_eq!(66, buffer.get_span()[4]);
        assert_eq!(66, buffer.get_span()[5]);
    }

    #[test]
    fn binary_buffer_append_strings() {
        let mut buffer = BinaryBuffer::new();
        buffer.append_string(&ByteString::from("AA"));
        buffer.append_string(&ByteString::from("BB"));
        assert_eq!(4, buffer.get_size());
        assert_eq!(4, buffer.get_length());
        assert_eq!(65, buffer.get_span()[0]);
        assert_eq!(65, buffer.get_span()[1]);
        assert_eq!(66, buffer.get_span()[2]);
        assert_eq!(66, buffer.get_span()[3]);
    }

    #[test]
    fn binary_buffer_append_bytes() {
        let mut buffer = BinaryBuffer::new();
        buffer.append_uint8(65);
        buffer.append_uint8(66);
        assert_eq!(2, buffer.get_size());
        assert_eq!(2, buffer.get_length());
        assert_eq!(65, buffer.get_span()[0]);
        assert_eq!(66, buffer.get_span()[1]);
    }

    #[test]
    fn binary_buffer_append_uint16() {
        let mut buffer = BinaryBuffer::new();
        buffer.append_uint16(0x4321);
        assert_eq!(2, buffer.get_size());
        assert_eq!(2, buffer.get_length());
        assert_eq!(0x4321u16.to_ne_bytes(), buffer.get_span());
    }

    #[test]
    fn binary_buffer_append_uint32() {
        let mut buffer = BinaryBuffer::new();
        buffer.append_uint32(0x87654321);
        assert_eq!(4, buffer.get_size());
        assert_eq!(4, buffer.get_length());
        assert_eq!(0x87654321u32.to_ne_bytes(), buffer.get_span());
    }

    #[test]
    fn binary_buffer_append_double() {
        let mut buffer = BinaryBuffer::new();
        buffer.append_double(1234.5678);
        assert_eq!(8, buffer.get_size());
        assert_eq!(8, buffer.get_length());
        assert_eq!(1234.5678f64.to_ne_bytes(), buffer.get_span());
    }

    // Not in PDFium: growth in steps, detaching and deleting.
    #[test]
    fn binary_buffer_growth_detach_delete() {
        let mut buffer = BinaryBuffer::new();
        buffer.append_span(b"abcdef");
        assert_eq!(128, buffer.buffer.len());
        buffer.append_span(&[b'x'; 123]);
        assert_eq!(129, buffer.get_size());
        assert_eq!(256, buffer.buffer.len());

        buffer.delete_buf(1, 2);
        assert_eq!(127, buffer.get_size());
        assert_eq!(b"adefx", &buffer.get_span()[..5]);
        // Out of range: nothing changes.
        buffer.delete_buf(127, 1);
        buffer.delete_buf(0, 128);
        assert_eq!(127, buffer.get_size());
        buffer.delete_buf(126, 1);
        assert_eq!(126, buffer.get_size());

        buffer.get_mutable_span()[0] = b'A';
        let detached = buffer.detach_buffer();
        assert_eq!(126, detached.len());
        assert_eq!(b"Adefx", &detached[..5]);
        assert!(buffer.is_empty());
        assert!(buffer.get_span().is_empty());

        let mut stepped = BinaryBuffer::new();
        stepped.set_alloc_step(1000);
        stepped.append_uint8(1);
        assert_eq!(1000, stepped.buffer.len());
        stepped.estimate_size(1001);
        assert_eq!(2000, stepped.buffer.len());
        assert_eq!(1, stepped.get_size());
        stepped.clear();
        assert_eq!(2000, stepped.buffer.len());
        assert!(stepped.is_empty());
    }
}
