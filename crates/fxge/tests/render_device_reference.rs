// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! The render device against the original.
//!
//! `tests/data/render_device/cases.txt` holds the cases that
//! `tests/data/render_device/ref/gen_cases.py` writes (and describes): each
//! is a render device over a fresh bitmap, with the AGG driver under it, and
//! the calls made on it. `tests/data/render_device/expected.bin` holds, for
//! every case, what PDFium's own `CFX_RenderDevice` returned from the calls,
//! the clip box it held after each and the bytes of the bitmap after them:
//! the output of `tests/data/render_device/ref/driver.cpp` (which says what
//! a record is), built from the original C++ by
//! `tests/data/render_device/ref/build.sh`. To make the data again:
//!
//! ```sh
//! cd crates/fxge/tests/data/render_device
//! python3 ref/gen_cases.py cases.txt
//! sh ref/build.sh <pdfium-src> <out-dir>
//! <out-dir>/driver cases.txt expected.bin
//! ```
//!
//! Here every case is run through the port, and everything the calls return
//! and every byte of the bitmap, the unused ones at the end of each row
//! included, have to be those of the original.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use fxcrt::{FloatRect, Matrix, PointF, Rect};
use fxge::agg_driver::AggDeviceDriver;
use fxge::color::{Color, ColorType};
use fxge::device::{
    BorderStyle, Continuation, DeviceType, DriverResult, RenderDevice, RenderDeviceDriver,
    StartResult, StateRestorer,
};
use fxge::dib::{BitmapRef, BlendMode, DIBBase, DIBitmap, DibFormat, DibSource, ResampleOptions};
use fxge::fill_render_options::{FillRenderOptions, FillType};
use fxge::graphstate::{GraphStateData, LineCap, LineJoin};
use fxge::path::{Path, PathPointType};
use fxge::pause::PauseIndicator;

const CASES: &str = include_str!("data/render_device/cases.txt");
const EXPECTED: &[u8] = include_bytes!("data/render_device/expected.bin");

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

/// `-` is no colour (a transparent one). Otherwise `t`, `g,<gray>`,
/// `r,<red>,<green>,<blue>` or `c,<cyan>,<magenta>,<yellow>,<black>`.
fn make_color(spec: &str) -> Color {
    let mut color = Color::default();
    if spec == "-" || spec == "t" {
        return color;
    }
    let parts: Vec<&str> = spec.split(',').collect();
    let (color_type, count) = match parts[0] {
        "g" => (ColorType::Gray, 2),
        "r" => (ColorType::Rgb, 4),
        "c" => (ColorType::Cmyk, 5),
        _ => panic!("bad colour {spec}"),
    };
    assert_eq!(parts.len(), count, "bad colour {spec}");
    color.color_type = color_type;
    color.color1 = float(parts[1]);
    if count >= 4 {
        color.color2 = float(parts[2]);
        color.color3 = float(parts[3]);
    }
    if count == 5 {
        color.color4 = float(parts[4]);
    }
    color
}

/// `l,b,r,t`: a `FloatRect`.
fn make_float_rect(spec: &str) -> FloatRect {
    let parts: Vec<f32> = spec.split(',').map(float).collect();
    assert_eq!(parts.len(), 4, "bad rectangle {spec}");
    FloatRect::new(parts[0], parts[1], parts[2], parts[3])
}

/// What a case gives, which the device under test and the driver under it
/// both write to.
type Out = Rc<RefCell<Vec<u8>>>;

fn put8(out: &Out, v: u8) {
    out.borrow_mut().push(v);
}

fn put_bool(out: &Out, v: bool) {
    put8(out, u8::from(v));
}

fn put_u32(out: &Out, v: u32) {
    put32(&mut out.borrow_mut(), v);
}

fn put_clip(out: &Out, rect: &Rect) {
    put_rect(&mut out.borrow_mut(), rect);
}

/// Of a bitmap its width, height, pitch and bits per pixel, whether it has
/// alpha and whether it is a mask.
fn put_format(out: &Out, bitmap: &DIBitmap) {
    put_u32(out, bitmap.width() as u32);
    put_u32(out, bitmap.height() as u32);
    put_u32(out, bitmap.pitch());
    put_u32(out, bitmap.bpp() as u32);
    put_bool(out, bitmap.is_alpha_format());
    put_bool(out, bitmap.is_mask_format());
}

