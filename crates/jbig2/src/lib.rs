// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! PDFium's JBIG2 decoder (core/fxcodec/jbig2).
//!
//! The way in is [`Jbig2Decoder::start_decode`], which decodes the page of an
//! embedded JBIG2 stream (the data of a PDF image with the `JBIG2Decode`
//! filter, and its `JBIG2Globals`) into a bitmap of one bit per pixel.

pub mod arith_decoder;
pub mod arith_int_decoder;
pub mod bit_stream;
pub mod context;
pub mod decoder;
pub mod define;
mod deps;
pub mod document_context;
pub mod grd_proc;
pub mod grrd_proc;
pub mod htrd_proc;
pub mod huffman_decoder;
pub mod huffman_table;
pub mod image;
pub mod page;
pub mod pattern_dict;
pub mod pdd_proc;
pub mod sdd_proc;
pub mod segment;
pub mod symbol_dict;
#[cfg(test)]
mod synthetic_tests;
#[cfg(test)]
mod test_support;
pub mod trd_proc;

pub use decoder::{Jbig2Context, Jbig2Decoder};
pub use deps::FxCodecStatus;
pub use document_context::DocumentContext;
