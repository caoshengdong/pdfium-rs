// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! For the tests only, and not a port: the encoding side of what this crate
//! decodes, written from ITU-T T.88, since PDFium has no encoder. Streams
//! made with it are decoded by this crate and, where a whole stream is made,
//! were also given to other decoders (see `synthetic_tests`).

use crate::arith_decoder::QE_TABLE;
use crate::image::Image;

/// A context of the arithmetic encoder: the index into the Qe table and the
/// more probable symbol.
#[derive(Clone, Copy, Default)]
pub(crate) struct EncCtx {
    i: u8,
    mps: u8,
}

/// The MQ encoder of T.88 Annex E.2 (INITENC, ENCODE, FLUSH).
pub(crate) struct MqEncoder {
    a: u32,
    c: u32,
    ct: u32,
    /// The bytes put out so far, after a first one that stands for the byte
    /// before the start of the data, which the procedure reads and may
    /// carry into.
    out: Vec<u8>,
}

impl MqEncoder {
    pub(crate) fn new() -> Self {
        Self {
            a: 0x8000,
            c: 0,
            ct: 12,
            out: vec![0],
        }
    }

    pub(crate) fn encode(&mut self, cx: &mut EncCtx, d: u32) {
        let qe = &QE_TABLE[cx.i as usize];
        let q = u32::from(qe.qe);
        if d == u32::from(cx.mps) {
            // CODEMPS
            self.a -= q;
            if self.a & 0x8000 == 0 {
                if self.a < q {
                    self.a = q;
                } else {
                    self.c += q;
                }
                cx.i = qe.nmps;
                self.renorme();
            } else {
                self.c += q;
            }
        } else {
            // CODELPS
            self.a -= q;
            if self.a < q {
                self.c += q;
            } else {
                self.a = q;
            }
            if qe.switch {
                cx.mps = 1 - cx.mps;
            }
            cx.i = qe.nlps;
            self.renorme();
        }
    }

    fn renorme(&mut self) {
        loop {
            self.a <<= 1;
            self.c <<= 1;
            self.ct -= 1;
            if self.ct == 0 {
                self.byte_out();
            }
            if self.a & 0x8000 != 0 {
                break;
            }
        }
    }

    fn b(&mut self) -> &mut u8 {
        self.out.last_mut().expect("never empty")
    }

    fn byte_out(&mut self) {
        if *self.b() == 0xff {
            self.out.push((self.c >> 20) as u8);
            self.c &= 0xf_ffff;
            self.ct = 7;
        } else if self.c < 0x800_0000 {
            self.out.push((self.c >> 19) as u8);
            self.c &= 0x7_ffff;
            self.ct = 8;
        } else {
            *self.b() += 1;
            if *self.b() == 0xff {
                self.c &= 0x7ff_ffff;
                self.out.push((self.c >> 20) as u8);
                self.c &= 0xf_ffff;
                self.ct = 7;
            } else {
                self.out.push((self.c >> 19) as u8);
                self.c &= 0x7_ffff;
                self.ct = 8;
            }
        }
    }

    /// FLUSH: ends the data with the marker 0xff 0xac.
    pub(crate) fn flush(mut self) -> Vec<u8> {
        // SETBITS
        let tempc = self.c + self.a;
        self.c |= 0xffff;
        if self.c >= tempc {
            self.c -= 0x8000;
        }
        self.c <<= self.ct;
        self.byte_out();
        self.c <<= self.ct;
        self.byte_out();
        if *self.b() != 0xff {
            self.out.push(0xff);
        }
        self.out.push(0xac);
        self.out.remove(0);
        self.out
    }
}

/// The integer encoding procedure of T.88 Annex A.2, with the 512 contexts
/// of one of the IAx procedures. `None` encodes OOB.
pub(crate) struct IntEncoder {
    iax: Vec<EncCtx>,
}

impl IntEncoder {
    pub(crate) fn new() -> Self {
        Self {
            iax: vec![EncCtx::default(); 512],
        }
    }