fn log_path(out: &Out, path: &Path) {
    put_u32(out, path.points().len() as u32);
    for point in path.points() {
        put8(
            out,
            match point.type_ {
                PathPointType::Line => 0,
                PathPointType::Bezier => 1,
                PathPointType::Move => 2,
            },
        );
        put_bool(out, point.close_figure);
        put_u32(out, point.point.x.to_bits());
        put_u32(out, point.point.y.to_bits());
    }
}

fn log_matrix(out: &Out, matrix: Option<&Matrix>) {
    put_bool(out, matrix.is_some());
    if let Some(matrix) = matrix {
        for value in [matrix.a, matrix.b, matrix.c, matrix.d, matrix.e, matrix.f] {
            put_u32(out, value.to_bits());
        }
    }
}

fn log_graph_state(out: &Out, graph_state: Option<&GraphStateData>) {
    put_bool(out, graph_state.is_some());
    if let Some(graph_state) = graph_state {
        put8(out, graph_state.line_cap() as u8);
        put8(out, graph_state.line_join() as u8);
        put_u32(out, graph_state.line_width().to_bits());
        put_u32(out, graph_state.miter_limit().to_bits());
        put_u32(out, graph_state.dash_phase().to_bits());
        put_u32(out, graph_state.dash_array().len() as u32);
        for dash in graph_state.dash_array() {
            put_u32(out, dash.to_bits());
        }
    }
}

fn log_fill_options(out: &Out, options: &FillRenderOptions) {
    put8(out, options.fill_type as u8);
    put8(
        out,
        u8::from(options.aliased_path)
            | u8::from(options.full_cover) << 1
            | u8::from(options.zero_area) << 2
            | u8::from(options.stroke_text_mode) << 3
            | u8::from(options.adjust_stroke) << 4
            | u8::from(options.rect_aa) << 5
            | u8::from(options.stroke) << 6
            | u8::from(options.text_mode) << 7,
    );
}

fn log_resample_options(out: &Out, options: &ResampleOptions) {
    put8(
        out,
        u8::from(options.interpolate_bilinear)
            | u8::from(options.halftone) << 1
            | u8::from(options.no_smoothing) << 2
            | u8::from(options.lossy) << 3,
    );
}

fn log_source(out: &Out, bitmap: &dyn DIBBase) {
    put_u32(out, bitmap.width() as u32);
    put_u32(out, bitmap.height() as u32);
    put_u32(out, bitmap.bpp() as u32);
    put_bool(out, bitmap.is_alpha_format());
    put_bool(out, bitmap.is_mask_format());
}

fn log_blend(out: &Out, blend: BlendMode) {
    let index = BlendMode::ALL
        .iter()
        .position(|mode| *mode == blend)
        .expect("a blend mode");
    put8(out, index as u8);
}

/// What a device is made over when the `dev` line asks for a driver of its
/// own (`RenderDevice::create_with_driver`): the AGG driver, with the
/// answers that `flags` change. See `WrappedDriver` in
/// `tests/data/render_device/ref/driver.cpp` for the flags.
struct WrappedDriver {
    inner: AggDeviceDriver,
    flags: i32,
    out: Out,
}

impl WrappedDriver {
    /// Whether the calls are written to the record.
    fn traces(&self) -> bool {
        self.flags & 256 != 0
    }
}

impl RenderDeviceDriver for WrappedDriver {
    fn get_device_type(&self) -> DeviceType {
        self.inner.get_device_type()
    }

    fn render_cap_get_bits(&self) -> bool {
        self.flags & 1 == 0 && self.inner.render_cap_get_bits()
    }

    fn render_cap_alpha_image(&self) -> bool {
        self.flags & 2 == 0 && self.inner.render_cap_alpha_image()
    }

    fn render_cap_blend_mode(&self) -> bool {
        self.flags & 4 == 0 && self.inner.render_cap_blend_mode()
    }

    fn render_cap_soft_clip(&self) -> bool {
        self.inner.render_cap_soft_clip()
    }

    fn render_cap_alpha_output(&self) -> bool {
        self.flags & 64 == 0 && self.inner.render_cap_alpha_output()
    }

