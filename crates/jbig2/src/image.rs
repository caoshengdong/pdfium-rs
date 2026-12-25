// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcodec/jbig2/jbig2_image.cpp, jbig2_image.h

use crate::define::JBIG2_MAX_IMAGE_SIZE;
use crate::deps::Rect;

/// `kMaxImagePixels`
const MAX_IMAGE_PIXELS: i32 = i32::MAX - 31;
/// `kMaxImageBytes`
const MAX_IMAGE_BYTES: i32 = MAX_IMAGE_PIXELS / 8;

/// `JBig2ComposeOp`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComposeOp {
    Or = 0,
    And = 1,
    Xor = 2,
    Xnor = 3,
    Replace = 4,
}

impl ComposeOp {
    /// The `static_cast<JBig2ComposeOp>` of a two-bit field.
    pub fn from_bits(bits: u32) -> ComposeOp {
        match bits & 0x03 {
            0 => ComposeOp::Or,
            1 => ComposeOp::And,
            2 => ComposeOp::Xor,
            _ => ComposeOp::Xnor,
        }
    }
}

/// `BitIndexToByte`
fn bit_index_to_byte(index: u32) -> u32 {
    index / 8
}

/// `BitIndexToAlignedUint32`
fn bit_index_to_aligned_u32(index: u32) -> u32 {
    index / 32
}

/// `GetMiddleElementCount`: the number of whole 32-bit words between `xd0`
/// and `xd1`. `None` where the C++ `checked_cast` would stop the program.
fn get_middle_element_count(xd0: i32, xd1: i32) -> Option<usize> {
    // CeilDiv of a non-negative value.
    let ceil = xd0 / 32 + i32::from(xd0 % 32 > 0);
    usize::try_from(xd1 / 32 - ceil).ok()
}

/// `DoCompose`
fn do_compose(op: ComposeOp, val1: u32, val2: u32) -> u32 {
    match op {
        ComposeOp::Or => val1 | val2,
        ComposeOp::And => val1 & val2,
        ComposeOp::Xor => val1 ^ val2,
        ComposeOp::Xnor => !(val1 ^ val2),
        ComposeOp::Replace => val1,
    }
}

/// `DoComposeWithMask`
fn do_compose_with_mask(op: ComposeOp, val1: u32, val2: u32, mask: u32) -> u32 {
    (val2 & !mask) | (do_compose(op, val1, val2) & mask)
}

/// `<<` that gives 0 for a shift of 32 or more, which C++ leaves undefined
/// and which the geometry of a composition never asks for.
fn shl(value: u32, shift: u32) -> u32 {
    value.checked_shl(shift).unwrap_or(0)
}

/// `>>`, in the same way.
fn shr(value: u32, shift: u32) -> u32 {
    value.checked_shr(shift).unwrap_or(0)
}

