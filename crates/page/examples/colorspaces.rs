// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! Loads every colour space, function, shading and pattern of every PDF file
//! of a directory, and evaluates each on a few inputs.
//!
//! ```text
//! cargo run --offline -p pdfium-rs-page --example colorspaces -- <corpus dir> [seconds per file] [--verbose]
//! ```
//!
//! With `--verbose`, every object that is refused is printed, with its file
//! and its object number (0 for an object inside another).
//!
//! Nothing is compared: this is there to show panics and hangs on real and
//! on damaged files, and how much of what the files have is accepted. For
//! each file that opens,
//!
//! * the resources of every page (and of the forms and patterns in them) are
//!   gone through: /ColorSpace, /Shading, /Pattern, the colour spaces of the
//!   images of /XObject and the functions of /ExtGState;
//! * every object of the file is walked for what the pages do not reach:
//!   arrays that start with the name of a colour space family, and
//!   dictionaries that have a /FunctionType, a /ShadingType or a
//!   /PatternType.
//!
//! A colour space is asked for its default colour and for the colours at the
//! ends and in the middle of its ranges, and converts a short image line. A
//! function is called at the ends and in the middle of its domain. A shading
//! is loaded and, if it is a mesh, read to its end. A file that panics or
//! takes longer than the time limit is reported; the exit status is then 1.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use fpdf_page::colorspace::{ColorSpace, Family, PatternValue};
use fpdf_page::docpagedata::DocPageData;
use fpdf_page::function::Function;
use fpdf_page::meshstream::MeshStream;
use fpdf_page::pattern::Pattern;
use fpdf_page::shadingpattern::{ShadingPattern, ShadingType};
use fxcrt::Matrix;
use fxcrt::stream::FileAccessStream;
use parser::{Dictionary, Document, Object, ObjectWalker, get_page_attr};

/// How many of a kind were loaded and how many were refused.
#[derive(Default, Clone, Copy)]
struct Count {
    loaded: u64,
    refused: u64,
}

/// What a file, or all files, had.
#[derive(Default)]
struct Stats {
    counts: BTreeMap<String, Count>,
    /// Colours asked for, and those that there was no colour for.
    colors: u64,
    no_color: u64,
    image_lines: u64,
    /// Calls of functions, and those that failed.
    calls: u64,
    failed_calls: u64,
    mesh_vertices: u64,
    /// What was refused, for `--verbose`.
    refusals: Vec<String>,
}

impl Stats {
    fn count(&mut self, kind: String, loaded: bool) {
        self.count_object(kind, loaded, None);
    }

    fn count_object(&mut self, kind: String, loaded: bool, obj: Option<&Object>) {
        if !loaded {
            let objnum = obj.map_or(0, Object::get_obj_num);
            self.refusals.push(format!("{kind} (object {objnum})"));
        }
        let count = self.counts.entry(kind).or_default();
        if loaded {
            count.loaded += 1;
        } else {
            count.refused += 1;
        }
    }

    fn add(&mut self, other: &Stats) {
        for (kind, count) in &other.counts {
            let total = self.counts.entry(kind.clone()).or_default();
            total.loaded += count.loaded;
            total.refused += count.refused;
        }
        self.colors += other.colors;
        self.no_color += other.no_color;
        self.image_lines += other.image_lines;
        self.calls += other.calls;
        self.failed_calls += other.failed_calls;
        self.mesh_vertices += other.mesh_vertices;
    }
}

/// The names of the families of colour spaces that are arrays.
const ARRAY_FAMILIES: [&str; 8] = [
    "CalGray",
    "CalRGB",
    "Lab",
    "ICCBased",
    "Indexed",
    "Separation",
    "DeviceN",
    "Pattern",
];

