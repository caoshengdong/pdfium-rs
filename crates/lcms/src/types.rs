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
// Ported from Little CMS 2.19.1 as PDFium carries it: third_party/lcms/src/src/cmstypes.c

//! Reading of the types of tags.
//!
//! Every count in a profile is compared with the bytes that are left before
//! anything is allocated for it. The original allocates first and fails when
//! it runs out of bytes, with the same result.

use std::rc::Rc;

use crate::gamma::{CurveSegment, MINUS_INF, PLUS_INF, ToneCurve};
use crate::intrp::{MAX_CHANNELS, MAX_INPUT_DIMENSIONS};
use crate::io0::{Signature, TagObject, tag};
use crate::lut::{ClutTable, Pipeline, Stage, clut_entries};
use crate::mtrx::Mat3;
use crate::plugin::{Reader, fixed8_to_double, from_8_to_16};

/// `cmsTagTypeSignature` and the other signatures inside of tags.
pub(crate) mod type_sig {
    use crate::io0::Signature;

    pub(crate) const CURVE: Signature = u32::from_be_bytes(*b"curv");
    pub(crate) const LUT16: Signature = u32::from_be_bytes(*b"mft2");
    pub(crate) const LUT8: Signature = u32::from_be_bytes(*b"mft1");
    pub(crate) const LUT_A_TO_B: Signature = u32::from_be_bytes(*b"mAB ");
    pub(crate) const MULTI_PROCESS_ELEMENT: Signature = u32::from_be_bytes(*b"mpet");
    pub(crate) const PARAMETRIC_CURVE: Signature = u32::from_be_bytes(*b"para");
    pub(crate) const XYZ: Signature = u32::from_be_bytes(*b"XYZ ");
    /// `cmsCorbisBrokenXYZtype`: some broken types from old profiles.
    pub(crate) const CORBIS_BROKEN_XYZ: Signature = 0x17A5_05B8;
    /// `cmsMonacoBrokenCurveType`
    pub(crate) const MONACO_BROKEN_CURVE: Signature = 0x9478_ee00;

    pub(super) const CURVE_SET_ELEM: Signature = u32::from_be_bytes(*b"cvst");
    pub(super) const MATRIX_ELEM: Signature = u32::from_be_bytes(*b"matf");
    pub(super) const CLUT_ELEM: Signature = u32::from_be_bytes(*b"clut");
    pub(super) const B_ACS_ELEM: Signature = u32::from_be_bytes(*b"bACS");
    pub(super) const E_ACS_ELEM: Signature = u32::from_be_bytes(*b"eACS");
    pub(super) const FORMULA_CURVE_SEG: Signature = u32::from_be_bytes(*b"parf");
    pub(super) const SAMPLED_CURVE_SEG: Signature = u32::from_be_bytes(*b"samf");
    pub(super) const SEGMENTED_CURVE: Signature = u32::from_be_bytes(*b"curf");
}

/// The size of `_cmsTagBase`: the signature of a type and a reserved value.
const TAG_BASE: u32 = 8;

/// `SupportedTags`: the types a tag may have, for the tags that a transform
/// to sRGB reads. None for every other tag.
fn supported_types(tag: Signature) -> &'static [Signature] {
    match tag {
        tag::A_TO_B0 | tag::A_TO_B1 | tag::A_TO_B2 => {
            &[type_sig::LUT16, type_sig::LUT_A_TO_B, type_sig::LUT8]
        }
        tag::RED_COLORANT | tag::GREEN_COLORANT | tag::BLUE_COLORANT => {
            &[type_sig::XYZ, type_sig::CORBIS_BROKEN_XYZ]
        }
        tag::RED_TRC | tag::GREEN_TRC | tag::BLUE_TRC => &[
            type_sig::CURVE,
            type_sig::PARAMETRIC_CURVE,
            type_sig::MONACO_BROKEN_CURVE,
        ],
        tag::GRAY_TRC => &[type_sig::CURVE, type_sig::PARAMETRIC_CURVE],
        tag::D_TO_B0 | tag::D_TO_B1 | tag::D_TO_B2 => &[type_sig::MULTI_PROCESS_ELEMENT],
        _ => &[],
    }
}