    pub(crate) fn encode(&mut self, encoder: &mut MqEncoder, value: Option<i32>) {
        let mut prev: usize = 1;
        let mut bit = |encoder: &mut MqEncoder, d: u32| {
            encoder.encode(&mut self.iax[prev], d);
            prev = if prev < 256 {
                (prev << 1) | d as usize
            } else {
                (((prev << 1) | d as usize) & 511) | 256
            };
        };
        // OOB is coded as minus zero.
        let (s, magnitude) = match value {
            None => (1, 0u32),
            Some(v) => (u32::from(v < 0), v.unsigned_abs()),
        };
        bit(encoder, s);
        // Table A.1: the prefix, the number of value bits, the first value.
        let (prefix, prefix_len, bits, low): (u32, u32, u32, u32) = match magnitude {
            0..=3 => (0b0, 1, 2, 0),
            4..=19 => (0b10, 2, 4, 4),
            20..=83 => (0b110, 3, 6, 20),
            84..=339 => (0b1110, 4, 8, 84),
            340..=4435 => (0b11110, 5, 12, 340),
            _ => (0b11111, 5, 32, 4436),
        };
        for i in (0..prefix_len).rev() {
            bit(encoder, (prefix >> i) & 1);
        }
        let rest = magnitude - low;
        for i in (0..bits).rev() {
            bit(encoder, (rest >> i) & 1);
        }
    }
}

/// The IAID encoding procedure of T.88 Annex A.3.
pub(crate) struct IaidEncoder {
    sbsymcodelen: u32,
    iaid: Vec<EncCtx>,
}

impl IaidEncoder {
    pub(crate) fn new(sbsymcodelen: u32) -> Self {
        Self {
            sbsymcodelen,
            iaid: vec![EncCtx::default(); 1 << sbsymcodelen],
        }
    }

    pub(crate) fn encode(&mut self, encoder: &mut MqEncoder, value: u32) {
        let mut prev: usize = 1;
        for i in (0..self.sbsymcodelen).rev() {
            let d = (value >> i) & 1;
            encoder.encode(&mut self.iaid[prev], d);
            prev = (prev << 1) | d as usize;
        }
    }
}

/// A small deterministic generator (xorshift64*), so that the tests need no
/// dependency.
pub(crate) struct Rng(u64);

impl Rng {
    pub(crate) fn new(seed: u64) -> Self {
        Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }

    pub(crate) fn next_u32(&mut self) -> u32 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 32) as u32
    }

    /// A number below `n`.
    pub(crate) fn below(&mut self, n: u32) -> u32 {
        self.next_u32() % n
    }

    pub(crate) fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.next_u32() as u8).collect()
    }
}

/// The pixel of `image` at (`x`, `y`); 0 outside it.
pub(crate) fn pixel(image: &Image, x: i32, y: i32) -> u32 {
    image.get_pixel(x, image.get_line(y)) as u32
}

/// An image of `w` by `h` with blobs and noise in it: something with enough
/// structure for the adaptive coder to have something to adapt to.
pub(crate) fn test_image(w: i32, h: i32, seed: u64) -> Image {
    let mut rng = Rng::new(seed);
    let mut image = Image::new(w, h);
    for y in 0..h {
        let line = image.get_line(y);
        for x in 0..w {
            let blob = ((x / 5 + y / 3) % 4 == 0) || (x % 11 == y % 7);
            let noise = rng.below(16) == 0;
            image.set_pixel(x, line, i32::from(blob ^ noise));
        }
    }
    image
}

/// The pixels a generic region template takes its context from, as (dx, dy)
/// from the pixel being coded, most significant context bit first: Figures
/// 3 to 6 of T.88, with the adaptive pixels at the positions in `at`. The
/// order is the one that the contexts of typical prediction (6.2.5.7) are
/// numbered in.
pub(crate) fn generic_template_pixels(template: u8, at: &[i8; 8]) -> Vec<(i32, i32)> {
    let a = |i: usize| (i32::from(at[2 * i]), i32::from(at[2 * i + 1]));
    let row = |dy: i32, from: i32, to: i32| (from..=to).map(move |dx| (dx, dy));
    let mut pixels: Vec<(i32, i32)> = Vec::new();
    match template {
        0 => {
            pixels.push(a(3));
            pixels.extend(row(-2, -1, 1));
            pixels.push(a(2));
            pixels.push(a(1));
            pixels.extend(row(-1, -2, 2));
            pixels.push(a(0));
            pixels.extend(row(0, -4, -1));
        }
        1 => {
            pixels.extend(row(-2, -1, 2));
            pixels.extend(row(-1, -2, 2));
            pixels.push(a(0));
            pixels.extend(row(0, -3, -1));
        }
        2 => {
            pixels.extend(row(-2, -1, 1));
            pixels.extend(row(-1, -2, 1));
            pixels.push(a(0));
            pixels.extend(row(0, -2, -1));
        }
        _ => {
            pixels.extend(row(-1, -3, 1));
            pixels.push(a(0));
            pixels.extend(row(0, -4, -1));
        }
    }
    pixels
}

