// Copyright 2026 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fxge/display_list_device_driver.cpp, display_list_device_driver.h

//! `DisplayListDeviceDriver`: a driver that draws nothing and writes down
//! every call it receives, one line of text each.

use std::cell::RefCell;
use std::fmt::Write as _;
use std::rc::Rc;

use fxcrt::{Matrix, PointF, Rect};

use super::driver::{DeviceType, DriverResult, RenderDeviceDriver, StartResult};
use crate::dib::{BlendMode, DIBBase, DIBitmap, DibSource, ResampleOptions};
use crate::fill_render_options::{FillRenderOptions, FillType};
use crate::font::Font;
use crate::graphstate::{GraphStateData, LineCap, LineJoin};
use crate::path::{Path, PathPointType};
use crate::text_char_pos::TextCharPos;
use crate::text_render_options::TextRenderOptions;

/// `%.4f` of the C library in the "C" locale, which is what
/// `ByteString::Format` comes down to. Rust's `{:.4}` rounds the same way
/// (the exact value, ties to even) and also keeps the sign of a negative
/// zero; only the not-a-number is spelled differently (`nan`, with the sign
/// as glibc prints it).
fn format_percent_4f(val: f32) -> String {
    if val.is_nan() {
        return if val.is_sign_negative() {
            "-nan".to_string()
        } else {
            "nan".to_string()
        };
    }
    format!("{val:.4}")
}

/// `FormatFloat`
fn format_float(mut val: f32) -> String {
    if val.abs() < 0.00005f32 {
        val = 0.0;
    }
    format_percent_4f(val)
}

/// `FormatColor`
fn format_color(color: u32) -> String {
    format!("0x{color:08x}")
}

/// `FormatPoint`
fn format_point(pt: &PointF) -> String {
    format!("({},{})", format_float(pt.x), format_float(pt.y))
}

/// `FormatGlyph`
fn format_glyph(cp: &TextCharPos) -> String {
    let origin = format_point(&cp.origin);
    if cp.unicode != 0 {
        format!(
            "(idx={},u=U+{:04X},origin={origin})",
            cp.glyph_index, cp.unicode
        )
    } else {
        format!("(idx={},origin={origin})", cp.glyph_index)
    }
}

/// `FormatDIBInfo`
fn format_dib_info(bitmap: &dyn DIBBase) -> String {
    format!(
        "size=[{},{}] bpp={}",
        bitmap.width(),
        bitmap.height(),
        bitmap.bpp()
    )
}

/// `FormatMatrix`
fn format_matrix(m: &Matrix) -> String {
    format!(
        "[{},{},{},{},{},{}]",
        format_float(m.a),
        format_float(m.b),
        format_float(m.c),
        format_float(m.d),
        format_float(m.e),
        format_float(m.f)
    )
}

/// `FormatPath`
fn format_path(path: &Path) -> String {
    let mut res = String::new();
    for (i, pt) in path.points().iter().enumerate() {
        if i > 0 {
            res.push(' ');
        }
        let type_str = match pt.type_ {
            PathPointType::Move => "move",
            PathPointType::Bezier => "bezier",
            PathPointType::Line => "line",
        };
        res.push_str(type_str);
        res.push('(');
        res.push_str(&format_float(pt.point.x));
        res.push(',');
        res.push_str(&format_float(pt.point.y));
        res.push_str(if pt.close_figure { ",close" } else { "" });
        res.push(')');
    }
    res
}

/// `FormatFillType`
fn format_fill_type(fill_type: FillType) -> &'static str {
    match fill_type {
        FillType::EvenOdd => "even-odd",
        FillType::Winding => "winding",
        FillType::NoFill => "no-fill",
    }
}

/// `FormatLineCap`
fn format_line_cap(line_cap: LineCap) -> &'static str {
    match line_cap {
        LineCap::Round => "round",
        LineCap::Square => "square",
        LineCap::Butt => "butt",
    }
}

/// `FormatLineJoin`
fn format_line_join(line_join: LineJoin) -> &'static str {
    match line_join {
        LineJoin::Round => "round",
        LineJoin::Bevel => "bevel",
        LineJoin::Miter => "miter",
    }
}