/// The part of `cmsReadTag` that reads: the type of the tag `sig` at `offset`
/// and its value.
pub(crate) fn read_tag_at(
    io: &mut Reader,
    sig: Signature,
    offset: u32,
) -> Option<(Signature, TagObject)> {
    io.seek(offset)?;
    let base_type = io.type_base()?;
    if !supported_types(sig).contains(&base_type) {
        return None;
    }
    let object = match base_type {
        // `Type_XYZ_Read`
        type_sig::XYZ | type_sig::CORBIS_BROKEN_XYZ => TagObject::Xyz(io.xyz()?),
        type_sig::CURVE | type_sig::MONACO_BROKEN_CURVE => {
            TagObject::Curve(Rc::new(type_curve_read(io)?))
        }
        type_sig::PARAMETRIC_CURVE => TagObject::Curve(Rc::new(type_parametric_curve_read(io)?)),
        type_sig::LUT8 => TagObject::Pipeline(Rc::new(type_lut8_read(io)?)),
        type_sig::LUT16 => TagObject::Pipeline(Rc::new(type_lut16_read(io)?)),
        type_sig::LUT_A_TO_B => TagObject::Pipeline(Rc::new(type_lut_a_to_b_read(io)?)),
        type_sig::MULTI_PROCESS_ELEMENT => TagObject::Pipeline(Rc::new(type_mpe_read(io)?)),
        _ => return None,
    };
    Some((base_type, object))
}

/// `ReadPositionTable`: a table of `count` offsets and sizes, whose offsets
/// count from `base_offset`, and what `element` makes of the data at each.
fn read_position_table(
    io: &mut Reader,
    count: u32,
    base_offset: u32,
    mut element: impl FnMut(&mut Reader) -> Option<()>,
) -> Option<()> {
    // Verify there is enough space left to read at least two values for count
    // items.
    if io.remaining() / 8 < count as usize {
        return None;
    }
    // The original gets no memory for a table without items, and fails.
    if count == 0 {
        return None;
    }

    // Let's take the offsets to each element
    io.charge(count as usize * 4)?;
    let mut offsets = Vec::with_capacity(count as usize);
    for _ in 0..count {
        offsets.push(io.u32()?.wrapping_add(base_offset));
        let _size = io.u32()?;
    }

    // Seek to each element and read it
    for offset in offsets {
        io.seek(offset)?;
        element(io)?;
    }
    Some(())
}

// ----------------------------------------------------------------------------
// Curves

/// `Type_Curve_Read`
fn type_curve_read(io: &mut Reader) -> Option<ToneCurve> {
    match io.u32()? {
        // Linear.
        0 => ToneCurve::build_parametric(1, &[1.0]),
        // Specified as the exponent of gamma function
        1 => ToneCurve::build_parametric(1, &[fixed8_to_double(io.u16()?)]),
        // This is to prevent bad guys for doing bad things
        count if count > 0x7FFF => None,
        count => ToneCurve::build_tabulated16(io.u16_array(count as usize)?),
    }
}

/// `Type_ParametricCurve_Read`
fn type_parametric_curve_read(io: &mut Reader) -> Option<ToneCurve> {
    const PARAMS_BY_TYPE: [usize; 5] = [1, 3, 4, 5, 7];
    let kind = io.u16()?;
    let _reserved = io.u16()?;
    let n = *PARAMS_BY_TYPE.get(usize::from(kind))?;
    let mut params = [0.0; 10];
    for param in &mut params[..n] {
        *param = io.s15_fixed16()?;
    }
    ToneCurve::build_parametric(i32::from(kind) + 1, &params)
}

/// `ReadEmbeddedCurve`
fn read_embedded_curve(io: &mut Reader) -> Option<ToneCurve> {
    match io.type_base()? {
        type_sig::CURVE => type_curve_read(io),
        type_sig::PARAMETRIC_CURVE => type_parametric_curve_read(io),
        _ => None,
    }
}

/// `ReadSetOfCurves`
fn read_set_of_curves(io: &mut Reader, offset: u32, curves: usize) -> Option<Stage> {
    io.seek(offset)?;
    let mut set = Vec::with_capacity(curves);
    for _ in 0..curves {
        set.push(Rc::new(read_embedded_curve(io)?));
        io.alignment()?;
    }
    Stage::alloc_tone_curves(set)
}

// ----------------------------------------------------------------------------
// Lut8 and Lut16