/// The nominal positions of the adaptive pixels of a template (6.2.5.3).
pub(crate) fn nominal_at(template: u8) -> [i8; 8] {
    match template {
        0 => [3, -1, -3, -1, 2, -2, -2, -2],
        1 => [3, -1, 0, 0, 0, 0, 0, 0],
        _ => [2, -1, 0, 0, 0, 0, 0, 0],
    }
}

/// The encoder of the arithmetically coded data of generic regions (6.2.5).
/// Several regions can go through one coder, as the bit planes of a
/// halftone region do.
pub(crate) struct GenericRegionEncoder {
    pub(crate) encoder: MqEncoder,
    contexts: Vec<EncCtx>,
}

impl GenericRegionEncoder {
    pub(crate) fn new() -> Self {
        Self {
            encoder: MqEncoder::new(),
            contexts: vec![EncCtx::default(); 1 << 16],
        }
    }

    pub(crate) fn encode(
        &mut self,
        image: &Image,
        template: u8,
        at: &[i8; 8],
        tpgdon: bool,
        skip: Option<&Image>,
    ) {
        let pixels = generic_template_pixels(template, at);
        // 6.2.5.7, the context of SLTP.
        let sltp_context: usize = match template {
            0 => 0x9b25,
            1 => 0x0795,
            2 => 0x00e5,
            _ => 0x0195,
        };
        let mut ltp = false;
        for y in 0..image.height() {
            if tpgdon {
                let same = (0..image.width()).all(|x| pixel(image, x, y) == pixel(image, x, y - 1));
                self.encoder
                    .encode(&mut self.contexts[sltp_context], u32::from(same != ltp));
                ltp = same;
                if ltp {
                    continue;
                }
            }
            for x in 0..image.width() {
                if skip.is_some_and(|skip| pixel(skip, x, y) != 0) {
                    assert_eq!(pixel(image, x, y), 0, "a skipped pixel must be 0");
                    continue;
                }
                let mut context = 0usize;
                for &(dx, dy) in &pixels {
                    context = (context << 1) | pixel(image, x + dx, y + dy) as usize;
                }
                self.encoder
                    .encode(&mut self.contexts[context], pixel(image, x, y));
            }
        }
    }

    pub(crate) fn finish(self) -> Vec<u8> {
        self.encoder.flush()
    }
}

/// Encodes `image` as the arithmetically coded data of one generic region.
pub(crate) fn encode_generic_region(
    image: &Image,
    template: u8,
    at: &[i8; 8],
    tpgdon: bool,
) -> Vec<u8> {
    let mut encoder = GenericRegionEncoder::new();
    encoder.encode(image, template, at, tpgdon, None);
    encoder.finish()
}

/// Whether the reference pixel at (`x`, `y`) and its eight neighbours all
/// have one value (6.3.5.6).
fn reference_is_uniform(reference: &Image, x: i32, y: i32) -> bool {
    let v = pixel(reference, x, y);
    (-1..=1).all(|ey| (-1..=1).all(|ex| pixel(reference, x + ex, y + ey) == v))
}

