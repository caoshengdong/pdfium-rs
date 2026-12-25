//----------------------------------------------------------------------------
// Anti-Grain Geometry - Version 2.3
// Copyright (C) 2002-2005 Maxim Shemanarev (http://www.antigrain.com)
//
// Permission to copy, use, modify, sell and distribute this software
// is granted provided this copyright notice appears in all copies.
// This software is provided "as is" without express or implied
// warranty, and with no claim as to its suitability for any purpose.
//
//----------------------------------------------------------------------------
// Contact: mcseem@antigrain.com
//          mcseemagg@yahoo.com
//          http://www.antigrain.com
//----------------------------------------------------------------------------

//! Compares the port with PDFium's own third_party/agg23.
//!
//! PDFium has no tests of AGG, so the reference was made from its C++:
//! `tests/data/ref/driver.cpp`, built by `tests/data/ref/build.sh` against
//! the sources of PDFium, ran the cases of `tests/data/cases.txt` (written
//! by `tests/data/ref/gen_cases.py`, which describes their format) and wrote
//! `tests/data/expected.bin`. This test runs the same cases through the port
//! the same way and wants the same bytes: for every case the vertices that
//! reached the rasterizer, its sorted cells, the spans of every scanline,
//! and the gray buffer that was drawn into.
//!
//! `AGG_TRACE=<case> cargo test -p pdfium-rs-agg --test reference` prints
//! what a case does, in the format `driver cases.txt out.bin <case>` prints
//! it, so that the two can be compared line by line.

use agg::{
    BaseRenderer, CoverType, Curve4, Curve4Div, Curve4Points, FillingRule, Gray8, InnerJoin,
    LineCap, LineJoin, PathStorage, PixfmtGray8, RasterizerScanlineAa, Rect, RectBase,
    RendererBase, RendererScanlineAa, RenderingBuffer, ScanlineHitTest, ScanlineRenderer,
    ScanlineU8, SpanGenerator, VertexSource, clip_liang_barsky, clipping_flags, is_stop,
    render_scanlines,
};
use agg::{
    ConvDash, ConvStroke, PodDeque, PointType, VertexDist, calc_distance, stroke_calc_arc,
    stroke_calc_cap,
};

const CASES: &str = include_str!("data/cases.txt");
const EXPECTED: &[u8] = include_bytes!("data/expected.bin");

/// FNV-1a, as `Hash` of the driver.
struct Hash(u64);

impl Hash {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    fn byte(&mut self, b: u8) {
        self.0 ^= u64::from(b);
        self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
    }

    fn u32(&mut self, v: u32) {
        for b in v.to_le_bytes() {
            self.byte(b);
        }
    }
}

/// `Blob` of the driver: what a case leaves behind.
#[derive(Default)]
struct Blob(Vec<u8>);

impl Blob {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }

    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }

    fn u64(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
}

/// `Tee` of the driver: passes a vertex source on and hashes what goes
/// through.
struct Tee<'a, VS: VertexSource + ?Sized> {
    src: &'a mut VS,
    count: u32,
    hash: Hash,
    trace: bool,
}

impl<'a, VS: VertexSource + ?Sized> Tee<'a, VS> {
    fn new(src: &'a mut VS, trace: bool) -> Self {
        Self {
            src,
            count: 0,
            hash: Hash::new(),
            trace,
        }
    }

    fn record(&self, blob: &mut Blob) {
        blob.u32(self.count);
        blob.u64(self.hash.0);
        if self.trace {
            eprintln!(" vertices {} {:016x}", self.count, self.hash.0);
        }
    }
}

impl<VS: VertexSource + ?Sized> VertexSource for Tee<'_, VS> {
    fn rewind(&mut self, path_id: u32) {
        self.src.rewind(path_id);
    }

    fn vertex(&mut self, x: &mut f32, y: &mut f32) -> u32 {
        let cmd = self.src.vertex(x, y);
        if !is_stop(cmd) {
            self.count += 1;
            self.hash.u32(cmd);
            self.hash.u32(x.to_bits());
            self.hash.u32(y.to_bits());
            if self.trace {
                eprintln!(
                    "  v {} {:08x} {:08x} ({} {})",
                    cmd,
                    x.to_bits(),
                    y.to_bits(),
                    x,
                    y
                );
            }
        }
        cmd
    }
}