/// The three numbers of channels and grid points that both types start with,
/// and the pipeline with the matrix.
fn read_lut_head(io: &mut Reader) -> Option<(Pipeline, usize, usize, u8)> {
    let input_channels = usize::from(io.u8()?);
    let output_channels = usize::from(io.u8()?);
    let clut_points = io.u8()?;
    let _padding = io.u8()?;

    // Impossible value, 0 for no CLUT and then 2 at least
    if clut_points == 1 {
        return None;
    }
    // Do some checking
    if input_channels == 0 || output_channels == 0 {
        return None;
    }
    // Allocates an empty Pipeline
    let mut lut = Pipeline::alloc(input_channels, output_channels)?;

    // Read the Matrix
    let mut matrix = [0.0; 9];
    for value in &mut matrix {
        *value = io.s15_fixed16()?;
    }
    // Only operates if not identity...
    let matrix = Mat3::from_slice(&matrix)?;
    if input_channels == 3 && !matrix.is_identity() {
        lut.insert_at_end(Stage::alloc_matrix3(&matrix, None))?;
    }
    Some((lut, input_channels, output_channels, clut_points))
}

/// `Read8bitTables`: 8-bit tables as gamma functions.
fn read_8bit_tables(io: &mut Reader, lut: &mut Pipeline, channels: usize) -> Option<()> {
    let mut tables = Vec::with_capacity(channels);
    for _ in 0..channels {
        let values = io.read(256)?.iter().map(|v| from_8_to_16(*v)).collect();
        tables.push(Rc::new(ToneCurve::build_tabulated16(values)?));
    }
    lut.insert_at_end(Stage::alloc_tone_curves(tables)?)
}

/// `Read16bitTables`: 16-bit tables as gamma functions.
fn read_16bit_tables(
    io: &mut Reader,
    lut: &mut Pipeline,
    channels: usize,
    entries: u16,
) -> Option<()> {
    // Maybe an empty table? (this is a lcms extension)
    if entries == 0 {
        return Some(());
    }
    // Check for malicious profiles
    if entries < 2 {
        return None;
    }
    let mut tables = Vec::with_capacity(channels);
    for _ in 0..channels {
        let values = io.u16_array(usize::from(entries))?;
        tables.push(Rc::new(ToneCurve::build_tabulated16(values)?));
    }
    // Add the table (which may certainly be an identity, but this is up to the
    // optimizer, not the reading code)
    lut.insert_at_end(Stage::alloc_tone_curves(tables)?)
}

/// `uipow`: `n * a ^ b`, `None` on overflow. The check for it comes after the
/// multiplication, so that a factor `a` too many has to fit.
fn uipow(n: u32, a: u32, b: usize) -> Option<u32> {
    if a == 0 || n == 0 {
        return Some(0);
    }
    let mut rv: u32 = 1;
    for _ in 0..b {
        rv = rv.wrapping_mul(a);
        // Check for overflow
        if rv > u32::MAX / a {
            return None;
        }
    }
    rv.checked_mul(n)
}

/// `Type_LUT8_Read`
fn type_lut8_read(io: &mut Reader) -> Option<Pipeline> {
    let (mut lut, inputs, outputs, clut_points) = read_lut_head(io)?;

    // Get input tables
    read_8bit_tables(io, &mut lut, inputs)?;

    // Get 3D CLUT. Check the overflow....
    let tab_size = uipow(outputs as u32, u32::from(clut_points), inputs)?;
    if tab_size > 0 {
        let bytes = io.read(tab_size as usize)?;
        io.charge(bytes.len() * 2)?;
        let table = bytes.iter().map(|v| from_8_to_16(*v)).collect();
        let grid = vec![u32::from(clut_points); inputs];
        lut.insert_at_end(Stage::alloc_clut(&grid, outputs, ClutTable::U16(table))?)?;
    }

    // Get output tables
    read_8bit_tables(io, &mut lut, outputs)?;
    Some(lut)
}

/// `Type_LUT16_Read`
fn type_lut16_read(io: &mut Reader) -> Option<Pipeline> {
    let (mut lut, inputs, outputs, clut_points) = read_lut_head(io)?;
    let input_entries = io.u16()?;
    let output_entries = io.u16()?;
    if input_entries > 0x7FFF || output_entries > 0x7FFF {
        return None;
    }

    // Get input tables
    read_16bit_tables(io, &mut lut, inputs, input_entries)?;

    // Get 3D CLUT
    let tab_size = uipow(outputs as u32, u32::from(clut_points), inputs)?;
    if tab_size > 0 {
        let table = io.u16_array(tab_size as usize)?;
        let grid = vec![u32::from(clut_points); inputs];
        let table = ClutTable::U16(table.into());
        lut.insert_at_end(Stage::alloc_clut(&grid, outputs, table)?)?;
    }

    // Get output tables
    read_16bit_tables(io, &mut lut, outputs, output_entries)?;
    Some(lut)
}