/// Encodes `image` as a refinement of `reference`, which is offset by
/// (`dx`, `dy`): the generic refinement region encoding of 6.3. `template`
/// is GRTEMPLATE; with `tpgron` the offsets must be 0.
pub(crate) fn encode_refinement_region(
    image: &Image,
    reference: &Image,
    (dx, dy): (i32, i32),
    template: bool,
    at: &[i8; 4],
    tpgron: bool,
) -> Vec<u8> {
    // Figures 12 and 13: the pixels of the region and of the reference that
    // make up the context, the centre of the reference first.
    type Pixels = Vec<(i32, i32)>;
    let (region_pixels, reference_pixels): (Pixels, Pixels) = if !template {
        (
            vec![
                (-1, 0),
                (0, -1),
                (1, -1),
                (i32::from(at[0]), i32::from(at[1])),
            ],
            vec![
                (0, 0),
                (-1, 0),
                (1, 0),
                (-1, 1),
                (0, 1),
                (1, 1),
                (0, -1),
                (1, -1),
                (i32::from(at[2]), i32::from(at[3])),
            ],
        )
    } else {
        (
            vec![(-1, 0), (-1, -1), (0, -1), (1, -1)],
            vec![(0, 0), (-1, 0), (1, 0), (0, 1), (1, 1), (0, -1)],
        )
    };
    let bits = region_pixels.len() + reference_pixels.len();
    // 6.3.5.6: SLTP is coded in the context where only the centre pixel of
    // the reference is set, which is the first pixel of the context here.
    let sltp_context = 1usize << (bits - 1);
    let mut contexts = vec![EncCtx::default(); 1 << bits];
    let mut encoder = MqEncoder::new();
    let mut ltp = false;
    for y in 0..image.height() {
        if tpgron {
            assert_eq!((dx, dy), (0, 0));
            let typical = (0..image.width()).all(|x| {
                !reference_is_uniform(reference, x, y)
                    || pixel(image, x, y) == pixel(reference, x, y)
            });
            encoder.encode(&mut contexts[sltp_context], u32::from(typical != ltp));
            ltp = typical;
        }
        for x in 0..image.width() {
            if ltp && reference_is_uniform(reference, x, y) {
                continue;
            }
            let mut context = 0usize;
            for &(ex, ey) in &reference_pixels {
                context = (context << 1) | pixel(reference, x - dx + ex, y - dy + ey) as usize;
            }
            for &(ex, ey) in &region_pixels {
                context = (context << 1) | pixel(image, x + ex, y + ey) as usize;
            }
            encoder.encode(&mut contexts[context], pixel(image, x, y));
        }
    }
    encoder.flush()
}

/// A segment of an embedded stream (7.2): the header and the data. For
/// segment numbers up to 256 and at most four referred-to segments.
pub(crate) fn segment(
    number: u32,
    segment_type: u8,
    referred: &[u32],
    page: u8,
    data: &[u8],
) -> Vec<u8> {
    assert!(number <= 256 && referred.len() <= 4);
    let mut out = number.to_be_bytes().to_vec();
    out.push(segment_type);
    out.push((referred.len() as u8) << 5);
    out.extend(referred.iter().map(|&r| r as u8));
    out.push(page);
    out.extend((data.len() as u32).to_be_bytes());
    out.extend_from_slice(data);
    out
}

/// The data of a page information segment (7.4.8) for a page of `w` by `h`
/// that starts out white.
pub(crate) fn page_info(w: u32, h: u32) -> Vec<u8> {
    let mut out = w.to_be_bytes().to_vec();
    out.extend(h.to_be_bytes());
    out.extend([0u8; 11]);
    out
}

/// The region segment information field (7.4.1).
pub(crate) fn region_info(w: u32, h: u32, x: u32, y: u32, flags: u8) -> Vec<u8> {
    let mut out = w.to_be_bytes().to_vec();
    out.extend(h.to_be_bytes());
    out.extend(x.to_be_bytes());
    out.extend(y.to_be_bytes());
    out.push(flags);
    out
}

/// The data of a generic region segment (7.4.6) that covers `image` at
/// (`x`, `y`), arithmetically coded.
pub(crate) fn generic_region_data(
    image: &Image,
    (x, y): (u32, u32),
    combination: u8,
    template: u8,
    at: &[i8; 8],
    tpgdon: bool,
) -> Vec<u8> {
    let mut out = region_info(
        image.width() as u32,
        image.height() as u32,
        x,
        y,
        combination,
    );
    out.push((template << 1) | (u8::from(tpgdon) << 3));
    let at_bytes = if template == 0 { 8 } else { 2 };
    out.extend(at[..at_bytes].iter().map(|&v| v as u8));
    out.extend(encode_generic_region(image, template, at, tpgdon));
    out
}

/// Writes bits, most significant first, for the Huffman coded parts.
#[derive(Default)]
pub(crate) struct BitWriter {
    bytes: Vec<u8>,
    bits: u32,
}

