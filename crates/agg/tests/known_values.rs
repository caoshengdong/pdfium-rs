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

//! What `reference.rs` cannot compare with the original: the containers,
//! whose values follow from reading agg_array.h, and the inputs for which
//! the original is undefined or ends the process, which must do neither
//! here.

use agg::{
    ConvDash, ConvStroke, FillingRule, Gray8, InnerJoin, LineCap, LineJoin, PATH_CMD_LINE_TO,
    PATH_CMD_MOVE_TO, PATH_CMD_STOP, PATH_FLAGS_CLOSE, PATH_FLAGS_JR, PathStorage, PixfmtGray8,
    PodAllocator, PodArray, PodDeque, RasterizerScanlineAa, Rect, RectBase, RendererBase,
    RenderingBuffer, ScanlineHitTest, ScanlineRenderer, ScanlineU8, VcgenDash, VertexSource,
    clip_liang_barsky, intersect_rectangles, is_close, is_closed, is_curve, is_end_poly,
    is_line_to, is_move_to, is_next_poly, is_stop, is_vertex, render_scanlines, unite_rectangles,
};

#[test]
fn pod_array() {
    let mut a: PodArray<u32> = PodArray::new();
    assert_eq!((a.size(), a.capacity()), (0, 0));
    // Nothing fits in an array without capacity.
    a.add(7);
    assert_eq!(a.size(), 0);

    a.allocate(4, 2);
    assert_eq!((a.size(), a.capacity()), (4, 6));
    assert_eq!(a.data(), &[0; 6]);
    a.add(1);
    a.add(2);
    a.add(3);
    assert_eq!(a.size(), 6);
    assert_eq!(a.data(), &[0, 0, 0, 0, 1, 2]);
    assert_eq!(a.byte_size(), 24);
    assert_eq!(a.value_at(5), 2);
    assert_eq!(a.value_at(6), 0);
    assert_eq!(a.get(6), None);

    // pod_array::resize does not change the size when it grows.
    a.resize(10);
    assert_eq!(a.size(), 6);
    assert_eq!(a[4], 1);
    a.resize(2);
    assert_eq!(a.size(), 2);

    // A smaller capacity keeps the storage and what is in it.
    a.set_capacity(3, 0);
    assert_eq!(a.size(), 0);
    assert_eq!(a.value_at(4), 1);

    let mut b: PodArray<u32> = PodArray::with_capacity(2, 0);
    b.add(9);
    let mut c = PodArray::new();
    c.clone_from(&b);
    assert_eq!((c.size(), c.capacity()), (1, 1));
    assert_eq!(c[0], 9);
    b.zero();
    assert_eq!(b[0], 0);
    b.cut_at(5);
    assert_eq!(b.size(), 1);
    b.cut_at(0);
    assert_eq!(b.size(), 0);
}

#[test]
fn pod_deque() {
    let mut d: PodDeque<u32, 2> = PodDeque::new();
    assert_eq!(d.size(), 0);
    // An empty deque has no neighbours and no last element.
    assert_eq!((d.prev(0), d.next(0), d.last(), d.curr(3)), (0, 0, 0, 0));
    assert_eq!((d.prev_index(0), d.next_index(0)), (None, None));

    for v in 1..=10 {
        d.add(v);
    }
    assert_eq!(d.size(), 10);
    assert_eq!(
        d.iter().copied().collect::<Vec<_>>(),
        (1..=10).collect::<Vec<_>>()
    );
    assert_eq!(d.block(0), Some(&[1, 2, 3, 4][..]));
    assert_eq!(d.block(2), Some(&[9, 10, 0, 0][..]));
    assert_eq!(d.block(3), None);
    assert_eq!((d.prev(0), d.next(9), d.curr(4), d.last()), (10, 1, 5, 10));
    assert_eq!(d.byte_size(), 40);

    d.modify_last(77);
    assert_eq!((d.size(), d.last()), (10, 77));
    d.remove_last();
    assert_eq!((d.size(), d.last()), (9, 9));

    // What was removed stays in its block.
    d.remove_all();
    assert_eq!(d.size(), 0);
    assert_eq!(d.value_at(3), 4);
    d.remove_last();
    assert_eq!(d.size(), 0);

    // A continuous block does not straddle two blocks.
    d.add(1);
    d.add(2);
    d.add(3);
    assert_eq!(d.allocate_continuous_block(3), Some(4));
    assert_eq!(d.size(), 7);
    assert_eq!(d.allocate_continuous_block(1), Some(7));
    assert_eq!(d.allocate_continuous_block(4), None);
    assert_eq!(d.size(), 8);

    d.cut_at(100);
    assert_eq!(d.size(), 8);
    d.free_tail(5);
    assert_eq!((d.size(), d.block(2)), (5, None));
    d.free_all();
    assert_eq!((d.size(), d.block(0)), (0, None));

    let mut e: PodDeque<u32, 2> = PodDeque::with_block_ptr_inc(1);
    e.add_array(&[5, 6, 7, 8, 9]);
    e.add_data([10, 11]);
    let mut f: PodDeque<u32, 2> = PodDeque::new();
    f.clone_from(&e);
    assert_eq!(
        f.iter().copied().collect::<Vec<_>>(),
        [5, 6, 7, 8, 9, 10, 11]
    );
    assert_eq!(e.clone().size(), 7);
}

