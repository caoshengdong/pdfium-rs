//---------------------------------------------------------------------------------
//
//  Little Color Management System
//  Copyright (c) 1998-2026 Marti Maria Saguer
//
// Permission is hereby granted, free of charge, to any person obtaining
// a copy of this software and associated documentation files (the "Software"),
// to deal in the Software without restriction, including without limitation
// the rights to use, copy, modify, merge, publish, distribute, sublicense,
// and/or sell copies of the Software, and to permit persons to whom the Software
// is furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in
// all copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
// EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO
// THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
// NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE
// LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
// OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION
// WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
//
//---------------------------------------------------------------------------------
//
// Ported from Little CMS 2.19.1 as PDFium carries it: third_party/lcms/src/src/cmsintrp.c

//! Interpolation in tables of one to fifteen dimensions, in 16 bits and in
//! floating point.
//!
//! The 16-bit routines are fixed point arithmetic that may wrap around in the
//! original (it is excused from the sanitizer there); here the wrapping is
//! written out. A read beyond the table, which rounding can cause just below
//! the last node and which then has the weight zero, gives zero.

/// `MAX_INPUT_DIMENSIONS`
pub(crate) const MAX_INPUT_DIMENSIONS: usize = 15;
/// `cmsMAXCHANNELS`: the maximum number of channels in ICC profiles.
pub(crate) const MAX_CHANNELS: usize = 16;

/// `cmsInterpParams`: the shape of a table and the way to interpolate in it.
#[derive(Debug, Clone)]
pub(crate) struct InterpParams {
    /// `CMS_LERP_FLAGS_TRILINEAR`
    pub(crate) trilinear: bool,
    inputs: usize,
    outputs: usize,
    /// Number of nodes minus one, for each input.
    domain: [u32; MAX_INPUT_DIMENSIONS],
    /// Factors to index the table, from the last input to the first.
    opta: [u32; MAX_INPUT_DIMENSIONS],
}

/// `_cmsToFixedDomain`
fn to_fixed_domain(a: i32) -> i32 {
    a.wrapping_add(a.wrapping_add(0x7fff) / 0xffff)
}

/// `FIXED_TO_INT`
fn fixed_to_int(x: i32) -> i32 {
    x >> 16
}

/// `FIXED_REST_TO_INT`
fn fixed_rest_to_int(x: i32) -> i32 {
    x & 0xffff
}

/// `LinearInterp`
fn linear_interp(a: i32, l: i32, h: i32) -> u16 {
    let dif = (h.wrapping_sub(l) as u32)
        .wrapping_mul(a as u32)
        .wrapping_add(0x8000);
    (dif >> 16).wrapping_add(l as u32) as u16
}

/// The macro `LERP` of the 16-bit bilinear and trilinear interpolation.
fn lerp16(a: i32, l: i32, h: i32) -> i32 {
    let step = h.wrapping_sub(l).wrapping_mul(a).wrapping_add(0x8000) >> 16;
    i32::from(l.wrapping_add(step) as u16)
}

/// The macro `LERP` of the floating point interpolation.
fn lerp_float(a: f32, l: f32, h: f32) -> f32 {
    l + ((h - l) * a)
}

/// `fclamp`: to prevent out of bounds indexing.
fn fclamp(v: f32) -> f32 {
    if v < 1.0e-9 || v.is_nan() {
        0.0
    } else if v > 1.0 {
        1.0
    } else {
        v
    }
}

fn at16(table: &[u16], index: usize) -> i32 {
    i32::from(table.get(index).copied().unwrap_or(0))
}

fn at_float(table: &[f32], index: usize) -> f32 {
    table.get(index).copied().unwrap_or(0.0)
}

/// `LinLerp1D`: linear interpolation in a table that is not empty.
pub(crate) fn lin_lerp_1d(value: u16, table: &[u16]) -> u16 {
    let domain = table.len().saturating_sub(1);

    // if last value or just one point
    if value == 0xffff || domain == 0 {
        return at16(table, domain) as u16;
    }
    let val3 = to_fixed_domain((domain as i32).wrapping_mul(i32::from(value)));
    let cell0 = fixed_to_int(val3) as usize; // Cell is 16 MSB bits
    let rest = fixed_rest_to_int(val3); // Rest is 16 LSB bits
    linear_interp(rest, at16(table, cell0), at16(table, cell0.wrapping_add(1)))
}