/// What a colour space object says it is, for the summary.
fn family_name_of(obj: &Object) -> String {
    let name = match obj {
        Object::Name(_) => obj.get_string(),
        Object::Array(array) => match array.get_direct_object_at(0) {
            Some(first) if first.is_name() => first.get_string(),
            _ => return "array".to_string(),
        },
        _ => return "other".to_string(),
    };
    let name = String::from_utf8_lossy(name.as_bytes()).into_owned();
    match name.as_str() {
        "DeviceGray" | "G" => "DeviceGray".to_string(),
        "DeviceRGB" | "RGB" => "DeviceRGB".to_string(),
        "DeviceCMYK" | "CMYK" => "DeviceCMYK".to_string(),
        "I" => "Indexed".to_string(),
        _ if ARRAY_FAMILIES.contains(&name.as_str()) => name,
        // A name of the resources, or something that is no colour space.
        _ => "named".to_string(),
    }
}

struct Walk {
    doc: Rc<Document>,
    page_data: Rc<DocPageData>,
    stats: Stats,
    /// The objects that were looked at, by address, and the objects
    /// themselves so that no other object gets one of the addresses.
    seen: HashSet<(u8, usize)>,
    keep: Vec<Object>,
    /// The resource dictionaries that were gone through.
    seen_resources: HashSet<usize>,
    keep_resources: Vec<Rc<Dictionary>>,
}

/// The address of the thing an object is a handle of.
fn address(obj: &Object) -> usize {
    match obj {
        Object::Boolean(o) => Rc::as_ptr(o) as usize,
        Object::Number(o) => Rc::as_ptr(o) as usize,
        Object::String(o) => Rc::as_ptr(o) as usize,
        Object::Name(o) => Rc::as_ptr(o) as usize,
        Object::Array(o) => Rc::as_ptr(o) as usize,
        Object::Dictionary(o) => Rc::as_ptr(o) as usize,
        Object::Stream(o) => Rc::as_ptr(o) as usize,
        Object::Null(o) => Rc::as_ptr(o) as usize,
        Object::Reference(o) => Rc::as_ptr(o) as usize,
    }
}

impl Walk {
    /// Whether this is the first time the object is looked at as `what`.
    fn first_time(&mut self, what: u8, obj: &Object) -> bool {
        if !self.seen.insert((what, address(obj))) {
            return false;
        }
        self.keep.push(obj.clone());
        true
    }

    fn color_space(&mut self, obj: &Object, resources: Option<&Dictionary>) {
        // A name means something else with other resources; an array is
        // the same colour space wherever it is used.
        if !obj.is_name() && !self.first_time(0, obj) {
            return;
        }
        let kind = format!("colour space {}", family_name_of(obj));
        let Some(cs) = self.page_data.get_color_space(Some(obj), resources) else {
            self.stats.count_object(kind, false, Some(obj));
            return;
        };
        self.stats.count(kind, true);
        self.evaluate_color_space(&cs);
    }

    fn evaluate_color_space(&mut self, cs: &ColorSpace) {
        if let Some(profile) = cs.get_icc_profile() {
            let kind = if profile.is_srgb() {
                "ICC profile sRGB"
            } else {
                "ICC profile other"
            };
            self.stats.count(kind.to_string(), profile.is_valid());
        }
        let components = cs.component_count() as usize;
        if let Some(pattern_cs) = cs.as_pattern_cs() {
            let mut value = PatternValue::new();
            value.set_comps(&[0.5; 16]);
            self.stats.colors += 1;
            if pattern_cs.get_pattern_rgb(&value).is_none() {
                self.stats.no_color += 1;
            }
            return;
        }

        let ranges: Vec<(f32, f32, f32)> = (0..components)
            .map(|i| cs.get_default_value(i as i32))
            .collect();
        let mut inputs: Vec<Vec<f32>> = vec![
            cs.create_buf_and_set_default_color(),
            ranges.iter().map(|range| range.1).collect(),
            ranges.iter().map(|range| range.2).collect(),
            ranges
                .iter()
                .map(|range| (range.1 + range.2) / 2.0)
                .collect(),
            vec![-1.0; components],
            vec![1e9; components],
            vec![f32::NAN; components],
        ];
        if let Some(indexed) = cs.as_indexed_cs() {
            let max_index = indexed.get_max_index() as f32;
            inputs.push(vec![max_index]);
            inputs.push(vec![max_index + 1.0]);
        }
        for input in &inputs {
            self.stats.colors += 1;
            if cs.get_rgb(input).is_none() {
                self.stats.no_color += 1;
            }
        }

        if components <= 64 {
            let pixels = 5;
            let src: Vec<u8> = (0..components * pixels)
                .map(|i| (i * 67 % 256) as u8)
                .collect();
            let mut dest = vec![0_u8; pixels * 3];
            cs.translate_image_line(&mut dest, &src, pixels, false);
            if cs.get_family() == Family::DeviceCMYK {
                cs.translate_image_line(&mut dest, &src, pixels, true);
            }
            self.stats.image_lines += 1;
        }
    }