#[test]
fn pod_allocator() {
    let mut a = PodAllocator::new(16, PodAllocator::DEFAULT_BLOCK_PTR_INC);
    assert_eq!(a.allocate(0, 1), None);

    let p = a.allocate(3, 1).expect("three bytes");
    assert_eq!((p.block, p.offset, p.size), (0, 0, 3));
    // Aligned to four bytes.
    let q = a.allocate(4, 4).expect("four bytes");
    assert_eq!((q.block, q.offset, q.size), (0, 4, 4));
    a.bytes_mut(&q).copy_from_slice(&[1, 2, 3, 4]);
    assert_eq!(a.bytes(&q), &[1, 2, 3, 4]);
    assert_eq!(a.bytes(&p), &[0, 0, 0]);

    // What does not fit in the rest of a block starts a new one.
    let r = a.allocate(9, 1).expect("nine bytes");
    assert_eq!((r.block, r.offset, r.size), (1, 0, 9));
    // And what is larger than a block gets a block of its own size.
    let s = a.allocate(100, 8).expect("a hundred bytes");
    assert_eq!((s.block, s.offset, s.size), (2, 0, 100));
    assert_eq!(a.bytes(&s).len(), 100);

    // The original does not come back from this.
    assert_eq!(a.allocate(200, 0), None);

    a.remove_all();
    assert_eq!(a.bytes(&p), &[] as &[u8]);
    let t = a.allocate(1, 1).expect("one byte");
    assert_eq!((t.block, t.offset), (0, 0));
}

#[test]
fn rectangles() {
    let mut r = Rect::new(10, 20, 2, 4);
    assert!(!r.is_valid());
    r.normalize();
    assert_eq!(r, Rect::new(2, 4, 10, 20));
    assert!(r.is_valid());

    assert!(r.clip(&Rect::new(5, 0, 30, 10)));
    assert_eq!(r, Rect::new(5, 4, 10, 10));
    assert!(!r.clip(&Rect::new(20, 20, 30, 30)));

    let a = Rect::new(0, 0, 10, 10);
    let b = Rect::new(5, -5, 20, 6);
    assert_eq!(intersect_rectangles(&a, &b), Rect::new(5, 0, 10, 6));
    assert_eq!(unite_rectangles(&a, &b), Rect::new(0, -5, 20, 10));
}

#[test]
fn path_commands() {
    assert!(is_stop(PATH_CMD_STOP));
    assert!(is_move_to(PATH_CMD_MOVE_TO) && is_vertex(PATH_CMD_MOVE_TO));
    assert!(is_line_to(PATH_CMD_LINE_TO) && is_vertex(PATH_CMD_LINE_TO));
    // The flag of a vertex that came from a curve is not looked at.
    let jr = PATH_CMD_LINE_TO | PATH_FLAGS_JR;
    assert!(is_vertex(jr) && is_line_to(jr) && !is_curve(jr) && !is_stop(jr));
    assert!(is_stop(PATH_FLAGS_JR));
    assert!(is_curve(3) && is_curve(4) && !is_curve(2));
    let end = 0x0f | PATH_FLAGS_CLOSE;
    assert!(is_end_poly(end) && is_close(end) && is_closed(end) && !is_vertex(end));
    assert!(is_next_poly(end) && is_next_poly(PATH_CMD_MOVE_TO) && is_next_poly(PATH_CMD_STOP));
    assert!(!is_next_poly(PATH_CMD_LINE_TO));
}