/// `RendererScanLineAaOffset` of core/fxge/agg/cfx_agg_devicedriver.cpp, as
/// the driver has it: it also hashes the spans it is given.
struct RendererScanLineAaOffset<'a, 'p, 'r, 'b> {
    ren: &'a mut RendererBase<'p, PixfmtGray8<'r, 'b>>,
    color: Gray8,
    left: u32,
    top: u32,
    span_count: u32,
    hash: Hash,
    trace: bool,
}

impl ScanlineRenderer<ScanlineU8> for RendererScanLineAaOffset<'_, '_, '_, '_> {
    fn prepare(&mut self, _max_span_len: u32) {}

    fn render(&mut self, sl: &ScanlineU8) {
        let y = sl.y();
        for span in sl.begin() {
            let x = i32::from(span.x);
            let covers = sl.covers(span);
            self.span_count += 1;
            self.hash.u32(y as u32);
            self.hash.u32(i32::from(span.x) as u32);
            self.hash.u32(i32::from(span.len) as u32);
            let len = usize::try_from(span.len).unwrap_or(0);
            for &c in &covers[..len] {
                self.hash.byte(c);
            }
            if self.trace {
                let shown: Vec<String> = covers[..len.min(40)].iter().map(u8::to_string).collect();
                let sep = if shown.is_empty() { "" } else { " " };
                eprintln!(
                    "  s y={} x={} len={}:{}{}",
                    y,
                    span.x,
                    span.len,
                    sep,
                    shown.join(" ")
                );
            }
            // x - left_ and y - top_ are unsigned in the original.
            let dx = (x as u32).wrapping_sub(self.left) as i32;
            let dy = (y as u32).wrapping_sub(self.top) as i32;
            if span.len > 0 {
                self.ren
                    .blend_solid_hspan(dx, dy, i32::from(span.len), &self.color, covers);
            } else {
                self.ren.blend_hline(
                    dx,
                    dy,
                    x.wrapping_sub(i32::from(span.len)).wrapping_sub(1),
                    &self.color,
                    covers.first().copied().unwrap_or(0),
                );
            }
        }
    }
}

/// `TestBaseRenderer` of the driver, for `renderer_scanline_aa`.
struct TestBaseRenderer<'a, 'r, 'b> {
    ren: &'a mut PixfmtGray8<'r, 'b>,
    clip: Rect,
}

impl BaseRenderer for TestBaseRenderer<'_, '_, '_> {
    type ColorType = Gray8;

    fn first_clip_box(&mut self) {}

    fn next_clip_box(&mut self) -> bool {
        false
    }

    fn xmin(&self) -> i32 {
        self.clip.x1
    }

    fn ymin(&self) -> i32 {
        self.clip.y1
    }

    fn xmax(&self) -> i32 {
        self.clip.x2
    }

    fn ymax(&self) -> i32 {
        self.clip.y2
    }

    fn blend_color_hspan_no_clip(
        &mut self,
        x: i32,
        y: i32,
        len: u32,
        colors: &[Gray8],
        covers: Option<&[CoverType]>,
        cover: CoverType,
    ) {
        for i in 0..len as usize {
            let c = covers.map_or(cover, |covers| covers[i]);
            self.ren.blend_pixel(x + i as i32, y, &colors[i], c);
        }
    }
}

/// `TestSpanGenerator` of the driver.
#[derive(Default)]
struct TestSpanGenerator {
    colors: Vec<Gray8>,
    prepared: u32,
}

impl SpanGenerator for TestSpanGenerator {
    type ColorType = Gray8;

    fn prepare(&mut self, max_span_len: u32) {
        self.colors.resize(max_span_len as usize, Gray8::default());
        self.prepared = max_span_len;
    }

    fn generate(&mut self, x: i32, y: i32, len: u32) -> &[Gray8] {
        for i in 0..len {
            let px = (x + i as i32) as u32;
            self.colors[i as usize] = Gray8::new(
                px.wrapping_mul(7).wrapping_add((y as u32).wrapping_mul(13)),
                255 - (px.wrapping_mul(3) & 127),
            );
        }
        &self.colors
    }
}

