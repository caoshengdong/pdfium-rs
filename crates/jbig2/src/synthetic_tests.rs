// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! Not a port: whole streams of the kinds that none of PDFium's test files
//! has, made with the encoders of the test support and decoded through
//! `Jbig2Decoder`. What the page must look like is worked out here pixel by
//! pixel.
//!
//! The streams were also given to two other decoders, `jbig2dec` 0.20 and
//! the one of poppler 26.07 (`pdfimages`, with the stream in a PDF); set
//! `JBIG2_DUMP_DIR` to get the streams and the pages for comparing again.
//! Both made the same pages of the generic regions, the MMR region and the
//! Huffman coded symbol dictionary and text region. Of the others:
//! - halftone regions: `jbig2dec` the same; poppler the same on the square
//!   grids and not on the turned ones;
//! - refinement of the page without typical prediction: both the same; with
//!   it, `jbig2dec` the same for template 0 and not for template 1, where
//!   PDFium codes SLTP in context 0x0008, and poppler not at all;
//! - refinement of an intermediate region: poppler the same without typical
//!   prediction; `jbig2dec` does not do intermediate regions.

use crate::image::Image;
use crate::test_support::{
    BitWriter, GenericRegionEncoder, decode_page, dump_stream, encode_generic_region,
    encode_refinement_region, generic_region_data, nominal_at, page_info, pixel, region_info,
    segment, test_image, to_pbm,
};

/// A blank page to work out the expected pixels on.
struct Page {
    image: Image,
}

impl Page {
    fn new(w: u32, h: u32) -> Self {
        Self {
            image: Image::new(w as i32, h as i32),
        }
    }

    /// Draws `src` at (`x`, `y`) with a function of the source and the
    /// destination pixel.
    fn draw(&mut self, src: &Image, x: i32, y: i32, op: impl Fn(u32, u32) -> u32) {
        for sy in 0..src.height() {
            for sx in 0..src.width() {
                let (dx, dy) = (x + sx, y + sy);
                if dx < 0 || dy < 0 || dx >= self.image.width() || dy >= self.image.height() {
                    continue;
                }
                let v = op(pixel(src, sx, sy), pixel(&self.image, dx, dy));
                let line = self.image.get_line(dy);
                self.image.set_pixel(dx, line, v as i32);
            }
        }
    }
}

/// Decodes the stream and checks the page against the expected one.
#[track_caller]
fn check(name: &str, src: &[u8], expected: &Image) {
    dump_stream(name, src);
    let (w, h) = (expected.width() as u32, expected.height() as u32);
    let page = decode_page(src, &[], w, h).unwrap_or_else(|| panic!("{name} does not decode"));
    if let Some(dir) = std::env::var_os("JBIG2_DUMP_DIR") {
        let path = std::path::Path::new(&dir).join(format!("{name}.pbm"));
        std::fs::write(path, to_pbm(&page)).expect("dump directory must be writable");
    }
    for y in 0..expected.height() {
        for x in 0..expected.width() {
            assert_eq!(
                pixel(&page, x, y),
                pixel(expected, x, y),
                "{name} at {x} {y}"
            );
        }
    }
}

#[test]
fn generic_regions() {
    let custom_at: [i8; 8] = [-5, 0, 4, -1, -7, -3, 6, -2];
    for template in 0..4u8 {
        for (a, at) in [nominal_at(template), custom_at].iter().enumerate() {
            for tpgdon in [false, true] {
                let mut image = test_image(70, 45, u64::from(template));
                if tpgdon {
                    image.copy_line(image.get_line(10), image.get_line(9));
                    image.copy_line(image.get_line(11), image.get_line(9));
                }
                let mut src = segment(0, 48, &[], 1, &page_info(80, 50));
                src.extend(segment(
                    1,
                    38,
                    &[],
                    1,
                    &generic_region_data(&image, (3, 2), 0, template, at, tpgdon),
                ));
                let mut page = Page::new(80, 50);
                page.draw(&image, 3, 2, |s, d| s | d);
                check(
                    &format!("generic_t{template}_at{a}_tp{}", u8::from(tpgdon)),
                    &src,
                    &page.image,
                );
            }
        }
    }
}