/// Where the original ends the process (`CHECK_GT(m_total_dash_len, 0)`,
/// `CHECK_GE(ds, 0)`) the port says no and leaves the dashes as they were.
#[test]
fn dash_start_refuses_what_the_original_dies_of() {
    let mut d = VcgenDash::new();
    assert!(!d.dash_start(0.0), "no dashes");
    d.add_dash(0.0);
    d.add_dash(0.0);
    assert!(!d.dash_start(1.0), "dashes without length");
    d.remove_all_dashes();
    d.add_dash(3.0);
    d.add_dash(-5.0);
    assert!(!d.dash_start(1.0), "a negative length");
    d.remove_all_dashes();
    d.add_dash(f32::NAN);
    assert!(!d.dash_start(1.0), "a length that is no number");

    d.remove_all_dashes();
    d.add_dash(3.0);
    d.add_dash(2.0);
    assert!(d.dash_start(1.0));
    assert!(d.dash_start(-1.0));
    assert!(!d.dash_start(f32::NAN), "a phase that is no number");
    assert!(d.dash_start(f32::INFINITY));
    assert!(!d.dash_start(f32::NEG_INFINITY));

    // Only 32 dashes are taken.
    d.remove_all_dashes();
    for _ in 0..40 {
        d.add_dash(1.0);
    }
    assert!(d.dash_start(31.5));
    d.set_shorten(2.5);
    assert_eq!(d.shorten(), 2.5);
}

/// A pattern of no length, which the original does not survive, draws
/// nothing.
#[test]
fn dashes_without_length_draw_nothing() {
    for pattern in [&[][..], &[0.0, 0.0], &[1.0, -1.0], &[-3.0]] {
        let mut path = PathStorage::new();
        path.move_to(1.0, 1.0);
        path.line_to(30.0, 1.0);
        path.line_to(30.0, 30.0);
        let mut dash = ConvDash::<PathStorage>::new(&mut path);
        for &d in pattern {
            dash.add_dash(d);
        }
        assert!(!dash.dash_start(0.0));
        let (mut x, mut y) = (0.0, 0.0);
        dash.rewind(0);
        assert!(is_stop(dash.vertex(&mut x, &mut y)), "{pattern:?}");
    }
}

/// A linear congruential generator; the tests want the same numbers each
/// time.
struct Lcg(u32);

impl Lcg {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        self.0 >> 8
    }

    fn below(&mut self, n: u32) -> u32 {
        self.next() % n
    }

    /// A coordinate: mostly on or near the buffer, sometimes far off, and
    /// sometimes not a number at all.
    fn coord(&mut self) -> f32 {
        const ODD: [f32; 14] = [
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::MAX,
            f32::MIN,
            f32::MIN_POSITIVE,
            -0.0,
            1e-40,
            1e30,
            -1e30,
            8_388_608.0,
            -8_388_608.5,
            2_147_483_648.0,
            -2_147_483_904.0,
        ];
        match self.below(20) {
            0 => ODD[self.below(ODD.len() as u32) as usize],
            1 => (self.next() as f32 / 16_777_216.0 - 0.5) * 20_000.0,
            2 => self.below(40) as f32,
            _ => (self.next() as f32 / 16_777_216.0) * 48.0 - 4.0,
        }
    }

    /// A parameter of a stroke: a width, a limit, a scale or a dash.
    fn param(&mut self) -> f32 {
        const ODD: [f32; 10] = [
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::MAX,
            0.0,
            -0.0,
            -1.0,
            1e-30,
            1e30,
            -1e30,
        ];
        match self.below(6) {
            0 => ODD[self.below(ODD.len() as u32) as usize],
            _ => (self.next() as f32 / 16_777_216.0) * 12.0,
        }
    }
}