    fn render_cap_byte_mask_output(&self) -> bool {
        self.flags & 128 != 0 || self.inner.render_cap_byte_mask_output()
    }

    fn get_pixel_width(&self) -> i32 {
        self.inner.get_pixel_width()
    }

    fn get_pixel_height(&self) -> i32 {
        self.inner.get_pixel_height()
    }

    fn get_bits_per_pixel(&self) -> i32 {
        self.inner.get_bits_per_pixel()
    }

    fn clear(&mut self, color: u32) {
        if self.traces() {
            put8(&self.out, 0xd0);
            put_u32(&self.out, color);
        }
        self.inner.clear(color);
    }

    fn save_state(&mut self) {
        if self.traces() {
            put8(&self.out, 0xd1);
        }
        self.inner.save_state();
    }

    fn restore_state(&mut self, keep_saved: bool) {
        if self.traces() {
            put8(&self.out, 0xd2);
            put_bool(&self.out, keep_saved);
        }
        self.inner.restore_state(keep_saved);
    }

    fn set_base_clip(&mut self, rect: &Rect) {
        if self.traces() {
            put8(&self.out, 0xd3);
            put_clip(&self.out, rect);
        }
        if self.flags & 512 != 0 {
            let mut path = Path::new();
            path.append_rect(
                rect.left as f32,
                rect.bottom as f32,
                rect.right as f32,
                rect.top as f32,
            );
            self.inner
                .set_clip_path_fill(&path, None, &FillRenderOptions::winding_options());
            return;
        }
        self.inner.set_base_clip(rect);
    }

    fn set_clip_path_fill(
        &mut self,
        path: &Path,
        object2device: Option<&Matrix>,
        fill_options: &FillRenderOptions,
    ) -> bool {
        if self.traces() {
            put8(&self.out, 0xd4);
            log_path(&self.out, path);
            log_matrix(&self.out, object2device);
            log_fill_options(&self.out, fill_options);
        }
        self.inner
            .set_clip_path_fill(path, object2device, fill_options)
    }

    fn set_clip_path_stroke(
        &mut self,
        path: &Path,
        object2device: Option<&Matrix>,
        graph_state: Option<&GraphStateData>,
    ) -> bool {
        if self.traces() {
            put8(&self.out, 0xd5);
            log_path(&self.out, path);
            log_matrix(&self.out, object2device);
            log_graph_state(&self.out, graph_state);
        }
        self.inner
            .set_clip_path_stroke(path, object2device, graph_state)
    }

    fn draw_path(
        &mut self,
        path: &Path,
        object2device: Option<&Matrix>,
        graph_state: Option<&GraphStateData>,
        fill_color: u32,
        stroke_color: u32,
        group_knockout: bool,
        fill_options: &FillRenderOptions,
    ) -> bool {
        if self.traces() {
            put8(&self.out, 0xd6);
            log_path(&self.out, path);
            log_matrix(&self.out, object2device);
            log_graph_state(&self.out, graph_state);
            put_u32(&self.out, fill_color);
            put_u32(&self.out, stroke_color);
            put_bool(&self.out, group_knockout);
            log_fill_options(&self.out, fill_options);
        }
        self.inner.draw_path(
            path,
            object2device,
            graph_state,
            fill_color,
            stroke_color,
            group_knockout,
            fill_options,
        )
    }

    fn fill_rect(&mut self, rect: &Rect, fill_color: u32) -> bool {
        if self.flags & 32 != 0 {
            put8(&self.out, 0xf1);
            put_clip(&self.out, rect);
            put_u32(&self.out, fill_color);
            return false;
        }
        if self.traces() {
            put8(&self.out, 0xd7);
            put_clip(&self.out, rect);
            put_u32(&self.out, fill_color);
        }
        self.inner.fill_rect(rect, fill_color)
    }