/// `LinLerp1Dfloat`
pub(crate) fn lin_lerp_1d_float(value: f32, table: &[f32]) -> f32 {
    let domain = table.len().saturating_sub(1);
    let mut val2 = fclamp(value);

    // if last value...
    if val2 == 1.0 || domain == 0 {
        return at_float(table, domain);
    }
    val2 *= domain as f32;
    let cell0 = val2.floor() as usize;
    let cell1 = val2.ceil() as usize;
    let rest = val2 - cell0 as f32;
    let y0 = at_float(table, cell0);
    let y1 = at_float(table, cell1);
    y0 + (y1 - y0) * rest
}

/// One input of a 16-bit interpolation: the index of its cell, the step to the
/// next one (zero on the last node) and the rest.
struct Cell16 {
    base: usize,
    step: usize,
    rest: i32,
}

fn cell16(input: u16, domain: u32, opta: u32) -> Cell16 {
    let fixed = to_fixed_domain(i32::from(input).wrapping_mul(domain as i32));
    Cell16 {
        base: (opta as usize).wrapping_mul(fixed_to_int(fixed) as usize),
        step: if input == 0xffff { 0 } else { opta as usize },
        rest: fixed_rest_to_int(fixed),
    }
}

/// The same for a floating point interpolation.
struct CellFloat {
    base: usize,
    step: usize,
    rest: f32,
}

fn cell_float(input: f32, domain: u32, opta: u32) -> CellFloat {
    let clamped = fclamp(input);
    let p = clamped * domain as f32;
    let cell = p.floor();
    CellFloat {
        base: (opta as usize).wrapping_mul(cell as usize),
        step: if clamped >= 1.0 { 0 } else { opta as usize },
        rest: p - cell,
    }
}

/// The slice of `N` inputs that an interpolation starts with.
fn first<const N: usize, T: Copy + Default>(values: &[T]) -> [T; N] {
    let mut out = [T::default(); N];
    for (o, v) in out.iter_mut().zip(values) {
        *o = *v;
    }
    out
}

/// `Eval1Input`
fn eval_1_input(input: &[u16], output: &mut [u16], table: &[u16], domain: &[u32], opta: &[u32]) {
    let [value] = first(input);
    let [domain] = first(domain);
    let [opta] = first(opta);

    // if last value...
    if value == 0xffff || domain == 0 {
        let y0 = (domain as usize).wrapping_mul(opta as usize);
        for (i, out) in output.iter_mut().enumerate() {
            *out = at16(table, y0 + i) as u16;
        }
        return;
    }
    let cell = cell16(value, domain, opta);
    for (i, out) in output.iter_mut().enumerate() {
        let y0 = at16(table, cell.base + i);
        let y1 = at16(table, cell.base + cell.step + i);
        *out = linear_interp(cell.rest, y0, y1);
    }
}

/// `Eval1InputFloat`
fn eval_1_input_float(
    input: &[f32],
    output: &mut [f32],
    table: &[f32],
    domain: &[u32],
    opta: &[u32],
) {
    let [value] = first(input);
    let [domain] = first(domain);
    let [opta] = first(opta);
    let opta = opta as usize;
    let mut val2 = fclamp(value);

    // if last value...
    if val2 == 1.0 || domain == 0 {
        let start = (domain as usize).wrapping_mul(opta);
        for (i, out) in output.iter_mut().enumerate() {
            *out = at_float(table, start + i);
        }
        return;
    }
    val2 *= domain as f32;
    let cell0 = val2.floor();
    let cell1 = val2.ceil();
    let rest = val2 - cell0;
    let cell0 = (cell0 as usize).wrapping_mul(opta);
    let cell1 = (cell1 as usize).wrapping_mul(opta);
    for (i, out) in output.iter_mut().enumerate() {
        let y0 = at_float(table, cell0 + i);
        let y1 = at_float(table, cell1 + i);
        *out = y0 + (y1 - y0) * rest;
    }
}