/// A renderer that blends what it gets into a buffer, as the device driver
/// does.
struct Blend<'a, 'p, 'r, 'b> {
    ren: &'a mut RendererBase<'p, PixfmtGray8<'r, 'b>>,
    color: Gray8,
    spans: u32,
}

impl ScanlineRenderer<ScanlineU8> for Blend<'_, '_, '_, '_> {
    fn prepare(&mut self, _max_span_len: u32) {}

    fn render(&mut self, sl: &ScanlineU8) {
        for span in sl.begin() {
            self.spans += 1;
            let covers = sl.covers(span);
            if span.len > 0 {
                self.ren.blend_solid_hspan(
                    i32::from(span.x),
                    sl.y(),
                    i32::from(span.len),
                    &self.color,
                    covers,
                );
            } else {
                self.ren.blend_hline(
                    i32::from(span.x),
                    sl.y(),
                    i32::from(span.x) - i32::from(span.len) - 1,
                    &self.color,
                    covers.first().copied().unwrap_or(0),
                );
            }
        }
    }
}

fn random_path(rng: &mut Lcg) -> PathStorage {
    let mut path = PathStorage::new();
    for _ in 0..rng.below(12) {
        match rng.below(12) {
            0 | 1 => path.move_to(rng.coord(), rng.coord()),
            2 => path.end_poly(),
            3 => path.curve4(
                rng.coord(),
                rng.coord(),
                rng.coord(),
                rng.coord(),
                rng.coord(),
                rng.coord(),
            ),
            // Any command at all, also those PDFium never makes.
            4 => path.add_vertex(rng.coord(), rng.coord(), rng.below(512)),
            _ => path.line_to(rng.coord(), rng.coord()),
        }
    }
    path
}

fn set_random_stroke<VS: VertexSource + ?Sized>(rng: &mut Lcg, stroke: &mut ConvStroke<'_, VS>) {
    const JOINS: [LineJoin; 5] = [
        LineJoin::Miter,
        LineJoin::MiterRevert,
        LineJoin::MiterRound,
        LineJoin::Round,
        LineJoin::Bevel,
    ];
    const CAPS: [LineCap; 3] = [LineCap::Butt, LineCap::Square, LineCap::Round];
    const INNERS: [InnerJoin; 4] = [
        InnerJoin::Bevel,
        InnerJoin::Miter,
        InnerJoin::Jag,
        InnerJoin::Round,
    ];
    stroke.set_line_join(JOINS[rng.below(5) as usize]);
    stroke.set_line_cap(CAPS[rng.below(3) as usize]);
    stroke.set_miter_limit(rng.param());
    stroke.set_inner_join(INNERS[rng.below(4) as usize]);
    if rng.below(3) == 0 {
        stroke.set_inner_miter_limit(rng.param());
    }
    if rng.below(3) == 0 {
        // A scale near zero asks for arcs of very many points; the original
        // makes them all, and so does the port.
        stroke.set_approximation_scale(rng.param().clamp(0.01, 100.0));
    }
    stroke.set_width(rng.param().clamp(-1000.0, 1000.0));
}

