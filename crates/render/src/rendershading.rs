// Copyright 2019 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/render/cpdf_rendershading.cpp, cpdf_rendershading.h

//! `CPDF_RenderShading`: draws shadings of all seven types.

use std::rc::Rc;

use fxcrt::system::{fxsys_is_float_zero, fxsys_roundf};
use fxcrt::{FloatRect, Matrix, PointF, Rect};
use fxge::device::RenderDevice;
use fxge::dib::{Argb, BitmapRef, DIBitmap, argb_encode};
use fxge::fill_render_options::FillRenderOptions;
use fxge::path::{Path, PathPointType};
use page::colorspace::ColorSpace;
use page::function::Function;
use page::meshstream::{MeshStream, MeshVertex};
use page::shadingpattern::{ShadingPattern, ShadingType};
use parser::utility::read_array_elements_to_vector;
use parser::{Dictionary, Stream};

use crate::devicebuffer::DeviceBuffer;
use crate::rendercontext::{RenderControl, area};
use crate::renderoptions::{ColorMode, RenderOptions};

/// `kShadingSteps`
const SHADING_STEPS: usize = 256;

type ShadingSteps = [Argb; SHADING_STEPS];
type Functions = [Option<Function>];

/// `static_cast<int32_t>(value * 255)`, as `ArgbEncode` takes it.
fn to_byte(value: f32) -> u32 {
    (value * 255.0) as i32 as u32
}

/// `FXSYS_roundf(value * 255)`
fn round_to_u32(value: f32) -> u32 {
    fxsys_roundf(value * 255.0) as u32
}

/// `std::min(a, b)`, which is `a` if one of them is not a number.
fn std_min(a: f32, b: f32) -> f32 {
    if b < a { b } else { a }
}

/// `std::max(a, b)`
fn std_max(a: f32, b: f32) -> f32 {
    if a < b { b } else { a }
}

/// `CountOutputsFromFunctions`
fn count_outputs_from_functions(funcs: &Functions) -> u32 {
    funcs
        .iter()
        .flatten()
        .try_fold(0_u32, |total, func| total.checked_add(func.output_count()))
        .unwrap_or(0)
}

/// `GetValidatedOutputsCount`
fn get_validated_outputs_count(funcs: &Functions, cs: &ColorSpace) -> u32 {
    match count_outputs_from_functions(funcs) {
        0 => 0,
        funcs_outputs => funcs_outputs.max(cs.component_count()),
    }
}

/// Calls the functions one after the other; the outputs of each come after
/// those of the one before.
fn call_functions(funcs: &Functions, inputs: &[f32], results: &mut [f32]) {
    let mut offset = 0;
    for func in funcs.iter().flatten() {
        if let Some(count) = func.call(inputs, &mut results[offset..]) {
            offset += count as usize;
        }
    }
}

/// `GetShadingSteps`: the colours for 256 values from `t_min` to `t_max`.
fn get_shading_steps(
    t_min: f32,
    t_max: f32,
    funcs: &Functions,
    cs: &ColorSpace,
    alpha: i32,
) -> Option<Box<ShadingSteps>> {
    let results_count = get_validated_outputs_count(funcs, cs);
    if results_count == 0 {
        return None;
    }

    let mut results = vec![0.0_f32; results_count as usize];
    let diff = t_max - t_min;
    let mut steps = Box::new([0; SHADING_STEPS]);
    for (i, step) in steps.iter_mut().enumerate() {
        let input = diff * i as f32 / SHADING_STEPS as f32 + t_min;
        call_functions(funcs, &[input], &mut results);
        let rgb = cs.get_rgb_or_zeros_on_error(&results);
        *step = argb_encode(
            alpha as u32,
            round_to_u32(rgb.red),
            round_to_u32(rgb.green),
            round_to_u32(rgb.blue),
        );
    }
    Some(steps)
}

/// `ComponentToShadingIndex`
fn component_to_shading_index(c: f32, c_min: f32, c_max: f32) -> f32 {
    if c_min == c_max {
        return 0.0;
    }
    ((c - c_min) / (c_max - c_min)) * (SHADING_STEPS - 1) as f32
}

/// The colour for a position from 0 to 1 along a shading, `None` where it
/// does not go on.
fn step_at(steps: &ShadingSteps, scale: f32, start_extend: bool, end_extend: bool) -> Option<Argb> {
    let index = (scale * (SHADING_STEPS - 1) as f32) as i32;
    if index < 0 {
        start_extend.then_some(steps[0])
    } else if index >= SHADING_STEPS as i32 {
        end_extend.then_some(steps[SHADING_STEPS - 1])
    } else {
        Some(steps[index as usize])
    }
}

fn set_pixel(pixel: &mut [u8], argb: Argb) {
    pixel.copy_from_slice(&argb.to_le_bytes());
}