/// `BilinearInterp16`
fn bilinear_interp16(
    input: &[u16],
    output: &mut [u16],
    table: &[u16],
    domain: &[u32],
    opta: &[u32],
) {
    let input: [u16; 2] = first(input);
    let domain: [u32; 2] = first(domain);
    let opta: [u32; 2] = first(opta);
    let x = cell16(input[0], domain[0], opta[1]);
    let y = cell16(input[1], domain[1], opta[0]);
    let origin = x.base + y.base;
    for (i, out) in output.iter_mut().enumerate() {
        let dens = |offset: usize| at16(table, origin + offset + i);
        let dx0 = lerp16(x.rest, dens(0), dens(x.step));
        let dx1 = lerp16(x.rest, dens(y.step), dens(x.step + y.step));
        *out = lerp16(y.rest, dx0, dx1) as u16;
    }
}

/// `BilinearInterpFloat`
fn bilinear_interp_float(
    input: &[f32],
    output: &mut [f32],
    table: &[f32],
    domain: &[u32],
    opta: &[u32],
) {
    let input: [f32; 2] = first(input);
    let domain: [u32; 2] = first(domain);
    let opta: [u32; 2] = first(opta);
    let x = cell_float(input[0], domain[0], opta[1]);
    let y = cell_float(input[1], domain[1], opta[0]);
    let origin = x.base + y.base;
    for (i, out) in output.iter_mut().enumerate() {
        let dens = |offset: usize| at_float(table, origin + offset + i);
        let dx0 = lerp_float(x.rest, dens(0), dens(x.step));
        let dx1 = lerp_float(x.rest, dens(y.step), dens(x.step + y.step));
        *out = lerp_float(y.rest, dx0, dx1);
    }
}

/// `TrilinearInterp16`
fn trilinear_interp16(
    input: &[u16],
    output: &mut [u16],
    table: &[u16],
    domain: &[u32],
    opta: &[u32],
) {
    let input: [u16; 3] = first(input);
    let domain: [u32; 3] = first(domain);
    let opta: [u32; 3] = first(opta);
    let x = cell16(input[0], domain[0], opta[2]);
    let y = cell16(input[1], domain[1], opta[1]);
    let z = cell16(input[2], domain[2], opta[0]);
    let origin = x.base + y.base + z.base;
    for (i, out) in output.iter_mut().enumerate() {
        let dens = |offset: usize| at16(table, origin + offset + i);
        let along_x = |offset: usize| lerp16(x.rest, dens(offset), dens(offset + x.step));
        let dx00 = along_x(0);
        let dx01 = along_x(z.step);
        let dx10 = along_x(y.step);
        let dx11 = along_x(y.step + z.step);
        let dxy0 = lerp16(y.rest, dx00, dx10);
        let dxy1 = lerp16(y.rest, dx01, dx11);
        *out = lerp16(z.rest, dxy0, dxy1) as u16;
    }
}

/// `TrilinearInterpFloat`
fn trilinear_interp_float(
    input: &[f32],
    output: &mut [f32],
    table: &[f32],
    domain: &[u32],
    opta: &[u32],
) {
    let input: [f32; 3] = first(input);
    let domain: [u32; 3] = first(domain);
    let opta: [u32; 3] = first(opta);
    let x = cell_float(input[0], domain[0], opta[2]);
    let y = cell_float(input[1], domain[1], opta[1]);
    let z = cell_float(input[2], domain[2], opta[0]);
    let origin = x.base + y.base + z.base;
    for (i, out) in output.iter_mut().enumerate() {
        let dens = |offset: usize| at_float(table, origin + offset + i);
        let along_x = |offset: usize| lerp_float(x.rest, dens(offset), dens(offset + x.step));
        let dx00 = along_x(0);
        let dx01 = along_x(z.step);
        let dx10 = along_x(y.step);
        let dx11 = along_x(y.step + z.step);
        let dxy0 = lerp_float(y.rest, dx00, dx10);
        let dxy1 = lerp_float(y.rest, dx01, dx11);
        *out = lerp_float(z.rest, dxy0, dxy1);
    }
}

