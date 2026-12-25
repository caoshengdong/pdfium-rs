// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! The colour spaces, functions, shadings and mesh streams against PDFium's
//! own.
//!
//! `tests/data/cases.txt` holds the cases, in a few words each (the file
//! says what they mean). `tests/data/ref` builds a driver from PDFium's
//! C++ that runs them and prints what PDFium gives; that is
//! `tests/data/expected.txt`. The test below runs the same cases through
//! this crate and prints the same lines.
//!
//! Floats are compared by their bits. The expected values were made on
//! macOS on arm64. The powers, logarithms and trigonometric functions come
//! from the C library there and here, so on that target every bit is the
//! same; elsewhere such a value may be off by a unit in the last place, and
//! up to four are let through.

use std::rc::Rc;

use fpdf_page::colorspace::ColorSpace;
use fpdf_page::function::Function;
use fpdf_page::meshstream::{MeshStream, MeshVertex};
use fpdf_page::psengine::PsEngine;
use fpdf_page::shadingpattern::ShadingPattern;
use fxcrt::Matrix;

mod common;

use common::case::{Case, data_of, from_hex, words};

/// A float as the driver prints it.
fn float(value: f32) -> String {
    if value.is_nan() {
        "nan".to_string()
    } else {
        format!("{:08x}", value.to_bits())
    }
}

trait RunCase {
    fn run_ps(&mut self);
    fn run_ps_grid(&mut self);
    fn run_fn(&mut self);
    fn run_cs(&mut self, with_resources: bool);
    fn run_mesh(&mut self, shading: &ShadingPattern);
    fn print_shading(&mut self, prefix: &str, shading: &ShadingPattern);
    fn run_sh(&mut self);
    fn run_pat(&mut self);
}

impl RunCase for Case {
    /// `ps "program" ; inputs`
    fn run_ps(&mut self) {
        let program = data_of(&self.next());
        self.skip_separator();
        let inputs = self.floats();
        let mut engine = PsEngine::new();
        if !engine.parse(&program) {
            self.out.push("ps 0".to_string());
            return;
        }
        for input in inputs {
            engine.push(input);
        }
        let executed = engine.execute();
        let size = engine.get_stack_size();
        let mut stack: Vec<f32> = (0..size).map(|_| engine.pop()).collect();
        stack.reverse();
        let mut line = format!("ps 1 {} {size}", i32::from(executed));
        for value in stack {
            line += &format!(" {}", float(value));
        }
        self.out.push(line);
    }

    /// `psgrid arity operator ; values`
    fn run_ps_grid(&mut self) {
        let arity: i32 = self.next().parse().unwrap();
        let program = format!("{{ {} }}", self.next());
        self.skip_separator();
        let values = self.floats();
        let run = |inputs: &[f32]| {
            let mut engine = PsEngine::new();
            if !engine.parse(program.as_bytes()) {
                return " -".to_string();
            }
            for input in inputs {
                engine.push(*input);
            }
            let executed = engine.execute();
            let size = engine.get_stack_size();
            let mut stack: Vec<f32> = (0..size).map(|_| engine.pop()).collect();
            stack.reverse();
            let mut result = format!(" {}/{size}", i32::from(executed));
            for value in stack {
                result += &format!("/{}", float(value));
            }
            result
        };
        if arity == 1 {
            let mut line = "psgrid".to_string();
            for a in &values {
                line += &run(&[*a]);
            }
            self.out.push(line);
            return;
        }
        for a in &values {
            let mut line = "psgrid".to_string();
            for b in &values {
                line += &run(&[*a, *b]);
            }
            self.out.push(line);
        }
    }

    /// `fn object ; inputs ; inputs ...`
    fn run_fn(&mut self) {
        let object = self.object(true);
        self.skip_separator();
        let Some(function) = Function::load(Some(object)) else {
            self.out.push("fn load 0".to_string());
            return;
        };
        self.out.push(format!(
            "fn load 1 {} {}",
            function.input_count(),
            function.output_count()
        ));
        while !self.at_end() {
            let inputs = self.floats();
            let mut results = vec![0.0_f32; function.output_count() as usize];
            let Some(count) = function.call(&inputs, &mut results) else {
                self.out.push("fn call 0".to_string());
                continue;
            };
            let mut line = "fn call 1".to_string();
            for result in &results[..count as usize] {
                line += &format!(" {}", float(*result));
            }
            self.out.push(line);
        }
    }