/// Paths, strokes and dashes of any numbers at all go through without a
/// panic, with and without a clip box. The original is undefined for some of
/// these (a line before any move_to with a clip box, numbers that are none),
/// so there is nothing to compare with; that it ends, and without a panic or
/// an overflow, is the test.
#[test]
fn any_input_goes_through() {
    let mut rng = Lcg(2026);
    let mut total_spans = 0u32;
    for round in 0..40_000 {
        let mut path = random_path(&mut rng);
        let mut ras = RasterizerScanlineAa::new();
        // Without a clip box the size of what is drawn has no bound; keep
        // such rounds few.
        let clipped = round % 16 != 0;
        let small = path_is_small(&mut path);
        if clipped {
            match rng.below(8) {
                0 => {
                    // Any box, but not one of millions of scanlines.
                    let mut side = || {
                        let c = rng.coord();
                        if c.abs() > 20_000.0 {
                            20_000.0f32.copysign(c)
                        } else {
                            c
                        }
                    };
                    let (x1, y1, x2, y2) = (side(), side(), side(), side());
                    ras.clip_box(x1, y1, x2, y2);
                }
                _ => ras.clip_box(0.0, 0.0, 40.0, 40.0),
            }
        } else if !small {
            continue;
        }
        if rng.below(2) == 0 {
            ras.filling_rule(FillingRule::EvenOdd);
        }
        let m = [
            rng.param() - 6.0,
            rng.param() - 6.0,
            rng.param() - 6.0,
            rng.param() - 6.0,
            rng.coord(),
            rng.coord(),
        ];
        let transform = |x: f32, y: f32| (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]);
        let with_matrix = clipped && rng.below(4) == 0;
        // A stroke without a clip box can be of any size, and so can the
        // number of dashes along a path of any length.
        let what = match rng.below(4) {
            1 if !clipped => 0,
            2 if !clipped || !small => 1,
            other => other,
        };
        match what {
            0 => ras.add_path(&mut path, 0),
            1 if !clipped => ras.add_path(&mut path, 0),
            1 => {
                let mut stroke = ConvStroke::<PathStorage>::new(&mut path);
                set_random_stroke(&mut rng, &mut stroke);
                if with_matrix {
                    ras.add_path_transformed(&mut stroke, Some(&transform), 0);
                } else {
                    ras.add_path_transformed(&mut stroke, None, 0);
                }
            }
            2 => {
                let mut dash = ConvDash::<PathStorage>::new(&mut path);
                for _ in 0..rng.below(5) {
                    // Dashes of no length at all make no progress along the
                    // path in the original either; PDFium does not pass them.
                    dash.add_dash(rng.param().clamp(0.05, 1000.0));
                }
                dash.set_shorten(rng.param().clamp(-10.0, 10.0));
                // Nor a phase so large that what is left of it after the
                // whole cycles are taken off is only rounding error, which
                // the original then walks off dash by dash.
                let _ = dash.dash_start(rng.param().clamp(-1e6, 1e6));
                let mut stroke = ConvStroke::<ConvDash<PathStorage>>::new(&mut dash);
                set_random_stroke(&mut rng, &mut stroke);
                ras.add_path_transformed(&mut stroke, None, 0);
            }
            _ => {
                // The rasterizer on its own: lines before any move_to, with
                // a clip box or without.
                for _ in 0..rng.below(8) {
                    let (x, y) = (rng.coord(), rng.coord());
                    if clipped || (x.abs() < 100.0 && y.abs() < 100.0) {
                        ras.add_vertex(x, y, rng.below(16));
                    }
                }
            }
        }

        let mut buf = vec![0u8; 40 * 40];
        let stride = if rng.below(4) == 0 { -40 } else { 40 };
        let mut rbuf = RenderingBuffer::new(&mut buf, 40, 40, stride);
        let mut pixf = PixfmtGray8::new(&mut rbuf);
        let mut base = RendererBase::new(&mut pixf);
        let mut ren = Blend {
            ren: &mut base,
            color: Gray8::new(rng.below(256), rng.below(256)),
            spans: 0,
        };
        let mut sl = ScanlineU8::new();
        render_scanlines(&mut ras, &mut sl, &mut ren, rng.below(4) == 0);
        total_spans = total_spans.wrapping_add(ren.spans);

        // And the same cells once more, for one point.
        if ras.navigate_scanline(rng.below(44) as i32 - 2) {
            let mut hit = ScanlineHitTest::new(rng.below(44) as i32 - 2);
            ras.sweep_scanline(&mut hit, false);
            total_spans = total_spans.wrapping_add(u32::from(hit.hit()));
        }
    }
    assert!(
        total_spans > 100_000,
        "the rounds drew something: {total_spans}"
    );
}

/// Whether no vertex of the path is far from the buffer.
fn path_is_small(path: &mut PathStorage) -> bool {
    (0..path.total_vertices()).all(|i| {
        let (mut x, mut y) = (0.0, 0.0);
        path.vertex_at(i, &mut x, &mut y);
        x.abs() < 100.0 && y.abs() < 100.0
    })
}