/// The text of a [`DisplayListDeviceDriver`], shared with the driver. The
/// original keeps a raw pointer to the driver after giving it to the render
/// device, to read `display_list()` later; a boxed driver cannot be reached
/// like that, so the text itself is what can be held on to.
#[derive(Debug, Clone, Default)]
pub struct DisplayList(Rc<RefCell<String>>);

impl DisplayList {
    /// `DisplayListDeviceDriver::display_list`: a copy of what was recorded
    /// so far. It is ASCII (the original is a `ByteString`).
    pub fn display_list(&self) -> String {
        self.0.borrow().clone()
    }

    /// `DisplayListDeviceDriver::ClearDisplayList`
    pub fn clear_display_list(&self) {
        self.0.borrow_mut().clear();
    }

    fn push_str(&self, text: &str) {
        self.0.borrow_mut().push_str(text);
    }
}

/// `DisplayListDeviceDriver`
#[derive(Debug)]
pub struct DisplayListDeviceDriver {
    width: i32,
    height: i32,
    clip_box: Rect,
    clip_stack: Vec<Rect>,
    display_list: DisplayList,
}

impl DisplayListDeviceDriver {
    /// `DisplayListDeviceDriver::DisplayListDeviceDriver`
    pub fn new(width: i32, height: i32) -> Self {
        Self {
            width,
            height,
            clip_box: Rect::new(0, 0, width, height),
            clip_stack: Vec::new(),
            display_list: DisplayList::default(),
        }
    }

    /// `display_list`: a copy of what was recorded so far.
    pub fn display_list(&self) -> String {
        self.display_list.display_list()
    }

    /// `ClearDisplayList`
    pub fn clear_display_list(&mut self) {
        self.display_list.clear_display_list();
    }

    /// The recorded text as a handle that stays usable after the driver has
    /// been given to a render device (see [`DisplayList`]).
    pub fn shared_display_list(&self) -> DisplayList {
        self.display_list.clone()
    }
}

impl RenderDeviceDriver for DisplayListDeviceDriver {
    fn get_device_type(&self) -> DeviceType {
        DeviceType::Display
    }

    fn get_pixel_width(&self) -> i32 {
        self.width
    }

    fn get_pixel_height(&self) -> i32 {
        self.height
    }

    fn get_bits_per_pixel(&self) -> i32 {
        32
    }

    fn render_cap_alpha_image(&self) -> bool {
        true
    }

    fn render_cap_alpha_output(&self) -> bool {
        true
    }

    fn clear(&mut self, color: u32) {
        self.display_list
            .push_str(&format!("Clear color=0x{color:08x}\n"));
    }

    fn save_state(&mut self) {
        self.clip_stack.push(self.clip_box);
        self.display_list.push_str("SaveState\n");
    }

    fn restore_state(&mut self, keep_saved: bool) {
        if let Some(&last) = self.clip_stack.last() {
            self.clip_box = last;
            if !keep_saved {
                self.clip_stack.pop();
            }
        }
        self.display_list.push_str("RestoreState\n");
    }

    fn set_base_clip(&mut self, rect: &Rect) {
        self.clip_box = *rect;
        self.display_list.push_str(&format!(
            "SetBaseClip [{},{},{},{}]\n",
            rect.left, rect.top, rect.right, rect.bottom
        ));
    }

    fn set_clip_path_fill(
        &mut self,
        path: &Path,
        object2device: Option<&Matrix>,
        fill_options: &FillRenderOptions,
    ) -> bool {
        let rule = format_fill_type(fill_options.fill_type);
        let mat_str = object2device.map_or_else(|| "none".to_string(), format_matrix);
        self.display_list.push_str(&format!(
            "SetClip_PathFill rule={rule} matrix={mat_str} points=[{}]\n",
            format_path(path)
        ));
        true
    }

    fn set_clip_path_stroke(
        &mut self,
        path: &Path,
        object2device: Option<&Matrix>,
        _graph_state: Option<&GraphStateData>,
    ) -> bool {
        let mat_str = object2device.map_or_else(|| "none".to_string(), format_matrix);
        self.display_list.push_str(&format!(
            "SetClip_PathStroke matrix={mat_str} points=[{}]\n",
            format_path(path)
        ));
        true
    }