// ----------------------------------------------------------------------------
// LutAtoB

/// `ReadMatrix`
fn read_matrix(io: &mut Reader, offset: u32) -> Option<Stage> {
    // Go to address
    io.seek(offset)?;
    let mut mat = [0.0; 9];
    let mut off = [0.0; 3];
    for value in mat.iter_mut().chain(&mut off) {
        *value = io.s15_fixed16()?;
    }
    Some(Stage::alloc_matrix3(&Mat3::from_slice(&mat)?, Some(off)))
}

/// `ReadCLUT`
fn read_clut(io: &mut Reader, offset: u32, inputs: usize, outputs: usize) -> Option<Stage> {
    io.seek(offset)?;
    let grid_points8 = io.read(MAX_CHANNELS)?;
    // Impossible value, 0 for no CLUT and then 2 at least
    if grid_points8.contains(&1) {
        return None;
    }
    let grid: Vec<u32> = grid_points8[..inputs.min(MAX_INPUT_DIMENSIONS)]
        .iter()
        .map(|v| u32::from(*v))
        .collect();
    let precision = io.u8()?;
    let _padding = io.read(3)?;
    let entries = clut_entries(&grid, outputs)?;

    // Precision can be 1 or 2 bytes
    let table = match precision {
        1 => {
            let bytes = io.read(entries)?;
            io.charge(bytes.len() * 2)?;
            bytes.iter().map(|v| from_8_to_16(*v)).collect()
        }
        2 => io.u16_array(entries)?.into(),
        _ => return None,
    };
    Stage::alloc_clut(&grid, outputs, ClutTable::U16(table))
}

/// `Type_LUTA2B_Read`: the elements that a tag of ICC version 4 may have, in
/// the order in which data goes through them.
///
/// "A" curves -> CLUT -> "M" curves -> matrix -> "B" curves
fn type_lut_a_to_b_read(io: &mut Reader) -> Option<Pipeline> {
    let base_offset = io.tell().wrapping_sub(TAG_BASE);
    let input_chan = usize::from(io.u8()?);
    let output_chan = usize::from(io.u8()?);
    let _padding = io.u16()?;
    let offset_b = io.u32()?;
    let offset_mat = io.u32()?;
    let offset_m = io.u32()?;
    let offset_c = io.u32()?;
    let offset_a = io.u32()?;
    if input_chan == 0 || output_chan == 0 {
        return None;
    }

    // Allocates an empty LUT
    let mut lut = Pipeline::alloc(input_chan, output_chan)?;
    let at = |offset: u32| base_offset.wrapping_add(offset);
    if offset_a != 0 {
        lut.insert_at_end(read_set_of_curves(io, at(offset_a), input_chan)?)?;
    }
    if offset_c != 0 {
        lut.insert_at_end(read_clut(io, at(offset_c), input_chan, output_chan)?)?;
    }
    if offset_m != 0 {
        lut.insert_at_end(read_set_of_curves(io, at(offset_m), output_chan)?)?;
    }
    if offset_mat != 0 {
        lut.insert_at_end(read_matrix(io, at(offset_mat))?)?;
    }
    if offset_b != 0 {
        lut.insert_at_end(read_set_of_curves(io, at(offset_b), output_chan)?)?;
    }
    Some(lut)
}

// ----------------------------------------------------------------------------
// Multi process elements