#[test]
fn generic_region_mmr() {
    // Four rows of ten pixels, coded by hand with the two-dimensional codes
    // of T.6: an empty row (V0), a row with a black run of 4 at 3
    // (horizontal mode: white 3, black 4; then V0), the same row again
    // (three times V0), and a black run of 6 at 2 (VL1, VR1, V0). Then the
    // end of facsimile block.
    let mut bits = BitWriter::default();
    bits.put(0b1, 1);
    bits.put(0b001, 3);
    bits.put(0b1000, 4);
    bits.put(0b011, 3);
    bits.put(0b1, 1);
    bits.put(0b111, 3);
    bits.put(0b010, 3);
    bits.put(0b011, 3);
    bits.put(0b1, 1);
    bits.put(0b0000_0000_0001, 12);
    bits.put(0b0000_0000_0001, 12);
    let mut data = region_info(10, 4, 1, 1, 0);
    data.push(0x01);
    data.extend(bits.finish());
    let mut src = segment(0, 48, &[], 1, &page_info(12, 6));
    src.extend(segment(1, 38, &[], 1, &data));

    let mut page = Page::new(12, 6);
    let mut image = Image::new(10, 4);
    for (y, from, to) in [(1, 3, 7), (2, 3, 7), (3, 2, 8)] {
        let line = image.get_line(y);
        for x in from..to {
            image.set_pixel(x, line, 1);
        }
    }
    page.draw(&image, 1, 1, |s, d| s | d);
    check("generic_mmr", &src, &page.image);
}

/// The data of a generic refinement region segment (7.4.7).
fn refinement_region_data(
    image: &Image,
    reference: &Image,
    (x, y): (u32, u32),
    combination: u8,
    template: bool,
    at: &[i8; 4],
    tpgron: bool,
) -> Vec<u8> {
    let mut out = region_info(
        image.width() as u32,
        image.height() as u32,
        x,
        y,
        combination,
    );
    out.push(u8::from(template) | (u8::from(tpgron) << 1));
    if !template {
        out.extend(at.iter().map(|&v| v as u8));
    }
    out.extend(encode_refinement_region(
        image,
        reference,
        (0, 0),
        template,
        at,
        tpgron,
    ));
    out
}

/// `reference` with some pixels changed in its left half.
fn refine(reference: &Image, seed: u64) -> Image {
    let noise = test_image(reference.width(), reference.height(), seed);
    let mut image = reference.clone();
    for y in 0..image.height() {
        let line = image.get_line(y);
        for x in 0..image.width() / 2 {
            if (x + y) % 5 == 0 {
                image.set_pixel(x, line, pixel(&noise, x, y) as i32);
            }
        }
    }
    image
}

