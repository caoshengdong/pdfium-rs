// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! The AGG device against the original.
//!
//! `tests/data/agg_device/cases.txt` holds the cases that
//! `tests/data/agg_device/ref/gen_cases.py` writes (and describes): each is
//! a device over a fresh bitmap and the calls made on it.
//! `tests/data/agg_device/expected.bin` holds, for every case, what PDFium's
//! own `CFX_AggDeviceDriver` returned from the calls and the bytes of the
//! bitmap after them: the output of `tests/data/agg_device/ref/driver.cpp`
//! (which says what a record is), built from the original C++ by
//! `tests/data/agg_device/ref/build.sh`. `cases_transform.txt` and
//! `expected_transform.bin` are the same for the images that the device
//! gives to `CFX_ImageTransformer`. To make the data again:
//!
//! ```sh
//! cd crates/fxge/tests/data/agg_device
//! python3 ref/gen_cases.py cases.txt cases_transform.txt
//! sh ref/build.sh <pdfium-src> <out-dir>
//! <out-dir>/driver cases.txt expected.bin
//! <out-dir>/driver cases_transform.txt expected_transform.bin
//! ```
//!
//! Here every case is run through the port, and everything the calls return
//! and every byte of the bitmap, the unused ones at the end of each row
//! included, have to be those of the original.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use fxcrt::{Matrix, PointF, Rect};
use fxge::agg_driver::AggDeviceDriver;
use fxge::device::{DeviceType, DriverResult, RenderDeviceDriver};
use fxge::dib::{BitmapRef, BlendMode, DIBitmap, DibFormat, DibSource, ResampleOptions};
use fxge::fill_render_options::{FillRenderOptions, FillType};
use fxge::graphstate::{GraphStateData, LineCap, LineJoin};
use fxge::path::{Path, PathPointType};
use fxge::pause::PauseIndicator;

const CASES: &str = include_str!("data/agg_device/cases.txt");
const EXPECTED: &[u8] = include_bytes!("data/agg_device/expected.bin");
const CASES_TRANSFORM: &str = include_str!("data/agg_device/cases_transform.txt");
const EXPECTED_TRANSFORM: &[u8] = include_bytes!("data/agg_device/expected_transform.bin");

/// xorshift32, and the bytes that the driver makes from it.
struct Rng {
    state: u32,
}

impl Rng {
    fn next(&mut self) -> u32 {
        self.state ^= self.state << 13;
        self.state ^= self.state >> 17;
        self.state ^= self.state << 5;
        self.state
    }

    fn byte(&mut self) -> u8 {
        const EDGE: [u8; 6] = [0, 1, 127, 128, 254, 255];
        let r = self.next();
        if r & 3 == 0 {
            return EDGE[((r >> 8) % 6) as usize];
        }
        (r >> 16) as u8
    }
}

fn source_kind(name: &str) -> (DibFormat, bool) {
    match name {
        "mask1" => (DibFormat::Mask1bpp, false),
        "rgb1" => (DibFormat::Rgb1bpp, false),
        "rgb1p" => (DibFormat::Rgb1bpp, true),
        "mask8" => (DibFormat::Mask8bpp, false),
        "rgb8" => (DibFormat::Rgb8bpp, false),
        "rgb8p" => (DibFormat::Rgb8bpp, true),
        "bgr" => (DibFormat::Bgr, false),
        "bgrx" => (DibFormat::Bgrx, false),
        "bgra" => (DibFormat::Bgra, false),
        _ => panic!("unknown format {name}"),
    }
}

fn hex(text: &str) -> u32 {
    u32::from_str_radix(text, 16).unwrap_or_else(|_| panic!("bad hex number {text}"))
}

fn int(text: &str) -> i32 {
    text.parse().unwrap_or_else(|_| panic!("bad number {text}"))
}

/// A float is written as the eight hex digits of its bits.
fn float(text: &str) -> f32 {
    f32::from_bits(hex(text))
}