fn parse_float(t: &str) -> f32 {
    match t.strip_prefix('x') {
        Some(hex) => f32::from_bits(u32::from_str_radix(hex, 16).expect("hex float")),
        None => t.parse().unwrap_or_else(|_| panic!("bad float {t}")),
    }
}

fn parse_int(t: &str) -> i32 {
    t.parse::<i64>().unwrap_or_else(|_| panic!("bad int {t}")) as i32
}

struct Args<'a> {
    t: &'a [&'a str],
    i: usize,
}

impl<'a> Args<'a> {
    fn new(t: &'a [&'a str]) -> Self {
        Self { t, i: 1 }
    }

    fn next(&mut self) -> &'a str {
        let v = self.t[self.i];
        self.i += 1;
        v
    }

    fn f(&mut self) -> f32 {
        parse_float(self.next())
    }

    fn i(&mut self) -> i32 {
        parse_int(self.next())
    }
}

/// `CFX_Matrix` of the driver's stub.
#[derive(Clone, Copy)]
struct Matrix {
    a: f32,
    b: f32,
    c: f32,
    d: f32,
    e: f32,
    f: f32,
}

impl Matrix {
    /// `CFX_Matrix::Transform`
    fn transform(&self, x: f32, y: f32) -> (f32, f32) {
        (
            self.a * x + self.c * y + self.e,
            self.b * x + self.d * y + self.f,
        )
    }
}

fn read_matrix(a: &mut Args) -> Option<Matrix> {
    let first = a.next();
    if first == "none" {
        return None;
    }
    Some(Matrix {
        a: parse_float(first),
        b: a.f(),
        c: a.f(),
        d: a.f(),
        e: a.f(),
        f: a.f(),
    })
}

struct StrokeParams {
    width: f32,
    join: LineJoin,
    cap: LineCap,
    miter: f32,
    inner: InnerJoin,
    inner_limit: f32,
    scale: f32,
    matrix: Option<Matrix>,
}

fn read_stroke(a: &mut Args) -> StrokeParams {
    let width = a.f();
    let join = match a.next() {
        "miter" => LineJoin::Miter,
        "revert" => LineJoin::MiterRevert,
        "mround" => LineJoin::MiterRound,
        "round" => LineJoin::Round,
        "bevel" => LineJoin::Bevel,
        other => panic!("bad join {other}"),
    };
    let cap = match a.next() {
        "butt" => LineCap::Butt,
        "square" => LineCap::Square,
        "round" => LineCap::Round,
        other => panic!("bad cap {other}"),
    };
    let miter = a.f();
    let inner = match a.next() {
        "bevel" => InnerJoin::Bevel,
        "miter" => InnerJoin::Miter,
        "jag" => InnerJoin::Jag,
        "round" => InnerJoin::Round,
        other => panic!("bad inner join {other}"),
    };
    let inner_limit = a.f();
    let scale = a.f();
    let matrix = read_matrix(a);
    StrokeParams {
        width,
        join,
        cap,
        miter,
        inner,
        inner_limit,
        scale,
        matrix,
    }
}

fn set_stroke<VS: VertexSource + ?Sized>(s: &mut ConvStroke<'_, VS>, p: &StrokeParams) {
    s.set_line_join(p.join);
    s.set_line_cap(p.cap);
    s.set_miter_limit(p.miter);
    s.set_inner_join(p.inner);
    s.set_inner_miter_limit(p.inner_limit);
    s.set_approximation_scale(p.scale);
    s.set_width(p.width);
}

fn read_dash<VS: VertexSource + ?Sized>(a: &mut Args, d: &mut ConvDash<'_, VS>) {
    let phase = a.next();
    let shorten = a.f();
    let n = a.i();
    for _ in 0..n {
        d.add_dash(a.f());
    }
    d.set_shorten(shorten);
    if phase != "nostart" {
        assert!(
            d.dash_start(parse_float(phase)),
            "the original would have ended the process"
        );
    }
}