    fn function(&mut self, obj: &Object) {
        if !self.first_time(1, obj) {
            return;
        }
        let function_type = obj
            .get_dict()
            .map_or(-1, |dict| dict.get_integer_for("FunctionType"));
        let kind = format!("function type {function_type}");
        let Some(function) = Function::load(Some(obj.clone())) else {
            self.stats.count_object(kind, false, Some(obj));
            return;
        };
        self.stats.count(kind, true);
        self.evaluate_function(&function);
    }

    fn evaluate_function(&mut self, function: &Function) {
        let inputs = function.input_count() as usize;
        let outputs = function.output_count() as usize;
        if inputs > 64 || outputs > 4096 {
            return;
        }
        let at = |position: f32| -> Vec<f32> {
            (0..inputs)
                .map(|i| {
                    let low = function.get_domain(i * 2);
                    let high = function.get_domain(i * 2 + 1);
                    low + (high - low) * position
                })
                .collect()
        };
        let mut results = vec![0.0_f32; outputs];
        for input in [
            at(0.0),
            at(1.0),
            at(0.5),
            at(0.123),
            at(2.0),
            vec![f32::NAN; inputs],
        ] {
            self.stats.calls += 1;
            if function.call(&input, &mut results).is_none() {
                self.stats.failed_calls += 1;
            }
        }
    }

    fn shading(&mut self, obj: &Object) {
        if !self.first_time(2, obj) {
            return;
        }
        let Some(shading) = self.page_data.get_shading(obj.clone(), &Matrix::IDENTITY) else {
            self.stats
                .count_object("shading (was a tiling pattern)".into(), false, Some(obj));
            return;
        };
        self.load_shading(&shading);
    }

    fn load_shading(&mut self, shading: &ShadingPattern) {
        let declared = shading
            .get_shading_dict()
            .map_or(-1, |dict| dict.get_integer_for("ShadingType"));
        let loaded = shading.load();
        self.stats.count_object(
            format!("shading type {declared}"),
            loaded,
            Some(shading.base().pattern_obj()),
        );
        if !loaded {
            return;
        }
        for function in shading.get_funcs().iter().flatten() {
            self.evaluate_function(function);
        }
        if let Some(cs) = shading.get_cs() {
            self.evaluate_color_space(&cs);
        }
        if shading.is_mesh_shading() {
            self.read_mesh(shading);
        }
    }