/// A bitmap with the bytes of the generator:
/// `<kind>:<width>:<height>:<seed>`.
fn make_source(spec: &str) -> DIBitmap {
    let parts: Vec<&str> = spec.split(':').collect();
    assert_eq!(parts.len(), 4, "bad bitmap {spec}");
    let (format, has_palette) = source_kind(parts[0]);
    let width = int(parts[1]);
    let height = int(parts[2]);
    let mut bitmap = DIBitmap::new();
    assert!(bitmap.create(width, height, format));
    let mut rng = Rng {
        state: hex(parts[3]),
    };
    if has_palette {
        let count = if format.bpp() == 1 { 2 } else { 256 };
        let palette: Vec<u32> = (0..count)
            .map(|_| 0xff000000 | (rng.next() & 0xffffff))
            .collect();
        bitmap.set_palette(&palette);
    }
    for byte in bitmap.writable_buffer() {
        *byte = rng.byte();
    }
    if format == DibFormat::Bgra {
        for row in 0..height {
            let scanline = bitmap.writable_scanline(row);
            for col in 0..width as usize {
                if rng.next() & 3 == 0 {
                    scanline[col * 4 + 3] = 0;
                }
            }
        }
    }
    bitmap
}

/// What a bitmap is filled with at first: `c<argb>` is `clear(argb)`,
/// `r<seed>` the bytes of the generator.
fn init_bitmap(bitmap: &mut DIBitmap, init: &str) {
    let (kind, value) = init.split_at(1);
    match kind {
        "c" => bitmap.clear(hex(value)),
        "r" => {
            let mut rng = Rng { state: hex(value) };
            for byte in bitmap.writable_buffer() {
                *byte = rng.byte();
            }
        }
        _ => panic!("bad init {init}"),
    }
}

/// `-` is an empty path, `@<name>` the path of that name in `paths`.
/// Otherwise points, with `;` between them, each `<type>:<x>:<y>`: the type
/// is m, l or b (move, line, bezier), a capital letter where the point
/// closes its figure.
fn make_path(spec: &str, paths: &HashMap<&str, &str>) -> Path {
    let mut path = Path::new();
    if spec == "-" {
        return path;
    }
    if let Some(name) = spec.strip_prefix('@') {
        let spec = paths
            .get(name)
            .unwrap_or_else(|| panic!("unknown path {spec}"));
        return make_path(spec, paths);
    }
    for point in spec.split(';') {
        let parts: Vec<&str> = point.split(':').collect();
        assert_eq!(parts.len(), 3, "bad point {point}");
        let type_ = match parts[0].to_ascii_lowercase().as_str() {
            "m" => PathPointType::Move,
            "l" => PathPointType::Line,
            "b" => PathPointType::Bezier,
            _ => panic!("bad point {point}"),
        };
        path.append_point(PointF::new(float(parts[1]), float(parts[2])), type_);
        if parts[0].chars().all(|c| c.is_ascii_uppercase()) {
            path.points_mut().last_mut().unwrap().close_figure = true;
        }
    }
    path
}

fn make_matrix(spec: &str) -> Option<Matrix> {
    if spec == "-" {
        return None;
    }
    let parts: Vec<f32> = spec.split(',').map(float).collect();
    assert_eq!(parts.len(), 6, "bad matrix {spec}");
    Some(Matrix::new(
        parts[0], parts[1], parts[2], parts[3], parts[4], parts[5],
    ))
}

fn make_graph_state(spec: &str) -> Option<GraphStateData> {
    if spec == "-" {
        return None;
    }
    let parts: Vec<&str> = spec.split(',').collect();
    assert_eq!(parts.len(), 6, "bad graph state {spec}");
    let mut graph_state = GraphStateData::new();
    graph_state.set_line_cap(match int(parts[0]) {
        0 => LineCap::Butt,
        1 => LineCap::Round,
        2 => LineCap::Square,
        _ => panic!("bad line cap in {spec}"),
    });
    graph_state.set_line_join(match int(parts[1]) {
        0 => LineJoin::Miter,
        1 => LineJoin::Round,
        2 => LineJoin::Bevel,
        _ => panic!("bad line join in {spec}"),
    });
    graph_state.set_miter_limit(float(parts[2]));
    graph_state.set_line_width(float(parts[3]));
    graph_state.set_dash_phase(float(parts[4]));
    let dashes = if parts[5] == "-" {
        Vec::new()
    } else {
        parts[5].split(':').map(float).collect()
    };
    graph_state.set_dash_array(dashes);
    Some(graph_state)
}