fn add_transformed<VS: VertexSource + ?Sized>(
    ras: &mut RasterizerScanlineAa,
    vs: &mut VS,
    matrix: Option<Matrix>,
) {
    match matrix {
        Some(m) => ras.add_path_transformed(vs, Some(&|x, y| m.transform(x, y)), 0),
        None => ras.add_path_transformed(vs, None, 0),
    }
}

fn run_case(lines: &[Vec<&str>], trace: bool) -> Vec<u8> {
    let mut blob = Blob::default();
    let mut head = Args::new(&lines[0]);
    let w = head.i() as u32;
    let h = head.i() as u32;
    let fill = head.i();
    let flip = head.i();
    let mut buf = vec![fill as u8; w as usize * h as usize];
    {
        let stride = if flip != 0 { -(w as i32) } else { w as i32 };
        let mut rbuf = RenderingBuffer::new(&mut buf, w, h, stride);
        let mut pixf = PixfmtGray8::new(&mut rbuf);
        let mut base = RendererBase::new(&mut pixf);

        let mut path = PathStorage::new();
        let mut ras = RasterizerScanlineAa::new();

        for line in &lines[1..] {
            let mut a = Args::new(line);
            if trace {
                eprintln!("{}", line.join(" "));
            }
            match line[0] {
                "path" => path = PathStorage::new(),
                "M" => {
                    let (x, y) = (a.f(), a.f());
                    path.move_to(x, y);
                }
                "L" => {
                    let (x, y) = (a.f(), a.f());
                    path.line_to(x, y);
                }
                "C" => {
                    // As BuildAggPath does for a Bezier segment.
                    let (mut x0, mut y0) = (0.0, 0.0);
                    path.last_vertex(&mut x0, &mut y0);
                    let (x1, y1, x2, y2, x3, y3) = (a.f(), a.f(), a.f(), a.f(), a.f(), a.f());
                    let mut curve = Curve4::from_points(x0, y0, x1, y1, x2, y2, x3, y3);
                    path.add_path(&mut curve, 0, true);
                }
                "K" => {
                    let (x1, y1, x2, y2, x3, y3) = (a.f(), a.f(), a.f(), a.f(), a.f(), a.f());
                    path.curve4(x1, y1, x2, y2, x3, y3);
                }
                "V" => {
                    let (x, y) = (a.f(), a.f());
                    path.add_vertex(x, y, a.i() as u32);
                }
                "Z" => path.end_poly(),
                "pathhash" => {
                    let mut hash = Hash::new();
                    for i in 0..path.total_vertices() {
                        let (mut x, mut y) = (0.0, 0.0);
                        let cmd = path.vertex_at(i, &mut x, &mut y);
                        hash.u32(cmd);
                        hash.u32(x.to_bits());
                        hash.u32(y.to_bits());
                        if trace {
                            eprintln!(
                                "  p {} {:08x} {:08x} ({} {})",
                                cmd,
                                x.to_bits(),
                                y.to_bits(),
                                x,
                                y
                            );
                        }
                    }
                    let (mut lx, mut ly, mut px, mut py) = (-1.0f32, -1.0f32, -1.0f32, -1.0f32);
                    let lc = path.last_vertex(&mut lx, &mut ly);
                    let pc = path.prev_vertex(&mut px, &mut py);
                    blob.u32(path.total_vertices());
                    blob.u64(hash.0);
                    blob.u32(lc);
                    blob.u32(lx.to_bits());
                    blob.u32(ly.to_bits());
                    blob.u32(pc);
                    blob.u32(px.to_bits());
                    blob.u32(py.to_bits());
                }
                "ras" => ras = RasterizerScanlineAa::new(),
                "rreset" => ras.reset(),
                "clip" => {
                    let (x1, y1, x2, y2) = (a.f(), a.f(), a.f(), a.f());
                    ras.clip_box(x1, y1, x2, y2);
                }
                "rule" => ras.filling_rule(if a.next() == "eo" {
                    FillingRule::EvenOdd
                } else {
                    FillingRule::NonZero
                }),
                "mv" => {
                    let (x, y) = (a.i(), a.i());
                    ras.move_to(x, y);
                }
                "ln" => {
                    let (x, y) = (a.i(), a.i());
                    ras.line_to(x, y);
                }
                "cl" => ras.close_polygon(),
                "av" => {
                    let (x, y) = (a.f(), a.f());
                    ras.add_vertex(x, y, a.i() as u32);
                }
                "add" => {
                    let mut tee = Tee::new(&mut path, trace);
                    ras.add_path(&mut tee, 0);
                    tee.record(&mut blob);
                }
                "addt" => {
                    let m = read_matrix(&mut a);
                    let mut tee = Tee::new(&mut path, trace);
                    add_transformed(&mut ras, &mut tee, m);
                    tee.record(&mut blob);
                }
                "stroke" => {
                    let p = read_stroke(&mut a);
                    let mut stroke = ConvStroke::<PathStorage>::new(&mut path);
                    set_stroke(&mut stroke, &p);
                    let mut tee = Tee::new(&mut stroke, trace);
                    add_transformed(&mut ras, &mut tee, p.matrix);
                    tee.record(&mut blob);
                }
                "dstroke" => {
                    let mut dash = ConvDash::<PathStorage>::new(&mut path);
                    read_dash(&mut a, &mut dash);
                    let p = read_stroke(&mut a);
                    let mut stroke = ConvStroke::<ConvDash<PathStorage>>::new(&mut dash);
                    set_stroke(&mut stroke, &p);
                    let mut tee = Tee::new(&mut stroke, trace);
                    add_transformed(&mut ras, &mut tee, p.matrix);
                    tee.record(&mut blob);
                }
                "dashonly" => {
                    let mut dash = ConvDash::<PathStorage>::new(&mut path);
                    read_dash(&mut a, &mut dash);
                    let mut tee = Tee::new(&mut dash, trace);
                    ras.add_path(&mut tee, 0);
                    tee.record(&mut blob);
                }
                op @ ("render" | "rensl") => {
                    let no_smooth = a.next() == "nosmooth";
                    let rewound = ras.rewind_scanlines();
                    blob.u8(u8::from(rewound));
                    if rewound {
                        let mut hash = Hash::new();
                        let mut n = 0u32;
                        let outline = ras.outline();
                        for y in ras.min_y()..=ras.max_y() {
                            let cells = outline.scanline_cells(y as u32);
                            assert_eq!(cells.len() as u32, outline.scanline_num_cells(y as u32));
                            for &index in cells {
                                let c = outline.cell(index);
                                hash.u32(c.x as u32);
                                hash.u32(c.y as u32);
                                hash.u32(c.cover as u32);
                                hash.u32(c.area as u32);
                                n += 1;
                                if trace && n < 4000 {
                                    eprintln!("  c {} {} {} {}", c.x, c.y, c.cover, c.area);
                                }
                            }
                        }
                        blob.u32(outline.total_cells());
                        blob.u32(n);
                        blob.u64(hash.0);
                        blob.u32(ras.min_x() as u32);
                        blob.u32(ras.min_y() as u32);
                        blob.u32(ras.max_x() as u32);
                        blob.u32(ras.max_y() as u32);
                        if trace {
                            eprintln!(
                                " cells {} {} {:016x} box {} {} {} {}",
                                outline.total_cells(),
                                n,
                                hash.0,
                                ras.min_x(),
                                ras.min_y(),
                                ras.max_x(),
                                ras.max_y()
                            );
                        }
                    }
                    let mut scanline = ScanlineU8::new();
                    if op == "render" {
                        let v = a.i() as u32;
                        let alpha = a.i() as u32;
                        let left = a.i();
                        let top = a.i();
                        let mut final_render = RendererScanLineAaOffset {
                            ren: &mut base,
                            color: Gray8::new(v, alpha),
                            left: left as u32,
                            top: top as u32,
                            span_count: 0,
                            hash: Hash::new(),
                            trace,
                        };
                        render_scanlines(&mut ras, &mut scanline, &mut final_render, no_smooth);
                        blob.u32(final_render.span_count);
                        blob.u64(final_render.hash.0);
                        if trace {
                            eprintln!(
                                " spans {} {:016x}",
                                final_render.span_count, final_render.hash.0
                            );
                        }
                    } else {
                        let pixf = base.ren_mut();
                        let clip =
                            Rect::new(1, 2, pixf.width() as i32 - 3, pixf.height() as i32 - 2);
                        let mut test_base = TestBaseRenderer { ren: pixf, clip };
                        let mut span_gen = TestSpanGenerator::default();
                        {
                            let mut ren = RendererScanlineAa::new(&mut test_base, &mut span_gen);
                            render_scanlines(&mut ras, &mut scanline, &mut ren, no_smooth);
                        }
                        blob.u32(span_gen.prepared);
                    }
                }
                "hit" => {
                    let (x, y) = (a.i(), a.i());
                    let mut hit = false;
                    let found = ras.navigate_scanline(y);
                    if found {
                        let mut sl = ScanlineHitTest::new(x);
                        ras.sweep_scanline(&mut sl, false);
                        hit = sl.hit();
                    }
                    blob.u8((if found { 2 } else { 0 }) | u8::from(hit));
                }
                "clipi" => {
                    let (x1, y1, x2, y2) = (a.i(), a.i(), a.i(), a.i());
                    let (bx1, by1, bx2, by2) = (a.i(), a.i(), a.i(), a.i());
                    let clip = RectBase::new(bx1, by1, bx2, by2);
                    let mut cx = [0i32; 4];
                    let mut cy = [0i32; 4];
                    let f1 = clipping_flags(x1, y1, &clip);
                    let f2 = clipping_flags(x2, y2, &clip);
                    let np = clip_liang_barsky(x1, y1, x2, y2, &clip, &mut cx, &mut cy);
                    blob.u32(f1);
                    blob.u32(f2);
                    blob.u32(np);
                    for i in 0..np as usize {
                        blob.u32(cx[i] as u32);
                        blob.u32(cy[i] as u32);
                    }
                }
                "clipf" => {
                    let (x1, y1, x2, y2) = (a.f(), a.f(), a.f(), a.f());
                    let (bx1, by1, bx2, by2) = (a.f(), a.f(), a.f(), a.f());
                    let clip = RectBase::new(bx1, by1, bx2, by2);
                    let mut cx = [0f32; 4];
                    let mut cy = [0f32; 4];
                    let f1 = clipping_flags(x1, y1, &clip);
                    let f2 = clipping_flags(x2, y2, &clip);
                    let np = clip_liang_barsky(x1, y1, x2, y2, &clip, &mut cx, &mut cy);
                    blob.u32(f1);
                    blob.u32(f2);
                    blob.u32(np);
                    for i in 0..np as usize {
                        blob.u32(cx[i].to_bits());
                        blob.u32(cy[i].to_bits());
                    }
                }
                "curve" => {
                    let mut c = [0f32; 8];
                    for v in &mut c {
                        *v = a.f();
                    }
                    let mut curve =
                        Curve4::from_points(c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]);
                    let mut tee = Tee::new(&mut curve, trace);
                    let (mut x, mut y) = (0.0, 0.0);
                    tee.rewind(0);
                    while !is_stop(tee.vertex(&mut x, &mut y)) {}
                    tee.record(&mut blob);
                    // And the points with their flags, through curve4_div.
                    let div = Curve4Div::from_curve4_points(&Curve4Points::new(
                        c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7],
                    ));
                    let mut hash = Hash::new();
                    for p in div.points().iter() {
                        hash.u32(p.x.to_bits());
                        hash.u32(p.y.to_bits());
                        hash.u32(p.flag);
                    }
                    blob.u32(div.points().size());
                    blob.u64(hash.0);
                }
                "arcs" => {
                    // stroke_calc_arc and stroke_calc_cap on their own, with
                    // numbers that need no math library to make.
                    let n = a.i();
                    let mut state = a.i() as u32;
                    let mut next = || {
                        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                        (state >> 8) as f32 / 16_777_216.0
                    };
                    let mut hash = Hash::new();
                    let mut count = 0u32;
                    let mut out: PodDeque<PointType, 6> = PodDeque::new();
                    for _ in 0..n {
                        let x = next() * 40.0;
                        let y = next() * 40.0;
                        let width = 0.1 + next() * 20.0;
                        let dx1 = (next() * 2.0 - 1.0) * width;
                        let dy1 = (next() * 2.0 - 1.0) * width;
                        let dx2 = (next() * 2.0 - 1.0) * width;
                        let dy2 = (next() * 2.0 - 1.0) * width;
                        let scale = 0.25 + next() * 4.0;
                        out.remove_all();
                        stroke_calc_arc(&mut out, x, y, dx1, dy1, dx2, dy2, width, scale);
                        for p in out.iter() {
                            hash.u32(p.x.to_bits());
                            hash.u32(p.y.to_bits());
                            count += 1;
                        }
                        let v0 = VertexDist::new(x, y);
                        let v1 = VertexDist::new(x + dx1, y + dy1);
                        let len = calc_distance(v0.x, v0.y, v1.x, v1.y);
                        stroke_calc_cap(&mut out, &v0, &v1, len, LineCap::Round, width, scale);
                        for p in out.iter() {
                            hash.u32(p.x.to_bits());
                            hash.u32(p.y.to_bits());
                            count += 1;
                        }
                    }
                    blob.u32(count);
                    blob.u64(hash.0);
                }
                "bh" => {
                    let (x1, y, x2) = (a.i(), a.i(), a.i());
                    let (v, alpha) = (a.i() as u32, a.i() as u32);
                    base.blend_hline(x1, y, x2, &Gray8::new(v, alpha), a.i() as u8);
                }
                "bs" => {
                    let (x, y) = (a.i(), a.i());
                    let (v, alpha) = (a.i() as u32, a.i() as u32);
                    let n = a.i();
                    let covers: Vec<u8> = (0..n).map(|_| a.i() as u8).collect();
                    base.blend_solid_hspan(x, y, n, &Gray8::new(v, alpha), &covers);
                }
                "pcp" => {
                    let (x, y) = (a.i(), a.i());
                    let (v, alpha) = (a.i() as u32, a.i() as u32);
                    base.ren_mut().copy_pixel(x, y, &Gray8::new(v, alpha));
                }
                "pbp" => {
                    let (x, y) = (a.i(), a.i());
                    let (v, alpha) = (a.i() as u32, a.i() as u32);
                    base.ren_mut()
                        .blend_pixel(x, y, &Gray8::new(v, alpha), a.i() as u8);
                }
                "pch" => {
                    let (x, y) = (a.i(), a.i());
                    let len = a.i() as u32;
                    let (v, alpha) = (a.i() as u32, a.i() as u32);
                    base.ren_mut().copy_hline(x, y, len, &Gray8::new(v, alpha));
                }
                "pbh" => {
                    let (x, y) = (a.i(), a.i());
                    let len = a.i() as u32;
                    let (v, alpha) = (a.i() as u32, a.i() as u32);
                    base.ren_mut()
                        .blend_hline(x, y, len, &Gray8::new(v, alpha), a.i() as u8);
                }
                "pbs" => {
                    let (x, y) = (a.i(), a.i());
                    let (v, alpha) = (a.i() as u32, a.i() as u32);
                    let n = a.i();
                    let covers: Vec<u8> = (0..n).map(|_| a.i() as u8).collect();
                    base.ren_mut().blend_solid_hspan(
                        x,
                        y,
                        n as u32,
                        &Gray8::new(v, alpha),
                        &covers,
                    );
                }
                "pget" => {
                    let (x, y) = (a.i(), a.i());
                    let c = base.ren().pixel(x, y);
                    blob.u8(c.v);
                    blob.u8(c.a);
                    let row = base.ren().row(x, y);
                    blob.u32(row.x1 as u32);
                    blob.u32(row.x2 as u32);
                    blob.u8(row.ptr[0]);
                }
                other => panic!("unknown op {other}"),
            }
        }
    }
    blob.0.extend_from_slice(&buf);
    blob.0
}