#[test]
fn generic_refinement_regions() {
    for (template, at) in [
        (false, [-1i8, -1, -1, -1]),
        (false, [-2, -1, 1, 1]),
        (true, [-1, -1, -1, -1]),
    ] {
        for tpgron in [false, true] {
            let name = format!(
                "refinement_t{}_at{}_tp{}",
                u8::from(template),
                at[0].unsigned_abs(),
                u8::from(tpgron)
            );
            // A solid block, so that typical prediction has something to do.
            let mut base = test_image(64, 40, 3);
            for y in 20..40 {
                let line = base.get_line(y);
                for x in 30..64 {
                    base.set_pixel(x, line, 1);
                }
            }
            let refined = refine(&base, 4);

            // The page itself is refined: a generic region puts the
            // reference on it, and the refinement replaces it.
            let mut src = segment(0, 48, &[], 1, &page_info(64, 40));
            src.extend(segment(
                1,
                38,
                &[],
                1,
                &generic_region_data(&base, (0, 0), 0, 0, &nominal_at(0), false),
            ));
            src.extend(segment(
                2,
                42,
                &[],
                1,
                &refinement_region_data(&refined, &base, (0, 0), 4, template, &at, tpgron),
            ));
            check(&format!("{name}_page"), &src, &refined);

            // An intermediate generic region is refined: only the
            // refinement is drawn, with XOR on what is there.
            let other = test_image(70, 45, 8);
            let mut src = segment(0, 48, &[], 1, &page_info(70, 45));
            src.extend(segment(
                1,
                38,
                &[],
                1,
                &generic_region_data(&other, (0, 0), 0, 0, &nominal_at(0), false),
            ));
            src.extend(segment(
                2,
                36,
                &[],
                1,
                &generic_region_data(&base, (0, 0), 0, 0, &nominal_at(0), false),
            ));
            src.extend(segment(
                3,
                42,
                &[2],
                1,
                &refinement_region_data(&refined, &base, (5, 3), 2, template, &at, tpgron),
            ));
            let mut page = Page::new(70, 45);
            page.draw(&other, 0, 0, |s, d| s | d);
            page.draw(&refined, 5, 3, |s, d| s ^ d);
            check(&format!("{name}_intermediate"), &src, &page.image);
        }
    }
}

/// The halftone regions of the test: a pattern dictionary of eight 4 by 4
/// patterns and a region that uses it.
struct Halftone {
    template: u8,
    enable_skip: bool,
    hgw: u32,
    hgh: u32,
    hgx: i32,
    hgy: i32,
    hrx: u16,
    hry: u16,
}

const HBW: i32 = 60;
const HBH: i32 = 40;
const HDPW: i32 = 4;
const HDPH: i32 = 4;
const PATTERNS: u32 = 8;

impl Halftone {
    /// Where the pattern of cell (`mg`, `ng`) goes (6.6.5.2).
    fn position(&self, mg: u32, ng: u32) -> (i32, i32) {
        let (mg, ng) = (i64::from(mg), i64::from(ng));
        let x = (i64::from(self.hgx) + mg * i64::from(self.hry) + ng * i64::from(self.hrx)) >> 8;
        let y = (i64::from(self.hgy) + mg * i64::from(self.hrx) - ng * i64::from(self.hry)) >> 8;
        (x as i32, y as i32)
    }

    /// Whether the pattern of the cell would lie outside the region.
    fn skipped(&self, mg: u32, ng: u32) -> bool {
        let (x, y) = self.position(mg, ng);
        self.enable_skip && (x + HDPW <= 0 || x >= HBW || y + HDPH <= 0 || y >= HBH)
    }

    fn gray(&self, mg: u32, ng: u32) -> u32 {
        if self.skipped(mg, ng) {
            0
        } else {
            (mg * 3 + ng) % PATTERNS
        }
    }

    /// Pattern `k`: the first `2 * k` pixels of a dither order are set.
    fn pattern(k: u32) -> Image {
        const ORDER: [i32; 16] = [0, 10, 2, 8, 5, 15, 7, 13, 1, 11, 3, 9, 4, 14, 6, 12];
        let mut image = Image::new(HDPW, HDPH);
        for &p in &ORDER[..2 * k as usize] {
            let line = image.get_line(p / 4);
            image.set_pixel(p % 4, line, 1);
        }
        image
    }

