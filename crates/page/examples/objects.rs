// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! Prints the page objects of the first pages of PDF files, as a program
//! that asks PDFium's public functions (`FPDFPage_*`, `FPDFPageObj_*`) can
//! print them, to compare the two.
//!
//! ```text
//! objects <file.pdf> <max pages>
//! objects <folder with PDF files> <max pages> <output folder>
//! ```
//!
//! For a folder there is one output file for each PDF file, and a line for
//! those that take long or panic. Floats are printed as the hex digits of
//! their bits. With `NOFONTS` in the environment the fonts of the computer
//! are not used, and with `FULL` all points of the paths are printed.

use std::fmt::{self, Write as _};
use std::path::{Path as FilePath, PathBuf};
use std::rc::Rc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use fpdf_page::docpagedata::DocPageData;
use fpdf_page::page::Page;
use fpdf_page::pageobject::PageObject;
use fxcrt::stream::FileAccessStream;
use fxcrt::{FloatRect, Matrix, PointF, Rect};
use fxge::FontMgr;
use fxge::dib::BlendMode;
use fxge::fill_render_options::FillType;
use fxge::path::{PathPoint, PathPointType};
use parser::{Document, Object};

/// How many objects of a page are printed, those in forms included.
const MAX_OBJECTS: usize = 20000;

/// A float as its bits.
struct F(f32);

impl fmt::Display for F {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:08x}", self.0.to_bits())
    }
}

fn rect(rect: &FloatRect) -> String {
    let FloatRect {
        left,
        bottom,
        right,
        top,
    } = *rect;
    format!("{} {} {} {}", F(left), F(bottom), F(right), F(top))
}

fn matrix(m: &Matrix) -> String {
    [m.a, m.b, m.c, m.d, m.e, m.f]
        .map(|v| F(v).to_string())
        .join(" ")
}

/// UTF-16 units as hex digits, up to the first 0.
fn hex_text(text: &str) -> String {
    let hex: String = text
        .encode_utf16()
        .take_while(|unit| *unit != 0)
        .map(|unit| format!("{unit:04x}"))
        .collect();
    if hex.is_empty() { "-".into() } else { hex }
}

fn hex_bytes(bytes: &[u8]) -> String {
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    if hex.is_empty() { "-".into() } else { hex }
}

/// The number of points, their FNV-1a hash and the first of them.
fn segments(points: &[PathPoint]) -> String {
    let full = std::env::var_os("FULL").is_some();
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    let mut add = |value: u32| {
        for byte in value.to_le_bytes() {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3);
        }
    };
    let mut first = String::new();
    for (i, segment) in points.iter().enumerate() {
        let PointF { x, y } = segment.point;
        let kind = match segment.type_ {
            PathPointType::Line => 0,
            PathPointType::Bezier => 1,
            PathPointType::Move => 2,
        } * 2
            + u32::from(segment.close_figure);
        // Adding 0 makes a 0 of a -0.
        add((x + 0.0).to_bits());
        add((y + 0.0).to_bits());
        add(kind);
        if i < 3 || full {
            let _ = write!(first, " {},{},{kind}", F(x), F(y));
        }
    }
    format!(" n={} h={hash:016x}{first}", points.len())
}

/// `FPDFPageObj_HasTransparency`
fn has_transparency(object: &PageObject) -> bool {
    let state = object.general_state();
    if state.get_blend_type() != BlendMode::Normal
        || state.get_soft_mask().is_some()
        || state.get_fill_alpha() != 1.0
        || (object.is_path() && state.get_stroke_alpha() != 1.0)
    {
        return true;
    }
    object.as_form().is_some_and(|form| {
        let transparency = form.form().get_transparency();
        transparency.is_group() || transparency.is_isolated()
    })
}