/// The /Domain (0 to 1 if there is none) and /Extend of an axial or a radial
/// shading.
fn get_domain_and_extend(dict: &Dictionary) -> (f32, f32, bool, bool) {
    let mut t_min = 0.0;
    let mut t_max = 1.0;
    if let Some(array) = dict.get_array_for("Domain") {
        t_min = array.get_float_at(0);
        t_max = array.get_float_at(1);
    }
    let array = dict.get_array_for("Extend");
    let extend = |i| {
        array
            .as_ref()
            .is_some_and(|array| array.get_boolean_at(i, false))
    };
    (t_min, t_max, extend(0), extend(1))
}

/// Calls `draw_row` for the rows of a bitmap until the drawing is stopped.
fn for_each_row(
    bitmap: &mut DIBitmap,
    control: &RenderControl<'_>,
    cost_of_pixel: u64,
    mut draw_row: impl FnMut(i32, &mut [u8]),
) {
    let width = bitmap.width() as usize;
    for row in 0..bitmap.height() {
        if !control.go_on(width as u64 * cost_of_pixel) {
            return;
        }
        draw_row(row, &mut bitmap.writable_scanline(row)[..width * 4]);
    }
}

/// `DrawAxialShading`
fn draw_axial_shading(
    bitmap: &mut DIBitmap,
    control: &RenderControl<'_>,
    object2bitmap: &Matrix,
    dict: &Dictionary,
    funcs: &Functions,
    cs: &ColorSpace,
    alpha: i32,
) {
    let Some(coords) = dict.get_array_for("Coords") else {
        return;
    };
    let start_x = coords.get_float_at(0);
    let start_y = coords.get_float_at(1);
    let end_x = coords.get_float_at(2);
    let end_y = coords.get_float_at(3);
    let (t_min, t_max, start_extend, end_extend) = get_domain_and_extend(dict);

    let x_span = end_x - start_x;
    let y_span = end_y - start_y;
    let axis_len_square = (x_span * x_span) + (y_span * y_span);
    if axis_len_square == 0.0 {
        return;
    }

    let Some(steps) = get_shading_steps(t_min, t_max, funcs, cs, alpha) else {
        return;
    };

    let matrix = object2bitmap.get_inverse();
    let delta_num = (matrix.a * x_span) + (matrix.b * y_span);
    let delta_scale = delta_num / axis_len_square;
    for_each_row(bitmap, control, 2, |row, line| {
        let pos = matrix.transform(PointF::new(0.0, row as f32));
        let num_0 = ((pos.x - start_x) * x_span) + ((pos.y - start_y) * y_span);
        let scale_0 = num_0 / axis_len_square;
        let mut column = 0.0_f32;
        for pixel in line.as_chunks_mut::<4>().0 {
            let scale = scale_0 + (column * delta_scale);
            column += 1.0;
            if let Some(color) = step_at(&steps, scale, start_extend, end_extend) {
                set_pixel(pixel, color);
            }
        }
    });
}

/// `DrawRadialShading`
fn draw_radial_shading(
    bitmap: &mut DIBitmap,
    control: &RenderControl<'_>,
    object2bitmap: &Matrix,
    dict: &Dictionary,
    funcs: &Functions,
    cs: &ColorSpace,
    alpha: i32,
) {
    let Some(coords) = dict.get_array_for("Coords") else {
        return;
    };
    let start_x = coords.get_float_at(0);
    let start_y = coords.get_float_at(1);
    let start_r = coords.get_float_at(2);
    let end_x = coords.get_float_at(3);
    let end_y = coords.get_float_at(4);
    let end_r = coords.get_float_at(5);
    let (t_min, t_max, start_extend, end_extend) = get_domain_and_extend(dict);

    let Some(steps) = get_shading_steps(t_min, t_max, funcs, cs, alpha) else {
        return;
    };

    let dx = end_x - start_x;
    let dy = end_y - start_y;
    let dr = end_r - start_r;
    let a = dx * dx + dy * dy - dr * dr;
    let a_is_float_zero = fxsys_is_float_zero(a);

    let decreasing = dr < 0.0 && ((dx.hypot(dy) as i32) as f32) < -dr;

    let matrix = object2bitmap.get_inverse();
    for_each_row(bitmap, control, 8, |row, line| {
        for (column, pixel) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let pos = matrix.transform(PointF::new(column as f32, row as f32));
            let pos_dx = pos.x - start_x;
            let pos_dy = pos.y - start_y;
            let b = -2.0 * (pos_dx * dx + pos_dy * dy + start_r * dr);
            let c = pos_dx * pos_dx + pos_dy * pos_dy - start_r * start_r;
            let s;
            if fxsys_is_float_zero(b) {
                s = (-c / a).sqrt();
            } else if a_is_float_zero {
                s = -c / b;
            } else {
                let b2_4ac = (b * b) - 4.0 * (a * c);
                if b2_4ac < 0.0 {
                    continue;
                }
                let root = b2_4ac.sqrt();
                let mut s1 = (-b - root) / (2.0 * a);
                let mut s2 = (-b + root) / (2.0 * a);
                if a <= 0.0 {
                    std::mem::swap(&mut s1, &mut s2);
                }
                s = if decreasing {
                    if s1 >= 0.0 || start_extend { s1 } else { s2 }
                } else if s2 <= 1.0 || end_extend {
                    s2
                } else {
                    s1
                };
                if start_r + s * dr < 0.0 {
                    continue;
                }
            }
            if let Some(color) = step_at(&steps, s, start_extend, end_extend) {
                set_pixel(pixel, color);
            }
        }
    });
}