    fn stream(&self) -> Vec<u8> {
        // The pattern dictionary (7.4.4): the patterns side by side in one
        // generic region whose first adaptive pixel is a pattern's width to
        // the left.
        let mut collective = Image::new(HDPW * PATTERNS as i32, HDPH);
        for k in 0..PATTERNS {
            Halftone::pattern(k).compose_to(
                &mut collective,
                i64::from(k as i32 * HDPW),
                0,
                crate::image::ComposeOp::Replace,
            );
        }
        let at: [i8; 8] = [-(HDPW as i8), 0, -3, -1, 2, -2, -2, -2];
        let mut dict = vec![self.template << 1, HDPW as u8, HDPH as u8];
        dict.extend((PATTERNS - 1).to_be_bytes());
        dict.extend(encode_generic_region(
            &collective,
            self.template,
            &at,
            false,
        ));

        // The halftone region (7.4.5): the bit planes of the gray values,
        // Gray coded, the most significant first, through one coder.
        let mut region = region_info(HBW as u32, HBH as u32, 2, 1, 0);
        region.push((self.template << 1) | (u8::from(self.enable_skip) << 3));
        region.extend(self.hgw.to_be_bytes());
        region.extend(self.hgh.to_be_bytes());
        region.extend(self.hgx.to_be_bytes());
        region.extend(self.hgy.to_be_bytes());
        region.extend(self.hrx.to_be_bytes());
        region.extend(self.hry.to_be_bytes());
        let mut skip = Image::new(self.hgw as i32, self.hgh as i32);
        for mg in 0..self.hgh {
            let line = skip.get_line(mg as i32);
            for ng in 0..self.hgw {
                skip.set_pixel(ng as i32, line, i32::from(self.skipped(mg, ng)));
            }
        }
        let at: [i8; 8] = [
            if self.template <= 1 { 3 } else { 2 },
            -1,
            -3,
            -1,
            2,
            -2,
            -2,
            -2,
        ];
        let mut encoder = GenericRegionEncoder::new();
        for plane in (0..3).rev() {
            let mut image = Image::new(self.hgw as i32, self.hgh as i32);
            for mg in 0..self.hgh {
                let line = image.get_line(mg as i32);
                for ng in 0..self.hgw {
                    let gray = self.gray(mg, ng);
                    let bit = ((gray >> plane) ^ (gray >> (plane + 1))) & 1;
                    image.set_pixel(ng as i32, line, bit as i32);
                }
            }
            let skip = self.enable_skip.then_some(&skip);
            encoder.encode(&image, self.template, &at, false, skip);
        }
        region.extend(encoder.finish());

        let mut src = segment(0, 48, &[], 1, &page_info(64, 44));
        src.extend(segment(1, 16, &[], 1, &dict));
        src.extend(segment(2, 23, &[1], 1, &region));
        src
    }

    fn expected(&self) -> Image {
        let mut region = Page::new(HBW as u32, HBH as u32);
        for mg in 0..self.hgh {
            for ng in 0..self.hgw {
                let (x, y) = self.position(mg, ng);
                region.draw(&Halftone::pattern(self.gray(mg, ng)), x, y, |s, d| s | d);
            }
        }
        let mut page = Page::new(64, 44);
        page.draw(&region.image, 2, 1, |s, d| s | d);
        page.image
    }
}

#[test]
fn halftone_regions() {
    for template in 0..4u8 {
        // A grid that lies square on the region, and one that is turned and
        // reaches beyond it, with and without skipping what lies outside.
        let square = Halftone {
            template,
            enable_skip: false,
            hgw: 15,
            hgh: 10,
            hgx: 0,
            hgy: 0,
            hrx: 4 * 256,
            hry: 0,
        };
        check(
            &format!("halftone_t{template}_square"),
            &square.stream(),
            &square.expected(),
        );
        for enable_skip in [false, true] {
            let turned = Halftone {
                template,
                enable_skip,
                hgw: 17,
                hgh: 14,
                hgx: -1500,
                hgy: 900,
                hrx: 4 * 256 + 60,
                hry: 300,
            };
            check(
                &format!("halftone_t{template}_turned_skip{}", u8::from(enable_skip)),
                &turned.stream(),
                &turned.expected(),
            );
        }
    }
}