/// `CPDF_Object::Type`
fn object_type(object: &Object) -> i32 {
    match object {
        Object::Boolean(_) => 1,
        Object::Number(_) => 2,
        Object::String(_) => 3,
        Object::Name(_) => 4,
        Object::Array(_) => 5,
        Object::Dictionary(_) => 6,
        Object::Stream(_) => 7,
        Object::Null(_) => 8,
        Object::Reference(_) => 9,
    }
}

fn color(color_ref: u32, alpha: f32) -> String {
    let alpha = (alpha * 255.0 + 0.5) as u32;
    let [r, g, b, _] = color_ref.to_le_bytes();
    format!("{r} {g} {b} {alpha}")
}

struct Dump {
    out: String,
    budget: usize,
}

impl Dump {
    fn line(&mut self, id: &str, args: fmt::Arguments<'_>) {
        let _ = writeln!(self.out, "{id} {args}");
    }

    fn object(&mut self, object: &PageObject, id: &str) {
        let Some(budget) = self.budget.checked_sub(1) else {
            return;
        };
        self.budget = budget;
        let (kind, object_matrix) = match object {
            PageObject::Text(text) => ("text", Some(text.get_text_matrix())),
            PageObject::Path(path) => ("path", Some(*path.matrix())),
            PageObject::Image(image) => ("image", Some(*image.matrix())),
            PageObject::Shading(_) => ("shading", None),
            PageObject::Form(form) => ("form", Some(*form.form_matrix())),
        };
        self.line(id, format_args!("{kind}"));
        self.line(id, format_args!("bounds {}", rect(object.get_rect())));
        if let Some(object_matrix) = &object_matrix {
            self.line(id, format_args!("matrix {}", matrix(object_matrix)));
        }
        let transparency = i32::from(has_transparency(object));
        self.line(id, format_args!("transp {transparency}"));
        let (colors, general) = (object.color_state(), object.general_state());
        if colors.has_ref() {
            let fill = color(colors.get_fill_color_ref(), general.get_fill_alpha());
            self.line(id, format_args!("fill {fill}"));
            let stroke = color(colors.get_stroke_color_ref(), general.get_stroke_alpha());
            self.line(id, format_args!("stroke {stroke}"));
        }
        let graph = object.graph_state();
        let dashes = graph.line_dash_array();
        let dash: String = dashes.iter().map(|dash| format!(" {}", F(*dash))).collect();
        self.line(
            id,
            format_args!(
                "line {} join={} cap={} dash={}{dash} phase={}",
                F(graph.line_width()),
                graph.line_join() as i32,
                graph.line_cap() as i32,
                dashes.len(),
                F(graph.line_dash_phase()),
            ),
        );
        let clip = object.clip_path();
        if clip.has_ref() {
            self.line(id, format_args!("clip {}", clip.get_path_count()));
            for i in 0..clip.get_path_count() {
                let path = clip.get_path(i).unwrap();
                let segments = segments(path.get_points());
                self.line(id, format_args!("clip.{i}{segments}"));
            }
        } else {
            self.line(id, format_args!("clip -1"));
        }
        self.marks(object, id);

        match object {
            PageObject::Path(path) => {
                let fill = match path.filltype() {
                    FillType::NoFill => 0,
                    FillType::EvenOdd => 1,
                    FillType::Winding => 2,
                };
                let stroke = i32::from(path.stroke());
                let segments = segments(path.path().get_points());
                self.line(
                    id,
                    format_args!("path fill={fill} stroke={stroke}{segments}"),
                );
            }
            PageObject::Image(image) => {
                let image = image.get_image().unwrap();
                let filter = image
                    .get_stream()
                    .get_dict()
                    .get_direct_object_for("Filter");
                let filters: Vec<_> = match &filter {
                    Some(Object::Array(array)) => (0..array.size())
                        .map(|i| array.get_byte_string_at(i))
                        .collect(),
                    Some(Object::Name(_)) => filter.iter().map(|name| name.get_string()).collect(),
                    _ => vec![],
                };
                let names: String = filters.iter().map(|name| format!(" {name}")).collect();
                self.line(
                    id,
                    format_args!(
                        "image {}x{} raw={} filters={}{names}",
                        image.get_pixel_width(),
                        image.get_pixel_height(),
                        image.get_stream().get_raw_size(),
                        filters.len(),
                    ),
                );
            }
            PageObject::Text(text) => {
                let font = text.get_font().unwrap();
                self.line(
                    id,
                    format_args!(
                        "font size={} mode={} embedded={} base={}",
                        F(text.get_font_size()),
                        text.get_text_render_mode() as i32,
                        i32::from(font.is_embedded()),
                        hex_bytes(font.get_base_font_name()),
                    ),
                );
                let string: String = text
                    .get_char_codes()
                    .iter()
                    .map(|&code| match font.unicode_from_char_code(code) {
                        // As text extraction does it.
                        unicode if unicode.is_empty() => {
                            char::from_u32(code).unwrap_or('\0').to_string()
                        }
                        unicode => unicode,
                    })
                    .collect();
                self.line(id, format_args!("text {}", hex_text(&string)));
            }
            PageObject::Form(form) => {
                let objects = form.form().page_objects();
                self.line(id, format_args!("form {}", objects.len()));
                for (i, object) in objects.iter().enumerate() {
                    self.object(object, &format!("{id}.{i}"));
                }
            }
            PageObject::Shading(_) => {}
        }
    }