fn make_fill_options(type_: &str, flags: i32) -> FillRenderOptions {
    let mut options = FillRenderOptions::new(match type_ {
        "n" => FillType::NoFill,
        "e" => FillType::EvenOdd,
        "w" => FillType::Winding,
        _ => panic!("bad fill type {type_}"),
    });
    options.aliased_path = flags & 1 != 0;
    options.full_cover = flags & 2 != 0;
    options.zero_area = flags & 4 != 0;
    options.stroke_text_mode = flags & 8 != 0;
    options.adjust_stroke = flags & 16 != 0;
    options.rect_aa = flags & 32 != 0;
    options.stroke = flags & 64 != 0;
    options.text_mode = flags & 128 != 0;
    options
}

fn make_resample_options(opts: i32) -> ResampleOptions {
    let mut options = ResampleOptions::new();
    options.interpolate_bilinear = opts & 1 != 0;
    options.halftone = opts & 2 != 0;
    options.no_smoothing = opts & 4 != 0;
    options.lossy = opts & 8 != 0;
    options
}

fn make_blend(text: &str) -> BlendMode {
    BlendMode::ALL[int(text) as usize]
}

fn put32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn put_rect(out: &mut Vec<u8>, rect: &Rect) {
    put32(out, rect.left as u32);
    put32(out, rect.top as u32);
    put32(out, rect.right as u32);
    put32(out, rect.bottom as u32);
}

/// Says to pause every time it is asked.
struct AlwaysPause;

impl PauseIndicator for AlwaysPause {
    fn need_to_pause_now(&mut self) -> bool {
        true
    }
}