    fn draw_path(
        &mut self,
        path: &Path,
        object2device: Option<&Matrix>,
        graph_state: Option<&GraphStateData>,
        fill_color: u32,
        stroke_color: u32,
        _group_knockout: bool,
        fill_options: &FillRenderOptions,
    ) -> bool {
        let mat_str = object2device.map_or_else(|| "none".to_string(), format_matrix);
        let stroke_str = match graph_state {
            Some(graph_state) => {
                let cap = format_line_cap(graph_state.line_cap());
                let join = format_line_join(graph_state.line_join());
                format!(
                    "width={} cap={cap} join={join} miter={}",
                    format_percent_4f(graph_state.line_width()),
                    format_percent_4f(graph_state.miter_limit())
                )
            }
            None => "none".to_string(),
        };
        let rule = format_fill_type(fill_options.fill_type);
        self.display_list.push_str(&format!(
            "DrawPath fill={} stroke={} rule={rule} stroke_state=[{stroke_str}] matrix={mat_str} points=[{}]\n",
            format_color(fill_color),
            format_color(stroke_color),
            format_path(path)
        ));
        true
    }

    fn fill_rect(&mut self, rect: &Rect, fill_color: u32) -> bool {
        self.display_list.push_str(&format!(
            "FillRect [{},{},{},{}] color=0x{fill_color:08x}\n",
            rect.left, rect.top, rect.right, rect.bottom
        ));
        true
    }

    fn draw_cosmetic_line(&mut self, pt_move_to: PointF, pt_line_to: PointF, color: u32) -> bool {
        self.display_list.push_str(&format!(
            "DrawCosmeticLine ({},{})->({},{}) color=0x{color:08x}\n",
            format_percent_4f(pt_move_to.x),
            format_percent_4f(pt_move_to.y),
            format_percent_4f(pt_line_to.x),
            format_percent_4f(pt_line_to.y)
        ));
        true
    }

    fn get_clip_box(&self) -> Rect {
        self.clip_box
    }

    fn set_dibits(
        &mut self,
        bitmap: &dyn DIBBase,
        color: u32,
        src_rect: &Rect,
        dest_left: i32,
        dest_top: i32,
        _blend_type: BlendMode,
    ) -> bool {
        let mut line = String::new();
        // Writing to a `String` cannot fail.
        let _ = writeln!(
            line,
            "SetDIBits size=[{},{}] bpp={} dest=({dest_left},{dest_top}) src=[{},{},{},{}] color=0x{color:08x}",
            bitmap.width(),
            bitmap.height(),
            bitmap.bpp(),
            src_rect.left,
            src_rect.top,
            src_rect.right,
            src_rect.bottom
        );
        self.display_list.push_str(&line);
        true
    }

    fn stretch_dibits(
        &mut self,
        bitmap: &dyn DIBBase,
        color: u32,
        dest_left: i32,
        dest_top: i32,
        dest_width: i32,
        dest_height: i32,
        _clip_rect: Option<&Rect>,
        _options: &ResampleOptions,
        _blend_type: BlendMode,
    ) -> bool {
        self.display_list.push_str(&format!(
            "StretchDIBits size=[{},{}] bpp={} dest=[{dest_left},{dest_top},{dest_width},{dest_height}] color=0x{color:08x}\n",
            bitmap.width(),
            bitmap.height(),
            bitmap.bpp()
        ));
        true
    }

    fn start_dibits(
        &mut self,
        bitmap: DibSource,
        alpha: f32,
        color: u32,
        matrix: &Matrix,
        _options: &ResampleOptions,
        _blend_type: BlendMode,
    ) -> StartResult {
        self.display_list.push_str(&format!(
            "StartDIBits {} matrix={} alpha={} color={}\n",
            format_dib_info(&*bitmap),
            format_matrix(matrix),
            format_float(alpha),
            format_color(color)
        ));
        StartResult::new(DriverResult::Success, None)
    }

    fn draw_device_text(
        &mut self,
        char_pos: &[TextCharPos],
        font: &Font,
        object2device: &Matrix,
        font_size: f32,
        color: u32,
        _options: &TextRenderOptions,
    ) -> bool {
        let mut font_name = font.get_family_name();
        if font_name.is_empty() {
            font_name = font.get_ps_name();
        }
        let glyphs: Vec<String> = char_pos.iter().map(format_glyph).collect();
        self.display_list.push_str(&format!(
            "DrawDeviceText font=\"{}\" size={} color={} matrix={} glyphs=[{}]\n",
            String::from_utf8_lossy(font_name.as_bytes()),
            format_float(font_size),
            format_color(color),
            format_matrix(object2device),
            glyphs.join(" ")
        ));
        true
    }