    fn marks(&mut self, object: &PageObject, id: &str) {
        let marks = object.get_content_marks();
        self.line(
            id,
            format_args!(
                "marks {} mcid={}",
                marks.count_items(),
                marks.get_marked_content_id()
            ),
        );
        for i in 0..marks.count_items() {
            let mark = marks.get_item(i).unwrap();
            let name = hex_text(&mark.get_name().to_string());
            let params = mark.get_param();
            let entries = params.as_ref().map_or(vec![], |params| params.entries());
            let mut line = format!("mark.{i} {name} params={}", entries.len());
            for (key, value) in entries.iter().take(20) {
                let _ = write!(line, " {}", hex_text(&key.to_string()));
                if !key.iter().all(|byte| (1..=126).contains(byte)) {
                    continue;
                }
                let _ = write!(line, ":{}", object_type(value));
                let direct = params
                    .as_ref()
                    .and_then(|dict| dict.get_direct_object_for(key));
                match (value, &direct) {
                    (Object::Number(_), Some(value)) => {
                        let _ = write!(line, "={}", F(value.get_number()));
                    }
                    (Object::String(_), Some(value)) => {
                        let _ = write!(line, "={}", hex_bytes(&value.get_string()));
                    }
                    _ => {}
                }
            }
            self.line(id, format_args!("{line}"));
        }
    }

    fn page(&mut self, page: &Page, id: &str) {
        self.line(
            id,
            format_args!(
                "size {} {}",
                F(page.get_page_width()),
                F(page.get_page_height())
            ),
        );
        self.line(id, format_args!("rotate {}", page.get_page_rotation()));
        let transparency = i32::from(page.background_alpha_needed());
        self.line(id, format_args!("transp {transparency}"));
        self.line(id, format_args!("bbox {}", rect(page.get_bbox())));
        for rotation in 0..4 {
            let points: String = [(0.0, 0.0), (700.0, 0.0), (0.0, 900.0)]
                .iter()
                .map(|&(x, y)| {
                    let rect = Rect::new(0, 0, 700, 900);
                    let point = page.device_to_page(&rect, rotation, PointF::new(x, y));
                    format!(" {} {}", F(point.x), F(point.y))
                })
                .collect();
            self.line(id, format_args!("device.{rotation}{points}"));
        }
        for name in ["MediaBox", "CropBox", "BleedBox", "TrimBox", "ArtBox"] {
            if let Some(array) = page.get_dict().get_array_for(name) {
                let [l, b, r, t] = [0, 1, 2, 3].map(|i| F(array.get_float_at(i)));
                self.line(id, format_args!("{name} {l} {b} {r} {t}"));
            }
        }
        self.line(id, format_args!("objects {}", page.get_page_object_count()));
        self.budget = MAX_OBJECTS;
        for (i, object) in page.page_objects().iter().enumerate() {
            self.object(object, &format!("{id}.{i}"));
        }
    }
}