/// The reverse of `Pack` of the driver.
fn unpack(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < data.len() {
        let c = data[i] as usize;
        i += 1;
        if c < 128 {
            out.extend_from_slice(&data[i..i + c + 1]);
            i += c + 1;
        } else {
            out.resize(out.len() + c - 126, data[i]);
            i += 1;
        }
    }
    out
}

fn read_u32(data: &[u8], at: &mut usize) -> u32 {
    let v = u32::from_le_bytes(data[*at..*at + 4].try_into().expect("four bytes"));
    *at += 4;
    v
}

fn read_expected() -> Vec<(String, Vec<u8>)> {
    let mut at = 0;
    assert_eq!(read_u32(EXPECTED, &mut at), 0x5247_4741, "magic");
    let count = read_u32(EXPECTED, &mut at);
    let mut out = Vec::new();
    for _ in 0..count {
        let name_len = read_u32(EXPECTED, &mut at) as usize;
        let name = String::from_utf8(EXPECTED[at..at + name_len].to_vec()).expect("name");
        at += name_len;
        let raw_len = read_u32(EXPECTED, &mut at) as usize;
        let packed_len = read_u32(EXPECTED, &mut at) as usize;
        let raw = unpack(&EXPECTED[at..at + packed_len]);
        at += packed_len;
        assert_eq!(raw.len(), raw_len, "{name}");
        out.push((name, raw));
    }
    assert_eq!(at, EXPECTED.len());
    out
}