/// A buffer that is not what its width, height and stride say: the original
/// writes outside it, the port leaves out what does not fit.
#[test]
fn buffers_that_do_not_fit() {
    let mut rng = Lcg(77);
    for round in 0..4000 {
        let len = rng.below(200) as usize;
        let mut buf = vec![3u8; len];
        let width = match rng.below(6) {
            0 => u32::MAX,
            1 => 0,
            _ => rng.below(30),
        };
        let height = match rng.below(6) {
            0 => u32::MAX,
            1 => 0,
            _ => rng.below(30),
        };
        let stride = match rng.below(8) {
            0 => i32::MIN,
            1 => i32::MAX,
            2 => 0,
            3 => -(rng.below(40) as i32),
            _ => rng.below(40) as i32,
        };
        let mut rbuf = RenderingBuffer::new(&mut buf, width, height, stride);
        assert_eq!(rbuf.rows().take(50).count(), height.min(50) as usize);
        let _ = rbuf.row(rng.below(64));
        let _ = rbuf.row_mut(u32::MAX);
        let _ = rbuf.next_row(rng.below(300) as usize);
        let mut pixf = PixfmtGray8::new(&mut rbuf);
        let c = Gray8::new(200, 255 - round % 2 * 100);
        let wild = |rng: &mut Lcg| match rng.below(6) {
            0 => i32::MIN,
            1 => i32::MAX,
            2 => -(rng.below(50) as i32),
            _ => rng.below(50) as i32,
        };
        for _ in 0..12 {
            let (x, y) = (wild(&mut rng), wild(&mut rng));
            let n = rng.below(40);
            let covers = vec![rng.below(256) as u8; rng.below(40) as usize];
            match rng.below(8) {
                0 => pixf.copy_pixel(x, y, &c),
                1 => pixf.blend_pixel(x, y, &c, 77),
                2 => pixf.copy_hline(x, y, n, &c),
                3 => pixf.blend_hline(x, y, n, &c, 200),
                4 => pixf.blend_solid_hspan(x, y, n, &c, &covers),
                5 => {
                    let _ = pixf.pixel(x, y);
                    let _ = pixf.row(x, y);
                    let _ = pixf.span(x, y, n);
                }
                6 => {
                    let mut base = RendererBase::new(&mut pixf);
                    base.blend_hline(x, y, wild(&mut rng), &c, 99);
                }
                _ => {
                    let mut base = RendererBase::new(&mut pixf);
                    base.blend_solid_hspan(x, y, wild(&mut rng), &c, &covers);
                }
            }
        }
    }
}

/// `clip_liang_barsky` with any numbers.
#[test]
fn clipping_any_line() {
    let mut rng = Lcg(5);
    let ints = [
        i32::MIN,
        i32::MIN + 1,
        -1,
        0,
        1,
        255,
        256,
        10_240,
        i32::MAX - 1,
        i32::MAX,
    ];
    let pick = |rng: &mut Lcg| match rng.below(3) {
        0 => ints[rng.below(ints.len() as u32) as usize],
        _ => (rng.next() as i32).wrapping_sub(8_388_608),
    };
    for _ in 0..20_000 {
        let clip = RectBase::new(
            pick(&mut rng),
            pick(&mut rng),
            pick(&mut rng),
            pick(&mut rng),
        );
        let (mut x, mut y) = ([0; 4], [0; 4]);
        let n = clip_liang_barsky(
            pick(&mut rng),
            pick(&mut rng),
            pick(&mut rng),
            pick(&mut rng),
            &clip,
            &mut x,
            &mut y,
        );
        assert!(n <= 4);
    }
    for _ in 0..20_000 {
        let clip = RectBase::new(rng.coord(), rng.coord(), rng.coord(), rng.coord());
        let (mut x, mut y) = ([0.0; 4], [0.0; 4]);
        let n = clip_liang_barsky(
            rng.coord(),
            rng.coord(),
            rng.coord(),
            rng.coord(),
            &clip,
            &mut x,
            &mut y,
        );
        assert!(n <= 4);
    }
}