impl BitWriter {
    pub(crate) fn put(&mut self, value: u32, count: u32) {
        for i in (0..count).rev() {
            if self.bits.is_multiple_of(8) {
                self.bytes.push(0);
            }
            let bit = ((value >> i) & 1) as u8;
            *self.bytes.last_mut().expect("just pushed") |= bit << (7 - self.bits % 8);
            self.bits += 1;
        }
    }

    pub(crate) fn align(&mut self) {
        self.bits = self.bits.div_ceil(8) * 8;
    }

    pub(crate) fn extend(&mut self, bytes: &[u8]) {
        self.align();
        self.bytes.extend_from_slice(bytes);
        self.bits += 8 * bytes.len() as u32;
    }

    pub(crate) fn finish(self) -> Vec<u8> {
        self.bytes
    }
}

/// Runs the decoder over an embedded stream and returns the page as an
/// image with 1 for black, as JBIG2 has it.
pub(crate) fn decode_page(src: &[u8], globals: &[u8], w: u32, h: u32) -> Option<Image> {
    use crate::{DocumentContext, FxCodecStatus, Jbig2Context, Jbig2Decoder};

    let pitch = w.div_ceil(32) * 4;
    let mut dest = vec![0xa5u8; (pitch * h) as usize];
    let mut context = Jbig2Context::new();
    let mut document_context = DocumentContext::new();
    let status = Jbig2Decoder::start_decode(
        &mut context,
        &mut document_context,
        w,
        h,
        src,
        1,
        globals,
        2,
        &mut dest,
        pitch,
        false,
    );
    assert_eq!(Jbig2Decoder::continue_decode(&mut context), status);
    if status != FxCodecStatus::DecodeFinished {
        assert_eq!(status, FxCodecStatus::Error);
        return None;
    }
    // The decoder inverts the page for the bitmap; turn it back.
    for byte in &mut dest {
        *byte = !*byte;
    }
    Some(Image::new_external(w as i32, h as i32, pitch as i32, &dest))
}

/// Writes the stream to the directory that the environment variable
/// `JBIG2_DUMP_DIR` names, if it is set: for comparing against other
/// decoders by hand.
pub(crate) fn dump_stream(name: &str, src: &[u8]) {
    if let Some(dir) = std::env::var_os("JBIG2_DUMP_DIR") {
        let path = std::path::Path::new(&dir).join(format!("{name}.jb2"));
        std::fs::write(path, src).expect("dump directory must be writable");
    }
}

/// The pixels of the image as a PBM file (P4), which is what `jbig2dec`
/// writes: for comparing by hand, and for the checksums of the tests.
pub(crate) fn to_pbm(image: &Image) -> Vec<u8> {
    let mut out = format!("P4\n{} {}\n", image.width(), image.height()).into_bytes();
    let row_bytes = (image.width() as usize).div_ceil(8);
    for y in 0..image.height() {
        let mut row = image.line_span(image.get_line(y))[..row_bytes].to_vec();
        // Whatever is in the bits after the last pixel does not count.
        if image.width() % 8 != 0
            && let Some(last) = row.last_mut()
        {
            *last &= 0xffu8 << (8 - image.width() % 8);
        }
        out.extend(row);
    }
    out
}

/// Writes `value` (`None` for OOB) with the code that `table` has for it:
/// the prefix of its line and the offset in the line's range. The lower and
/// upper range lines are not used.
pub(crate) fn huffman_put(
    bits: &mut BitWriter,
    table: &crate::huffman_table::HuffmanTable,
    value: Option<i32>,
) {
    let size = table.size() as usize;
    let codes = table.get_codes();
    let (lows, lens) = (table.get_rangelow(), table.get_rangelen());
    let special = if table.is_htoob() { 3 } else { 2 };
    let line = match value {
        None => {
            assert!(table.is_htoob());
            size - 1
        }
        Some(v) => (0..size - special)
            .find(|&i| {
                codes[i].codelen > 0
                    && v >= lows[i]
                    && i64::from(v) < i64::from(lows[i]) + (1i64 << lens[i])
            })
            .expect("a line for the value"),
    };
    bits.put(codes[line].code, codes[line].codelen);
    if let Some(v) = value {
        bits.put((v - lows[line]) as u32, lens[line] as u32);
    }
}