#[test]
fn huffman_symbol_dictionary_and_text_region() {
    use crate::huffman_table::HuffmanTable;
    use crate::test_support::huffman_put;

    let symbols = [
        test_image(4, 5, 1),
        test_image(6, 5, 2),
        test_image(7, 8, 3),
    ];
    let table = HuffmanTable::new_standard;

    // The symbol dictionary (7.4.2) with Huffman coding and the standard
    // tables: two height classes, of the symbols 0 and 1 and of the symbol
    // 2, each with its symbols side by side in a bitmap that is not
    // compressed.
    let mut bits = BitWriter::default();
    for (class, dh) in [(&symbols[..2], 5), (&symbols[2..], 3)] {
        huffman_put(&mut bits, &table(4), Some(dh));
        let mut width = 0;
        for symbol in class {
            huffman_put(&mut bits, &table(2), Some(symbol.width() - width));
            width = symbol.width();
        }
        huffman_put(&mut bits, &table(2), None);
        huffman_put(&mut bits, &table(1), Some(0));
        let total_width: i32 = class.iter().map(Image::width).sum();
        let mut collective = Page::new(total_width as u32, class[0].height() as u32);
        let mut x = 0;
        for symbol in class {
            collective.draw(symbol, x, 0, |s, _| s);
            x += symbol.width();
        }
        for y in 0..collective.image.height() {
            let row = collective.image.line_span(collective.image.get_line(y));
            bits.extend(&row[..(total_width as usize).div_ceil(8)]);
        }
    }
    // The export flags: no symbol that is not exported, then three that are.
    huffman_put(&mut bits, &table(1), Some(0));
    huffman_put(&mut bits, &table(1), Some(3));
    let mut dict = vec![0x00, 0x01];
    dict.extend(3u32.to_be_bytes());
    dict.extend(3u32.to_be_bytes());
    dict.extend(bits.finish());

    // The text region (7.4.3): two strips, the reference corner top left.
    // (strip, the symbol, the distance from the symbol before or from the
    // first symbol of the strip before)
    let strips: [(i32, &[(usize, i32)]); 2] =
        [(0, &[(0, 2), (2, 2), (1, 2)]), (12, &[(1, 3), (1, 3)])];
    let mut region = region_info(30, 24, 1, 1, 0);
    region.extend([0x00, 0x11, 0x00, 0x00]);
    region.extend(5u32.to_be_bytes());
    let mut bits = BitWriter::default();
    // The symbol ID code lengths: the run codes 1 and 2 get a code of one
    // bit each, and say that the symbols have codes of 1, 2 and 2 bits.
    for run_code in 0..35 {
        bits.put(u32::from(run_code == 1 || run_code == 2), 4);
    }
    bits.put(0b011, 3);
    bits.align();
    let symbol_codes = HuffmanTable::new_from_prefix_lengths(&[1, 2, 2]);
    let mut expected = Page::new(30, 24);
    // STRIPT starts at minus the first value, and the smallest is 1.
    huffman_put(&mut bits, &table(11), Some(1));
    let mut stript = -1;
    let mut firsts = 0;
    for (t, instances) in strips {
        huffman_put(&mut bits, &table(11), Some(t - stript));
        stript = t;
        let mut curs = 0;
        for (n, &(id, distance)) in instances.iter().enumerate() {
            if n == 0 {
                huffman_put(&mut bits, &table(6), Some(distance));
                firsts += distance;
                curs = firsts;
            } else {
                huffman_put(&mut bits, &table(8), Some(distance));
                curs += distance;
            }
            huffman_put(&mut bits, &symbol_codes, Some(id as i32));
            expected.draw(&symbols[id], curs, t, |s, d| s | d);
            curs += symbols[id].width() - 1;
        }
        huffman_put(&mut bits, &table(8), None);
    }
    region.extend(bits.finish());

    let mut src = segment(0, 48, &[], 1, &page_info(34, 28));
    src.extend(segment(1, 0, &[], 1, &dict));
    src.extend(segment(2, 6, &[1], 1, &region));
    let mut page = Page::new(34, 28);
    page.draw(&expected.image, 1, 1, |s, d| s | d);
    check("huffman_text", &src, &page.image);
}