/// Runs the case of `lines` (its `dev` line and its calls) and returns what
/// it gave, as the driver writes it.
fn run_case(lines: &[&str], paths: &HashMap<&str, &str>) -> Vec<u8> {
    let mut out = Vec::new();
    let dev: Vec<&str> = lines[0].split_whitespace().collect();
    assert_eq!(dev[0], "dev");
    let (format, _) = source_kind(dev[1]);
    let width = int(dev[2]);
    let height = int(dev[3]);
    let rgb_byte_order = int(dev[4]) != 0;
    let mut device_bitmap = DIBitmap::new();
    assert!(device_bitmap.create(width, height, format));
    init_bitmap(&mut device_bitmap, dev[5]);
    let bitmap: BitmapRef = Rc::new(RefCell::new(device_bitmap));
    let mut backdrop: Option<BitmapRef> = None;
    let driver_backdrop = match dev[6] {
        "self" => Some(Rc::clone(&bitmap)),
        "-" => None,
        init => {
            let mut backdrop_bitmap = DIBitmap::new();
            assert!(backdrop_bitmap.create(width, height, format));
            init_bitmap(&mut backdrop_bitmap, init);
            let backdrop_bitmap = Rc::new(RefCell::new(backdrop_bitmap));
            backdrop = Some(Rc::clone(&backdrop_bitmap));
            Some(backdrop_bitmap)
        }
    };
    let mut driver = AggDeviceDriver::new(Rc::clone(&bitmap), rgb_byte_order, driver_backdrop);

    for line in &lines[1..] {
        let args: Vec<&str> = line.split_whitespace().collect();
        match args[0] {
            "save" => driver.save_state(),
            "restore" => driver.restore_state(int(args[1]) != 0),
            "clipfill" => {
                let path = make_path(args[1], paths);
                let matrix = make_matrix(args[2]);
                let options = make_fill_options(args[3], int(args[4]));
                out.push(u8::from(driver.set_clip_path_fill(
                    &path,
                    matrix.as_ref(),
                    &options,
                )));
            }
            "clipstroke" => {
                let path = make_path(args[1], paths);
                let matrix = make_matrix(args[2]);
                let graph_state = make_graph_state(args[3]);
                out.push(u8::from(driver.set_clip_path_stroke(
                    &path,
                    matrix.as_ref(),
                    graph_state.as_ref(),
                )));
            }
            "draw" => {
                let path = make_path(args[1], paths);
                let matrix = make_matrix(args[2]);
                let graph_state = make_graph_state(args[3]);
                let options = make_fill_options(args[7], int(args[8]));
                out.push(u8::from(driver.draw_path(
                    &path,
                    matrix.as_ref(),
                    graph_state.as_ref(),
                    hex(args[4]),
                    hex(args[5]),
                    int(args[6]) != 0,
                    &options,
                )));
            }
            "fillrect" => {
                let rect = Rect::new(int(args[1]), int(args[2]), int(args[3]), int(args[4]));
                out.push(u8::from(driver.fill_rect(&rect, hex(args[5]))));
            }
            "getdibits" => {
                let mut dest = make_source(args[1]);
                out.push(u8::from(driver.get_dibits(
                    &mut dest,
                    int(args[2]),
                    int(args[3]),
                )));
                out.extend_from_slice(dest.buffer());
            }
            "setdibits" => {
                let source = make_source(args[1]);
                let src_rect = Rect::new(int(args[3]), int(args[4]), int(args[5]), int(args[6]));
                out.push(u8::from(driver.set_dibits(
                    &source,
                    hex(args[2]),
                    &src_rect,
                    int(args[7]),
                    int(args[8]),
                    make_blend(args[9]),
                )));
            }
            "stretch" => {
                let source = make_source(args[1]);
                let clip = Rect::new(int(args[7]), int(args[8]), int(args[9]), int(args[10]));
                out.push(u8::from(driver.stretch_dibits(
                    &source,
                    hex(args[2]),
                    int(args[3]),
                    int(args[4]),
                    int(args[5]),
                    int(args[6]),
                    Some(&clip),
                    &make_resample_options(int(args[11])),
                    make_blend(args[12]),
                )));
            }
            "start" => {
                let source: DibSource = Rc::new(make_source(args[1]));
                let matrix = make_matrix(args[4]).expect("an image wants a matrix");
                let mut result = driver.start_dibits(
                    source,
                    float(args[2]),
                    hex(args[3]),
                    &matrix,
                    &make_resample_options(int(args[5])),
                    make_blend(args[6]),
                );
                out.push(match result.result {
                    DriverResult::Failure => 0,
                    DriverResult::Success => 1,
                });
                out.push(u8::from(result.continuation.is_some()));
                let mut paused = 0u32;
                if let Some(continuation) = result.continuation.as_deref_mut() {
                    let mut indicator = AlwaysPause;
                    loop {
                        let pause: Option<&mut dyn PauseIndicator> = if int(args[7]) != 0 {
                            Some(&mut indicator)
                        } else {
                            None
                        };
                        if !driver.continue_dibits(continuation, pause) {
                            break;
                        }
                        paused += 1;
                        assert!(paused <= 1_000_000, "continue_dibits does not end");
                    }
                }
                put32(&mut out, paused);
            }
            "mulalpha" => out.push(u8::from(driver.multiply_alpha(float(args[1])))),
            "mulmask" => {
                let mask = make_source(args[1]);
                out.push(u8::from(driver.multiply_alpha_mask(&mask)));
            }
            "clear" => driver.clear(hex(args[1])),
            "clipbox" => put_rect(&mut out, &driver.get_clip_box()),
            "caps" => {
                out.push(match driver.get_device_type() {
                    DeviceType::Display => 0,
                });
                out.push(u8::from(driver.render_cap_get_bits()));
                out.push(u8::from(driver.render_cap_alpha_image()));
                out.push(u8::from(driver.render_cap_blend_mode()));
                out.push(u8::from(driver.render_cap_soft_clip()));
                out.push(u8::from(driver.render_cap_alpha_output()));
                out.push(u8::from(driver.render_cap_byte_mask_output()));
                put32(&mut out, driver.get_pixel_width() as u32);
                put32(&mut out, driver.get_pixel_height() as u32);
                put32(&mut out, driver.get_bits_per_pixel() as u32);
                put32(&mut out, driver.get_driver_type() as u32);
                out.push(u8::from(driver.get_back_drop().is_some()));
            }
            other => panic!("unknown call {other}"),
        }
    }

    out.extend_from_slice(bitmap.borrow().buffer());
    if let Some(backdrop) = &backdrop {
        out.extend_from_slice(backdrop.borrow().buffer());
    }
    put_rect(&mut out, &driver.get_clip_box());
    out
}