    /// `cs object ; queries`, or `csr object ; resources ; queries`. The
    /// queries: `rgb components ; line mask <hex>`
    fn run_cs(&mut self, with_resources: bool) {
        let object = self.object(true);
        self.skip_separator();
        let mut resources = None;
        if with_resources {
            resources = self.object(true).get_dict();
            self.skip_separator();
        }
        let Some(cs) = self
            .page_data()
            .get_color_space(Some(&object), resources.as_deref())
        else {
            self.out.push("cs load 0".to_string());
            return;
        };
        self.out.push(format!("cs load 1{}", color_space_line(&cs)));
        while !self.at_end() {
            let query = self.next();
            match query.as_str() {
                "rgb" => {
                    let comps = self.floats();
                    self.out.push(match cs.get_rgb(&comps) {
                        Some(rgb) => format!(
                            "cs rgb 1 {} {} {}",
                            float(rgb.red),
                            float(rgb.green),
                            float(rgb.blue)
                        ),
                        None => "cs rgb 0".to_string(),
                    });
                }
                "line" => {
                    let mask = self.next() == "1";
                    let src = from_hex(&self.next());
                    self.skip_separator();
                    let pixels = src.len() / cs.component_count() as usize;
                    let mut dest = vec![0xbd_u8; pixels * 3];
                    cs.translate_image_line(&mut dest, &src, pixels, mask);
                    let hex: String = dest.iter().map(|byte| format!("{byte:02x}")).collect();
                    self.out.push(format!("cs line x{hex}"));
                }
                _ => panic!("unknown query {query}"),
            }
        }
    }

    /// The reading of a mesh: `v ; row n ; f ; p ; c ; a ; e ; s n`
    fn run_mesh(&mut self, shading: &ShadingPattern) {
        let stream = shading
            .get_shading_object()
            .and_then(|object| object.as_stream().cloned());
        let (Some(stream), Some(cs)) = (stream, shading.get_cs()) else {
            self.out.push("mesh load 0".to_string());
            return;
        };
        let mut mesh =
            MeshStream::new(shading.get_shading_type(), &shading.get_funcs(), stream, cs);
        if !mesh.load() {
            self.out.push("mesh load 0".to_string());
            return;
        }
        self.out.push(format!(
            "mesh load 1 {} {}",
            mesh.component_bits(),
            mesh.components()
        ));
        let identity = Matrix::IDENTITY;
        while !self.at_end() {
            let op = self.next();
            let line = match op.as_str() {
                "v" => match mesh.read_vertex(&identity) {
                    Some((vertex, flag)) => format!("mesh v 1 {flag}{}", vertex_line(&vertex)),
                    None => "mesh v 0".to_string(),
                },
                "row" => {
                    let count: i32 = self.next().parse().unwrap();
                    let row = mesh.read_vertex_row(&identity, count);
                    let mut line = format!("mesh row {}", row.len());
                    for vertex in &row {
                        line += &vertex_line(vertex);
                    }
                    line
                }
                "f" => {
                    if mesh.can_read_flag() {
                        format!("mesh f 1 {}", mesh.read_flag())
                    } else {
                        "mesh f 0".to_string()
                    }
                }
                "p" => {
                    if mesh.can_read_coords() {
                        let point = mesh.read_coords();
                        format!("mesh p 1 {} {}", float(point.x), float(point.y))
                    } else {
                        "mesh p 0".to_string()
                    }
                }
                "c" => {
                    if mesh.can_read_color() {
                        let rgb = mesh.read_color();
                        format!(
                            "mesh c 1 {} {} {}",
                            float(rgb.red),
                            float(rgb.green),
                            float(rgb.blue)
                        )
                    } else {
                        "mesh c 0".to_string()
                    }
                }
                "a" => {
                    mesh.byte_align();
                    "mesh a".to_string()
                }
                "e" => format!("mesh e {}", i32::from(mesh.is_eof())),
                "s" => {
                    mesh.skip_bits(self.next().parse().unwrap());
                    "mesh s".to_string()
                }
                _ => panic!("unknown mesh operation {op}"),
            };
            self.out.push(line);
        }
    }

    fn print_shading(&mut self, prefix: &str, shading: &ShadingPattern) {
        let loaded = shading.load();
        let mut line = format!(
            "{prefix} {} {} {}",
            i32::from(loaded),
            shading.get_shading_type() as i32,
            i32::from(shading.is_mesh_shading())
        );
        match shading.get_cs() {
            Some(cs) => {
                line += &format!(" {} {}", cs.get_family() as i32, cs.component_count());
            }
            None => line += " -",
        }
        let functions = shading.get_funcs();
        line += &format!(" {}", functions.len());
        for function in functions.iter() {
            line += &format!(" {}", i32::from(function.is_some()));
        }
        // A second time: a shading that has a type is taken for loaded.
        line += &format!(" {}", i32::from(shading.load()));
        self.out.push(line);
        if loaded && !self.at_end() {
            self.run_mesh(shading);
        }
    }

    /// `sh object ; operations of the mesh`
    fn run_sh(&mut self) {
        let object = self.object(true);
        self.skip_separator();
        let shading = self
            .page_data()
            .get_shading(object, &Matrix::IDENTITY)
            .unwrap();
        self.print_shading("sh", &shading);
    }