    fn draw_cosmetic_line(&mut self, pt_move_to: PointF, pt_line_to: PointF, color: u32) -> bool {
        if self.flags & 16 != 0 {
            put8(&self.out, 0xc1);
            put_u32(&self.out, pt_move_to.x.to_bits());
            put_u32(&self.out, pt_move_to.y.to_bits());
            put_u32(&self.out, pt_line_to.x.to_bits());
            put_u32(&self.out, pt_line_to.y.to_bits());
            put_u32(&self.out, color);
            return true;
        }
        if self.traces() {
            put8(&self.out, 0xdf);
            put_u32(&self.out, pt_move_to.x.to_bits());
            put_u32(&self.out, pt_move_to.y.to_bits());
            put_u32(&self.out, pt_line_to.x.to_bits());
            put_u32(&self.out, pt_line_to.y.to_bits());
            put_u32(&self.out, color);
        }
        self.inner.draw_cosmetic_line(pt_move_to, pt_line_to, color)
    }

    fn get_clip_box(&self) -> Rect {
        self.inner.get_clip_box()
    }

    fn get_dibits(&self, bitmap: &mut DIBitmap, left: i32, top: i32) -> bool {
        if self.traces() {
            put8(&self.out, 0xd8);
            log_source(&self.out, bitmap);
            put_u32(&self.out, left as u32);
            put_u32(&self.out, top as u32);
        }
        self.inner.get_dibits(bitmap, left, top)
    }

    fn get_back_drop(&self) -> Option<BitmapRef> {
        self.inner.get_back_drop()
    }

    fn set_dibits(
        &mut self,
        bitmap: &dyn DIBBase,
        color: u32,
        src_rect: &Rect,
        dest_left: i32,
        dest_top: i32,
        blend_type: BlendMode,
    ) -> bool {
        if self.traces() {
            put8(&self.out, 0xd9);
            log_source(&self.out, bitmap);
            put_u32(&self.out, color);
            put_clip(&self.out, src_rect);
            put_u32(&self.out, dest_left as u32);
            put_u32(&self.out, dest_top as u32);
            log_blend(&self.out, blend_type);
        }
        self.inner
            .set_dibits(bitmap, color, src_rect, dest_left, dest_top, blend_type)
    }

    fn stretch_dibits(
        &mut self,
        bitmap: &dyn DIBBase,
        color: u32,
        dest_left: i32,
        dest_top: i32,
        dest_width: i32,
        dest_height: i32,
        clip_rect: Option<&Rect>,
        options: &ResampleOptions,
        blend_type: BlendMode,
    ) -> bool {
        if self.traces() {
            put8(&self.out, 0xda);
            log_source(&self.out, bitmap);
            put_u32(&self.out, color);
            put_u32(&self.out, dest_left as u32);
            put_u32(&self.out, dest_top as u32);
            put_u32(&self.out, dest_width as u32);
            put_u32(&self.out, dest_height as u32);
            put_bool(&self.out, clip_rect.is_some());
            if let Some(clip_rect) = clip_rect {
                put_clip(&self.out, clip_rect);
            }
            log_resample_options(&self.out, options);
            log_blend(&self.out, blend_type);
        }
        self.inner.stretch_dibits(
            bitmap,
            color,
            dest_left,
            dest_top,
            dest_width,
            dest_height,
            clip_rect,
            options,
            blend_type,
        )
    }

    fn start_dibits(
        &mut self,
        bitmap: DibSource,
        alpha: f32,
        color: u32,
        matrix: &Matrix,
        options: &ResampleOptions,
        blend_type: BlendMode,
    ) -> StartResult {
        if self.traces() {
            put8(&self.out, 0xdb);
            log_source(&self.out, &*bitmap);
            put_u32(&self.out, alpha.to_bits());
            put_u32(&self.out, color);
            log_matrix(&self.out, Some(matrix));
            log_resample_options(&self.out, options);
            log_blend(&self.out, blend_type);
        }
        self.inner
            .start_dibits(bitmap, alpha, color, matrix, options, blend_type)
    }

    fn continue_dibits(
        &mut self,
        continuation: &mut dyn Continuation,
        pause: Option<&mut dyn PauseIndicator>,
    ) -> bool {
        if self.traces() {
            put8(&self.out, 0xdc);
            put_bool(&self.out, pause.is_some());
        }
        self.inner.continue_dibits(continuation, pause)
    }

    fn get_driver_type(&self) -> i32 {
        if self.flags & 8 != 0 {
            0
        } else {
            self.inner.get_driver_type()
        }
    }