    fn multiply_alpha(&mut self, alpha: f32) -> bool {
        self.display_list.push_str(&format!(
            "MultiplyAlpha alpha={}\n",
            format_percent_4f(alpha)
        ));
        true
    }

    fn multiply_alpha_mask(&mut self, mask: &DIBitmap) -> bool {
        // The original prints 0,0 for a null mask; a reference is never null.
        self.display_list.push_str(&format!(
            "MultiplyAlphaMask size=[{},{}]\n",
            mask.width(),
            mask.height()
        ));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // There is no unit test for this driver in PDFium; these check the text
    // against lines derived by hand from the format strings of the original.

    /// `%.4f` as the C library prints it: tests/data/display_list/printf_4f.txt
    /// is the output of printf_4f.c next to it (bit pattern, text), built
    /// with clang on macOS.
    #[test]
    fn float_formatting_matches_printf() {
        let reference = include_str!("../../tests/data/display_list/printf_4f.txt");
        let mut count = 0;
        for line in reference.lines() {
            let (bits, text) = line.split_once(' ').unwrap();
            let value = f32::from_bits(u32::from_str_radix(bits, 16).unwrap());
            assert_eq!(format_percent_4f(value), text, "bits {bits}");
            count += 1;
        }
        assert!(count > 5000);
        // An optional larger reference of the same form.
        if let Ok(path) = std::env::var("FXGE_PRINTF_4F_REFERENCE") {
            for line in std::fs::read_to_string(path).unwrap().lines() {
                let (bits, text) = line.split_once(' ').unwrap();
                let value = f32::from_bits(u32::from_str_radix(bits, 16).unwrap());
                assert_eq!(format_percent_4f(value), text, "bits {bits}");
            }
        }

        // `FormatFloat` snaps what is nearly zero to a positive zero.
        assert_eq!(format_float(0.0), "0.0000");
        assert_eq!(format_float(-0.0), "0.0000");
        assert_eq!(format_float(0.00004), "0.0000");
        assert_eq!(format_float(-0.00004), "0.0000");
        assert_eq!(format_float(-0.00006), "-0.0001");
        assert_eq!(format_float(1.5), "1.5000");
        assert_eq!(format_float(-2.25), "-2.2500");
        assert_eq!(format_float(f32::INFINITY), "inf");
        assert_eq!(format_float(f32::NEG_INFINITY), "-inf");
        // The spelling of a not-a-number depends on the C library; this is
        // the one of glibc and of macOS for a positive one.
        assert_eq!(format_float(f32::NAN), "nan");
        // The raw "%.4f" keeps the sign of what rounds to zero.
        assert_eq!(format_percent_4f(-0.00004), "-0.0000");
        assert_eq!(format_percent_4f(-0.0), "-0.0000");
        assert_eq!(format_color(0xff00_12ab), "0xff0012ab");
        assert_eq!(format_color(0x1), "0x00000001");
    }

    #[test]
    fn records_calls() {
        let mut driver = DisplayListDeviceDriver::new(20, 30);
        let shared = driver.shared_display_list();
        assert_eq!(driver.get_pixel_width(), 20);
        assert_eq!(driver.get_pixel_height(), 30);
        assert_eq!(driver.get_bits_per_pixel(), 32);
        assert!(driver.render_cap_alpha_image());
        assert!(driver.render_cap_alpha_output());
        assert!(!driver.render_cap_get_bits());
        assert_eq!(driver.get_clip_box(), Rect::new(0, 0, 20, 30));

        driver.clear(0xffff_ffff);
        driver.save_state();
        driver.set_base_clip(&Rect::new(1, 2, 3, 4));
        assert_eq!(driver.get_clip_box(), Rect::new(1, 2, 3, 4));
        driver.restore_state(true);
        assert_eq!(driver.get_clip_box(), Rect::new(0, 0, 20, 30));
        driver.restore_state(false);
        driver.restore_state(false);

        let mut path = Path::new();
        path.append_point(PointF::new(1.0, 2.0), PathPointType::Move);
        path.append_point(PointF::new(3.5, -4.25), PathPointType::Line);
        path.close_path();
        let matrix = Matrix::new(1.0, 0.0, 0.0, -1.0, 0.5, 100.0);
        assert!(driver.set_clip_path_fill(
            &path,
            Some(&matrix),
            &FillRenderOptions::even_odd_options()
        ));
        assert!(driver.set_clip_path_stroke(&path, None, None));
        let mut graph_state = GraphStateData::default();
        graph_state.set_line_width(2.5);
        graph_state.set_line_cap(LineCap::Round);
        graph_state.set_line_join(LineJoin::Bevel);
        assert!(driver.draw_path(
            &path,
            None,
            Some(&graph_state),
            0x1234_5678,
            0xff00_0000,
            false,
            &FillRenderOptions::winding_options()
        ));
        assert!(driver.draw_path(
            &path,
            Some(&matrix),
            None,
            0,
            0,
            true,
            &FillRenderOptions::default()
        ));
        assert!(driver.fill_rect(&Rect::new(-1, 0, 5, 6), 0x8000_00ff));
        assert!(driver.draw_cosmetic_line(
            PointF::new(0.0, 0.5),
            PointF::new(10.0, -0.00001),
            0xff11_2233
        ));

        let bitmap = DIBitmap::with_size(4, 3, crate::dib::DibFormat::Bgra).unwrap();
        assert!(driver.set_dibits(&bitmap, 0, &Rect::new(0, 0, 4, 3), 7, 8, BlendMode::Normal));
        assert!(driver.stretch_dibits(
            &bitmap,
            0xff00_00ff,
            1,
            2,
            30,
            40,
            None,
            &ResampleOptions::new(),
            BlendMode::Normal
        ));
        let mask = DIBitmap::with_size(5, 6, crate::dib::DibFormat::Mask8bpp).unwrap();
        let result = driver.start_dibits(
            Rc::new(mask.clone()),
            0.5,
            0xff00_0000,
            &matrix,
            &ResampleOptions::new(),
            BlendMode::Normal,
        );
        assert_eq!(result.result, DriverResult::Success);
        assert!(result.continuation.is_none());
        assert!(driver.multiply_alpha(0.25));
        assert!(driver.multiply_alpha_mask(&mask));

        let expected = concat!(
            "Clear color=0xffffffff\n",
            "SaveState\n",
            "SetBaseClip [1,2,3,4]\n",
            "RestoreState\n",
            "RestoreState\n",
            "RestoreState\n",
            "SetClip_PathFill rule=even-odd matrix=[1.0000,0.0000,0.0000,-1.0000,0.5000,100.0000] ",
            "points=[move(1.0000,2.0000) line(3.5000,-4.2500,close)]\n",
            "SetClip_PathStroke matrix=none points=[move(1.0000,2.0000) line(3.5000,-4.2500,close)]\n",
            "DrawPath fill=0x12345678 stroke=0xff000000 rule=winding ",
            "stroke_state=[width=2.5000 cap=round join=bevel miter=10.0000] matrix=none ",
            "points=[move(1.0000,2.0000) line(3.5000,-4.2500,close)]\n",
            "DrawPath fill=0x00000000 stroke=0x00000000 rule=no-fill stroke_state=[none] ",
            "matrix=[1.0000,0.0000,0.0000,-1.0000,0.5000,100.0000] ",
            "points=[move(1.0000,2.0000) line(3.5000,-4.2500,close)]\n",
            "FillRect [-1,0,5,6] color=0x800000ff\n",
            "DrawCosmeticLine (0.0000,0.5000)->(10.0000,-0.0000) color=0xff112233\n",
            "SetDIBits size=[4,3] bpp=32 dest=(7,8) src=[0,0,4,3] color=0x00000000\n",
            "StretchDIBits size=[4,3] bpp=32 dest=[1,2,30,40] color=0xff0000ff\n",
            "StartDIBits size=[5,6] bpp=8 matrix=[1.0000,0.0000,0.0000,-1.0000,0.5000,100.0000] ",
            "alpha=0.5000 color=0xff000000\n",
            "MultiplyAlpha alpha=0.2500\n",
            "MultiplyAlphaMask size=[5,6]\n",
        );
        assert_eq!(driver.display_list(), expected);
        assert_eq!(shared.display_list(), expected);

        driver.clear_display_list();
        assert_eq!(driver.display_list(), "");
        assert_eq!(shared.display_list(), "");
    }
}