/// The path of a tetrahedral interpolation from the first corner of a cell to
/// the last: the offsets of the two corners between them, and which rest
/// belongs to which of the three steps (0 for x, 1 for y, 2 for z).
fn tetrahedron<T: PartialOrd>(rest: [T; 3], step: [usize; 3]) -> Option<([usize; 2], [usize; 3])> {
    let [rx, ry, rz] = rest;
    let order = if rx >= ry && ry >= rz {
        [0, 1, 2]
    } else if rx >= rz && rz >= ry {
        [0, 2, 1]
    } else if rz >= rx && rx >= ry {
        [2, 0, 1]
    } else if ry >= rx && rx >= rz {
        [1, 0, 2]
    } else if ry >= rz && rz >= rx {
        [1, 2, 0]
    } else if rz >= ry && ry >= rx {
        [2, 1, 0]
    } else {
        return None;
    };
    let near = step[order[0]];
    Some(([near, near + step[order[1]]], order))
}

/// `TetrahedralInterp16`, and the same thing written differently in the middle
/// of `Eval4Inputs`: Sakamoto's algorithm.
///
/// Where two rests are equal the original's two versions may go through
/// different corners, but the corner's weight is then zero in the difference
/// of the two rests, so that the sums are the same.
fn tetrahedral_interp16(
    input: &[u16],
    output: &mut [u16],
    table: &[u16],
    domain: &[u32],
    opta: &[u32],
) {
    let input: [u16; 3] = first(input);
    let domain: [u32; 3] = first(domain);
    let opta: [u32; 3] = first(opta);
    let x = cell16(input[0], domain[0], opta[2]);
    let y = cell16(input[1], domain[1], opta[1]);
    let z = cell16(input[2], domain[2], opta[0]);
    let rests = [x.rest, y.rest, z.rest];
    let steps = [x.step, y.step, z.step];
    let last = x.step + y.step + z.step;
    let Some((corners, order)) = tetrahedron(rests, steps) else {
        return;
    };
    let table = table.get(x.base + y.base + z.base..).unwrap_or_default();

    // The output should be ROUND_FIXED_TO_INT(_cmsToFixedDomain(rest)), which
    // the original replaces by this at the cost of being off by one at 7fff
    // and 17ffe.
    for (i, out) in output.iter_mut().enumerate() {
        let c0 = at16(table, i);
        let p1 = at16(table, corners[0] + i);
        let p2 = at16(table, corners[1] + i);
        let p3 = at16(table, last + i);
        let rest = (p1 - c0)
            .wrapping_mul(rests[order[0]])
            .wrapping_add((p2 - p1).wrapping_mul(rests[order[1]]))
            .wrapping_add((p3 - p2).wrapping_mul(rests[order[2]]))
            .wrapping_add(0x8001);
        *out = c0.wrapping_add(rest.wrapping_add(rest >> 16) >> 16) as u16;
    }
}

/// `TetrahedralInterpFloat`
fn tetrahedral_interp_float(
    input: &[f32],
    output: &mut [f32],
    table: &[f32],
    domain: &[u32],
    opta: &[u32],
) {
    let input: [f32; 3] = first(input);
    let domain: [u32; 3] = first(domain);
    let opta: [u32; 3] = first(opta);
    let x = cell_float(input[0], domain[0], opta[2]);
    let y = cell_float(input[1], domain[1], opta[1]);
    let z = cell_float(input[2], domain[2], opta[0]);
    let rests = [x.rest, y.rest, z.rest];
    let steps = [x.step, y.step, z.step];
    let last = x.step + y.step + z.step;
    let origin = x.base + y.base + z.base;
    let path = tetrahedron(rests, steps);
    for (i, out) in output.iter_mut().enumerate() {
        let dens = |offset: usize| at_float(table, origin + offset + i);
        let c0 = dens(0);
        let mut c = [0.0f32; 3];
        if let Some((corners, order)) = path {
            let p1 = dens(corners[0]);
            let p2 = dens(corners[1]);
            c[order[0]] = p1 - c0;
            c[order[1]] = p2 - p1;
            c[order[2]] = dens(last) - p2;
        }
        // The order of this sum is that of the axes, not of the path.
        *out = c0 + c[0] * x.rest + c[1] * y.rest + c[2] * z.rest;
    }
}