/// The big-endian 32-bit word `index` of a row: what `FromBE32` makes of an
/// element of the `uint32_t` view C++ takes of the image.
fn word(row: &[u8], index: usize) -> Option<u32> {
    let start = index.checked_mul(4)?;
    let bytes = row.get(start..start.checked_add(4)?)?;
    Some(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn set_word(row: &mut [u8], index: usize, value: u32) -> Option<()> {
    let start = index.checked_mul(4)?;
    row.get_mut(start..start.checked_add(4)?)?
        .copy_from_slice(&value.to_be_bytes());
    Some(())
}

/// The six ways the source and destination words can line up in
/// `ComposeToInternal`.
#[derive(Clone, Copy)]
// The names are the ones of the C++ enum.
#[allow(clippy::enum_variant_names)]
enum ComposeToOp {
    DestAlignedSrcAlignedSrcGreaterThanDest,
    DestAlignedSrcAlignedSrcLessThanEqualDest,
    DestAlignedSrcNotAligned,
    DestNotAlignedSrcGreaterThanDest,
    DestNotAlignedSrcEqualToDest,
    DestNotAlignedSrcLessThanDest,
}

/// What `ComposeToInternal` works out once and then applies to every row.
struct ComposeGeometry {
    op: ComposeOp,
    compose_to_op: ComposeToOp,
    d1: u32,
    d2: u32,
    s1: u32,
    mask_l: u32,
    mask_r: u32,
    mask_m: u32,
    /// First word of the source row that takes part.
    src_offset: usize,
    /// One past the last word of the source row that may be read.
    src_end: usize,
    /// First word of the destination row that is written.
    dest_offset: usize,
    /// Whole words of the destination between its first and last one.
    middle_elem_count: usize,
}

impl ComposeGeometry {
    /// Reads source word `index`, which must be before `src_end`.
    fn src_word(&self, row: &[u8], index: usize) -> Option<u32> {
        if index < self.src_end {
            word(row, index)
        } else {
            None
        }
    }

    /// The body of the row loops of `ComposeToInternal`: combines one source
    /// row into one destination row. `None` where a C++ span check fails.
    fn compose_line(&self, src: &[u8], dest: &mut [u8]) -> Option<()> {
        let op = self.op;
        let (d1, d2, s1) = (self.d1, self.d2, self.s1);
        let (src_offset, dest_offset) = (self.src_offset, self.dest_offset);
        let middle_elem_count = self.middle_elem_count;
        match self.compose_to_op {
            ComposeToOp::DestAlignedSrcAlignedSrcGreaterThanDest => {
                let shift = s1 - d1;
                let src_val = shl(word(src, src_offset)?, shift);
                let dest_val = word(dest, dest_offset)?;
                set_word(
                    dest,
                    dest_offset,
                    do_compose_with_mask(op, src_val, dest_val, self.mask_m),
                )?;
            }
            ComposeToOp::DestAlignedSrcAlignedSrcLessThanEqualDest => {
                let shift = d1 - s1;
                let src_val = shr(word(src, src_offset)?, shift);
                let dest_val = word(dest, dest_offset)?;
                set_word(
                    dest,
                    dest_offset,
                    do_compose_with_mask(op, src_val, dest_val, self.mask_m),
                )?;
            }
            ComposeToOp::DestAlignedSrcNotAligned => {
                let shift1 = s1.wrapping_sub(d1);
                let shift2 = 32u32.wrapping_sub(shift1);
                let src_val = shl(self.src_word(src, src_offset)?, shift1)
                    | shr(self.src_word(src, src_offset + 1)?, shift2);
                let dest_val = word(dest, dest_offset)?;
                set_word(
                    dest,
                    dest_offset,
                    do_compose_with_mask(op, src_val, dest_val, self.mask_m),
                )?;
            }
            ComposeToOp::DestNotAlignedSrcGreaterThanDest => {
                let shift1 = s1 - d1;
                let shift2 = 32 - shift1;
                let mut si = src_offset;
                let mut di = dest_offset;
                let mut saved_src_elem = self.src_word(src, si)?;
                si += 1;
                if d1 != 0 {
                    let next_src_elem = self.src_word(src, si)?;
                    si += 1;
                    let src_val = shl(saved_src_elem, shift1) | shr(next_src_elem, shift2);
                    saved_src_elem = next_src_elem;
                    let dest_val = word(dest, di)?;
                    set_word(
                        dest,
                        di,
                        do_compose_with_mask(op, src_val, dest_val, self.mask_l),
                    )?;
                    di += 1;
                }
                // The words zipped together: the source must have at
                // least as many as the destination's middle.
                if self.src_end - si < middle_elem_count {
                    return None;
                }
                for j in 0..middle_elem_count {
                    let next_src_elem = self.src_word(src, si + j)?;
                    let src_val = shl(saved_src_elem, shift1) | shr(next_src_elem, shift2);
                    saved_src_elem = next_src_elem;
                    let dest_val = word(dest, di + j)?;
                    set_word(dest, di + j, do_compose(op, src_val, dest_val))?;
                }
                if d2 != 0 {
                    let mut src_val = shl(saved_src_elem, shift1);
                    if let Some(last) = self.src_word(src, si + middle_elem_count) {
                        src_val |= shr(last, shift2);
                    }
                    let dest_val = word(dest, di + middle_elem_count)?;
                    set_word(
                        dest,
                        di + middle_elem_count,
                        do_compose_with_mask(op, src_val, dest_val, self.mask_r),
                    )?;
                }
            }
            ComposeToOp::DestNotAlignedSrcEqualToDest => {
                let mut si = src_offset;
                let mut di = dest_offset;
                if d1 != 0 {
                    let src_val = self.src_word(src, si)?;
                    si += 1;
                    let dest_val = word(dest, di)?;
                    set_word(
                        dest,
                        di,
                        do_compose_with_mask(op, src_val, dest_val, self.mask_l),
                    )?;
                    di += 1;
                }
                if self.src_end - si < middle_elem_count {
                    return None;
                }
                for j in 0..middle_elem_count {
                    let src_val = self.src_word(src, si + j)?;
                    let dest_val = word(dest, di + j)?;
                    set_word(dest, di + j, do_compose(op, src_val, dest_val))?;
                }
                if d2 != 0 {
                    let src_val = self.src_word(src, si + middle_elem_count)?;
                    let dest_val = word(dest, di + middle_elem_count)?;
                    set_word(
                        dest,
                        di + middle_elem_count,
                        do_compose_with_mask(op, src_val, dest_val, self.mask_r),
                    )?;
                }
            }
            ComposeToOp::DestNotAlignedSrcLessThanDest => {
                let shift1 = d1 - s1;
                let shift2 = 32 - shift1;
                let mut si = src_offset;
                let mut di = dest_offset;
                let mut saved_src_elem = self.src_word(src, si)?;
                si += 1;
                if d1 != 0 {
                    let src_val = shr(saved_src_elem, shift1);
                    let dest_val = word(dest, di)?;
                    set_word(
                        dest,
                        di,
                        do_compose_with_mask(op, src_val, dest_val, self.mask_l),
                    )?;
                    di += 1;
                }
                if self.src_end - si < middle_elem_count {
                    return None;
                }
                for j in 0..middle_elem_count {
                    let next_src_elem = self.src_word(src, si + j)?;
                    let src_val = shl(saved_src_elem, shift2) | shr(next_src_elem, shift1);
                    saved_src_elem = next_src_elem;
                    let dest_val = word(dest, di + j)?;
                    set_word(dest, di + j, do_compose(op, src_val, dest_val))?;
                }
                if d2 != 0 {
                    let mut src_val = shl(saved_src_elem, shift2);
                    if let Some(last) = self.src_word(src, si + middle_elem_count) {
                        src_val |= shr(last, shift1);
                    }
                    let dest_val = word(dest, di + middle_elem_count)?;
                    set_word(
                        dest,
                        di + middle_elem_count,
                        do_compose_with_mask(op, src_val, dest_val, self.mask_r),
                    )?;
                }
            }
        }
        Some(())
    }
}

/// A row of an image as `GetLine` hands it out: where C++ has a span of the
/// row's bytes, this is the offset of the row in the image's data, so that a
/// row can be kept while the image is written to. The empty line is what
/// `GetLine` returns for a row outside the image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Line(Option<usize>);

impl Line {
    pub const EMPTY: Line = Line(None);

    pub fn is_empty(self) -> bool {
        self.0.is_none()
    }
}

/// `CJBig2_Image`: a bitmap of one bit per pixel, most significant bit first,
/// with rows of `stride` bytes, a multiple of 4.
///
/// An image made over a caller's buffer copies it: this port always owns its
/// pixels.
#[derive(Debug, Clone, Default)]
pub struct Image {
    data: Vec<u8>,
    /// 1-bit pixels
    width: i32,
    /// lines
    height: i32,
    /// bytes, must be multiple of 4.
    stride: i32,
}

impl Image {
    /// `CJBig2_Image(int32_t w, int32_t h)`: an image of zeros, or one
    /// without data when the size is not acceptable.
    pub fn new(w: i32, h: i32) -> Self {
        let mut image = Image::default();
        if w <= 0 || h <= 0 || w > MAX_IMAGE_PIXELS {
            return image;
        }

        // FxAlignToBoundary<32>(w)
        let stride_pixels = (w + 31) & !31;
        if h > MAX_IMAGE_PIXELS / stride_pixels {
            return image;
        }

        image.width = w;
        image.height = h;
        image.stride = stride_pixels / 8;
        image.data = vec![0u8; image.stride as usize * image.height as usize];
        image
    }

    /// `CJBig2_Image(int32_t w, int32_t h, int32_t stride, span<uint8_t>)`:
    /// an image with the given rows. `buf` must hold `stride * h` bytes; of a
    /// shorter one, which C++ does not survive, an image without data is made.
    pub fn new_external(w: i32, h: i32, stride: i32, buf: &[u8]) -> Self {
        let mut image = Image::default();
        if w < 0 || h < 0 {
            return image;
        }

        // Stride must be word-aligned.
        if !(0..=MAX_IMAGE_BYTES).contains(&stride) || stride % 4 != 0 {
            return image;
        }

        let stride_pixels = 8 * stride;
        // A stride of 0 with a width of 0 divides by zero in C++.
        if stride_pixels < w || stride_pixels == 0 || h > MAX_IMAGE_PIXELS / stride_pixels {
            return image;
        }

        if stride > 0 && h > 0 && buf.is_empty() {
            return image;
        }

        let Some(rows) = buf.get(..stride as usize * h as usize) else {
            return image;
        };
        image.width = w;
        image.height = h;
        image.stride = stride;
        image.data = rows.to_vec();
        image
    }

    /// `IsValidImageSize`
    pub fn is_valid_image_size(w: i32, h: i32) -> bool {
        w > 0 && w <= JBIG2_MAX_IMAGE_SIZE && h > 0 && h <= JBIG2_MAX_IMAGE_SIZE
    }

    pub fn width(&self) -> i32 {
        self.width
    }

    pub fn height(&self) -> i32 {
        self.height
    }

    pub fn stride(&self) -> i32 {
        self.stride
    }

    pub fn has_data(&self) -> bool {
        !self.data.is_empty()
    }

    /// `span() const`: all rows.
    pub fn span(&self) -> &[u8] {
        &self.data
    }

    /// `span()`
    pub fn span_mut(&mut self) -> &mut [u8] {
        &mut self.data
    }

    /// `GetPixel`: the pixel at position `x` in `line`, which must come from
    /// `get_line()` of the same image. 0 if `x` is out of bounds.
    pub fn get_pixel(&self, x: i32, line: Line) -> i32 {
        let Some(offset) = line.0 else {
            return 0;
        };
        if x < 0 || x >= self.width {
            return 0;
        }

        let m = bit_index_to_byte(x as u32) as usize;
        let n = x & 7;
        match self.data.get(offset + m) {
            Some(byte) => i32::from((byte >> (7 - n)) & 1),
            None => 0,
        }
    }

    /// `SetPixel`: a no-op if `x` is out of bounds.
    pub fn set_pixel(&mut self, x: i32, line: Line, v: i32) {
        let Some(offset) = line.0 else {
            return;
        };
        if x < 0 || x >= self.width {
            return;
        }

        let m = bit_index_to_byte(x as u32) as usize;
        let n = 1u8 << (7 - (x & 7));
        if let Some(byte) = self.data.get_mut(offset + m) {
            if v != 0 {
                *byte |= n;
            } else {
                *byte &= !n;
            }
        }
    }

    /// `GetLine`: the empty line if `y` is out of bounds, or if there is no
    /// data.
    pub fn get_line(&self, y: i32) -> Line {
        Line(self.get_line_offset(y))
    }

    /// The bytes of a line from `get_line()`: what `GetLine` returns in C++.
    pub fn line_span(&self, line: Line) -> &[u8] {
        line.0
            .and_then(|offset| self.data.get(offset..offset + self.stride as usize))
            .unwrap_or(&[])
    }

    /// The bytes of a line from `get_line()`, to write to.
    pub fn line_span_mut(&mut self, line: Line) -> &mut [u8] {
        let stride = self.stride as usize;
        line.0
            .and_then(|offset| self.data.get_mut(offset..offset + stride))
            .unwrap_or(&mut [])
    }

    /// `CopyLine`: an empty `src` clears `dest`.
    pub fn copy_line(&mut self, dest: Line, src: Line) {
        let Some(dest_offset) = dest.0 else {
            return;
        };
        let stride = self.stride as usize;
        if dest_offset + stride > self.data.len() {
            return;
        }
        match src.0 {
            Some(src_offset) if src_offset + stride <= self.data.len() => {
                self.data
                    .copy_within(src_offset..src_offset + stride, dest_offset);
            }
            _ => self.data[dest_offset..dest_offset + stride].fill(0),
        }
    }

    /// `Fill`
    pub fn fill(&mut self, v: bool) {
        self.data.fill(if v { 0xff } else { 0 });
    }

    /// `ComposeTo`: combines this image into `dst` with its top left corner
    /// at (`x`, `y`).
    pub fn compose_to(&self, dst: &mut Image, x: i64, y: i64, op: ComposeOp) -> bool {
        self.has_data()
            && self.compose_to_internal(dst, x, y, op, &Rect::new(0, 0, self.width, self.height))
    }

    /// `ComposeToWithRect`
    fn compose_to_with_rect(
        &self,
        dst: &mut Image,
        x: i64,
        y: i64,
        rt_src: &Rect,
        op: ComposeOp,
    ) -> bool {
        self.has_data() && self.compose_to_internal(dst, x, y, op, rt_src)
    }

    /// `ComposeFrom`
    pub fn compose_from(&mut self, x: i64, y: i64, src: &Image, op: ComposeOp) -> bool {
        self.has_data() && src.compose_to(self, x, y, op)
    }

    /// `ComposeFromWithRect`
    pub fn compose_from_with_rect(
        &mut self,
        x: i64,
        y: i64,
        src: &Image,
        rt_src: &Rect,
        op: ComposeOp,
    ) -> bool {
        self.has_data() && src.compose_to_with_rect(self, x, y, rt_src, op)
    }

    /// `SubImage`: the part of this image that starts at (`x`, `y`), in a new
    /// image of `w` by `h` that is zero where this image does not reach.
    pub fn sub_image(&self, x: i32, y: i32, w: i32, h: i32) -> Image {
        let mut image = Image::new(w, h);
        if !image.has_data() || !self.has_data() {
            return image;
        }

        if x < 0 || x >= self.width || y < 0 || y >= self.height {
            return image;
        }

        // Fast case when byte-aligned, normal slow case otherwise.
        if (x & 7) == 0 {
            self.sub_image_fast(x as u32, y as u32, &mut image);
        } else {
            self.sub_image_slow(x as u32, y as u32, &mut image);
        }
        image
    }

    /// `GetLineOffset`
    fn get_line_offset(&self, y: i32) -> Option<usize> {
        if !self.has_data() || y < 0 || y >= self.height {
            return None;
        }
        Some(self.stride as usize * y as usize)
    }

    /// `GetLines32`, as the offset of the first of `count` rows from `y` on:
    /// `None` if `y`, `count`, or `y + count` is out of bounds, or if there
    /// is no data.
    fn get_lines_32(&self, y: i32, count: i32) -> Option<usize> {
        let offset = self.get_line_offset(y)?;
        // `get_line_offset()` verified `y` is in bounds.
        if count <= 0 || count > self.height - y {
            return None;
        }
        Some(offset)
    }

    /// Stride in terms of number of `uint32_t`. No rounding issues since
    /// `stride` is a multiple of 4.
    fn stride32(&self) -> u32 {
        (self.stride / 4) as u32
    }

    /// `SubImageFast`. `sub_image()` already checked `x` and `y` are valid.
    fn sub_image_fast(&self, x: u32, y: u32, image: &mut Image) {
        let m = bit_index_to_byte(x) as usize;
        let stride = self.stride as usize;
        // `sub_image()` made sure `x` is in `0..width`.
        if stride <= m {
            return;
        }
        let bytes_to_copy = (image.stride as usize).min(stride - m);
        let lines_to_copy = image.height.min(self.height - y as i32);
        for i in 0..lines_to_copy.max(0) as usize {
            let src_start = (y as usize + i) * stride + m;
            let dest_start = i * image.stride as usize;
            let (Some(src), Some(dest)) = (
                self.data.get(src_start..src_start + bytes_to_copy),
                image.data.get_mut(dest_start..dest_start + bytes_to_copy),
            ) else {
                return;
            };
            dest.copy_from_slice(src);
        }
    }

    /// `SubImageSlow`
    fn sub_image_slow(&self, x: u32, y: u32, image: &mut Image) {
        let m = bit_index_to_aligned_u32(x) as usize;
        // `sub_image()` made sure `x` is in `0..width`.
        if self.stride32() as usize <= m {
            return;
        }
        let n = x & 31;
        let src_elems_count = self.stride32() as usize - m;
        let elems_to_copy = (image.stride32() as usize).min(src_elems_count);
        let lines_to_copy = image.height.min(self.height - y as i32);
        let src_stride = self.stride as usize;
        let dest_stride = image.stride as usize;
        for i in 0..lines_to_copy.max(0) as usize {
            let src_start = (y as usize + i) * src_stride;
            let dest_start = i * dest_stride;
            let (Some(src), Some(dest)) = (
                self.data.get(src_start..src_start + src_stride),
                image.data.get_mut(dest_start..dest_start + dest_stride),
            ) else {
                return;
            };
            let Some(mut saved_src_elem) = word(src, m) else {
                return;
            };
            // Words that have a successor in the source row.
            let zipped = elems_to_copy.min(src_elems_count - 1);
            for j in 0..zipped {
                let Some(next_src_elem) = word(src, m + 1 + j) else {
                    return;
                };
                set_word(dest, j, shl(saved_src_elem, n) | shr(next_src_elem, 32 - n));
                saved_src_elem = next_src_elem;
            }
            if zipped < elems_to_copy {
                set_word(dest, zipped, shl(saved_src_elem, n));
            }
        }
    }

    /// `Expand`: grows the image to `h` rows, the new ones filled with `v`.
    pub fn expand(&mut self, h: i32, v: bool) {
        if !self.has_data() || h <= self.height || h > MAX_IMAGE_BYTES / self.stride {
            return;
        }

        let desired_size = h as usize * self.stride as usize;
        self.data.resize(desired_size, if v { 0xff } else { 0 });
        self.height = h;
    }

    /// `ComposeToInternal`. Works on the rows as big-endian 32-bit words.
    /// Where the C++ code would stop the program on a span that is too
    /// short, which takes a source rectangle that is not inside this image,
    /// this returns false.
    fn compose_to_internal(
        &self,
        dst: &mut Image,
        x_in: i64,
        y_in: i64,
        op: ComposeOp,
        rt_src: &Rect,
    ) -> bool {
        debug_assert!(self.has_data());

        // TODO(weili): Check whether the range check is correct. Should x>=1048576?
        if !(-1048576..=1048576).contains(&x_in) || !(-1048576..=1048576).contains(&y_in) {
            return false;
        }
        let x = x_in as i32;
        let y = y_in as i32;

        let sw = rt_src.width();
        let sh = rt_src.height();

        let xs0 = if x < 0 { -x } else { 0 };
        let xs1 = match dst.width.checked_sub(x) {
            Some(checked) if sw > checked => checked,
            _ => sw,
        };

        let ys0 = if y < 0 { -y } else { 0 };
        let ys1 = match dst.height.checked_sub(y) {
            Some(checked) if sh > checked => checked,
            _ => sh,
        };

        if ys0 >= ys1 || xs0 >= xs1 {
            return false;
        }

        let xd0 = x.max(0);
        let yd0 = y.max(0);
        let w = xs1 - xs0;
        let h = ys1 - ys0;
        let xd1 = xd0 + w;
        let d1 = (xd0 & 31) as u32;
        let d2 = (xd1 & 31) as u32;
        let s1 = (xs0 & 31) as u32;
        let mask_l = 0xffff_ffffu32 >> d1;
        let mask_r = 0xffff_ffffu32 << ((32 - (xd1 & 31)) % 32);
        let mask_m = mask_l & mask_r;

        let src_start_line = rt_src.top.wrapping_add(ys0);
        let dest_start_line = yd0;
        let Some(src_bit) = xs0
            .checked_add(rt_src.left)
            .and_then(|v| u32::try_from(v).ok())
        else {
            return false;
        };
        let src_offset = bit_index_to_aligned_u32(src_bit) as usize;
        let src_stride32 = self.stride32() as usize;
        if src_stride32 <= src_offset {
            return false;
        }
        let src_size = src_stride32 - src_offset;

        let dest_offset = bit_index_to_aligned_u32(xd0 as u32) as usize;
        let dest_stride32 = dst.stride32() as usize;
        if dest_stride32 <= dest_offset {
            return false;
        }

        let Some(line_size) =
            src_stride32.checked_sub(bit_index_to_aligned_u32(xs0 as u32) as usize)
        else {
            return false;
        };

        let (Some(src_lines), Some(dest_lines)) = (
            self.get_lines_32(src_start_line, h),
            dst.get_lines_32(dest_start_line, h),
        ) else {
            return false;
        };

        let compose_to_op = if (xd0 & !31) == ((xd1 - 1) & !31) {
            if (xs0 & !31) == ((xs1 - 1) & !31) {
                if s1 > d1 {
                    ComposeToOp::DestAlignedSrcAlignedSrcGreaterThanDest
                } else {
                    ComposeToOp::DestAlignedSrcAlignedSrcLessThanEqualDest
                }
            } else {
                ComposeToOp::DestAlignedSrcNotAligned
            }
        } else if s1 > d1 {
            ComposeToOp::DestNotAlignedSrcGreaterThanDest
        } else if s1 == d1 {
            ComposeToOp::DestNotAlignedSrcEqualToDest
        } else {
            ComposeToOp::DestNotAlignedSrcLessThanDest
        };

        // Only the cases that cross a word boundary in the destination use
        // these.
        let middle_elem_count = match compose_to_op {
            ComposeToOp::DestNotAlignedSrcGreaterThanDest
            | ComposeToOp::DestNotAlignedSrcEqualToDest
            | ComposeToOp::DestNotAlignedSrcLessThanDest => {
                match get_middle_element_count(xd0, xd1) {
                    Some(count) => count,
                    None => return false,
                }
            }
            _ => 0,
        };
        // The end of the source row's words: `src.first(line_size)` applies
        // where the destination ends inside a word.
        let src_end = match compose_to_op {
            ComposeToOp::DestNotAlignedSrcGreaterThanDest
            | ComposeToOp::DestNotAlignedSrcLessThanDest
                if d2 != 0 =>
            {
                if line_size > src_size {
                    return false;
                }
                src_offset + line_size
            }
            _ => src_offset + src_size,
        };

        let src_stride = self.stride as usize;
        let dest_stride = dst.stride as usize;
        let geometry = ComposeGeometry {
            op,
            compose_to_op,
            d1,
            d2,
            s1,
            mask_l,
            mask_r,
            mask_m,
            src_offset,
            src_end,
            dest_offset,
            middle_elem_count,
        };

        for line in 0..h as usize {
            let src_start = src_lines + line * src_stride;
            let dest_start = dest_lines + line * dest_stride;
            let (Some(src), Some(dest)) = (
                self.data.get(src_start..src_start + src_stride),
                dst.data.get_mut(dest_start..dest_start + dest_stride),
            ) else {
                return false;
            };

            if geometry.compose_line(src, dest).is_none() {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fxcodec/jbig2/jbig2_image_unittest.cpp, and
    // tests of the compose operations, which PDFium does not have.
    use super::*;
    use crate::test_support::{Rng, pixel, test_image};

    const WIDTH_PIXELS: i32 = 80;
    const WIDTH_BYTES: i32 = 10;
    const STRIDE_BYTES: i32 = WIDTH_BYTES + 2; // For testing stride != width.
    const HEIGHT_LINES: i32 = 20;
    const LARGER_HEIGHT_LINES: i32 = 100;
    const TOO_LARGE_HEIGHT_LINES: i32 = 40000000;

    #[track_caller]
    fn check_image_eq(img1: &Image, img2: &Image) {
        assert_eq!(img1.width(), img2.width());
        assert_eq!(img1.height(), img2.height());
        for y in 0..img1.height() {
            for x in 0..img1.width() {
                assert_eq!(pixel(img1, x, y), pixel(img2, x, y), " at {x} {y}");
            }
        }
    }

    #[test]
    fn empty_image() {
        let mut empty = Image::new(0, 0);
        assert_eq!(empty.width(), 0);
        assert_eq!(empty.height(), 0);

        // Out-of-bounds GetLine() returns empty.
        let line0 = empty.get_line(0);
        let line1 = empty.get_line(1);
        assert!(line0.is_empty());
        assert!(line1.is_empty());

        // Out-of-bounds SetPixel() is silent no-op.
        empty.set_pixel(0, line0, 1);
        empty.set_pixel(1, line1, 1);

        // Out-of-bounds GetPixel returns 0.
        assert_eq!(empty.get_pixel(0, line0), 0);
        assert_eq!(empty.get_pixel(1, line1), 0);
    }

    #[test]
    fn jbig2_image_create() {
        let mut img = Image::new(WIDTH_PIXELS, HEIGHT_LINES);
        assert_eq!(WIDTH_PIXELS, img.width());
        assert_eq!(HEIGHT_LINES, img.height());
        let line0 = img.get_line(0);
        assert_eq!(0, img.get_pixel(0, line0));
        assert_eq!(STRIDE_BYTES as usize, img.line_span(line0).len());
        assert_eq!(0, img.line_span(line0)[0]);
        let line_last = img.get_line(HEIGHT_LINES - 1);
        assert_eq!(STRIDE_BYTES as usize, img.line_span(line_last).len());
        assert_eq!(0, img.line_span(line_last)[WIDTH_BYTES as usize - 1]);

        img.set_pixel(0, line0, 1);
        img.set_pixel(WIDTH_PIXELS - 1, line_last, 1);
        assert_eq!(1, img.get_pixel(0, line0));
        assert_eq!(1, img.get_pixel(WIDTH_PIXELS - 1, line_last));
        assert_eq!(0x80, img.line_span(line0)[0]);
        assert_eq!(0x01, img.line_span(line_last)[WIDTH_BYTES as usize - 1]);

        // Out-of-bounds SetPixel() is silent no-op.
        let line1 = img.get_line(1);
        img.set_pixel(-1, line1, 1);
        let line_oob = img.get_line(HEIGHT_LINES);
        img.set_pixel(WIDTH_PIXELS, line_oob, 1);

        // Out-of-bounds GetPixel returns 0.
        assert_eq!(0, img.get_pixel(-1, img.get_line(-1)));
        assert_eq!(0, img.get_pixel(WIDTH_PIXELS, img.get_line(HEIGHT_LINES)));

        // Out-of-bounds GetLine() returns empty.
        assert!(img.get_line(-1).is_empty());
        assert!(img.get_line(HEIGHT_LINES).is_empty());
    }

    #[track_caller]
    fn check_no_image(img: &Image) {
        assert_eq!(0, img.width());
        assert_eq!(0, img.height());
        assert!(!img.has_data());
        assert!(img.span().is_empty());
    }

    #[test]
    fn jbig2_image_create_too_big() {
        check_no_image(&Image::new(WIDTH_PIXELS, TOO_LARGE_HEIGHT_LINES));
    }

    fn external_buf() -> Vec<u8> {
        vec![0u8; (HEIGHT_LINES * STRIDE_BYTES) as usize]
    }

    /// The start of the tests that set a pixel in the first row and clear
    /// one in the last.
    fn set_and_clear(img: &mut Image) {
        let line0 = img.get_line(0);
        let line_last = img.get_line(HEIGHT_LINES - 1);
        img.set_pixel(0, line0, 1);
        img.set_pixel(WIDTH_PIXELS - 1, line_last, 0);
    }

    #[track_caller]
    fn check_set_and_cleared(img: &Image) {
        assert_ne!(img.get_pixel(0, img.get_line(0)), 0);
        assert_eq!(
            img.get_pixel(WIDTH_PIXELS - 1, img.get_line(HEIGHT_LINES - 1)),
            0
        );
    }

    #[test]
    fn jbig2_image_create_external() {
        let buf = external_buf();
        let mut img = Image::new_external(WIDTH_PIXELS, HEIGHT_LINES, STRIDE_BYTES, &buf);
        set_and_clear(&mut img);
        assert_eq!(WIDTH_PIXELS, img.width());
        assert_eq!(HEIGHT_LINES, img.height());
        check_set_and_cleared(&img);
    }

    #[test]
    fn jbig2_image_create_external_too_big() {
        let buf = external_buf();
        check_no_image(&Image::new_external(
            WIDTH_PIXELS,
            TOO_LARGE_HEIGHT_LINES,
            STRIDE_BYTES,
            &buf,
        ));
    }

    #[test]
    fn jbig2_image_create_external_size_but_no_data() {
        check_no_image(&Image::new_external(
            WIDTH_PIXELS,
            HEIGHT_LINES,
            STRIDE_BYTES,
            &[],
        ));
        // Not in PDFium, which does not survive it: a buffer that is too short.
        check_no_image(&Image::new_external(
            WIDTH_PIXELS,
            HEIGHT_LINES,
            STRIDE_BYTES,
            &[0; 100],
        ));
    }

    #[test]
    fn jbig2_image_create_external_bad_stride() {
        let buf = external_buf();
        check_no_image(&Image::new_external(
            WIDTH_PIXELS,
            TOO_LARGE_HEIGHT_LINES,
            STRIDE_BYTES - 1,
            &buf,
        ));
        check_no_image(&Image::new_external(
            WIDTH_PIXELS,
            HEIGHT_LINES,
            STRIDE_BYTES - 1,
            &buf,
        ));
    }

    #[track_caller]
    fn check_expanded(img: &Image) {
        assert_eq!(WIDTH_PIXELS, img.width());
        assert_eq!(LARGER_HEIGHT_LINES, img.height());
        check_set_and_cleared(img);
        assert_ne!(pixel(img, WIDTH_PIXELS - 1, LARGER_HEIGHT_LINES - 1), 0);
    }

    #[track_caller]
    fn check_not_expanded(img: &Image) {
        assert_eq!(WIDTH_PIXELS, img.width());
        assert_eq!(HEIGHT_LINES, img.height());
        check_set_and_cleared(img);
    }

    #[test]
    fn jbig2_image_expand() {
        let mut img = Image::new(WIDTH_PIXELS, HEIGHT_LINES);
        set_and_clear(&mut img);
        img.expand(LARGER_HEIGHT_LINES, true);
        check_expanded(&img);
    }

    #[test]
    fn jbig2_image_expand_too_big() {
        let mut img = Image::new(WIDTH_PIXELS, HEIGHT_LINES);
        set_and_clear(&mut img);
        img.expand(TOO_LARGE_HEIGHT_LINES, true);
        check_not_expanded(&img);
    }

    #[test]
    fn jbig2_image_expand_external() {
        let buf = external_buf();
        let mut img = Image::new_external(WIDTH_PIXELS, HEIGHT_LINES, STRIDE_BYTES, &buf);
        set_and_clear(&mut img);
        img.expand(LARGER_HEIGHT_LINES, true);
        check_expanded(&img);
    }

    #[test]
    fn jbig2_image_expand_external_too_big() {
        let buf = external_buf();
        let mut img = Image::new_external(WIDTH_PIXELS, HEIGHT_LINES, STRIDE_BYTES, &buf);
        set_and_clear(&mut img);
        img.expand(TOO_LARGE_HEIGHT_LINES, true);
        check_not_expanded(&img);
    }

    #[test]
    fn jbig2_empty_image() {
        let empty = Image::new(0, 0);

        // Empty subimage.
        let sub1 = empty.sub_image(0, 0, 0, 0);
        assert_eq!(sub1.width(), 0);
        assert_eq!(sub1.height(), 0);

        // Larger dimensions are zero-padded.
        let sub2 = empty.sub_image(0, 0, 1, 1);
        assert_eq!(1, sub2.width());
        assert_eq!(1, sub2.height());
        assert_eq!(0, sub2.get_pixel(0, sub2.get_line(0)));

        // Bad dimensions give an empty image.
        let sub2 = empty.sub_image(0, 0, -1, -1);
        assert_eq!(sub2.width(), 0);
        assert_eq!(sub2.height(), 0);

        // Bad offsets zero pad the image.
        let sub3 = empty.sub_image(-1, -1, 2, 2);
        assert_eq!(sub3.width(), 2);
        assert_eq!(sub3.height(), 2);

        // Bad dimensions and bad offsets give an empty image.
        let sub3 = empty.sub_image(-1, -1, -100, -100);
        assert_eq!(sub3.width(), 0);
        assert_eq!(sub3.height(), 0);
    }

    #[test]
    fn jbig2_sub_image() {
        // 1-px wide rectangle in image.
        #[rustfmt::skip]
        let pattern: [u8; 40] = [
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x01, 0xff, 0x80, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x01, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x01, 0xff, 0x80, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        ];

        // 1-px wide rectangle in image, offset 2 in x.
        #[rustfmt::skip]
        let pattern20: [u8; 40] = [
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x07, 0xfe, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x04, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x07, 0xfe, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        ];

        // 1-px wide rectangle in image, offset 2 in x and y, padded.
        #[rustfmt::skip]
        let pattern22: [u8; 40] = [
            0x00, 0x04, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x07, 0xfe, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        ];

        // 1-px wide rectangle in image, offset 16 in x, 1 in y, padded.
        #[rustfmt::skip]
        let pattern161: [u8; 40] = [
            0xff, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0xff, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        ];

        // Image size a nice clean power of two.
        let img32 = Image::new_external(32, 5, 8, &pattern);

        // Image size not a nice clean value.
        let img37 = Image::new_external(37, 5, 8, &pattern);

        // Expected results to check against.
        let expected20 = Image::new_external(30, 5, 8, &pattern20);
        let expected22 = Image::new_external(30, 5, 8, &pattern22);
        let expected161 = Image::new_external(25, 5, 8, &pattern161);
        let expected_zeros = Image::new(32, 5);

        // Empty subimage.
        let sub = img32.sub_image(0, 0, 0, 0);
        assert_eq!(sub.width(), 0);
        assert_eq!(sub.height(), 0);

        // Full sub-image.
        let sub = img32.sub_image(0, 0, 32, 5);
        assert_eq!(sub.width(), 32);
        assert_eq!(sub.height(), 5);
        check_image_eq(&img32, &sub);

        let sub = img37.sub_image(0, 0, 32, 5);
        assert_eq!(sub.width(), 32);
        assert_eq!(sub.height(), 5);
        check_image_eq(&img32, &sub);

        // Actual bit manipulations.
        let sub = img32.sub_image(2, 0, 30, 5);
        check_image_eq(&expected20, &sub);

        let sub = img37.sub_image(2, 2, 30, 5);
        check_image_eq(&expected22, &sub);

        // Fast path.
        let sub = img37.sub_image(16, 1, 25, 5);
        check_image_eq(&expected161, &sub);

        // Aligned Sub-image including cruft in stride beyond width.
        let sub = img37.sub_image(32, 0, 32, 5);
        check_image_eq(&expected_zeros, &sub);

        // Sub-image waaaaay beyond width.
        let sub = img37.sub_image(2000, 0, 32, 5);
        check_image_eq(&expected_zeros, &sub);

        // Sub-image waaaaay beyond height.
        let sub = img37.sub_image(0, 2000, 32, 5);
        check_image_eq(&expected_zeros, &sub);

        // Sub-image with negative x offset.
        let sub = img37.sub_image(-1, 0, 32, 5);
        check_image_eq(&expected_zeros, &sub);

        // Sub-image with negative y offset.
        let sub = img37.sub_image(0, -1, 32, 5);
        check_image_eq(&expected_zeros, &sub);

        // Sub-image with negative width.
        let sub = img37.sub_image(-1, 0, 32, 5);
        check_image_eq(&expected_zeros, &sub);

        // Sub-image with negative height.
        let sub = img37.sub_image(0, -1, 32, 5);
        check_image_eq(&expected_zeros, &sub);

        // Sub-image wider than original.
        let sub = img37.sub_image(0, 0, 128, 5);
        assert_eq!(128, sub.width());
        assert_eq!(5, sub.height());

        // Sub-image higher than original.
        let sub = img37.sub_image(0, 0, 32, 40);
        assert_eq!(32, sub.width());
        assert_eq!(40, sub.height());
    }

    #[test]
    fn jbig2_copy_line() {
        // Horizontal line in image.
        #[rustfmt::skip]
        let pattern: [u8; 24] = [
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x01, 0xff, 0x80, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        ];

        #[rustfmt::skip]
        let expected_pattern: [u8; 24] = [
            0x00, 0x01, 0xff, 0x80, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        ];

        let mut img = Image::new_external(37, 3, 8, &pattern);
        let expected = Image::new_external(37, 3, 8, &expected_pattern);

        // Shuffle.
        img.copy_line(img.get_line(2), img.get_line(1));
        img.copy_line(img.get_line(1), img.get_line(0));
        img.copy_line(img.get_line(0), img.get_line(2));

        // Clear top line via invalid |from| offset.
        img.copy_line(img.get_line(2), img.get_line(3));

        // Copies with invalid |to|s don't mess with things.
        img.copy_line(img.get_line(-1), img.get_line(0));
        img.copy_line(img.get_line(4), img.get_line(0));
        img.copy_line(img.get_line(-1), img.get_line(-1));
        img.copy_line(img.get_line(4), img.get_line(4));

        check_image_eq(&expected, &img);
    }

    /// What a compose operation does to one pixel.
    fn apply(op: ComposeOp, src: u32, dst: u32) -> u32 {
        match op {
            ComposeOp::Or => src | dst,
            ComposeOp::And => src & dst,
            ComposeOp::Xor => src ^ dst,
            ComposeOp::Xnor => 1 ^ src ^ dst,
            ComposeOp::Replace => src,
        }
    }

    const OPS: [ComposeOp; 5] = [
        ComposeOp::Or,
        ComposeOp::And,
        ComposeOp::Xor,
        ComposeOp::Xnor,
        ComposeOp::Replace,
    ];

    /// Composes the part `rect` of `src` onto `dst` at (`x`, `y`) pixel by
    /// pixel.
    fn compose_by_pixel(
        dst: &Image,
        src: &Image,
        x: i32,
        y: i32,
        rect: &Rect,
        op: ComposeOp,
    ) -> Image {
        let mut out = dst.clone();
        for j in 0..rect.height() {
            for i in 0..rect.width() {
                let (dx, dy) = (x + i, y + j);
                if dx < 0 || dy < 0 || dx >= dst.width() || dy >= dst.height() {
                    continue;
                }
                let s = pixel(src, rect.left + i, rect.top + j);
                let line = out.get_line(dy);
                out.set_pixel(dx, line, apply(op, s, pixel(dst, dx, dy)) as i32);
            }
        }
        out
    }

    #[test]
    fn compose_matches_pixel_by_pixel() {
        // Every way the source and the destination can lie against the
        // 32-bit words that ComposeToInternal works in.
        let mut rng = Rng::new(11);
        let mut count = 0;
        for (n, &(sw, sh)) in [
            (1, 1),
            (5, 3),
            (31, 4),
            (32, 2),
            (33, 5),
            (64, 3),
            (70, 6),
            (130, 2),
        ]
        .iter()
        .enumerate()
        {
            let src = test_image(sw, sh, n as u64);
            for &(dw, dh) in &[
                (1, 1),
                (20, 4),
                (32, 7),
                (45, 5),
                (64, 3),
                (100, 9),
                (200, 4),
            ] {
                let dst = test_image(dw, dh, 100 + n as u64);
                for _ in 0..40 {
                    let x = rng.below((sw + dw + 6) as u32) as i32 - sw - 3;
                    let y = rng.below((sh + dh + 4) as u32) as i32 - sh - 2;
                    let op = OPS[rng.below(5) as usize];
                    let rect = Rect::new(0, 0, sw, sh);
                    let expected = compose_by_pixel(&dst, &src, x, y, &rect, op);
                    let mut actual = dst.clone();
                    let drawn = src.compose_to(&mut actual, i64::from(x), i64::from(y), op);
                    assert_eq!(drawn, x < dw && y < dh && x + sw > 0 && y + sh > 0);
                    check_image_eq(&expected, &actual);
                    let mut actual = dst.clone();
                    actual.compose_from(i64::from(x), i64::from(y), &src, op);
                    check_image_eq(&expected, &actual);
                    count += 1;
                }
            }
        }
        assert_eq!(count, 8 * 7 * 40);
    }

    #[test]
    fn compose_with_rect_matches_pixel_by_pixel() {
        let mut rng = Rng::new(12);
        for (n, &(sw, sh)) in [(8, 8), (33, 9), (64, 12), (97, 20)].iter().enumerate() {
            let src = test_image(sw, sh, 50 + n as u64);
            for &(dw, dh) in &[(16, 6), (40, 30), (128, 10)] {
                let dst = test_image(dw, dh, 60 + n as u64);
                for _ in 0..60 {
                    // ComposeToInternal does not take a left edge of the
                    // source rectangle other than 0 into account in all its
                    // cases; the decoder only ever passes 0.
                    let left = 0;
                    let top = rng.below(sh as u32) as i32;
                    let right = left + 1 + rng.below((sw - left) as u32) as i32;
                    let bottom = top + 1 + rng.below((sh - top) as u32) as i32;
                    let rect = Rect::new(left, top, right, bottom);
                    let x = rng.below((dw + 40) as u32) as i32 - 20;
                    let y = rng.below((dh + 10) as u32) as i32 - 5;
                    let op = OPS[rng.below(5) as usize];
                    let expected = compose_by_pixel(&dst, &src, x, y, &rect, op);
                    let mut actual = dst.clone();
                    actual.compose_from_with_rect(i64::from(x), i64::from(y), &src, &rect, op);
                    check_image_eq(&expected, &actual);
                }
            }
        }
    }

    #[test]
    fn compose_rejects_what_it_cannot_draw() {
        let src = test_image(10, 10, 1);
        let mut dst = Image::new(10, 10);
        // Too far out, in either direction.
        assert!(!src.compose_to(&mut dst, 1048577, 0, ComposeOp::Or));
        assert!(!src.compose_to(&mut dst, 0, -1048577, ComposeOp::Or));
        assert!(!src.compose_to(&mut dst, i64::MAX, i64::MIN, ComposeOp::Or));
        // Images without data, on either side.
        let mut none = Image::new(0, 0);
        assert!(!src.compose_to(&mut none, 0, 0, ComposeOp::Or));
        assert!(!none.compose_from(0, 0, &src, ComposeOp::Or));
        assert!(!Image::new(0, 0).compose_to(&mut dst, 0, 0, ComposeOp::Or));
        // A source rectangle that is not inside the source: C++ stops the
        // program on some of these; here nothing or the part that exists is
        // drawn.
        for rect in [
            Rect::new(5, 5, 400, 400),
            Rect::new(-50, -50, 5, 5),
            Rect::new(0, 20, 10, 30),
            Rect::new(i32::MIN, i32::MIN, i32::MAX, i32::MAX),
            Rect::new(8, 8, 2, 2),
        ] {
            let mut dst = Image::new(64, 64);
            dst.compose_from_with_rect(3, 3, &src, &rect, ComposeOp::Replace);
        }
        check_image_eq(&Image::new(10, 10), &dst);
    }
}