/// `DrawFuncShading`
fn draw_func_shading(
    bitmap: &mut DIBitmap,
    control: &RenderControl<'_>,
    object2bitmap: &Matrix,
    dict: &Dictionary,
    funcs: &Functions,
    cs: &ColorSpace,
    alpha: i32,
) {
    let total_results = get_validated_outputs_count(funcs, cs);
    if total_results == 0 {
        return;
    }

    let mut xmin = 0.0;
    let mut ymin = 0.0;
    let mut xmax = 1.0;
    let mut ymax = 1.0;
    if let Some(domain) = dict.get_array_for("Domain") {
        xmin = domain.get_float_at(0);
        xmax = domain.get_float_at(1);
        ymin = domain.get_float_at(2);
        ymax = domain.get_float_at(3);
    }
    let domain2target = dict.get_matrix_for("Matrix");
    let matrix = object2bitmap.get_inverse() * domain2target.get_inverse();

    let mut results = vec![0.0_f32; total_results as usize];
    let cost = 100 * (1 + funcs.len() as u64);
    for_each_row(bitmap, control, cost, |row, line| {
        for (column, pixel) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let pos = matrix.transform(PointF::new(column as f32, row as f32));
            if pos.x < xmin || pos.x > xmax || pos.y < ymin || pos.y > ymax {
                continue;
            }

            call_functions(funcs, &[pos.x, pos.y], &mut results);
            let rgb = cs.get_rgb_or_zeros_on_error(&results);
            set_pixel(
                pixel,
                argb_encode(
                    alpha as u32,
                    to_byte(rgb.red),
                    to_byte(rgb.green),
                    to_byte(rgb.blue),
                ),
            );
        }
    });
}

/// `GetScanlineIntersect`
fn get_scanline_intersect(y: i32, first: PointF, second: PointF) -> Option<f32> {
    if first.y == second.y {
        return None;
    }

    let y = y as f32;
    if first.y < second.y {
        if y < first.y || y > second.y {
            return None;
        }
    } else if y < second.y || y > first.y {
        return None;
    }
    Some(first.x + ((second.x - first.x) * (y - first.y) / (second.y - first.y)))
}