/// `Eval4Inputs` to `Eval15Inputs`: two interpolations in one dimension less,
/// and a linear one between them.
fn eval_n_inputs(input: &[u16], output: &mut [u16], table: &[u16], domain: &[u32], opta: &[u32]) {
    let n = domain.len();
    let (Some((&value, input_rest)), Some((&first_domain, domain_rest)), Some(&factor)) = (
        input.split_first(),
        domain.split_first(),
        opta.get(n.wrapping_sub(1)),
    ) else {
        return;
    };
    if n <= 3 {
        return tetrahedral_interp16(input, output, table, domain, opta);
    }
    let cell = cell16(value, first_domain, factor);
    let mut tmp1 = [0u16; MAX_CHANNELS];
    let mut tmp2 = [0u16; MAX_CHANNELS];
    let outputs = output.len().min(MAX_CHANNELS);
    for (tmp, start) in [(&mut tmp1, cell.base), (&mut tmp2, cell.base + cell.step)] {
        let part = table.get(start..).unwrap_or_default();
        eval_n_inputs(input_rest, &mut tmp[..outputs], part, domain_rest, opta);
    }
    for (out, (y0, y1)) in output.iter_mut().zip(tmp1.iter().zip(&tmp2)) {
        *out = linear_interp(cell.rest, i32::from(*y0), i32::from(*y1));
    }
}

/// `Eval4InputsFloat` to `Eval15InputsFloat`
fn eval_n_inputs_float(
    input: &[f32],
    output: &mut [f32],
    table: &[f32],
    domain: &[u32],
    opta: &[u32],
) {
    let n = domain.len();
    let (Some((&value, input_rest)), Some((&first_domain, domain_rest)), Some(&factor)) = (
        input.split_first(),
        domain.split_first(),
        opta.get(n.wrapping_sub(1)),
    ) else {
        return;
    };
    if n <= 3 {
        return tetrahedral_interp_float(input, output, table, domain, opta);
    }
    let cell = cell_float(value, first_domain, factor);
    let mut tmp1 = [0f32; MAX_CHANNELS];
    let mut tmp2 = [0f32; MAX_CHANNELS];
    let outputs = output.len().min(MAX_CHANNELS);
    for (tmp, start) in [(&mut tmp1, cell.base), (&mut tmp2, cell.base + cell.step)] {
        let part = table.get(start..).unwrap_or_default();
        eval_n_inputs_float(input_rest, &mut tmp[..outputs], part, domain_rest, opta);
    }
    for (out, (y0, y1)) in output.iter_mut().zip(tmp1.iter().zip(&tmp2)) {
        *out = y0 + (y1 - y0) * cell.rest;
    }
}

impl InterpParams {
    /// `_cmsComputeInterpParamsEx`, for a table with `samples` nodes for each
    /// input. More than [`MAX_INPUT_DIMENSIONS`] inputs are refused, and so
    /// are as many outputs as no pipeline can have.
    pub(crate) fn new(samples: &[u32], outputs: usize) -> Option<InterpParams> {
        let inputs = samples.len();
        if inputs == 0 || inputs > MAX_INPUT_DIMENSIONS || outputs > MAX_CHANNELS {
            return None;
        }
        let mut domain = [0; MAX_INPUT_DIMENSIONS];
        for (d, n) in domain.iter_mut().zip(samples) {
            *d = n.checked_sub(1)?;
        }

        // Compute factors to apply to each component to index the grid array
        let mut opta = [0; MAX_INPUT_DIMENSIONS];
        let mut factor = outputs as u32;
        for (o, n) in opta.iter_mut().zip(samples.iter().rev()) {
            *o = factor;
            factor = factor.wrapping_mul(*n);
        }
        Some(InterpParams {
            trilinear: false,
            inputs,
            outputs,
            domain,
            opta,
        })
    }