    fn read_mesh(&mut self, shading: &ShadingPattern) {
        let stream = shading
            .get_shading_object()
            .and_then(|object| object.as_stream().cloned());
        let (Some(stream), Some(cs)) = (stream, shading.get_cs()) else {
            return;
        };
        let shading_type = shading.get_shading_type();
        let per_row = stream.get_dict().get_integer_for("VerticesPerRow");
        let mut mesh = MeshStream::new(shading_type, &shading.get_funcs(), stream, cs);
        let loaded = mesh.load();
        self.stats
            .count(format!("mesh stream type {}", shading_type as i32), loaded);
        if !loaded {
            return;
        }
        let identity = Matrix::IDENTITY;
        // No more than this many: the data of a mesh can be large.
        for _ in 0..200_000 {
            match shading_type {
                ShadingType::FreeFormGouraudTriangleMesh => {
                    if mesh.read_vertex(&identity).is_none() {
                        break;
                    }
                    self.stats.mesh_vertices += 1;
                }
                ShadingType::LatticeFormGouraudTriangleMesh => {
                    let row = mesh.read_vertex_row(&identity, per_row.clamp(0, 100_000));
                    if row.is_empty() {
                        break;
                    }
                    self.stats.mesh_vertices += row.len() as u64;
                }
                _ => {
                    // A patch: a flag, its points and the colours of its
                    // corners, as the renderer reads them.
                    if mesh.is_eof() || !mesh.can_read_flag() {
                        break;
                    }
                    let flag = mesh.read_flag();
                    let tensor = shading_type == ShadingType::TensorProductPatchMesh;
                    let (points, colors) = match (flag, tensor) {
                        (0, false) => (12, 4),
                        (0, true) => (16, 4),
                        (_, false) => (8, 2),
                        (_, true) => (12, 2),
                    };
                    let mut complete = true;
                    for _ in 0..points {
                        if !mesh.can_read_coords() {
                            complete = false;
                            break;
                        }
                        mesh.read_coords();
                    }
                    for _ in 0..colors {
                        if !complete || !mesh.can_read_color() {
                            complete = false;
                            break;
                        }
                        mesh.read_color();
                    }
                    if !complete {
                        break;
                    }
                    mesh.byte_align();
                    self.stats.mesh_vertices += points;
                }
            }
        }
    }

    fn pattern(&mut self, obj: &Object, depth: u32) {
        if !self.first_time(3, obj) {
            return;
        }
        let pattern = self.page_data.get_pattern(obj.clone(), &Matrix::IDENTITY);
        match pattern {
            None => self.stats.count_object("pattern".into(), false, Some(obj)),
            Some(Pattern::Tiling(tiling)) => {
                // The content of the tile is not parsed here; its
                // parameters and its resources are read.
                let has_content = tiling.load_parameters().is_some();
                self.stats
                    .count_object("tiling pattern".into(), has_content, Some(obj));
                let _ = (tiling.bbox(), tiling.x_step(), tiling.y_step());
                if let Some(resources) = obj.get_dict().and_then(|d| d.get_dict_for("Resources")) {
                    self.resources(&resources, depth + 1);
                }
            }
            Some(Pattern::Shading(shading)) => {
                let _ = (shading.get_background(), shading.get_bbox());
                self.load_shading(&shading);
            }
        }
    }