/// The cases of a file, the name of each and its lines, and the paths that
/// the head of the file lists, by name.
#[allow(clippy::type_complexity)]
fn parse_cases(text: &str) -> (Vec<(&str, Vec<&str>)>, HashMap<&str, &str>) {
    let mut cases = Vec::new();
    let mut paths = HashMap::new();
    let mut name = "";
    let mut lines = Vec::new();
    for line in text.lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(path) = line.strip_prefix("path ") {
            let (path_name, spec) = path.split_once(' ').expect("bad path line");
            paths.insert(path_name, spec);
        } else if let Some(case_name) = line.strip_prefix("case ") {
            name = case_name;
            lines.clear();
        } else if line == "end" {
            cases.push((name, std::mem::take(&mut lines)));
        } else {
            lines.push(line);
        }
    }
    (cases, paths)
}

/// Runs the cases of `text` and compares what they give with `expected`.
/// Returns how many cases were compared and how many the original traps in.
fn check(text: &str, expected: &[u8]) -> (usize, usize) {
    let (cases, paths) = parse_cases(text);
    let mut pos = 0;
    let mut compared = 0;
    let mut trapped = 0;
    let mut failures = Vec::new();
    for (name, lines) in &cases {
        let status = expected[pos];
        pos += 1;
        if status == 0xff {
            // The original stops in a CHECK here, so there is nothing to
            // compare with. The port has to get through the case all the
            // same, without a panic.
            trapped += 1;
            run_case(lines, &paths);
            continue;
        }
        assert_eq!(status, 0, "bad record for case {name}");
        let len = u32::from_le_bytes(expected[pos..pos + 4].try_into().unwrap()) as usize;
        pos += 4;
        let want = &expected[pos..pos + len];
        pos += len;
        let got = run_case(lines, &paths);
        compared += 1;
        if got != want {
            let at = got
                .iter()
                .zip(want)
                .position(|(a, b)| a != b)
                .unwrap_or(got.len().min(want.len()));
            let differing = got.iter().zip(want).filter(|(a, b)| a != b).count();
            failures.push(format!(
                "{name}: {} bytes for {}, {differing} differ, the first at {at} ({:02x?} for {:02x?})",
                got.len(),
                want.len(),
                got.get(at),
                want.get(at)
            ));
        }
    }
    assert_eq!(
        pos,
        expected.len(),
        "the expected results do not end with the cases"
    );
    assert!(
        failures.is_empty(),
        "{} of {} cases differ from the original:\n{}",
        failures.len(),
        compared,
        failures.join("\n")
    );
    (compared, trapped)
}

#[test]
fn agg_device_matches_the_original() {
    let (compared, trapped) = check(CASES, EXPECTED);
    assert!(compared > 0);
    println!("{compared} cases compared, {trapped} in which the original traps");
}

/// The images that the device gives to `CFX_ImageTransformer`.
#[test]
fn agg_device_transformed_images_match_the_original() {
    let (compared, trapped) = check(CASES_TRANSFORM, EXPECTED_TRANSFORM);
    assert!(compared > 0);
    println!("{compared} cases compared, {trapped} in which the original traps");
}
