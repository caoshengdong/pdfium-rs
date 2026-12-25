// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! What an image is, as a line of text: the format of
//! `tests/data/ref/driver_images.cpp`, which `tests/data/cases_images.txt`
//! describes.

use std::fmt::Write;

use fxge::dib::DIBBase;

use fpdf_page::dib::DibError;
use fpdf_page::image::LoadedImage;

/// `kMaxPrintedSize`
const MAX_PRINTED_SIZE: usize = 256;
/// `kMaxHashedSize`
const MAX_HASHED_SIZE: usize = 64 * 1024 * 1024;
/// `kLinesOfHugeImage`
const LINES_OF_HUGE_IMAGE: i32 = 100;

/// FNV-1a
struct Hash(u64);

impl Hash {
    fn new() -> Self {
        Hash(0xcbf29ce484222325)
    }

    fn add(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = (self.0 ^ u64::from(*byte)).wrapping_mul(0x100000001b3);
        }
    }
}

/// `PrintDib`
fn dib(out: &mut String, dib: &dyn DIBBase) {
    let _ = write!(
        out,
        " 1 {:03x} {} {} {}",
        dib.format() as u16,
        dib.width(),
        dib.height(),
        dib.pitch()
    );
    match &dib.palette()[..] {
        [] => out.push_str(" -"),
        [first, second] => {
            let _ = write!(out, " {first:08x}/{second:08x}");
        }
        palette => {
            let mut hash = Hash::new();
            for argb in palette {
                hash.add(&argb.to_le_bytes());
            }
            let _ = write!(out, " #{:016x}", hash.0);
        }
    }
    let line_size = (dib.width() as usize * dib.bpp() as usize).div_ceil(8);
    let size = line_size * dib.height() as usize;
    let height = if size > MAX_HASHED_SIZE {
        dib.height().min(LINES_OF_HUGE_IMAGE)
    } else {
        dib.height()
    };
    let mut hash = Hash::new();
    for row in 0..height {
        let line = dib.get_scanline(row);
        let line = &line[..line.len().min(line_size)];
        if size <= MAX_PRINTED_SIZE {
            out.push_str(if row == 0 { " x" } else { "/" });
            for byte in line {
                let _ = write!(out, "{byte:02x}");
            }
        } else {
            hash.add(line);
        }
    }
    if size > MAX_PRINTED_SIZE {
        let _ = write!(out, " #{:016x}", hash.0);
    }
}

/// `PrintImage`: the image, its matte colour and its mask.
pub fn image(image: &Result<LoadedImage, DibError>) -> String {
    let mut out = String::new();
    match image {
        Ok(image) => {
            dib(&mut out, &*image.bitmap);
            let _ = write!(out, " matte {:08x} mask", image.matte_color);
            match &image.mask {
                Some(mask) => dib(&mut out, &**mask),
                None => out.push_str(" 0"),
            }
        }
        Err(_) => out.push_str(" 0"),
    }
    out
}