fn read_cases() -> Vec<Vec<Vec<&'static str>>> {
    let mut cases = Vec::new();
    let mut cur: Vec<Vec<&str>> = Vec::new();
    for line in CASES.lines() {
        let toks: Vec<&str> = line.split_whitespace().collect();
        if toks.is_empty() || toks[0].starts_with('#') {
            continue;
        }
        match toks[0] {
            "case" => {
                cur.clear();
                cur.push(toks[1..].to_vec());
            }
            "end" => cases.push(std::mem::take(&mut cur)),
            _ => cur.push(toks),
        }
    }
    cases
}

/// The name of the case that tells whether sin, cos, atan2 and acos give
/// here what they gave where the reference was made.
const LIBM_PROBE: &str = "libm_probe";

/// Whether a case goes through the functions of the math library: only the
/// arcs of round joins and caps do, in agg_math_stroke.h.
fn uses_libm(case: &[Vec<&str>]) -> bool {
    case.iter()
        .skip(1)
        .any(|line| matches!(line[0], "stroke" | "dstroke" | "arcs"))
}

#[test]
fn same_bytes_as_the_original() {
    let trace_case = std::env::var("AGG_TRACE").unwrap_or_default();
    let cases = read_cases();
    let expected = read_expected();
    assert_eq!(cases.len(), expected.len());
    let mut failures = Vec::new();
    let mut libm_failures = Vec::new();
    let mut same_libm = true;
    for (case, (name, want)) in cases.iter().zip(&expected) {
        assert_eq!(case[0][0], name);
        let trace = *name == trace_case;
        if trace {
            eprintln!("case {name}");
        }
        let got = run_case(case, trace);
        if got == *want {
            continue;
        }
        if name == LIBM_PROBE {
            same_libm = false;
        }
        let w: usize = case[0][1].parse().expect("width");
        let h: usize = case[0][2].parse().expect("height");
        let first = got
            .iter()
            .zip(want)
            .position(|(a, b)| a != b)
            .unwrap_or(got.len().min(want.len()));
        // The buffer is the end of what a case leaves behind.
        let pixels =
            got.len() != want.len() || got[got.len() - w * h..] != want[want.len() - w * h..];
        let message = format!(
            "{name}: {} bytes, expected {}, first difference at {first}, the buffer {}",
            got.len(),
            want.len(),
            if pixels { "differs" } else { "is the same" }
        );
        if !same_libm && uses_libm(case) {
            libm_failures.push(message);
        } else {
            failures.push(message);
        }
    }
    eprintln!(
        "{} reference cases, {} identical",
        cases.len(),
        cases.len() - failures.len() - libm_failures.len()
    );
    if !same_libm {
        // sin, cos, atan2 and acos are not part of the port. Where they give
        // something else than where the reference was made (another system,
        // or a build that does not merge sin and cos into one call as the
        // reference build did), the arcs of round joins and caps may differ
        // in the last bit, and such cases are listed, not failed. All others
        // still have to be the same.
        eprintln!(
            "the math library differs from the one of the reference: {} cases with strokes \
             differ and are not counted as failures:\n{}",
            libm_failures.len(),
            libm_failures.join("\n")
        );
    }
    assert!(
        failures.is_empty(),
        "{} of {} cases differ from the original:\n{}",
        failures.len(),
        cases.len(),
        failures.join("\n")
    );
}
