// This file is part of pdfium-rs. It is not ported from OpenJPEG; its licence is that of the
// crate.

//! Compares what the decoder makes of a set of files, and of damaged copies of them, with what
//! the C library makes of them: see resources/expected.txt.

use std::fmt::Write;
use std::path::PathBuf;

use openjpeg::{Decoder, Format, Image, Parameters};

fn resource(name: &str) -> PathBuf {
    [env!("CARGO_MANIFEST_DIR"), "tests", "resources", name]
        .iter()
        .collect()
}

/// The generator of random numbers of the program that made expected.txt.
struct Random(u64);

impl Random {
    fn new(seed: u64) -> Random {
        let mut random = Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        random.next();
        random.next();
        random
    }

    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 >> 8
    }
}

/// Damages the data in one of five ways. A seed of zero leaves it as it is.
fn damage(data: &mut Vec<u8>, seed: u64) {
    if seed == 0 {
        return;
    }
    let len = data.len() as u64;
    let header = len.min(300);
    let mut random = Random::new(seed);
    match random.next() % 5 {
        0 => data.truncate((random.next() % len) as usize),
        1 => {
            for _ in 0..1 + random.next() % 8 {
                let at = random.next() % len;
                data[at as usize] = random.next() as u8;
            }
        }
        2 => {
            let start = random.next() % len;
            let end = (start + 1 + random.next() % 64).min(len);
            let value = if random.next().is_multiple_of(2) {
                0
            } else {
                0xff
            };
            data[start as usize..end as usize].fill(value);
        }
        3 => {
            for _ in 0..1 + random.next() % 3 {
                let at = random.next() % header;
                data[at as usize] = random.next() as u8;
            }
        }
        _ => {
            let at = random.next() % header;
            data[at as usize] ^= 1 << (random.next() % 8);
        }
    }
}

/// Decodes the data, or tells which step failed.
fn decode(
    data: Vec<u8>,
    parameters: Parameters,
    strict: Option<bool>,
    area: [i32; 4],
) -> Result<Image, &'static str> {
    let is_jp2 = data.starts_with(b"\0\0\0\x0cjP  \r\n\x87\n");
    let format = if is_jp2 { Format::Jp2 } else { Format::J2k };
    let mut decoder = Decoder::new(data, format, parameters);
    if let Some(strict) = strict {
        decoder.set_strict_mode(strict);
    }
    let mut image = decoder.read_header().ok_or("header")?;
    if !decoder.set_decode_area(&mut image, area) {
        return Err("area");
    }
    if !decoder.decode(&mut image) {
        return Err("decode");
    }
    if !decoder.end_decompress() {
        return Err("end");
    }
    Ok(image)
}

fn describe(image: &Image) -> String {
    let mut text = format!(
        "ok {} {} {} {} cs{} icc{}",
        image.x0,
        image.y0,
        image.x1,
        image.y1,
        image.color_space as i32,
        image.icc_profile.len()
    );
    for comp in &image.comps {
        let samples = comp.data.as_deref().unwrap_or_default();
        assert_eq!(samples.len(), comp.w as usize * comp.h as usize);
        let hash = samples
            .iter()
            .fold(0xcbf2_9ce4_8422_2325u64, |hash, sample| {
                (hash ^ u64::from(*sample as u32)).wrapping_mul(0x0100_0000_01b3)
            });
        let sign = if comp.sgnd { 's' } else { 'u' };
        write!(
            text,
            " [{}x{} d{},{} o{},{} p{}{sign} a{} f{} r{} {hash:016x}]",
            comp.w,
            comp.h,
            comp.dx,
            comp.dy,
            comp.x0,
            comp.y0,
            comp.prec,
            comp.alpha,
            comp.factor,
            comp.resno_decoded
        )
        .unwrap();
    }
    text
}

#[test]
fn decodes_what_the_c_library_decodes() {
    let expected = std::fs::read_to_string(resource("expected.txt")).unwrap();
    let mut count = 0;
    for line in expected.lines().filter(|line| !line.starts_with('#')) {
        let (job, expected) = line.split_once(" => ").unwrap();
        let mut fields = job.split(' ');
        let mut data = std::fs::read(resource(fields.next().unwrap())).unwrap();
        let mut number = || fields.next().unwrap().parse::<u64>().unwrap();
        let reduce = number() as u32;
        let layer = number() as u32;
        let strict = [Some(false), Some(true), None][number() as usize];
        let parameters = Parameters {
            reduce,
            layer,
            ignore_pclr_cmap_cdef: number() != 0,
        };
        let area = [(); 4].map(|()| number() as i32);
        damage(&mut data, number());
        let result = match decode(data, parameters, strict, area) {
            Ok(image) => describe(&image),
            Err(step) => step.to_string(),
        };
        assert_eq!(result, expected, "{job}");
        count += 1;
    }
    assert!(count > 800);
}

/// The C library cannot decode a part of an image with High Throughput code-blocks: it gets
/// zeros. So these are compared with the whole image.
#[test]
fn parts_of_high_throughput_images_are_right() {
    let mut count = 0;
    for entry in std::fs::read_dir(resource("")).unwrap() {
        let path = entry.unwrap().path();
        if !path
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("ht_")
        {
            continue;
        }
        let data = std::fs::read(path).unwrap();
        let whole = decode(data.clone(), Parameters::default(), None, [0; 4]).unwrap();
        let (w, h) = (whole.x1, whole.y1);
        let (x0, y0, x1, y1) = (w / 3, h / 4, w - w / 5, h - h / 6);
        let area = [x0, y0, x1, y1].map(|at| at as i32);
        let part = decode(data, Parameters::default(), None, area).unwrap();
        assert_eq!((part.comps[0].w, part.comps[0].h), (x1 - x0, y1 - y0));
        let whole = whole.comps[0].data.as_deref().unwrap();
        let rows = whole
            .chunks_exact(w as usize)
            .skip(y0 as usize)
            .take((y1 - y0) as usize);
        let expected: Vec<i32> = rows
            .flat_map(|row| &row[x0 as usize..x1 as usize])
            .copied()
            .collect();
        assert_eq!(part.comps[0].data.as_deref().unwrap(), expected);
        count += 1;
    }
    assert!(count >= 10);
}