/// `DrawGouraud`: draws a triangle whose corners have colours, or indexes
/// for `shading_steps` in the red. False if the drawing was stopped.
fn draw_gouraud(
    bitmap: &mut DIBitmap,
    control: &RenderControl<'_>,
    alpha: i32,
    triangle: &[MeshVertex; 3],
    shading_steps: Option<&ShadingSteps>,
) -> bool {
    if !control.spend(64) {
        return false;
    }
    let mut min_y = triangle[0].position.y;
    let mut max_y = triangle[0].position.y;
    for vertex in &triangle[1..] {
        min_y = std_min(min_y, vertex.position.y);
        max_y = std_max(max_y, vertex.position.y);
    }
    if min_y == max_y {
        return true;
    }

    let min_yi = (min_y.floor() as i32).max(0);
    let max_yi = (max_y.ceil() as i32).min(bitmap.height() - 1);

    for y in min_yi..=max_yi {
        let mut intersects = 0;
        let mut inter_x = [0.0_f32; 3];
        let mut colors = [[0.0_f32; 3]; 3];
        for i in 0..3 {
            let vertex1 = &triangle[i];
            let vertex2 = &triangle[(i + 1) % 3];
            let position1 = vertex1.position;
            let position2 = vertex2.position;
            let Some(x) = get_scanline_intersect(y, position1, position2) else {
                continue;
            };
            inter_x[intersects] = x;

            let y_dist = (y as f32 - position1.y) / (position2.y - position1.y);
            let mix = |c1: f32, c2: f32| c1 + ((c2 - c1) * y_dist);
            colors[intersects] = [
                mix(vertex1.rgb.red, vertex2.rgb.red),
                mix(vertex1.rgb.green, vertex2.rgb.green),
                mix(vertex1.rgb.blue, vertex2.rgb.blue),
            ];
            intersects += 1;
        }
        if intersects != 2 {
            continue;
        }

        let (start_index, end_index) = if inter_x[0] < inter_x[1] {
            (0, 1)
        } else {
            (1, 0)
        };
        let min_x = inter_x[start_index].floor() as i32;
        let max_x = inter_x[end_index].ceil() as i32;

        let start_x = min_x.clamp(0, bitmap.width());
        let end_x = max_x.clamp(0, bitmap.width());
        let range_x = max_x.saturating_sub(min_x) as f32;
        let start = &colors[start_index];
        let end = &colors[end_index];
        let unit: [f32; 3] = std::array::from_fn(|i| (end[i] - start[i]) / range_x);
        let diff_x = start_x.saturating_sub(min_x) as f32;
        let mut result: [f32; 3] = std::array::from_fn(|i| start[i] + diff_x * unit[i]);
        if start_x >= end_x {
            continue;
        }
        if !control.spend((end_x - start_x) as u64) {
            return false;
        }

        let line = &mut bitmap.writable_scanline(y)[start_x as usize * 4..end_x as usize * 4];
        for pixel in line.as_chunks_mut::<4>().0 {
            result[0] += unit[0];
            let color = if let Some(shading_steps) = shading_steps {
                let index = (result[0] as i32).clamp(0, SHADING_STEPS as i32 - 1);
                shading_steps[index as usize]
            } else {
                result[1] += unit[1];
                result[2] += unit[2];
                argb_encode(
                    alpha as u32,
                    to_byte(result[0]),
                    to_byte(result[1]),
                    to_byte(result[2]),
                )
            };
            set_pixel(pixel, color);
        }
    }
    true
}

/// A mesh with its colours: what the functions for the mesh shadings have in
/// common at their begin.
struct Mesh {
    stream: MeshStream,
    /// `None` if the colours in the stream are not inputs of functions.
    steps: Option<Box<ShadingSteps>>,
    c0_min: f32,
    c0_max: f32,
}

impl Mesh {
    fn load(
        shading_type: ShadingType,
        shading_stream: Rc<Stream>,
        funcs: &Functions,
        cs: &Rc<ColorSpace>,
        alpha: i32,
    ) -> Option<Self> {
        let mut stream = MeshStream::new(shading_type, funcs, shading_stream, Rc::clone(cs));
        if !stream.load() {
            return None;
        }

        let c0_min = stream.component_min(0);
        let c0_max = stream.component_max(0);
        let steps = if funcs.is_empty() {
            None
        } else {
            Some(get_shading_steps(c0_min, c0_max, funcs, cs, alpha)?)
        };
        Some(Mesh {
            stream,
            steps,
            c0_min,
            c0_max,
        })
    }

    fn to_index(&self, vertex: &mut MeshVertex) {
        if self.steps.is_some() {
            vertex.rgb.red = component_to_shading_index(vertex.rgb.red, self.c0_min, self.c0_max);
        }
    }

    fn read_vertex(&mut self, object2bitmap: &Matrix) -> Option<(MeshVertex, u32)> {
        let (mut vertex, flag) = self.stream.read_vertex(object2bitmap)?;
        self.to_index(&mut vertex);
        Some((vertex, flag))
    }

    /// `None` if there is no whole row any more.
    fn read_vertex_row(&mut self, object2bitmap: &Matrix, count: i32) -> Option<Vec<MeshVertex>> {
        let mut row = self.stream.read_vertex_row(object2bitmap, count);
        for vertex in &mut row {
            self.to_index(vertex);
        }
        (!row.is_empty()).then_some(row)
    }
}

/// `DrawFreeGouraudShading`
fn draw_free_gouraud_shading(
    bitmap: &mut DIBitmap,
    control: &RenderControl<'_>,
    object2bitmap: &Matrix,
    mut mesh: Mesh,
    alpha: i32,
) {
    let mut triangle = [MeshVertex::default(); 3];
    while !mesh.stream.is_eof() {
        let Some((vertex, flag)) = mesh.read_vertex(object2bitmap) else {
            return;
        };

        if flag == 0 {
            triangle[0] = vertex;
            for corner in &mut triangle[1..] {
                let Some((vertex, _)) = mesh.read_vertex(object2bitmap) else {
                    return;
                };
                *corner = vertex;
            }
        } else {
            if flag == 1 {
                triangle[0] = triangle[1];
            }

            triangle[1] = triangle[2];
            triangle[2] = vertex;
        }
        if !draw_gouraud(bitmap, control, alpha, &triangle, mesh.steps.as_deref()) {
            return;
        }
    }
}