/// `ReadSegmentedCurve`
///
/// Each curve is stored in one or more curve segments, with break-points
/// specified between curve segments. The first curve segment always starts at
/// -Infinity, and the last curve segment always ends at +Infinity.
fn read_segmented_curve(io: &mut Reader) -> Option<ToneCurve> {
    // That should be a segmented curve
    if io.u32()? != type_sig::SEGMENTED_CURVE {
        return None;
    }
    let _reserved = io.u32()?;
    let count = usize::from(io.u16()?);
    let _reserved = io.u16()?;
    if count < 1 {
        return None;
    }

    // The breakpoints, and the least a segment can take.
    if io.remaining() < (count - 1) * 4 + count * 12 {
        return None;
    }
    // Every curve gets a table of 4096 entries, for each of which up to all
    // segments are looked at.
    io.charge(8192 + count * 512)?;

    // Read breakpoints
    let mut breaks = Vec::with_capacity(count + 1);
    breaks.push(MINUS_INF);
    for _ in 1..count {
        breaks.push(io.f32()?);
    }
    breaks.push(PLUS_INF);

    // Read segments
    let mut segments = Vec::with_capacity(count);
    for x in breaks.windows(2) {
        let mut segment = CurveSegment {
            x0: x[0],
            x1: x[1],
            kind: 0,
            params: [0.0; 10],
            sampled_points: Vec::new(),
        };
        let element_sig = io.u32()?;
        let _reserved = io.u32()?;
        match element_sig {
            type_sig::FORMULA_CURVE_SEG => {
                const PARAMS_BY_TYPE: [usize; 3] = [4, 5, 5];
                let kind = io.u16()?;
                let _reserved = io.u16()?;
                segment.kind = i32::from(kind) + 6;
                let n = *PARAMS_BY_TYPE.get(usize::from(kind))?;
                for param in &mut segment.params[..n] {
                    *param = f64::from(io.f32()?);
                }
            }
            type_sig::SAMPLED_CURVE_SEG => {
                let count = io.u32()? as usize;
                if io.remaining() / 4 < count {
                    return None;
                }
                io.charge((count + 1) * 4)?;
                // The first point is implicit in the last stage, we allocate
                // an extra note to be populated latter on
                let mut points = Vec::with_capacity(count + 1);
                points.push(0.0);
                for _ in 0..count {
                    points.push(io.f32()?);
                }
                segment.sampled_points = points;
            }
            _ => return None,
        }
        segments.push(segment);
    }
    let mut curve = ToneCurve::build_segmented(segments)?;

    // Explore for missing implicit points. The table of 16 bits has been
    // made without them.
    for i in 0..curve.segments.len() {
        // If sampled curve, fix it
        if curve.segments[i].kind == 0 {
            let value = curve.eval_float(curve.segments[i].x0);
            if let Some(point) = curve.segments[i].sampled_points.first_mut() {
                *point = value;
            }
        }
    }
    Some(curve)
}

/// `Type_MPEcurve_Read`
fn type_mpe_curve_read(io: &mut Reader) -> Option<Stage> {
    // Get actual position as a basis for element offsets
    let base_offset = io.tell().wrapping_sub(TAG_BASE);
    let input_chans = io.u16()?;
    let output_chans = io.u16()?;
    if input_chans != output_chans {
        return None;
    }
    // The original has no such limit here. A pipeline with more channels than
    // this somewhere has more at its ends, which `Type_MPE_Read` refuses.
    if usize::from(input_chans) >= MAX_CHANNELS {
        return None;
    }
    let mut curves = Vec::with_capacity(usize::from(input_chans));
    read_position_table(io, u32::from(input_chans), base_offset, |io| {
        curves.push(Rc::new(read_segmented_curve(io)?));
        Some(())
    })?;
    Stage::alloc_tone_curves(curves)
}

/// `Type_MPEmatrix_Read`
fn type_mpe_matrix_read(io: &mut Reader) -> Option<Stage> {
    let input_chans = usize::from(io.u16()?);
    let output_chans = usize::from(io.u16()?);
    // Input and output chans may be ANY (up to 0xffff), but we choose to limit
    // to 16 channels for now
    if input_chans >= MAX_CHANNELS || output_chans >= MAX_CHANNELS {
        return None;
    }
    let mut read =
        |n: usize| -> Option<Vec<f64>> { (0..n).map(|_| io.f32().map(f64::from)).collect() };
    let matrix = read(input_chans * output_chans)?;
    let offsets = read(output_chans)?;
    Stage::alloc_matrix(output_chans, input_chans, matrix, Some(offsets))
}

/// `Type_MPEclut_Read`
fn type_mpe_clut_read(io: &mut Reader) -> Option<Stage> {
    let input_chans = usize::from(io.u16()?);
    let output_chans = usize::from(io.u16()?);
    if input_chans == 0 || input_chans >= MAX_CHANNELS {
        return None;
    }
    if output_chans == 0 || output_chans >= MAX_CHANNELS {
        return None;
    }
    let dimensions8 = &io.read(16)?[..input_chans];
    // Impossible value, 0 for no CLUT and then 2 at least
    if dimensions8.contains(&1) {
        return None;
    }
    let grid: Vec<u32> = dimensions8.iter().map(|v| u32::from(*v)).collect();

    // Read and sanitize the data
    let entries = clut_entries(&grid, output_chans)?;
    if io.remaining() / 4 < entries {
        return None;
    }
    io.charge(entries * 4)?;
    let table: Option<Rc<[f32]>> = (0..entries).map(|_| io.f32()).collect();
    Stage::alloc_clut(&grid, output_chans, ClutTable::Float(table?))
}