    fn multiply_alpha(&mut self, alpha: f32) -> bool {
        if self.traces() {
            put8(&self.out, 0xdd);
            put_u32(&self.out, alpha.to_bits());
        }
        self.inner.multiply_alpha(alpha)
    }

    fn multiply_alpha_mask(&mut self, mask: &DIBitmap) -> bool {
        if self.traces() {
            put8(&self.out, 0xde);
            log_source(&self.out, mask);
        }
        self.inner.multiply_alpha_mask(mask)
    }
}

/// Runs the calls of `lines` from `pos` on, on `device`, until they end or
/// a scope does. Returns whether it was a scope that ended.
fn run_calls(
    device: &mut RenderDevice,
    lines: &[&str],
    pos: &mut usize,
    paths: &HashMap<&str, &str>,
    out: &Out,
) -> bool {
    while *pos < lines.len() {
        let args: Vec<&str> = lines[*pos].split_whitespace().collect();
        *pos += 1;
        match args[0] {
            "save" => device.save_state(),
            "restore" => device.restore_state(int(args[1]) != 0),
            "scope" => {
                let ended = {
                    let mut restorer = StateRestorer::new(device);
                    put_clip(out, restorer.get_clip_box());
                    run_calls(&mut restorer, lines, pos, paths, out)
                };
                if !ended {
                    // The case ended inside the scope: the device has
                    // restored its state, and what follows the calls is
                    // written by the caller.
                    return false;
                }
            }
            "endscope" => return true,
            "knockout" => device.set_group_knockout(int(args[1]) != 0),
            "baseclip" => {
                let rect = Rect::new(int(args[1]), int(args[2]), int(args[3]), int(args[4]));
                device.set_base_clip(&rect);
            }
            "cliprect" => {
                let rect = Rect::new(int(args[1]), int(args[2]), int(args[3]), int(args[4]));
                let ok = device.set_clip_rect(&rect);
                put_bool(out, ok);
            }
            "clipfill" => {
                let path = make_path(args[1], paths);
                let matrix = make_matrix(args[2]);
                let options = make_fill_options(args[3], int(args[4]));
                let ok = device.set_clip_path_fill(&path, matrix.as_ref(), &options);
                put_bool(out, ok);
            }
            "clipstroke" => {
                let path = make_path(args[1], paths);
                let matrix = make_matrix(args[2]);
                let graph_state = make_graph_state(args[3]);
                let ok = device.set_clip_path_stroke(&path, matrix.as_ref(), graph_state.as_ref());
                put_bool(out, ok);
            }
            "draw" => {
                let path = make_path(args[1], paths);
                let matrix = make_matrix(args[2]);
                let graph_state = make_graph_state(args[3]);
                let options = make_fill_options(args[6], int(args[7]));
                let ok = device.draw_path(
                    &path,
                    matrix.as_ref(),
                    graph_state.as_ref(),
                    hex(args[4]),
                    hex(args[5]),
                    &options,
                );
                put_bool(out, ok);
            }
            "fillrect" => {
                let rect = Rect::new(int(args[1]), int(args[2]), int(args[3]), int(args[4]));
                let ok = device.fill_rect(&rect, hex(args[5]));
                put_bool(out, ok);
            }
            "getdibits" => {
                let mut dest = make_source(args[1]);
                let ok = device.get_dibits(&mut dest, int(args[2]), int(args[3]));
                put_bool(out, ok);
                out.borrow_mut().extend_from_slice(dest.buffer());
            }
            "compat" => {
                let mut compatible = DIBitmap::new();
                let ok =
                    device.create_compatible_bitmap(&mut compatible, int(args[1]), int(args[2]));
                put_bool(out, ok);
                if ok {
                    put_format(out, &compatible);
                    out.borrow_mut().extend_from_slice(compatible.buffer());
                }
            }
            "setdibits" => {
                let source = make_source(args[1]);
                let ok = device.set_dibits(&source, int(args[2]), int(args[3]));
                put_bool(out, ok);
            }
            "setblend" => {
                let source = make_source(args[1]);
                let ok = device.set_dibits_with_blend(
                    &source,
                    int(args[2]),
                    int(args[3]),
                    make_blend(args[4]),
                );
                put_bool(out, ok);
            }
            "stretch" => {
                let source = make_source(args[1]);
                let ok = device.stretch_dibits(
                    &source,
                    int(args[2]),
                    int(args[3]),
                    int(args[4]),
                    int(args[5]),
                );
                put_bool(out, ok);
            }
            "stretchblend" => {
                let source = make_source(args[1]);
                let ok = device.stretch_dibits_with_flags_and_blend(
                    &source,
                    int(args[2]),
                    int(args[3]),
                    int(args[4]),
                    int(args[5]),
                    &make_resample_options(int(args[6])),
                    make_blend(args[7]),
                );
                put_bool(out, ok);
            }
            "setmask" => {
                let source = make_source(args[1]);
                let ok = device.set_bit_mask(&source, int(args[2]), int(args[3]), hex(args[4]));
                put_bool(out, ok);
            }
            "stretchmask" => {
                let source = make_source(args[1]);
                let ok = device.stretch_bit_mask(
                    &source,
                    int(args[2]),
                    int(args[3]),
                    int(args[4]),
                    int(args[5]),
                    hex(args[6]),
                );
                put_bool(out, ok);
            }
            "stretchmaskflags" => {
                let source = make_source(args[1]);
                let ok = device.stretch_bit_mask_with_flags(
                    &source,
                    int(args[2]),
                    int(args[3]),
                    int(args[4]),
                    int(args[5]),
                    hex(args[6]),
                    &make_resample_options(int(args[7])),
                );
                put_bool(out, ok);
            }
            "start" | "startblend" => {
                let source: DibSource = Rc::new(make_source(args[1]));
                let matrix = make_matrix(args[4]).expect("an image wants a matrix");
                let options = make_resample_options(int(args[5]));
                let mut result = if args[0] == "start" {
                    device.start_dibits(source, float(args[2]), hex(args[3]), &matrix, &options)
                } else {
                    device.start_dibits_with_blend(
                        source,
                        float(args[2]),
                        hex(args[3]),
                        &matrix,
                        &options,
                        make_blend(args[7]),
                    )
                };
                put8(
                    out,
                    match result.result {
                        DriverResult::Failure => 0,
                        DriverResult::Success => 1,
                    },
                );
                put_bool(out, result.continuation.is_some());
                let mut paused = 0u32;
                if let Some(continuation) = result.continuation.as_deref_mut() {
                    let mut indicator = AlwaysPause;
                    loop {
                        let pause: Option<&mut dyn PauseIndicator> = if int(args[6]) != 0 {
                            Some(&mut indicator)
                        } else {
                            None
                        };
                        if !device.continue_dibits(continuation, pause) {
                            break;
                        }
                        paused += 1;
                        assert!(paused <= 1_000_000, "continue_dibits does not end");
                    }
                }
                put_u32(out, paused);
            }
            "drawfillrect" => {
                let matrix = make_matrix(args[1]);
                device.draw_fill_rect(matrix.as_ref(), &make_float_rect(args[2]), hex(args[3]));
            }
            "drawfillrectcolor" => {
                let matrix = make_matrix(args[1]);
                device.draw_fill_rect_with_color(
                    matrix.as_ref(),
                    &make_float_rect(args[2]),
                    &make_color(args[3]),
                    int(args[4]),
                );
            }
            "drawstrokerect" => {
                let matrix = make_matrix(args[1]).expect("this call wants a matrix");
                device.draw_stroke_rect(
                    &matrix,
                    &make_float_rect(args[2]),
                    hex(args[3]),
                    float(args[4]),
                );
            }
            "drawstrokeline" => {
                let matrix = make_matrix(args[1]);
                device.draw_stroke_line(
                    matrix.as_ref(),
                    PointF::new(float(args[2]), float(args[3])),
                    PointF::new(float(args[4]), float(args[5])),
                    hex(args[6]),
                    float(args[7]),
                );
            }
            "drawborder" => {
                let matrix = make_matrix(args[1]);
                let style = match int(args[7]) {
                    0 => BorderStyle::Solid,
                    1 => BorderStyle::Dash,
                    2 => BorderStyle::Beveled,
                    3 => BorderStyle::Inset,
                    4 => BorderStyle::Underline,
                    other => panic!("bad border style {other}"),
                };
                device.draw_border(
                    matrix.as_ref(),
                    &make_float_rect(args[2]),
                    float(args[3]),
                    &make_color(args[4]),
                    &make_color(args[5]),
                    &make_color(args[6]),
                    style,
                    int(args[8]),
                );
            }
            "drawfillarea" => {
                let matrix = make_matrix(args[1]).expect("this call wants a matrix");
                let points: Vec<PointF> = args[2]
                    .split(';')
                    .map(|point| {
                        let (x, y) = point.split_once(':').expect("bad point");
                        PointF::new(float(x), float(y))
                    })
                    .collect();
                device.draw_fill_area(&matrix, &points, hex(args[3]));
            }
            "drawshadow" => {
                let matrix = make_matrix(args[1]).expect("this call wants a matrix");
                device.draw_shadow(
                    &matrix,
                    &make_float_rect(args[2]),
                    int(args[3]),
                    int(args[4]),
                    int(args[5]),
                );
            }
            "mulalpha" => {
                let ok = device.multiply_alpha(float(args[1]));
                put_bool(out, ok);
            }
            "mulmask" => {
                let mask = make_source(args[1]);
                let ok = device.multiply_alpha_mask(&mask);
                put_bool(out, ok);
            }
            "clear" => device.clear(hex(args[1])),
            "flip" => {
                let flip = RenderDevice::get_flip_matrix(
                    float(args[1]),
                    float(args[2]),
                    float(args[3]),
                    float(args[4]),
                );
                for value in [flip.a, flip.b, flip.c, flip.d, flip.e, flip.f] {
                    put_u32(out, value.to_bits());
                }
            }
            "caps" => {
                put_u32(out, device.get_width() as u32);
                put_u32(out, device.get_height() as u32);
                put8(
                    out,
                    match device.get_device_type() {
                        DeviceType::Display => 0,
                    },
                );
                put_bool(out, device.render_cap_get_bits());
                put_bool(out, device.render_cap_blend_mode());
                put_bool(out, device.render_cap_soft_clip());
                put_bool(out, device.render_cap_alpha_output());
                put_bool(out, device.can_use_argb_premul());
                put_bool(out, device.get_bitmap().is_some());
                put_bool(out, device.get_back_drop().is_some());
            }
            other => panic!("unknown call {other}"),
        }
        put_clip(out, device.get_clip_box());
    }
    false
}