/// `DrawLatticeGouraudShading`
fn draw_lattice_gouraud_shading(
    bitmap: &mut DIBitmap,
    control: &RenderControl<'_>,
    object2bitmap: &Matrix,
    mut mesh: Mesh,
    row_verts: i32,
    alpha: i32,
) {
    let Some(mut last) = mesh.read_vertex_row(object2bitmap, row_verts) else {
        return;
    };
    while let Some(row) = mesh.read_vertex_row(object2bitmap, row_verts) {
        for (last, row) in last.windows(2).zip(row.windows(2)) {
            for triangle in [[last[1], row[0], last[0]], [last[1], row[0], row[1]]] {
                if !draw_gouraud(bitmap, control, alpha, &triangle, mesh.steps.as_deref()) {
                    return;
                }
            }
        }
        last = row;
    }
}

/// `CubicBezierPatch`: `points[x][y]`
#[derive(Clone, Copy, Default)]
struct CubicBezierPatch {
    points: [[PointF; 4]; 4],
}

/// Divides a cubic Bézier curve in the middle.
fn subdivide_curve(p: [PointF; 4]) -> ([PointF; 4], [PointF; 4]) {
    let level1 = [
        0.5 * (p[0] + p[1]),
        0.5 * (p[1] + p[2]),
        0.5 * (p[2] + p[3]),
    ];
    let level2 = [0.5 * (level1[0] + level1[1]), 0.5 * (level1[1] + level1[2])];
    let level3 = 0.5 * (level2[0] + level2[1]);
    (
        [p[0], level1[0], level2[0], level3],
        [level3, level2[1], level1[2], p[3]],
    )
}

impl CubicBezierPatch {
    /// `kBoundaryPathSize`
    const BOUNDARY_PATH_SIZE: usize = 13;

    /// `CubicBezierPatch::IsSmall`
    fn is_small(&self) -> bool {
        let bbox = FloatRect::get_bbox(self.points.as_flattened());
        bbox.width() < 2.0 && bbox.height() < 2.0
    }

    /// `CubicBezierPatch::GetBoundary`: a cubic Bézier path of the outer
    /// control points. The boundary of the patch does not always contain all
    /// its points, but for "small" patches it is reasonably close.
    fn get_boundary(&self) -> [PointF; Self::BOUNDARY_PATH_SIZE] {
        let p = &self.points;
        [
            p[0][0], p[0][1], p[0][2], p[0][3], p[1][3], p[2][3], p[3][3], p[3][2], p[3][1],
            p[3][0], p[2][0], p[1][0], p[0][0],
        ]
    }

    /// `CubicBezierPatch::SubdivideVertical`: the top and the bottom.
    fn subdivide_vertical(&self) -> (Self, Self) {
        let mut top = Self::default();
        let mut bottom = Self::default();
        for x in 0..4 {
            (top.points[x], bottom.points[x]) = subdivide_curve(self.points[x]);
        }
        (top, bottom)
    }

    /// `CubicBezierPatch::SubdivideHorizontal`: the left and the right.
    fn subdivide_horizontal(&self) -> (Self, Self) {
        let mut left = Self::default();
        let mut right = Self::default();
        for y in 0..4 {
            let (l, r) = subdivide_curve(std::array::from_fn(|x| self.points[x][y]));
            for x in 0..4 {
                left.points[x][y] = l[x];
                right.points[x][y] = r[x];
            }
        }
        (left, right)
    }
}

/// `Interpolate`: `None` if it overflows.
fn interpolate(p1: i32, p2: i32, delta1: i32, delta2: i32) -> Option<i32> {
    p2.checked_sub(p1)?
        .checked_mul(delta1)?
        .checked_div(delta2)?
        .checked_add(p1)
}

/// `CoonColor`
type CoonColor = [i32; 3];

/// `CoonColor::BiInterpol`: `None` if it overflows.
fn bi_interpol(
    colors: &[CoonColor; 4],
    x: i32,
    y: i32,
    x_scale: i32,
    y_scale: i32,
) -> Option<CoonColor> {
    let mut result = [0; 3];
    for (i, comp) in result.iter_mut().enumerate() {
        // `BiInterpolImpl`
        let x1 = interpolate(colors[0][i], colors[3][i], x, x_scale)?;
        let x2 = interpolate(colors[1][i], colors[2][i], x, x_scale)?;
        *comp = interpolate(x1, x2, y, y_scale)?;
    }
    Some(result)
}

/// `CoonColor::Distance`
fn distance(a: &CoonColor, b: &CoonColor) -> i32 {
    let mut max = i32::MIN;
    for (a, b) in a.iter().zip(b) {
        max = max.max(a.wrapping_sub(*b).wrapping_abs());
    }
    max
}