/// `Type_MPE_Read`, with `ReadMPEElem` for each element: the main dispatcher
/// for multi process elements.
fn type_mpe_read(io: &mut Reader) -> Option<Pipeline> {
    // Get actual position as a basis for element offsets
    let base_offset = io.tell().wrapping_sub(TAG_BASE);
    // Read channels and element count
    let input_chans = usize::from(io.u16()?);
    let output_chans = usize::from(io.u16()?);
    if input_chans == 0 || output_chans == 0 {
        return None;
    }

    // Allocates an empty LUT
    let mut lut = Pipeline::alloc(input_chans, output_chans)?;
    let element_count = io.u32()?;
    read_position_table(io, element_count, base_offset, |io| {
        // Take signature and channels for each element.
        let element_sig = io.u32()?;
        // The reserved placeholder
        let _reserved = io.u32()?;
        // Several elements may share their data, and each of them takes its
        // time for every colour.
        io.charge(1 << 16)?;
        let stage = match element_sig {
            type_sig::CURVE_SET_ELEM => type_mpe_curve_read(io)?,
            type_sig::MATRIX_ELEM => type_mpe_matrix_read(io)?,
            type_sig::CLUT_ELEM => type_mpe_clut_read(io)?,
            // No read method, just ignore the element
            type_sig::B_ACS_ELEM | type_sig::E_ACS_ELEM => return Some(()),
            _ => return None,
        };
        lut.insert_at_end(stage)
    })?;

    // Check channel count
    (input_chans == lut.input_channels && output_chans == lut.output_channels).then_some(lut)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn curve(bytes: &[u8]) -> Option<ToneCurve> {
        type_curve_read(&mut Reader::new(bytes))
    }

    #[test]
    fn curve_counts() {
        assert_eq!(curve(&[0, 0, 0, 0]).unwrap().table16, [0, 0xffff]);
        let gamma = curve(&[0, 0, 0, 1, 2, 0]).unwrap();
        assert_eq!(gamma.eval_float(0.5), 0.25);
        let table = curve(&[0, 0, 0, 2, 1, 2, 3, 4]).unwrap();
        assert_eq!(table.table16, [0x102, 0x304]);
        assert!(curve(&[0, 0, 0, 2, 1, 2, 3]).is_none());
        assert!(curve(&[0, 0, 0x80, 0]).is_none());
        assert!(curve(&[0xff; 4]).is_none());
    }

    #[test]
    fn powers() {
        assert_eq!(uipow(3, 33, 3), Some(3 * 33 * 33 * 33));
        assert_eq!(uipow(3, 0, 3), Some(0));
        assert_eq!(uipow(3, 255, 4), None);
        // 2 ^ 31 would fit, but not once more times two.
        assert_eq!(uipow(1, 2, 30), Some(1 << 30));
        assert_eq!(uipow(1, 2, 31), None);
    }

    #[test]
    fn multi_process_elements() {
        // One element that is ignored, for three channels.
        let mut data = vec![0, 3, 0, 3, 0, 0, 0, 1, 0, 0, 0, 24, 0, 0, 0, 8];
        data.extend(*b"bACS\0\0\0\0");
        let read = |data: &[u8]| {
            // The offsets count from the type of the tag.
            let tag = [b"mpet\0\0\0\0", data].concat();
            let mut io = Reader::new(&tag);
            io.type_base()?;
            type_mpe_read(&mut io)
        };
        assert!(read(&data).unwrap().elements.is_empty());
        // The same without any.
        data[7] = 0;
        assert!(read(&data).is_none());
        data[7] = 2;
        assert!(read(&data).is_none());
    }

    #[test]
    fn huge_counts_allocate_nothing() {
        // A position table with more entries than there are bytes.
        let mut data = vec![0, 3, 0, 3, 0xff, 0xff, 0xff, 0xff];
        data.extend([0; 64]);
        assert!(type_mpe_read(&mut Reader::new(&data)).is_none());
        // A CLUT of 255 nodes in three dimensions.
        let mut data = vec![3, 3, 255, 0];
        data.extend([0; 2000]);
        assert!(type_lut8_read(&mut Reader::new(&data)).is_none());
    }
}