    /// `Interpolation.Lerp16`, chosen as `DefaultInterpolatorsFactory` does.
    pub(crate) fn lerp16(&self, table: &[u16], input: &[u16], output: &mut [u16]) {
        let eval = match self.inputs {
            1 => eval_1_input,
            2 => bilinear_interp16,
            3 if self.trilinear => trilinear_interp16,
            3 => tetrahedral_interp16,
            _ => eval_n_inputs,
        };
        let outputs = self.outputs.min(output.len());
        eval(
            input,
            &mut output[..outputs],
            table,
            &self.domain[..self.inputs],
            &self.opta,
        );
    }

    /// `Interpolation.LerpFloat`, chosen as `DefaultInterpolatorsFactory`
    /// does.
    pub(crate) fn lerp_float(&self, table: &[f32], input: &[f32], output: &mut [f32]) {
        let eval = match self.inputs {
            1 => eval_1_input_float,
            2 => bilinear_interp_float,
            3 if self.trilinear => trilinear_interp_float,
            3 => tetrahedral_interp_float,
            _ => eval_n_inputs_float,
        };
        let outputs = self.outputs.min(output.len());
        eval(
            input,
            &mut output[..outputs],
            table,
            &self.domain[..self.inputs],
            &self.opta,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A table whose output is its input, for a grid of `nodes` per input.
    fn identity(inputs: usize, nodes: u32) -> Vec<u16> {
        let total = nodes.pow(inputs as u32);
        (0..total)
            .flat_map(|index| {
                (0..inputs).map(move |input| {
                    let node = index / nodes.pow((inputs - 1 - input) as u32) % nodes;
                    crate::gamma::quantize_val(f64::from(node), nodes)
                })
            })
            .collect()
    }

    #[test]
    fn identity_in_every_dimension() {
        for inputs in 1..=6usize {
            for nodes in [2, 3] {
                let table = identity(inputs, nodes);
                let table_float: Vec<f32> = table.iter().map(|v| f32::from(*v) / 65535.0).collect();
                let mut params = InterpParams::new(&vec![nodes; inputs], inputs).unwrap();
                for trilinear in [false, true] {
                    params.trilinear = trilinear;
                    for seed in 0..200u32 {
                        let input: Vec<u16> = (0..inputs as u32)
                            .map(|i| (seed * 7919 * (i + 3) + i * 12345).wrapping_mul(97) as u16)
                            .collect();
                        let mut output = vec![0; inputs];
                        params.lerp16(&table, &input, &mut output);
                        for (i, o) in input.iter().zip(&output) {
                            assert!((i32::from(*i) - i32::from(*o)).abs() <= 1);
                        }
                        let input: Vec<f32> =
                            input.iter().map(|v| f32::from(*v) / 65535.0).collect();
                        let mut output = vec![0.0; inputs];
                        params.lerp_float(&table_float, &input, &mut output);
                        for (i, o) in input.iter().zip(&output) {
                            assert!((i - o).abs() < 1e-4);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn short_tables_do_not_panic() {
        for inputs in 1..=5usize {
            let mut params = InterpParams::new(&vec![3; inputs], 3).unwrap();
            for trilinear in [false, true] {
                params.trilinear = trilinear;
                for value in [0, 0x8000, 0xfffe, 0xffff] {
                    params.lerp16(&[1; 5], &vec![value; inputs], &mut [0; 3]);
                    let value = f32::from(value) / 65535.0;
                    params.lerp_float(&[1.0; 5], &vec![value; inputs], &mut [0.0; 3]);
                }
                params.lerp_float(&[], &vec![f32::NAN; inputs], &mut [0.0; 3]);
            }
        }
    }

    #[test]
    fn limits() {
        assert!(InterpParams::new(&[2; 16], 1).is_none());
        assert!(InterpParams::new(&[], 1).is_none());
        assert!(InterpParams::new(&[2, 0], 1).is_none());
        assert_eq!(lin_lerp_1d_float(0.5, &[0.0, 1.0]), 0.5);
        assert_eq!(lin_lerp_1d_float(0.5, &[]), 0.0);
    }
}