/// `PatchDrawer`
struct PatchDrawer<'a> {
    path: Path,
    device: RenderDevice,
    control: &'a RenderControl<'a>,
    no_path_smooth: bool,
    alpha: i32,
    patch_colors: [CoonColor; 4],
    steps: Option<&'a ShadingSteps>,
}

impl PatchDrawer<'_> {
    /// `kCoonColorThreshold`
    const COON_COLOR_THRESHOLD: i32 = 4;

    /// `PatchDrawer::Draw`: divides the patch until its parts are small or
    /// have one colour. The depth is that of the bits of the scales, which
    /// overflow at the end.
    fn draw(
        &mut self,
        x_scale: i32,
        y_scale: i32,
        left: i32,
        bottom: i32,
        patch: &CubicBezierPatch,
    ) {
        if !self.control.spend(200) {
            return;
        }
        let small = patch.is_small();

        let color_at = |x: i32, y: i32| bi_interpol(&self.patch_colors, x, y, x_scale, y_scale);
        let Some(color) = color_at(left, bottom) else {
            return;
        };
        let mut d_bottom = 0;
        let mut d_left = 0;
        let mut d_top = 0;
        let mut d_right = 0;
        if !small {
            let right = left.wrapping_add(1);
            let top = bottom.wrapping_add(1);
            let Some(color1) = color_at(left, top) else {
                return;
            };
            let Some(color2) = color_at(right, top) else {
                return;
            };
            let Some(color3) = color_at(right, bottom) else {
                return;
            };
            d_bottom = distance(&color3, &color);
            d_left = distance(&color1, &color);
            d_top = distance(&color1, &color2);
            d_right = distance(&color2, &color3);
        }

        let is_close = |distance: i32| distance < Self::COON_COLOR_THRESHOLD;
        if small || (is_close(d_bottom) && is_close(d_left) && is_close(d_top) && is_close(d_right))
        {
            self.draw_part(patch, &color);
        } else if is_close(d_bottom) && is_close(d_top) {
            let (top_patch, bottom_patch) = patch.subdivide_vertical();
            let y_scale = y_scale.wrapping_mul(2);
            let bottom = bottom.wrapping_mul(2);
            self.draw(x_scale, y_scale, left, bottom, &top_patch);
            self.draw(
                x_scale,
                y_scale,
                left,
                bottom.wrapping_add(1),
                &bottom_patch,
            );
        } else if is_close(d_left) && is_close(d_right) {
            let (left_patch, right_patch) = patch.subdivide_horizontal();
            let x_scale = x_scale.wrapping_mul(2);
            let left = left.wrapping_mul(2);
            self.draw(x_scale, y_scale, left, bottom, &left_patch);
            self.draw(x_scale, y_scale, left.wrapping_add(1), bottom, &right_patch);
        } else {
            let (top_patch, bottom_patch) = patch.subdivide_vertical();
            let (top_left, top_right) = top_patch.subdivide_horizontal();
            let (bottom_left, bottom_right) = bottom_patch.subdivide_horizontal();
            let x_scale = x_scale.wrapping_mul(2);
            let y_scale = y_scale.wrapping_mul(2);
            let left = left.wrapping_mul(2);
            let bottom = bottom.wrapping_mul(2);
            let right = left.wrapping_add(1);
            let top = bottom.wrapping_add(1);
            self.draw(x_scale, y_scale, left, bottom, &top_left);
            self.draw(x_scale, y_scale, left, top, &bottom_left);
            self.draw(x_scale, y_scale, right, bottom, &top_right);
            self.draw(x_scale, y_scale, right, top, &bottom_right);
        }
    }

    /// The part of `Draw` that fills the patch with a colour.
    fn draw_part(&mut self, patch: &CubicBezierPatch, color: &CoonColor) {
        let boundary = patch.get_boundary();
        for (point, boundary) in self.path.points_mut().iter_mut().zip(boundary) {
            point.point = boundary;
        }
        let mut bbox = FloatRect::get_bbox(&boundary).get_outer_rect();
        bbox.intersect(self.device.get_clip_box());
        if !self.control.spend(1000 + area(&bbox)) {
            return;
        }

        let mut fill_options = FillRenderOptions::winding_options();
        fill_options.full_cover = true;
        if self.no_path_smooth {
            fill_options.aliased_path = true;
        }

        let color = match self.steps {
            Some(steps) => steps[color[0].clamp(0, SHADING_STEPS as i32 - 1) as usize],
            None => argb_encode(
                self.alpha as u32,
                color[0] as u32,
                color[1] as u32,
                color[2] as u32,
            ),
        };
        self.device
            .draw_path(&self.path, None, None, color, 0, &fill_options);
    }
}