fn dump(file: &FilePath, max_pages: i32) -> String {
    let mut dump = Dump {
        out: String::new(),
        budget: 0,
    };
    let font_mgr = if std::env::var_os("NOFONTS").is_some() {
        FontMgr::with_system_fonts(Some(&[]))
    } else {
        FontMgr::with_system_fonts(None)
    };
    let page_data = DocPageData::with_font_mgr(Rc::new(font_mgr));
    let doc = Document::new(None, Some(page_data));
    let loaded = FileAccessStream::create_from_filename(file)
        .is_ok_and(|stream| doc.load_doc(Rc::new(stream), &"".into()).is_ok());
    if !loaded {
        return "noload\n".into();
    }
    let count = doc.get_page_count();
    let _ = writeln!(dump.out, "pages {count}");
    for i in 0..count.min(max_pages) {
        let id = format!("p{i}");
        match Page::load(&doc, i) {
            Some(mut page) => {
                page.parse_content();
                dump.page(&page, &id);
            }
            None => dump.line(&id, format_args!("nopage")),
        }
    }
    dump.out
}

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let (Some(path), Some(max_pages)) = (args.first(), args.get(1)) else {
        eprintln!("objects <file.pdf> <max pages>, or <folder> <max pages> <output folder>");
        return;
    };
    let path = PathBuf::from(path);
    let max_pages: i32 = max_pages.parse().expect("a number of pages");
    let Some(out) = args.get(2).map(PathBuf::from) else {
        print!("{}", dump(&path, max_pages));
        return;
    };

    let mut files: Vec<_> = std::fs::read_dir(&path)
        .expect("a folder")
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|file| file.extension().is_some_and(|extension| extension == "pdf"))
        .collect();
    files.sort();
    std::fs::create_dir_all(&out).expect("the output folder");
    let next = AtomicUsize::new(0);
    // What each thread is at, for files that never end.
    let current: Vec<_> = (0..std::thread::available_parallelism().map_or(4, |n| n.get().min(4)))
        .map(|_| Mutex::new(None::<(PathBuf, Instant)>))
        .collect();
    let running = AtomicUsize::new(current.len());
    std::thread::scope(|scope| {
        for slot in &current {
            let (files, next, out, running) = (&files, &next, &out, &running);
            // The size of the main thread's stack.
            let builder = std::thread::Builder::new().stack_size(8 << 20);
            let run = move || {
                while let Some(file) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let start = Instant::now();
                    *slot.lock().unwrap() = Some((file.clone(), start));
                    let result = std::panic::catch_unwind(|| dump(file, max_pages));
                    *slot.lock().unwrap() = None;
                    if start.elapsed() > Duration::from_secs(1) {
                        println!("{} took {:?}", file.display(), start.elapsed());
                    }
                    let text = result.unwrap_or_else(|_| {
                        println!("{} PANIC", file.display());
                        "panic\n".into()
                    });
                    let folder = file.parent().and_then(|folder| folder.file_name());
                    let name = format!(
                        "{}__{}.txt",
                        folder.unwrap_or_default().display(),
                        file.file_name().unwrap_or_default().display()
                    );
                    std::fs::write(out.join(name), text).expect("an output file");
                }
                running.fetch_sub(1, Ordering::Relaxed);
            };
            builder.spawn_scoped(scope, run).expect("a thread");
        }
        while running.load(Ordering::Relaxed) > 0 {
            std::thread::sleep(Duration::from_millis(100));
            for slot in &current {
                if let Some((file, start)) = &*slot.lock().unwrap()
                    && start.elapsed() > Duration::from_secs(50)
                {
                    println!("{} HANGS", file.display());
                    std::process::exit(1);
                }
            }
        }
    });
    println!("{} files", files.len());
}