    /// `pat object`
    fn run_pat(&mut self) {
        let object = self.object(true);
        self.skip_separator();
        let parent = Matrix::new(2.0, 0.0, 0.0, 3.0, 10.0, 20.0);
        let Some(pattern) = self.page_data().get_pattern(object, &parent) else {
            self.out.push("pat 0".to_string());
            return;
        };
        let matrix = pattern.pattern_to_form();
        self.out.push(format!(
            "pat 1 {} {} {} {} {} {}",
            float(matrix.a),
            float(matrix.b),
            float(matrix.c),
            float(matrix.d),
            float(matrix.e),
            float(matrix.f)
        ));
        if let Some(tiling) = pattern.as_tiling_pattern() {
            self.out
                .push(format!("pat tiling {}", i32::from(tiling.colored())));
            return;
        }
        let shading = Rc::clone(pattern.as_shading_pattern().unwrap());
        self.print_shading("pat shading", &shading);
    }
}

fn color_space_line(cs: &ColorSpace) -> String {
    let mut line = format!(" {} {}", cs.get_family() as i32, cs.component_count());
    for i in 0..cs.component_count() {
        let (value, min, max) = cs.get_default_value(i as i32);
        line += &format!(" {} {} {}", float(value), float(min), float(max));
    }
    line
}

fn vertex_line(vertex: &MeshVertex) -> String {
    format!(
        " {} {} {} {} {}",
        float(vertex.position.x),
        float(vertex.position.y),
        float(vertex.rgb.red),
        float(vertex.rgb.green),
        float(vertex.rgb.blue)
    )
}

/// What this crate gives for the cases: the lines of the driver.
fn run_cases(cases: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    for (number, line) in cases.lines().enumerate() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut case = Case::new(words(line));
        let kind = case.next();
        match kind.as_str() {
            "ps" => case.run_ps(),
            "psgrid" => case.run_ps_grid(),
            "fn" => case.run_fn(),
            "cs" => case.run_cs(false),
            "csr" => case.run_cs(true),
            "sh" => case.run_sh(),
            "pat" => case.run_pat(),
            _ => panic!("unknown case {kind}"),
        }
        out.extend(case.out.into_iter().map(|line| (number + 1, line)));
    }
    out
}

/// The float of a word of a line, if it is one: eight hex digits, which
/// nothing else in a line is (counts are decimal and short, bytes follow an
/// `x`).
fn float_of(word: &str) -> Option<f32> {
    if word.len() == 8 {
        u32::from_str_radix(word, 16).ok().map(f32::from_bits)
    } else {
        None
    }
}

/// Whether two floats are within four units in the last place.
fn close(a: f32, b: f32) -> bool {
    let ordered = |v: f32| {
        let bits = i64::from(v.to_bits() & 0x7fff_ffff);
        if v.is_sign_negative() { -bits } else { bits }
    };
    (ordered(a) - ordered(b)).abs() <= 4
}

/// Whether a line is the expected one. Off the target the expected values
/// were made on, floats may differ in the last place.
fn same_line(expected: &str, actual: &str) -> bool {
    if expected == actual {
        return true;
    }
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        return false;
    }
    let split =
        |line: &str| -> Vec<String> { line.split([' ', '/']).map(str::to_string).collect() };
    let (expected, actual) = (split(expected), split(actual));
    expected.len() == actual.len()
        && expected.iter().zip(&actual).all(|(e, a)| {
            e == a || matches!((float_of(e), float_of(a)), (Some(e), Some(a)) if close(e, a))
        })
}

fn compare(cases: &str, expected: &str) {
    let actual = run_cases(cases);
    let expected: Vec<&str> = expected.lines().collect();
    let mut failures = Vec::new();
    for (i, (case_line, line)) in actual.iter().enumerate() {
        let want = expected.get(i).copied().unwrap_or("<nothing>");
        if !same_line(want, line) {
            failures.push(format!(
                "case at line {case_line}, answer {}:\n  expected {want}\n  actual   {line}",
                i + 1
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} answers differ:\n{}",
        failures.len(),
        actual.len(),
        failures
            .iter()
            .take(40)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
    assert_eq!(actual.len(), expected.len(), "the number of answers");
    assert!(!actual.is_empty(), "there are cases");
}

#[test]
fn matches_pdfium() {
    compare(
        include_str!("data/cases.txt"),
        include_str!("data/expected.txt"),
    );
}

/// The cases whose answers come from Adobe's CMYK table.
#[test]
fn matches_pdfium_cmyk() {
    compare(
        include_str!("data/cases_cmyk.txt"),
        include_str!("data/expected_cmyk.txt"),
    );
}