/// `DrawCoonPatchMeshes`
fn draw_coon_patch_meshes(
    shading_type: ShadingType,
    bitmap: &BitmapRef,
    control: &RenderControl<'_>,
    object2bitmap: &Matrix,
    mut mesh: Mesh,
    no_path_smooth: bool,
    alpha: i32,
) {
    let Some(device) = RenderDevice::create_for_bitmap(Rc::clone(bitmap), None, false) else {
        return;
    };
    let width = device.get_width() as f32;
    let height = device.get_height() as f32;

    let mut path = Path::new();
    for i in 0..CubicBezierPatch::BOUNDARY_PATH_SIZE {
        let point_type = if i == 0 {
            PathPointType::Move
        } else {
            PathPointType::Bezier
        };
        path.append_point(PointF::default(), point_type);
    }
    let steps = mesh.steps.take();
    let mut patch_drawer = PatchDrawer {
        path,
        device,
        control,
        no_path_smooth,
        alpha,
        patch_colors: [[0; 3]; 4],
        steps: steps.as_deref(),
    };

    let mut coords = [PointF::default(); 16];
    let is_tensor = shading_type == ShadingType::TensorProductPatchMesh;
    let point_count = if is_tensor { 16 } else { 12 };
    let stream = &mut mesh.stream;
    while !stream.is_eof() && stream.can_read_flag() {
        if !control.go_on(200) {
            return;
        }
        let flag = stream.read_flag() as usize;
        let mut start_point = 0;
        let mut start_color = 0;
        if flag != 0 {
            start_point = 4;
            start_color = 2;
            let temp_coords: [PointF; 4] = std::array::from_fn(|i| coords[(flag * 3 + i) % 12]);
            coords[..4].copy_from_slice(&temp_coords);
            let colors = &mut patch_drawer.patch_colors;
            let temp_colors = [colors[flag % 4], colors[(flag + 1) % 4]];
            colors[..2].copy_from_slice(&temp_colors);
        }
        for coord in &mut coords[start_point..point_count] {
            if !stream.can_read_coords() {
                break;
            }
            *coord = object2bitmap.transform(stream.read_coords());
        }

        for color in &mut patch_drawer.patch_colors[start_color..] {
            if !stream.can_read_color() {
                break;
            }

            let rgb = stream.read_color();
            *color = if steps.is_none() {
                [rgb.red, rgb.green, rgb.blue].map(|c| (c * 255.0) as i32)
            } else {
                let index = component_to_shading_index(rgb.red, mesh.c0_min, mesh.c0_max);
                [index as i32, 0, 0]
            };
        }

        let bbox = FloatRect::get_bbox(&coords[..point_count]);
        if bbox.right <= 0.0 || bbox.left >= width || bbox.top <= 0.0 || bbox.bottom >= height {
            continue;
        }

        let mut patch = CubicBezierPatch::default();
        let p = &mut patch.points;
        p[0] = [coords[0], coords[1], coords[2], coords[3]];
        p[1][3] = coords[4];
        p[2][3] = coords[5];
        p[3] = [coords[9], coords[8], coords[7], coords[6]];
        p[2][0] = coords[10];
        p[1][0] = coords[11];
        if is_tensor {
            p[1][1] = coords[12];
            p[1][2] = coords[13];
            p[2][2] = coords[14];
            p[2][1] = coords[15];
        } else {
            // These equations are from ISO 32000-2:2020, page 267, in
            // 8.7.4.5.8 Type 7 (tensor-product patch mesh) shadings. The
            // corner next to the point, its two neighbours, the two corners
            // at the sides, the points of the far sides, the far corner.
            let inner = |corner: PointF, near: PointF, sides: PointF, far: PointF, last: PointF| {
                (1.0_f32 / 9.0)
                    * ((((-4.0_f32 * corner) + (6.0_f32 * near)) - (2.0_f32 * sides))
                        + (3.0_f32 * far)
                        - (1.0_f32 * last))
            };
            p[1][1] = inner(
                p[0][0],
                p[0][1] + p[1][0],
                p[0][3] + p[3][0],
                p[3][1] + p[1][3],
                p[3][3],
            );
            p[1][2] = inner(
                p[0][3],
                p[0][2] + p[1][3],
                p[0][0] + p[3][3],
                p[3][2] + p[1][0],
                p[3][0],
            );
            p[2][1] = inner(
                p[3][0],
                p[3][1] + p[2][0],
                p[3][3] + p[0][0],
                p[0][1] + p[2][3],
                p[0][3],
            );
            p[2][2] = inner(
                p[3][3],
                p[3][2] + p[2][3],
                p[3][0] + p[0][3],
                p[0][2] + p[2][0],
                p[0][0],
            );
        }

        patch_drawer.draw(1, 1, 0, 0, &patch);
    }
}

