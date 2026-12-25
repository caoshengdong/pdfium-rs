// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! PDFium's codecs (core/fxcodec): Flate, LZW, predictors, run length, CCITT fax, JPEG.
//!
//! What a PDF reader decodes is here: [`flate`] (FlateDecode and LZWDecode
//! with their predictors), [`basic`] (RunLengthDecode), [`fax`]
//! (CCITTFaxDecode, and the Group 4 decoder JBIG2 uses) and [`jpeg`]
//! (DCTDecode), all behind the row interface of [`scanlinedecoder`]; [`jpx`]
//! (JPXDecode), which decodes whole images; and the colours of ICC profiles
//! in [`icc`]. JBIG2 is in its own crate. The encoders, and the
//! BMP, GIF, PNG and TIFF decoders that only XFA uses, are left out.

pub mod basic;
pub mod data_and_bytes_consumed;
pub mod fax;
pub mod flate;
pub mod fx_codec;
mod fxcrt_standin;
pub mod icc;
pub mod image_predictors;
pub mod jpeg;
pub mod jpx;
pub mod scanlinedecoder;

pub use data_and_bytes_consumed::DataAndBytesConsumed;
pub use scanlinedecoder::{ScanlineDecoder, ScanlineDecoderBase};