/// Runs the case of `lines` (its `dev` line and its calls) and returns what
/// it gave, as the driver writes it.
fn run_case(lines: &[&str], paths: &HashMap<&str, &str>) -> Vec<u8> {
    let out: Out = Rc::new(RefCell::new(Vec::new()));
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
    let device = if dev[7] == "-" {
        RenderDevice::create_for_bitmap(Rc::clone(&bitmap), driver_backdrop, rgb_byte_order)
    } else if format.bpp() == 1 {
        // The AGG driver is not made over a bitmap of one bit per pixel
        // (the original stops in a CHECK, the port panics).
        None
    } else {
        RenderDevice::create_with_driver(Some(Box::new(WrappedDriver {
            inner: AggDeviceDriver::new(Rc::clone(&bitmap), rgb_byte_order, driver_backdrop),
            flags: int(dev[7]),
            out: Rc::clone(&out),
        })))
    };
    put_bool(&out, device.is_some());
    let Some(mut device) = device else {
        return out.take();
    };

    let mut pos = 1;
    let ended_a_scope = run_calls(&mut device, lines, &mut pos, paths, &out);
    // The cases end no scope that they have not begun.
    assert!(!ended_a_scope, "no scope to end");

    put_clip(&out, device.get_clip_box());
    put_format(&out, &bitmap.borrow());
    out.borrow_mut().extend_from_slice(bitmap.borrow().buffer());
    if let Some(backdrop) = &backdrop {
        out.borrow_mut()
            .extend_from_slice(backdrop.borrow().buffer());
    }
    put_clip(&out, &device.get_device_driver().get_clip_box());
    drop(device);
    out.take()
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

/// Runs the cases and compares what they give with the expected results.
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
fn render_device_matches_the_original() {
    let (compared, trapped) = check(CASES, EXPECTED);
    assert!(compared > 0);
    println!("{compared} cases compared, {trapped} in which the original traps");
}