/// `CPDF_RenderShading::Draw`: draws the part `clip_rect` of a shading, with
/// `matrix` from the shading to the device.
pub fn draw(
    device: &mut RenderDevice,
    control: &RenderControl<'_>,
    pattern: &ShadingPattern,
    matrix: &Matrix,
    clip_rect: &Rect,
    alpha: i32,
    options: &RenderOptions,
) {
    let Some(cs) = pattern.get_cs() else {
        return;
    };
    let Some(dict) = pattern.get_shading_dict() else {
        return;
    };

    let mut background = 0;
    if !pattern.is_shading_object()
        && dict.key_exist("Background")
        && let Some(back_color) = dict.get_array_for("Background")
        && back_color.size() >= cs.component_count() as usize
    {
        let comps = read_array_elements_to_vector(&back_color, cs.component_count() as usize);
        let rgb = cs.get_rgb_or_zeros_on_error(&comps);
        background = argb_encode(255, to_byte(rgb.red), to_byte(rgb.green), to_byte(rgb.blue));
    }
    let mut clip_rect_bbox = *clip_rect;
    if dict.key_exist("BBox") {
        clip_rect_bbox.intersect(
            &matrix
                .transform_rect(&dict.get_rect_for("BBox"))
                .get_outer_rect(),
        );
    }
    let Some(buffer) = DeviceBuffer::new(&clip_rect_bbox) else {
        return;
    };
    let bitmap = buffer.bitmap();

    if background != 0 {
        bitmap.borrow_mut().clear(background);
    }
    let final_matrix = *matrix * *buffer.get_matrix();
    let funcs = pattern.get_funcs();
    let shading_type = pattern.get_shading_type();
    match shading_type {
        ShadingType::Invalid => return,
        ShadingType::FunctionBased => draw_func_shading(
            &mut bitmap.borrow_mut(),
            control,
            &final_matrix,
            &dict,
            &funcs,
            &cs,
            alpha,
        ),
        ShadingType::Axial => draw_axial_shading(
            &mut bitmap.borrow_mut(),
            control,
            &final_matrix,
            &dict,
            &funcs,
            &cs,
            alpha,
        ),
        ShadingType::Radial => draw_radial_shading(
            &mut bitmap.borrow_mut(),
            control,
            &final_matrix,
            &dict,
            &funcs,
            &cs,
            alpha,
        ),
        ShadingType::FreeFormGouraudTriangleMesh
        | ShadingType::LatticeFormGouraudTriangleMesh
        | ShadingType::CoonsPatchMesh
        | ShadingType::TensorProductPatchMesh => {
            // The shading object can be a stream or a dictionary. We do not
            // handle the case of dictionary at the moment.
            let object = pattern.get_shading_object();
            if let Some(stream) = object.as_ref().and_then(|object| object.as_stream()) {
                draw_mesh(
                    shading_type,
                    bitmap,
                    control,
                    &final_matrix,
                    stream,
                    &funcs,
                    &cs,
                    options.get_options().no_path_smooth,
                    alpha,
                );
            }
        }
    }

    if options.color_mode_is(ColorMode::Alpha) {
        bitmap.borrow_mut().set_red_from_alpha();
    } else if options.color_mode_is(ColorMode::Gray) {
        bitmap
            .borrow_mut()
            .convert_color_scale(/*is_white_on_black=*/ false);
    }

    buffer.output_to_device(device);
}

#[allow(clippy::too_many_arguments)]
fn draw_mesh(
    shading_type: ShadingType,
    bitmap: &BitmapRef,
    control: &RenderControl<'_>,
    object2bitmap: &Matrix,
    stream: &Rc<Stream>,
    funcs: &Functions,
    cs: &Rc<ColorSpace>,
    no_path_smooth: bool,
    alpha: i32,
) {
    let is_lattice = shading_type == ShadingType::LatticeFormGouraudTriangleMesh;
    let row_verts = if is_lattice {
        stream.get_dict().get_integer_for("VerticesPerRow")
    } else {
        0
    };
    if is_lattice && row_verts < 2 {
        return;
    }
    let Some(mesh) = Mesh::load(shading_type, Rc::clone(stream), funcs, cs, alpha) else {
        return;
    };
    if is_lattice {
        draw_lattice_gouraud_shading(
            &mut bitmap.borrow_mut(),
            control,
            object2bitmap,
            mesh,
            row_verts,
            alpha,
        );
    } else if shading_type == ShadingType::FreeFormGouraudTriangleMesh {
        draw_free_gouraud_shading(
            &mut bitmap.borrow_mut(),
            control,
            object2bitmap,
            mesh,
            alpha,
        );
    } else {
        draw_coon_patch_meshes(
            shading_type,
            bitmap,
            control,
            object2bitmap,
            mesh,
            no_path_smooth,
            alpha,
        );
    }
}