    /// Everything of a resource dictionary that this crate loads.
    fn resources(&mut self, resources: &Rc<Dictionary>, depth: u32) {
        if depth > 16 || !self.seen_resources.insert(Rc::as_ptr(resources) as usize) {
            return;
        }
        self.keep_resources.push(Rc::clone(resources));

        if let Some(color_spaces) = resources.get_dict_for("ColorSpace") {
            for (_, value) in color_spaces.entries() {
                if let Some(direct) = value.get_direct() {
                    self.color_space(&direct, Some(resources));
                }
            }
        }
        // The device colour spaces, which the resources can redefine.
        for name in ["DeviceGray", "DeviceRGB", "DeviceCMYK", "Pattern"] {
            let name: Object = parser::Name::new(name).into();
            self.color_space(&name, Some(resources));
        }
        if let Some(shadings) = resources.get_dict_for("Shading") {
            for (_, value) in shadings.entries() {
                match value.get_direct() {
                    Some(direct) if direct.is_dictionary() || direct.is_stream() => {
                        self.shading(&direct);
                    }
                    _ => self.stats.count("shading (no dictionary)".into(), false),
                }
            }
        }
        if let Some(patterns) = resources.get_dict_for("Pattern") {
            for (_, value) in patterns.entries() {
                match value.get_direct() {
                    Some(direct) if direct.is_dictionary() || direct.is_stream() => {
                        self.pattern(&direct, depth);
                    }
                    _ => self.stats.count("pattern".into(), false),
                }
            }
        }
        if let Some(xobjects) = resources.get_dict_for("XObject") {
            for (_, value) in xobjects.entries() {
                let Some(dict) = value.get_direct().and_then(|direct| direct.get_dict()) else {
                    continue;
                };
                // An image has a colour space, a form has resources.
                for key in ["ColorSpace", "CS"] {
                    if let Some(cs) = dict.get_direct_object_for(key) {
                        self.color_space(&cs, Some(resources));
                    }
                }
                if let Some(form_resources) = dict.get_dict_for("Resources") {
                    self.resources(&form_resources, depth + 1);
                }
            }
        }
        if let Some(states) = resources.get_dict_for("ExtGState") {
            for (_, value) in states.entries() {
                let Some(dict) = value.get_direct().and_then(|direct| direct.get_dict()) else {
                    continue;
                };
                for key in ["TR", "TR2", "BG", "BG2", "UCR", "UCR2"] {
                    match dict.get_direct_object_for(key) {
                        Some(function) if function.is_dictionary() || function.is_stream() => {
                            self.function(&function);
                        }
                        Some(Object::Array(functions)) => {
                            for i in 0..functions.size().min(4) {
                                if let Some(function) = functions.get_direct_object_at(i)
                                    && (function.is_dictionary() || function.is_stream())
                                {
                                    self.function(&function);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    /// What an object of the file is, whatever uses it.
    fn object(&mut self, obj: &Object) {
        match obj {
            Object::Array(array) => {
                if array.size() >= 2
                    && let Some(first) = array.get_direct_object_at(0)
                    && first.is_name()
                {
                    let name = first.get_string();
                    let name = String::from_utf8_lossy(name.as_bytes()).into_owned();
                    if ARRAY_FAMILIES.contains(&name.as_str()) {
                        self.color_space(obj, None);
                    }
                }
            }
            Object::Dictionary(_) | Object::Stream(_) => {
                let Some(dict) = obj.get_dict() else {
                    return;
                };
                if dict.key_exist("FunctionType") {
                    self.function(obj);
                }
                if dict.key_exist("ShadingType") {
                    self.shading(obj);
                }
                if dict.key_exist("PatternType") {
                    self.pattern(obj, 0);
                }
            }
            _ => {}
        }
    }

    fn run(&mut self) {
        let page_count = self.doc.get_page_count();
        for i in 0..page_count.min(5000) {
            let Some(page) = self.doc.get_page_dictionary(i) else {
                continue;
            };
            if let Some(resources) =
                get_page_attr(&page, "Resources").and_then(|resources| resources.get_dict())
            {
                self.resources(&resources, 0);
            }
        }

        let last_obj_num = self
            .doc
            .get_parser()
            .map_or(0, |parser| parser.get_last_obj_num());
        for objnum in 1..=last_obj_num.min(200_000) {
            let Some(object) = self.doc.get_or_parse_indirect_object(objnum) else {
                continue;
            };
            let mut walker = ObjectWalker::new(object);
            // The dictionary of a stream comes after the stream, as an
            // object of its own: it was looked at with the stream.
            let mut stream_dict = None;
            while let Some(child) = walker.get_next() {
                if let Object::Dictionary(dict) = &child
                    && stream_dict.as_ref().is_some_and(|d| Rc::ptr_eq(d, dict))
                {
                    continue;
                }
                if let Object::Stream(stream) = &child {
                    stream_dict = Some(stream.get_dict());
                }
                self.object(&child);
            }
        }
    }
}

/// The statistics of a file; `None` if it does not open.
fn process(path: &Path) -> Option<Stats> {
    let file = FileAccessStream::create_from_filename(path).ok()?;
    let doc = Document::new(None, Some(DocPageData::new()));
    doc.load_doc(Rc::new(file), &"".into()).ok()?;
    let page_data = DocPageData::from_document(&doc)?;
    let mut walk = Walk {
        doc,
        page_data,
        stats: Stats::default(),
        seen: HashSet::new(),
        keep: Vec::new(),
        seen_resources: HashSet::new(),
        keep_resources: Vec::new(),
    };
    walk.run();
    Some(walk.stats)
}

enum Run {
    Done(Option<Stats>, Duration),
    Panicked,
    TimedOut,
}

fn run_with_limit(path: PathBuf, limit: Duration) -> Run {
    let (sender, receiver) = mpsc::channel();
    let start = Instant::now();
    let handle = std::thread::Builder::new()
        .name("corpus-file".into())
        .stack_size(8 * 1024 * 1024)
        .spawn(move || {
            let stats = process(&path);
            let _ = sender.send(stats);
        });
    let Ok(handle) = handle else {
        return Run::Panicked;
    };
    match receiver.recv_timeout(limit) {
        Ok(stats) => {
            let _ = handle.join();
            Run::Done(stats, start.elapsed())
        }
        Err(mpsc::RecvTimeoutError::Timeout) => Run::TimedOut,
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            let _ = handle.join();
            Run::Panicked
        }
    }
}

fn main() -> ExitCode {
    let verbose = std::env::args().any(|arg| arg == "--verbose");
    let args: Vec<String> = std::env::args().filter(|arg| arg != "--verbose").collect();
    if args.len() < 2 {
        eprintln!("usage: colorspaces <corpus dir> [seconds per file] [--verbose]");
        return ExitCode::from(2);
    }
    let corpus_dir = PathBuf::from(&args[1]);
    let limit = Duration::from_secs(args.get(2).and_then(|s| s.parse().ok()).unwrap_or(20));

    let mut files: Vec<PathBuf> = match std::fs::read_dir(&corpus_dir) {
        Ok(entries) => entries
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| path.is_file())
            .collect(),
        Err(error) => {
            eprintln!("cannot read {}: {error}", corpus_dir.display());
            return ExitCode::from(2);
        }
    };
    files.sort();

    let mut total = Stats::default();
    let mut opened = 0;
    let mut not_opened = 0;
    let mut panicked = 0;
    let mut timed_out = 0;
    let mut slowest: (Duration, String) = (Duration::ZERO, String::new());

    for path in &files {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        match run_with_limit(path.clone(), limit) {
            Run::Done(stats, elapsed) => {
                if elapsed > slowest.0 {
                    slowest = (elapsed, name.clone());
                }
                match stats {
                    Some(stats) => {
                        opened += 1;
                        if verbose {
                            for refusal in &stats.refusals {
                                println!("{name}: refused: {refusal}");
                            }
                        }
                        total.add(&stats);
                    }
                    None => not_opened += 1,
                }
            }
            Run::Panicked => {
                println!("{name}: PANIC");
                panicked += 1;
            }
            Run::TimedOut => {
                println!("{name}: TIMEOUT after {} s", limit.as_secs());
                timed_out += 1;
            }
        }
    }

    println!(
        "{} files: {opened} opened, {not_opened} not opened, {panicked} panicked, {timed_out} timed out",
        files.len()
    );
    println!("{:<34} {:>8} {:>8}", "", "loaded", "refused");
    for (kind, count) in &total.counts {
        println!("{kind:<34} {:>8} {:>8}", count.loaded, count.refused);
    }
    println!(
        "colours asked for: {} ({} without a colour); image lines: {}",
        total.colors, total.no_color, total.image_lines
    );
    println!(
        "function calls: {} ({} failed); mesh vertices and patch points read: {}",
        total.calls, total.failed_calls, total.mesh_vertices
    );
    println!(
        "slowest file: {} ({:.2} s)",
        slowest.1,
        slowest.0.as_secs_f64()
    );

    if panicked == 0 && timed_out == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}
