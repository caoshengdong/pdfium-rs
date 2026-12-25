// Copyright 2019 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Not a port: an interpreter for Type 1 and Type 2 charstrings, written from
// Adobe's "Type 1 Font Format" (chapters 6 and 8), Technical Note #5177 (The
// Type 2 Charstring Format) and #5015 (Type 1 Font Format Supplement, for
// the multiple master OtherSubrs). It keeps the arithmetic (16.16 values)
// and the path bookkeeping of the Adobe engine FreeType uses, so that the
// outlines come out as FreeType gives them to PDFium. How the path follows
// the hint maps comes from FreeType's src/psaux/pshints.c (Copyright
// 2007-2014 Adobe Systems Incorporated), under the FreeType License.

//! Charstrings: the little programs that draw the glyphs of PostScript fonts.

use crate::cff_hints::{Blues, HintMap, MAX_HINTS, MaskBits, StemHint};
use crate::fixed::{div_fix32, mul_fix32};
use crate::outline::{Outline, PointTag, Vector};

/// Why a charstring gave no glyph. FreeType reports one error or another;
/// PDFium only looks at whether there was one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CharstringError;

type Result<T> = core::result::Result<T, CharstringError>;

/// What the interpreter asks of the font.
pub(crate) trait CharstringSource {
    /// A Type 1 charstring (operators of chapter 6 of the Type 1 book) rather
    /// than Type 2.
    fn is_type1(&self) -> bool;
    /// The subroutine `callsubr` names, bias not yet applied.
    fn local_subr(&self, number: i32) -> Option<&[u8]>;
    /// The subroutine `callgsubr` names, bias not yet applied.
    fn global_subr(&self, number: i32) -> Option<&[u8]>;
    /// The charstring of the glyph that a code of the Standard Encoding
    /// stands for, for `seac` and the `endchar` with four arguments.
    fn seac_component(&self, code: i32) -> Option<&[u8]>;
    /// `defaultWidthX` of the Private dictionary, 16.16.
    fn default_width_x(&self) -> i32 {
        0
    }
    /// `nominalWidthX` of the Private dictionary, 16.16.
    fn nominal_width_x(&self) -> i32 {
        0
    }
    /// The weight vector of a multiple master font, 16.16; empty otherwise.
    fn weight_vector(&self) -> &[i32] {
        &[]
    }
    /// The length of `BuildCharArray` of a multiple master font.
    fn len_buildchar(&self) -> usize {
        0
    }
    /// A CFF2 charstring: no width, no `endchar`, and the `blend` and
    /// `vsindex` operators of a variable font.
    fn is_cff2(&self) -> bool {
        false
    }
    /// The item variation data a CFF2 charstring blends with unless it
    /// has a `vsindex` of its own.
    fn default_vsindex(&self) -> u32 {
        0
    }
    /// The number of regions of item variation data `vsindex` of a CFF2
    /// font: how many deltas follow each value that `blend` takes. `None`
    /// if the font has no such data.
    fn blend_region_count(&self, _vsindex: u32) -> Option<usize> {
        None
    }
}

/// What a charstring gives.
#[derive(Clone, Debug, Default)]
pub(crate) struct GlyphProgramResult {
    /// Points in the unit of the charstring (font units for the unscaled
    /// loads PDFium asks for).
    pub outline: Outline,
    /// The advance width, 16.16. Type 1: from `hsbw` or `sbw`; Type 2: from
    /// the width operand and the Private dictionary.
    pub advance_x: i32,
}

/// The operand stack of Type 2 charstrings; Type 1 needs 24.
const OPERAND_STACK_SIZE: usize = 48;
/// The operand stack of CFF2 charstrings.
const CFF2_OPERAND_STACK_SIZE: usize = 513;
/// The deepest nesting of subroutine calls.
const MAX_SUBR: usize = 16;
/// The transient array of Type 2 charstrings.
const STORAGE_SIZE: usize = 32;
/// Results kept for unknown OtherSubrs.
const PS_STORAGE_SIZE: usize = 16;
/// The most points of an outline (`FT_OUTLINE_POINTS_MAX`).
const MAX_POINTS: usize = 0xFFFF;
/// Operators one glyph may run: nested subroutines can ask for an
/// astronomical number without ever looping.
const MAX_OPERATIONS: u32 = 4_000_000;

/// The scale the Adobe engine draws unhinted outlines at: 1/64 in 16.16.
/// Its points are then shifted right by ten bits, which gives font units and
/// drops what is left of a fraction.
const UNITY_SCALE: i32 = 0x0400;

#[derive(Clone, Copy)]
enum Number {
    Int(i32),
    Fixed(i32),
}

struct Stack {
    items: Vec<Number>,
    limit: usize,
}

impl Stack {
    fn new(limit: usize) -> Self {
        Self { items: Vec::with_capacity(OPERAND_STACK_SIZE), limit }
    }
    fn count(&self) -> usize {
        self.items.len()
    }
    fn clear(&mut self) {
        self.items.clear();
    }
    fn push(&mut self, n: Number) -> Result<()> {
        if self.items.len() >= self.limit {
            return Err(CharstringError);
        }
        self.items.push(n);
        Ok(())
    }
    fn push_int(&mut self, v: i32) -> Result<()> {
        self.push(Number::Int(v))
    }
    fn push_fixed(&mut self, v: i32) -> Result<()> {
        self.push(Number::Fixed(v))
    }
    /// `cf2_stack_popInt`: only for operands written as integers.
    fn pop_int(&mut self) -> Result<i32> {
        match self.items.pop() {
            Some(Number::Int(v)) => Ok(v),
            _ => Err(CharstringError),
        }
    }
    fn pop_fixed(&mut self) -> Result<i32> {
        match self.items.pop() {
            Some(n) => Ok(to_fixed(n)),
            None => Err(CharstringError),
        }
    }
    /// `cf2_stack_getReal`: index 0 is the bottom of the stack.
    fn get_real(&self, idx: usize) -> Result<i32> {
        self.items.get(idx).map(|&n| to_fixed(n)).ok_or(CharstringError)
    }
    fn set_real(&mut self, idx: usize, v: i32) -> Result<()> {
        *self.items.get_mut(idx).ok_or(CharstringError)? = Number::Fixed(v);
        Ok(())
    }
    fn pop_n(&mut self, n: usize) -> Result<()> {
        if n > self.items.len() {
            return Err(CharstringError);
        }
        self.items.truncate(self.items.len() - n);
        Ok(())
    }
    /// `cf2_stack_roll`: the PostScript `roll` of the top `count` operands.
    fn roll(&mut self, count: i32, shift: i32) -> Result<()> {
        if count < 2 {
            return Ok(());
        }
        let count = count as usize;
        if count > self.items.len() {
            return Err(CharstringError);
        }
        let shift = shift.rem_euclid(count as i32) as usize;
        if shift == 0 {
            return Ok(());
        }
        let from = self.items.len() - count;
        self.items[from..].rotate_right(shift);
        Ok(())
    }
}

fn to_fixed(n: Number) -> i32 {
    match n {
        // `cf2_intToFixed`: the shift may drop high bits.
        Number::Int(v) => ((v as u32) << 16) as i32,
        Number::Fixed(v) => v,
    }
}

/// `PS_Builder`: collects the points of the glyph.
struct Builder {
    outline: Outline,
    path_begun: bool,
}

impl Builder {
    fn add_point(&mut self, x: i32, y: i32, on: bool) -> Result<()> {
        if self.outline.points.len() >= MAX_POINTS {
            return Err(CharstringError);
        }
        self.outline.points.push(Vector::new(i64::from(x >> 10), i64::from(y >> 10)));
        self.outline.tags.push(if on { PointTag::On } else { PointTag::Cubic });
        Ok(())
    }

    /// `ps_builder_start_point`.
    fn start_point(&mut self, x: i32, y: i32) -> Result<()> {
        if !self.path_begun {
            self.path_begun = true;
            // `ps_builder_add_contour`
            if let Some(last) = self.outline.contours.last_mut() {
                *last = self.outline.points.len().wrapping_sub(1);
            }
            self.outline.contours.push(0);
            self.add_point(x, y, true)?;
        }
        Ok(())
    }

    /// `ps_builder_close_contour`.
    fn close_contour(&mut self) {
        let o = &mut self.outline;
        let n_contours = o.contours.len();
        let first = if n_contours <= 1 { 0 } else { o.contours[n_contours - 2].wrapping_add(1) };

        // In malformed fonts it can happen that a contour was started but no
        // points were added.
        if n_contours > 0 && first == o.points.len() {
            o.contours.pop();
            return;
        }

        // The last point is not kept if it is located on the first point and
        // is not a control point.
        if o.points.len() > 1
            && let (Some(p1), Some(p2)) = (o.points.get(first), o.points.last())
            && p1 == p2
            && o.tags.last() == Some(&PointTag::On)
        {
            o.points.pop();
            o.tags.pop();
        }

        if n_contours > 0 {
            // Contours consisting of one point only are not added.
            if first == o.points.len().wrapping_sub(1) {
                o.contours.pop();
                o.points.pop();
                o.tags.pop();
            } else {
                let last = o.points.len().wrapping_sub(1);
                if let Some(c) = o.contours.last_mut() {
                    *c = last;
                }
            }
        }
    }

    fn line_to(&mut self, pt0: (i32, i32), pt1: (i32, i32)) -> Result<()> {
        if !self.path_begun {
            self.start_point(pt0.0, pt0.1)?;
        }
        self.add_point(pt1.0, pt1.1, true)
    }

    fn cube_to(&mut self, pt0: (i32, i32), pt1: (i32, i32), pt2: (i32, i32), pt3: (i32, i32)) -> Result<()> {
        if !self.path_begun {
            self.start_point(pt0.0, pt0.1)?;
        }
        self.add_point(pt1.0, pt1.1, false)?;
        self.add_point(pt2.0, pt2.1, false)?;
        self.add_point(pt3.0, pt3.1, true)
    }

    fn move_to(&mut self) {
        // Two successive moves simply close the contour twice.
        self.close_contour();
        self.path_begun = false;
    }
}

/// State shared by a glyph and the components `seac` draws into it.
struct Decoder<'a> {
    source: &'a dyn CharstringSource,
    builder: Builder,
    /// Type 1: the advance from `hsbw` or `sbw`, 16.16.
    advance: (i32, i32),
    /// Type 1: the left side bearing, 16.16.
    left_bearing: (i32, i32),
    flex_state: bool,
    num_flex_vectors: i32,
    buildchar: Vec<i32>,
    scale_x: i32,
    /// For heights in an unhinted load.
    scale_y: i32,
    /// Where the hints of a CFF font move its stems; `None` for an unhinted
    /// load.
    blues: Option<&'a Blues>,
    operations: u32,
}

#[derive(Clone, Copy)]
enum PrevElem {
    Line { p1: (i32, i32) },
    Cube { p1: (i32, i32), p2: (i32, i32), p3: (i32, i32) },
}

/// The hint mask: whether one is in force, whether the path has seen it yet,
/// and the stems it has.
#[derive(Clone, Copy)]
struct HintMask {
    is_valid: bool,
    is_new: bool,
    bits: MaskBits,
}

impl HintMask {
    const NONE: Self = Self { is_valid: false, is_new: true, bits: [0; MAX_HINTS / 8] };
}

/// `CF2_GlyphPath` without stem darkening: the path in the space of the
/// charstring (CS), sent on to the builder in the space of the outline (DS)
/// one element late, so that a closing line can be dropped.
struct GlyphPath {
    start: (i32, i32),
    current_cs: (i32, i32),
    current_ds: (i32, i32),
    offset_start0: (i32, i32),
    move_is_pending: bool,
    path_is_open: bool,
    path_is_closing: bool,
    elem_is_queued: bool,
    prev_elem: PrevElem,
    hint_map_valid: bool,
    /// The horizontal stems, and the maps they give; of use only in a hinted
    /// load. The first map is the one the subpath started with.
    h_stems: Vec<StemHint>,
    initial_hint_map: Option<HintMap>,
    first_hint_map: HintMap,
    hint_map: HintMap,
    /// How far up the accent of `seac` is moved.
    hint_origin_y: i32,
    /// Type 1 fonts go on without hints where Type 2 fonts fail.
    is_t1: bool,
}

impl GlyphPath {
    fn new(d: &Decoder, is_t1: bool, hint_origin_y: i32) -> Self {
        // Until there is a map, a uniform scale.
        let no_map = d.blues.map_or_else(HintMap::default, HintMap::empty);
        Self {
            start: (0, 0),
            current_cs: (0, 0),
            current_ds: (0, 0),
            offset_start0: (0, 0),
            move_is_pending: true,
            path_is_open: false,
            path_is_closing: false,
            elem_is_queued: false,
            prev_elem: PrevElem::Line { p1: (0, 0) },
            hint_map_valid: false,
            h_stems: Vec::new(),
            initial_hint_map: None,
            first_hint_map: no_map.clone(),
            hint_map: no_map,
            hint_origin_y,
            is_t1,
        }
    }

    /// `cf2_glyphpath_hintPoint`: a uniform scale, except that a hinted
    /// glyph has its heights from `map`.
    fn hint_point(d: &Decoder, map: &HintMap, p: (i32, i32)) -> (i32, i32) {
        let y = if d.blues.is_some() { map.map(p.1) } else { mul_fix32(p.1, d.scale_y) };
        (mul_fix32(d.scale_x, p.0), y)
    }

    /// `cf2_hintmap_build`: a glyph without a hint mask uses all its stems,
    /// and there is a limit to how many a mask can cover.
    fn build_hint_map(&mut self, d: &Decoder, mask: &mut HintMask, stem_count: usize) -> Result<()> {
        if !mask.is_valid {
            if stem_count > MAX_HINTS {
                if self.is_t1 {
                    // No error, just continue unhinted.
                    return Ok(());
                }
                return Err(CharstringError);
            }
            mask.is_valid = true;
            mask.bits = [0xFF; MAX_HINTS / 8];
        }
        if let Some(blues) = d.blues {
            let initial =
                self.initial_hint_map.get_or_insert_with(|| HintMap::initial(blues, &self.h_stems, self.hint_origin_y));
            self.hint_map.build(blues, mask.bits, &mut self.h_stems, self.hint_origin_y, initial);
        }
        self.hint_map_valid = true;
        mask.is_new = false;
        Ok(())
    }

    /// What `cntrmask` does: a map that is not used, but that places its
    /// stems before those of the hint masks.
    fn place_counters(&mut self, d: &Decoder, bits: MaskBits) {
        if let Some(blues) = d.blues {
            let initial = self.initial_hint_map.get_or_insert_with(|| HintMap::initial(blues, &self.h_stems, 0));
            HintMap::default().build(blues, bits, &mut self.h_stems, 0, initial);
        }
    }

    fn move_to(&mut self, d: &mut Decoder, mask: &mut HintMask, stems: usize, x: i32, y: i32) -> Result<()> {
        self.close_open_path(d, mask, stems)?;

        // Save the parameters of the move for later.
        self.current_cs = (x, y);
        self.start = (x, y);
        self.move_is_pending = true;

        // Ensure there is a valid map with the current mask.
        if !self.hint_map_valid || mask.is_new {
            self.build_hint_map(d, mask, stems)?;
        }
        if d.blues.is_some() {
            self.first_hint_map.clone_from(&self.hint_map);
        }
        Ok(())
    }

    fn push_move(&mut self, d: &mut Decoder, mask: &mut HintMask, stems: usize, start: (i32, i32)) -> Result<()> {
        // Test whether a move has really happened yet; it would have built
        // the hint map.
        if !self.hint_map_valid {
            let s = self.start;
            self.move_to(d, mask, stems, s.0, s.1)?;
        }
        let pt1 = Self::hint_point(d, &self.hint_map, start);
        d.builder.move_to();
        self.current_ds = pt1;
        self.offset_start0 = start;
        Ok(())
    }

    fn push_prev_elem(&mut self, d: &mut Decoder, next_p0: (i32, i32), close: bool) -> Result<()> {
        // Without stem darkening the previous element always joins the next
        // one, so there is no intersection to compute.
        let pt0 = self.current_ds;
        // The end of a subpath is where its start was put.
        let line_map = if close { &self.first_hint_map } else { &self.hint_map };
        match self.prev_elem {
            PrevElem::Line { p1 } => {
                let pt1 = Self::hint_point(d, line_map, p1);
                // Output only non-zero length lines.
                if pt0 != pt1 {
                    d.builder.line_to(pt0, pt1)?;
                    self.current_ds = pt1;
                }
            }
            PrevElem::Cube { p1, p2, p3 } => {
                let pt1 = Self::hint_point(d, &self.hint_map, p1);
                let pt2 = Self::hint_point(d, &self.hint_map, p2);
                let pt3 = Self::hint_point(d, &self.hint_map, p3);
                d.builder.cube_to(pt0, pt1, pt2, pt3)?;
                self.current_ds = pt3;
            }
        }

        // Insert a connecting line between the end of the previous element
        // and the start of the current one.
        let pt1 = Self::hint_point(d, line_map, next_p0);
        if pt1 != self.current_ds {
            d.builder.line_to(self.current_ds, pt1)?;
            self.current_ds = pt1;
        }
        Ok(())
    }

    fn line_to(&mut self, d: &mut Decoder, mask: &mut HintMask, stems: usize, x: i32, y: i32) -> Result<()> {
        // True if there is a new hint map and the path is not closing.
        let new_hint_map = mask.is_new && !self.path_is_closing;

        // Zero-length lines are removed, except where a change of hint map
        // could have made them visible.
        if self.current_cs == (x, y) && !new_hint_map {
            return Ok(());
        }

        let p0 = self.current_cs;
        let p1 = (x, y);

        if self.move_is_pending {
            // Emit the first point as a move.
            self.push_move(d, mask, stems, p0)?;
            self.move_is_pending = false;
            self.path_is_open = true;
        }

        if self.elem_is_queued {
            self.push_prev_elem(d, p0, false)?;
        }

        // Queue the current element.
        self.elem_is_queued = true;
        self.prev_elem = PrevElem::Line { p1 };

        // Update the current map, unless the missing move of the first subpath
        // just did.
        if new_hint_map && mask.is_new {
            self.build_hint_map(d, mask, stems)?;
        }

        self.current_cs = (x, y);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn curve_to(
        &mut self,
        d: &mut Decoder,
        mask: &mut HintMask,
        stems: usize,
        p1: (i32, i32),
        p2: (i32, i32),
        p3: (i32, i32),
    ) -> Result<()> {
        let p0 = self.current_cs;

        if self.move_is_pending {
            self.push_move(d, mask, stems, p0)?;
            self.move_is_pending = false;
            self.path_is_open = true;
        }

        if self.elem_is_queued {
            self.push_prev_elem(d, p0, false)?;
        }

        self.elem_is_queued = true;
        self.prev_elem = PrevElem::Cube { p1, p2, p3 };

        if mask.is_new {
            self.build_hint_map(d, mask, stems)?;
        }

        self.current_cs = p3;
        Ok(())
    }

    fn close_open_path(&mut self, d: &mut Decoder, mask: &mut HintMask, stems: usize) -> Result<()> {
        if self.path_is_open {
            // A closing line in the space of the charstring is always
            // generated; it is ignored if it turns out to be of zero length.
            self.path_is_closing = true;
            let s = self.start;
            self.line_to(d, mask, stems, s.0, s.1)?;

            // Empty the final element from the queue and close the path.
            if self.elem_is_queued {
                let p0 = self.offset_start0;
                self.push_prev_elem(d, p0, true)?;
            }

            // Reset the state machine.
            self.move_is_pending = true;
            self.path_is_open = false;
            self.path_is_closing = false;
            self.elem_is_queued = false;
        }
        Ok(())
    }
}

// One-byte operators.
const CMD_HSTEM: u8 = 1;
const CMD_VSTEM: u8 = 3;
const CMD_VMOVETO: u8 = 4;
const CMD_RLINETO: u8 = 5;
const CMD_HLINETO: u8 = 6;
const CMD_VLINETO: u8 = 7;
const CMD_RRCURVETO: u8 = 8;
const CMD_CLOSEPATH: u8 = 9;
const CMD_CALLSUBR: u8 = 10;
const CMD_RETURN: u8 = 11;
const CMD_ESC: u8 = 12;
const CMD_HSBW: u8 = 13;
const CMD_ENDCHAR: u8 = 14;
const CMD_VSINDEX: u8 = 15;
const CMD_BLEND: u8 = 16;
const CMD_HSTEMHM: u8 = 18;
const CMD_HINTMASK: u8 = 19;
const CMD_CNTRMASK: u8 = 20;
const CMD_RMOVETO: u8 = 21;
const CMD_HMOVETO: u8 = 22;
const CMD_VSTEMHM: u8 = 23;
const CMD_RCURVELINE: u8 = 24;
const CMD_RLINECURVE: u8 = 25;
const CMD_VVCURVETO: u8 = 26;
const CMD_HHCURVETO: u8 = 27;
const CMD_EXTENDEDNMBR: u8 = 28;
const CMD_CALLGSUBR: u8 = 29;
const CMD_VHCURVETO: u8 = 30;
const CMD_HVCURVETO: u8 = 31;

// Two-byte operators, after the escape.
const ESC_DOTSECTION: u8 = 0;
const ESC_VSTEM3: u8 = 1;
const ESC_HSTEM3: u8 = 2;
const ESC_AND: u8 = 3;
const ESC_OR: u8 = 4;
const ESC_NOT: u8 = 5;
const ESC_SEAC: u8 = 6;
const ESC_SBW: u8 = 7;
const ESC_ABS: u8 = 9;
const ESC_ADD: u8 = 10;
const ESC_SUB: u8 = 11;
const ESC_DIV: u8 = 12;
const ESC_NEG: u8 = 14;
const ESC_EQ: u8 = 15;
const ESC_CALLOTHERSUBR: u8 = 16;
const ESC_POP: u8 = 17;
const ESC_DROP: u8 = 18;
const ESC_PUT: u8 = 20;
const ESC_GET: u8 = 21;
const ESC_IFELSE: u8 = 22;
const ESC_RANDOM: u8 = 23;
const ESC_MUL: u8 = 24;
const ESC_SQRT: u8 = 26;
const ESC_DUP: u8 = 27;
const ESC_EXCH: u8 = 28;
const ESC_INDEX: u8 = 29;
const ESC_ROLL: u8 = 30;
const ESC_SETCURRENTPT: u8 = 33;
const ESC_HFLEX: u8 = 34;
const ESC_FLEX: u8 = 35;
const ESC_HFLEX1: u8 = 36;
const ESC_FLEX1: u8 = 37;
const ESC_RESERVED_38: u8 = 38;

struct Frame<'a> {
    data: &'a [u8],
    pos: usize,
}

impl Frame<'_> {
    /// `cf2_buf_readByte`: zero at the end of the charstring, which is not
    /// an error.
    fn read_byte(&mut self) -> u8 {
        let b = self.data.get(self.pos).copied();
        self.pos += usize::from(b.is_some());
        b.unwrap_or(0)
    }
}

/// `cf2_doStems`: takes pairs of stem edges off the stack, which go to
/// `h_stems` if the glyph is hinted and they are horizontal. Otherwise only
/// their number matters.
fn do_stems(
    stack: &mut Stack,
    stem_count: &mut usize,
    source_width: Option<(&mut i32, i32)>,
    h_stems: Option<&mut Vec<StemHint>>,
) {
    let count = stack.count();
    let has_width_arg = count & 1 == 1;
    if let Some((width, nominal)) = source_width
        && has_width_arg
        && let Ok(w) = stack.get_real(0)
    {
        *width = w.wrapping_add(nominal);
    }
    if let Some(h_stems) = h_stems {
        let mut position = 0i32;
        let mut next = |i| {
            position = position.wrapping_add(stack.get_real(i).unwrap_or(0));
            position
        };
        // A glyph with more stems than a mask can cover is not drawn.
        let room = (MAX_HINTS + 1).saturating_sub(h_stems.len());
        h_stems.extend((usize::from(has_width_arg)..count).step_by(2).take(room).map(|i| StemHint::new(next(i), next(i + 1))));
    }
    *stem_count += count / 2;
    stack.clear();
}

/// `cf2_doFlex`: two curves from the operands of one of the flex operators.
#[allow(clippy::too_many_arguments)]
fn do_flex(
    stack: &mut Stack,
    cur: &mut (i32, i32),
    path: &mut GlyphPath,
    d: &mut Decoder,
    mask: &mut HintMask,
    stems: usize,
    read_from_stack: &[bool; 12],
    do_conditional_last_read: bool,
) -> Result<()> {
    let mut vals = [0i32; 14];
    vals[0] = cur.0;
    vals[1] = cur.1;
    let mut idx = 0usize;
    let is_hflex = !read_from_stack[9];
    let top = if is_hflex { 9 } else { 10 };

    for i in 0..top {
        vals[i + 2] = vals[i];
        if read_from_stack[i] {
            vals[i + 2] = vals[i + 2].wrapping_add(stack.get_real(idx)?);
            idx += 1;
        }
    }
    if is_hflex {
        vals[9 + 2] = cur.1;
    }

    if do_conditional_last_read {
        let dx = vals[10].wrapping_sub(cur.0).wrapping_abs();
        let dy = vals[11].wrapping_sub(cur.1).wrapping_abs();
        let last_is_x = dx > dy;
        let last_val = stack.get_real(idx)?;
        if last_is_x {
            vals[12] = vals[10].wrapping_add(last_val);
            vals[13] = cur.1;
        } else {
            vals[12] = cur.0;
            vals[13] = vals[11].wrapping_add(last_val);
        }
    } else {
        if read_from_stack[10] {
            vals[12] = vals[10].wrapping_add(stack.get_real(idx)?);
            idx += 1;
        } else {
            vals[12] = cur.0;
        }
        if read_from_stack[11] {
            vals[13] = vals[11].wrapping_add(stack.get_real(idx)?);
        } else {
            vals[13] = cur.1;
        }
    }

    for j in 0..2 {
        path.curve_to(
            d,
            mask,
            stems,
            (vals[j * 6 + 2], vals[j * 6 + 3]),
            (vals[j * 6 + 4], vals[j * 6 + 5]),
            (vals[j * 6 + 6], vals[j * 6 + 7]),
        )?;
    }
    stack.clear();
    *cur = (vals[12], vals[13]);
    Ok(())
}

/// `cf2_interpT2CharString`: runs one charstring, drawing into the decoder's
/// outline. Returns the width a Type 2 charstring gives, 16.16.
fn interpret(d: &mut Decoder, charstring: &[u8], doing_seac: bool, cur_x: i32, cur_y: i32) -> Result<i32> {
    let source = d.source;
    let is_t1 = source.is_type1();
    let is_cff2 = source.is_cff2();

    let mut stack = Stack::new(if is_cff2 { CFF2_OPERAND_STACK_SIZE } else { OPERAND_STACK_SIZE });
    let mut frames: Vec<Frame> = Vec::with_capacity(MAX_SUBR + 1);
    frames.push(Frame { data: charstring, pos: 0 });

    let mut cur = (cur_x, cur_y);
    let mut path = GlyphPath::new(d, is_t1, cur_y);
    let mut mask = HintMask::NONE;
    let mut stem_count = 0usize;

    // A CFF2 charstring has no width: the advance is in `hmtx`.
    let mut have_width = is_cff2;
    let mut width = source.default_width_x();
    let mut vsindex = source.default_vsindex();
    let mut used_blend = false;
    let nominal_width_x = source.nominal_width_x();

    let mut storage = [0i32; STORAGE_SIZE];

    // Type 1 state.
    let mut flex_store = [0i32; 6];
    let mut results = [0i32; PS_STORAGE_SIZE];
    let mut result_cnt = 0usize;
    let mut known_othersubr_result_cnt = 0i32;
    let mut large_int = false;
    // A Type 1 charstring is read twice: first for its hints only, then,
    // after `endchar` has rewound it, for its outline.
    let mut initial_map_ready = false;

    loop {
        d.operations += 1;
        if d.operations > MAX_OPERATIONS {
            return Err(CharstringError);
        }

        let op1 = {
            let top = frames.last_mut().ok_or(CharstringError)?;
            match top.data.get(top.pos) {
                Some(&b) => {
                    top.pos += 1;
                    // An explicit `return` or `endchar` does nothing in
                    // CFF2.
                    if is_cff2 && (b == CMD_RETURN || b == CMD_ENDCHAR) {
                        stack.clear();
                        continue;
                    }
                    b
                }
                // The end of the charstring stands for `return` in a
                // subroutine and for `endchar` at the top level.
                None => {
                    if frames.len() > 1 {
                        CMD_RETURN
                    } else {
                        CMD_ENDCHAR
                    }
                }
            }
        };

        if is_t1 {
            if !initial_map_ready
                && !(op1 == CMD_HSTEM
                    || op1 == CMD_VSTEM
                    || op1 == CMD_HSBW
                    || op1 == CMD_CALLSUBR
                    || op1 == CMD_RETURN
                    || op1 == CMD_ESC
                    || op1 == CMD_ENDCHAR
                    || op1 >= 32)
            {
                // Skip outline commands the first time round.
                stack.clear();
                continue;
            }

            if result_cnt > 0 && !(op1 == CMD_CALLSUBR || op1 == CMD_RETURN || op1 == CMD_ESC || op1 >= 32) {
                // All operands have been transferred by previous pops.
                result_cnt = 0;
            }

            if large_int && !(op1 >= 32 || op1 == CMD_ESC) {
                // No `div' after a large integer.
                large_int = false;
            }
        }

        match op1 {
            CMD_HSTEMHM | CMD_HSTEM | CMD_VSTEMHM | CMD_VSTEM => {
                // Never add hints after the mask is computed, except in a
                // Type 1 font.
                if is_t1 || !mask.is_valid {
                    let w = if is_t1 || have_width { None } else { Some((&mut width, nominal_width_x)) };
                    let is_horizontal = op1 == CMD_HSTEMHM || op1 == CMD_HSTEM;
                    let h_stems = Some(&mut path.h_stems).filter(|_| d.blues.is_some() && is_horizontal);
                    do_stems(&mut stack, &mut stem_count, w, h_stems);
                    have_width = true;
                }
                stack.clear();
            }

            CMD_VMOVETO | CMD_HMOVETO | CMD_RMOVETO => {
                let args = if op1 == CMD_RMOVETO { 2 } else { 1 };
                if stack.count() > args && !have_width {
                    width = stack.get_real(0)?.wrapping_add(nominal_width_x);
                }
                // The width is defined or default after this.
                have_width = true;

                if op1 != CMD_HMOVETO {
                    cur.1 = cur.1.wrapping_add(stack.pop_fixed()?);
                }
                if op1 != CMD_VMOVETO {
                    cur.0 = cur.0.wrapping_add(stack.pop_fixed()?);
                }
                if !d.flex_state {
                    path.move_to(d, &mut mask, stem_count, cur.0, cur.1)?;
                }
                stack.clear();
            }

            CMD_RLINETO => {
                let count = stack.count();
                let mut idx = 0;
                while idx < count {
                    cur.0 = cur.0.wrapping_add(stack.get_real(idx)?);
                    cur.1 = cur.1.wrapping_add(stack.get_real(idx + 1)?);
                    path.line_to(d, &mut mask, stem_count, cur.0, cur.1)?;
                    idx += 2;
                }
                stack.clear();
            }

            CMD_HLINETO | CMD_VLINETO => {
                let mut is_x = op1 == CMD_HLINETO;
                for idx in 0..stack.count() {
                    let v = stack.get_real(idx)?;
                    if is_x {
                        cur.0 = cur.0.wrapping_add(v);
                    } else {
                        cur.1 = cur.1.wrapping_add(v);
                    }
                    is_x = !is_x;
                    path.line_to(d, &mut mask, stem_count, cur.0, cur.1)?;
                }
                stack.clear();
            }

            CMD_RCURVELINE | CMD_RRCURVETO => {
                let count = stack.count();
                let mut idx = 0;
                while idx + 6 <= count {
                    let x1 = stack.get_real(idx)?.wrapping_add(cur.0);
                    let y1 = stack.get_real(idx + 1)?.wrapping_add(cur.1);
                    let x2 = stack.get_real(idx + 2)?.wrapping_add(x1);
                    let y2 = stack.get_real(idx + 3)?.wrapping_add(y1);
                    let x3 = stack.get_real(idx + 4)?.wrapping_add(x2);
                    let y3 = stack.get_real(idx + 5)?.wrapping_add(y2);
                    path.curve_to(d, &mut mask, stem_count, (x1, y1), (x2, y2), (x3, y3))?;
                    cur = (x3, y3);
                    idx += 6;
                }
                if op1 == CMD_RCURVELINE {
                    cur.0 = cur.0.wrapping_add(stack.get_real(idx)?);
                    cur.1 = cur.1.wrapping_add(stack.get_real(idx + 1)?);
                    path.line_to(d, &mut mask, stem_count, cur.0, cur.1)?;
                }
                stack.clear();
            }

            CMD_CLOSEPATH => {
                if is_t1 {
                    // If there is no path, `closepath' is a no-op.
                    path.close_open_path(d, &mut mask, stem_count)?;
                    have_width = true;
                }
                stack.clear();
            }

            CMD_CALLGSUBR | CMD_CALLSUBR => {
                if frames.len() > MAX_SUBR {
                    return Err(CharstringError);
                }
                let subr_num = stack.pop_int()?;
                let subr = if op1 == CMD_CALLGSUBR {
                    source.global_subr(subr_num)
                } else {
                    source.local_subr(subr_num)
                };
                frames.push(Frame { data: subr.ok_or(CharstringError)?, pos: 0 });
                // Do not clear the stack.
            }

            CMD_RETURN => {
                if frames.len() < 2 {
                    // Cannot return from the top charstring.
                    return Err(CharstringError);
                }
                frames.pop();
                // Do not clear the stack.
            }

            CMD_ESC => {
                let op2 = frames.last_mut().ok_or(CharstringError)?.read_byte();

                match op2 {
                    ESC_HFLEX => {
                        const R: [bool; 12] =
                            [true, false, true, true, true, false, true, false, true, false, true, false];
                        do_flex(&mut stack, &mut cur, &mut path, d, &mut mask, stem_count, &R, false)?;
                    }
                    ESC_FLEX => {
                        const R: [bool; 12] = [true; 12];
                        do_flex(&mut stack, &mut cur, &mut path, d, &mut mask, stem_count, &R, false)?;
                    }
                    ESC_HFLEX1 => {
                        const R: [bool; 12] =
                            [true, true, true, true, true, false, true, false, true, true, true, false];
                        do_flex(&mut stack, &mut cur, &mut path, d, &mut mask, stem_count, &R, false)?;
                    }
                    ESC_FLEX1 => {
                        const R: [bool; 12] =
                            [true, true, true, true, true, true, true, true, true, true, false, false];
                        do_flex(&mut stack, &mut cur, &mut path, d, &mut mask, stem_count, &R, true)?;
                    }
                    // Always reserved.
                    8 | 13 | 19 | 25 | 31 | 32 => stack.clear(),
                    _ if is_cff2 || op2 >= ESC_RESERVED_38 => stack.clear(),
                    _ if is_t1 && result_cnt > 0 && op2 != ESC_POP => {
                        // All operands have been transferred by previous pops.
                        result_cnt = 0;
                        stack.clear();
                    }
                    ESC_DOTSECTION => stack.clear(),
                    // Not known in a CFF font, and left out.
                    ESC_VSTEM3 | ESC_HSTEM3 | ESC_SEAC | ESC_SBW | ESC_CALLOTHERSUBR | ESC_POP | ESC_SETCURRENTPT
                        if !is_t1 =>
                    {
                        stack.clear();
                    }

                    ESC_VSTEM3 | ESC_HSTEM3 => {
                        // Three stems; nothing of them is needed unhinted.
                        stem_count += 3;
                        have_width = true;
                        stack.clear();
                    }

                    ESC_AND => {
                        let arg2 = stack.pop_fixed()?;
                        let arg1 = stack.pop_fixed()?;
                        stack.push_int(i32::from(arg1 != 0 && arg2 != 0))?;
                    }
                    ESC_OR => {
                        let arg2 = stack.pop_fixed()?;
                        let arg1 = stack.pop_fixed()?;
                        stack.push_int(i32::from(arg1 != 0 || arg2 != 0))?;
                    }
                    ESC_NOT => {
                        let arg = stack.pop_fixed()?;
                        stack.push_int(i32::from(arg == 0))?;
                    }

                    ESC_SEAC => {
                        let achar = stack.pop_int()?;
                        let bchar = stack.pop_int()?;
                        let ady = stack.pop_fixed()?;
                        let mut adx = stack.pop_fixed()?;
                        let asb = stack.pop_fixed()?;

                        if doing_seac {
                            // Nested seac.
                            return Err(CharstringError);
                        }

                        // "seac weirdness"
                        adx = adx.wrapping_add(d.left_bearing.0);

                        let base = source.seac_component(bchar).ok_or(CharstringError)?;
                        let accent = source.seac_component(achar).ok_or(CharstringError)?;

                        // First the base character.
                        interpret(d, base, true, 0, 0)?;

                        // Save the left bearing and width of the base
                        // character as they will be erased by the next load.
                        let left_bearing = d.left_bearing;
                        let advance = d.advance;
                        d.left_bearing = (0, 0);

                        // Now the accent on top of the base outline.
                        interpret(d, accent, true, adx.wrapping_sub(asb), ady)?;

                        // Restore the left side bearing and advance width of
                        // the base character.
                        d.left_bearing = left_bearing;
                        d.advance = advance;
                        return Ok(width);
                    }

                    ESC_SBW => {
                        let adv_y = stack.pop_fixed()?;
                        let adv_x = stack.pop_fixed()?;
                        let lsb_y = stack.pop_fixed()?;
                        let lsb_x = stack.pop_fixed()?;
                        d.advance = (adv_x, adv_y);
                        d.left_bearing.0 = d.left_bearing.0.wrapping_add(lsb_x);
                        d.left_bearing.1 = d.left_bearing.1.wrapping_add(lsb_y);
                        have_width = true;
                        if initial_map_ready {
                            cur.0 = cur.0.wrapping_add(lsb_x);
                            cur.1 = cur.1.wrapping_add(lsb_y);
                        }
                        stack.clear();
                    }

                    ESC_ABS => {
                        let arg = stack.pop_fixed()?;
                        stack.push_fixed(if arg < -i32::MAX { i32::MAX } else { arg.wrapping_abs() })?;
                    }
                    ESC_ADD => {
                        let summand2 = stack.pop_fixed()?;
                        let summand1 = stack.pop_fixed()?;
                        stack.push_fixed(summand1.wrapping_add(summand2))?;
                    }
                    ESC_SUB => {
                        let subtrahend = stack.pop_fixed()?;
                        let minuend = stack.pop_fixed()?;
                        stack.push_fixed(minuend.wrapping_sub(subtrahend))?;
                    }
                    ESC_DIV => {
                        let (dividend, divisor);
                        if is_t1 && large_int {
                            // The quotient of two integers, of which at least
                            // one was too large for a 16.16 value.
                            divisor = match stack.items.pop() {
                                Some(Number::Int(v)) | Some(Number::Fixed(v)) => v,
                                None => return Err(CharstringError),
                            };
                            dividend = match stack.items.pop() {
                                Some(Number::Int(v)) | Some(Number::Fixed(v)) => v,
                                None => return Err(CharstringError),
                            };
                            large_int = false;
                        } else {
                            divisor = stack.pop_fixed()?;
                            dividend = stack.pop_fixed()?;
                        }
                        stack.push_fixed(div_fix32(dividend, divisor))?;
                    }
                    ESC_NEG => {
                        let arg = stack.pop_fixed()?;
                        stack.push_fixed(if arg < -i32::MAX { i32::MAX } else { -arg })?;
                    }
                    ESC_EQ => {
                        let arg2 = stack.pop_fixed()?;
                        let arg1 = stack.pop_fixed()?;
                        stack.push_int(i32::from(arg1 == arg2))?;
                    }

                    ESC_CALLOTHERSUBR => {
                        let subr_no = stack.pop_int()?;
                        let arg_cnt = stack.pop_int()?;

                        let count = stack.count();
                        if arg_cnt < 0 || arg_cnt as usize > count {
                            return Err(CharstringError);
                        }
                        known_othersubr_result_cnt = 0;
                        result_cnt = 0;

                        match subr_no {
                            // End flex feature.
                            0 => {
                                if arg_cnt != 3 {
                                    return Err(CharstringError);
                                }
                                if initial_map_ready && (!d.flex_state || d.num_flex_vectors != 7) {
                                    return Err(CharstringError);
                                }
                                // The two `results' are popped by the
                                // following setcurrentpoint.
                                stack.push_fixed(cur.0)?;
                                stack.push_fixed(cur.1)?;
                                known_othersubr_result_cnt = 2;
                            }
                            // Start flex feature.
                            1 => {
                                if arg_cnt != 0 {
                                    return Err(CharstringError);
                                }
                                if initial_map_ready {
                                    d.flex_state = true;
                                    d.num_flex_vectors = 0;
                                }
                            }
                            // Add flex vectors.
                            2 => {
                                if arg_cnt != 0 {
                                    return Err(CharstringError);
                                }
                                if initial_map_ready {
                                    if !d.flex_state {
                                        return Err(CharstringError);
                                    }
                                    // No point is added for index 0: this
                                    // moves the current position to the flex
                                    // point without adding to the outline.
                                    let idx = d.num_flex_vectors;
                                    d.num_flex_vectors += 1;
                                    if idx > 0 && idx < 7 {
                                        // Map: 1->2 2->4 3->6 4->2 5->4 6->6.
                                        let idx2 = ((if idx > 3 { idx - 3 } else { idx }) * 2) as usize;
                                        flex_store[idx2 - 2] = cur.0;
                                        flex_store[idx2 - 1] = cur.1;
                                        if idx == 3 || idx == 6 {
                                            path.curve_to(
                                                d,
                                                &mut mask,
                                                stem_count,
                                                (flex_store[0], flex_store[1]),
                                                (flex_store[2], flex_store[3]),
                                                (flex_store[4], flex_store[5]),
                                            )?;
                                        }
                                    }
                                }
                            }
                            // Change hints.
                            3 => {
                                if arg_cnt != 1 {
                                    return Err(CharstringError);
                                }
                                if initial_map_ready {
                                    // The hints are not cleared before the
                                    // initial hint map is ready: all are
                                    // needed for it.
                                    stem_count = 0;
                                    mask = HintMask::NONE;
                                }
                                known_othersubr_result_cnt = 1;
                            }
                            // Counter control hints: clear the stack.
                            12 | 13 => stack.clear(),
                            // Multiple masters.
                            14..=18 => {
                                let weights = source.weight_vector();
                                let num_designs = weights.len();
                                if num_designs == 0 {
                                    return Err(CharstringError);
                                }
                                let num_points = (subr_no - 13 + i32::from(subr_no == 18)) as usize;
                                if arg_cnt as usize != num_points * num_designs {
                                    return Err(CharstringError);
                                }

                                // The operands are a0, a1-a0, ..., ak-a0 for
                                // each value; since the weights add up to
                                // one, a0*w0 + ... + ak*wk is
                                // a0 + (a1-a0)*w1 + ... + (ak-a0)*wk.
                                let first_value = stack.count() - arg_cnt as usize;
                                let mut delta = first_value + num_points;
                                for values in (first_value..).take(num_points) {
                                    let mut tmp = stack.get_real(values)?;
                                    for w in weights.iter().skip(1) {
                                        tmp = tmp.wrapping_add(mul_fix32(stack.get_real(delta)?, *w));
                                        delta += 1;
                                    }
                                    stack.set_real(values, tmp)?;
                                }
                                stack.pop_n(arg_cnt as usize - num_points)?;
                                known_othersubr_result_cnt = num_points as i32;
                            }
                            // <idx> 1 19 callothersubr: copy the weight
                            // vector into BuildCharArray at <idx>.
                            19 => {
                                let weights = source.weight_vector();
                                if arg_cnt != 1 || weights.is_empty() {
                                    return Err(CharstringError);
                                }
                                let idx = stack.pop_int()?;
                                let len = d.buildchar.len();
                                if idx < 0 || len < weights.len() || len - weights.len() < idx as usize {
                                    return Err(CharstringError);
                                }
                                let idx = idx as usize;
                                d.buildchar[idx..idx + weights.len()].copy_from_slice(weights);
                            }
                            // <arg1> <arg2> 2 20 callothersubr pop: the sum.
                            20 => {
                                if arg_cnt != 2 {
                                    return Err(CharstringError);
                                }
                                let summand2 = stack.pop_fixed()?;
                                let summand1 = stack.pop_fixed()?;
                                stack.push_fixed(summand1.wrapping_add(summand2))?;
                                known_othersubr_result_cnt = 1;
                            }
                            // The difference.
                            21 => {
                                if arg_cnt != 2 {
                                    return Err(CharstringError);
                                }
                                let subtrahend = stack.pop_fixed()?;
                                let minuend = stack.pop_fixed()?;
                                stack.push_fixed(minuend.wrapping_sub(subtrahend))?;
                                known_othersubr_result_cnt = 1;
                            }
                            // The product.
                            22 => {
                                if arg_cnt != 2 {
                                    return Err(CharstringError);
                                }
                                let factor2 = stack.pop_fixed()?;
                                let factor1 = stack.pop_fixed()?;
                                stack.push_fixed(mul_fix32(factor1, factor2))?;
                                known_othersubr_result_cnt = 1;
                            }
                            // The quotient.
                            23 => {
                                if arg_cnt != 2 {
                                    return Err(CharstringError);
                                }
                                let divisor = stack.pop_fixed()?;
                                let dividend = stack.pop_fixed()?;
                                if divisor == 0 {
                                    return Err(CharstringError);
                                }
                                stack.push_fixed(div_fix32(dividend, divisor))?;
                                known_othersubr_result_cnt = 1;
                            }
                            // <val> <idx> 2 24 callothersubr: set
                            // BuildCharArray[<idx>] to <val>.
                            24 => {
                                if arg_cnt != 2 || source.weight_vector().is_empty() {
                                    return Err(CharstringError);
                                }
                                let idx = stack.pop_int()?;
                                let val = stack.pop_fixed()?;
                                let slot =
                                    usize::try_from(idx).ok().and_then(|i| d.buildchar.get_mut(i)).ok_or(CharstringError)?;
                                *slot = val;
                            }
                            // <idx> 1 25 callothersubr pop: push
                            // BuildCharArray[<idx>].
                            25 => {
                                if arg_cnt != 1 || source.weight_vector().is_empty() {
                                    return Err(CharstringError);
                                }
                                let idx = stack.pop_int()?;
                                let val =
                                    usize::try_from(idx).ok().and_then(|i| d.buildchar.get(i)).ok_or(CharstringError)?;
                                stack.push_fixed(*val)?;
                                known_othersubr_result_cnt = 1;
                            }
                            // <res1> <res2> <val1> <val2> 4 27 callothersubr
                            // pop: <res1> if <val1> <= <val2>, else <res2>.
                            27 => {
                                if arg_cnt != 4 {
                                    return Err(CharstringError);
                                }
                                let cond2 = stack.pop_fixed()?;
                                let cond1 = stack.pop_fixed()?;
                                let arg2 = stack.pop_fixed()?;
                                let arg1 = stack.pop_fixed()?;
                                stack.push_fixed(if cond1 <= cond2 { arg1 } else { arg2 })?;
                                known_othersubr_result_cnt = 1;
                            }
                            // 0 28 callothersubr pop: a random number in
                            // [0, 1); a fixed one serves a reader better.
                            28 => {
                                if arg_cnt != 0 {
                                    return Err(CharstringError);
                                }
                                stack.push_fixed(0x8000)?;
                                known_othersubr_result_cnt = 1;
                            }
                            _ => {
                                if subr_no < 0 {
                                    return Err(CharstringError);
                                }
                                // An unknown OtherSubr: keep its arguments
                                // for the pops that follow.
                                let n = (arg_cnt as usize).min(PS_STORAGE_SIZE);
                                result_cnt = n;
                                for i in 1..=n {
                                    results[n - i] = stack.pop_fixed()?;
                                }
                            }
                        }
                        // Do not clear the stack.
                    }

                    ESC_POP => {
                        if known_othersubr_result_cnt > 0 {
                            // The operands are on the stack already.
                            known_othersubr_result_cnt -= 1;
                        } else {
                            if result_cnt == 0 {
                                return Err(CharstringError);
                            }
                            result_cnt -= 1;
                            stack.push_fixed(results[result_cnt])?;
                        }
                        // Do not clear the stack.
                    }

                    ESC_DROP => {
                        stack.pop_fixed()?;
                    }
                    ESC_PUT => {
                        let idx = stack.pop_int()?;
                        let val = stack.pop_fixed()?;
                        if let Some(slot) = usize::try_from(idx).ok().and_then(|i| storage.get_mut(i)) {
                            *slot = val;
                        }
                    }
                    ESC_GET => {
                        let idx = stack.pop_int()?;
                        if let Some(val) = usize::try_from(idx).ok().and_then(|i| storage.get(i)) {
                            stack.push_fixed(*val)?;
                        }
                    }
                    ESC_IFELSE => {
                        let cond2 = stack.pop_fixed()?;
                        let cond1 = stack.pop_fixed()?;
                        let arg2 = stack.pop_fixed()?;
                        let arg1 = stack.pop_fixed()?;
                        stack.push_fixed(if cond1 <= cond2 { arg1 } else { arg2 })?;
                    }
                    ESC_RANDOM => {
                        // FreeType draws from a seeded generator; nothing a
                        // glyph should depend on.
                        stack.push_fixed(0x8000)?;
                    }
                    ESC_MUL => {
                        let factor2 = stack.pop_fixed()?;
                        let factor1 = stack.pop_fixed()?;
                        stack.push_fixed(mul_fix32(factor1, factor2))?;
                    }
                    ESC_SQRT => {
                        let mut arg = stack.pop_fixed()?;
                        if arg > 0 {
                            // A start value that does not make the addition
                            // overflow; then the Babylonian method.
                            let mut root = if arg < 10 { arg } else { arg >> 1 };
                            let mut rounds = 0;
                            loop {
                                let new_root = (root.wrapping_add(div_fix32(arg, root)).wrapping_add(1)) >> 1;
                                rounds += 1;
                                if new_root == root || rounds > 64 {
                                    break;
                                }
                                root = new_root;
                            }
                            arg = root;
                        } else {
                            arg = 0;
                        }
                        stack.push_fixed(arg)?;
                    }
                    ESC_DUP => {
                        let arg = stack.pop_fixed()?;
                        stack.push_fixed(arg)?;
                        stack.push_fixed(arg)?;
                    }
                    ESC_EXCH => {
                        let arg2 = stack.pop_fixed()?;
                        let arg1 = stack.pop_fixed()?;
                        stack.push_fixed(arg2)?;
                        stack.push_fixed(arg1)?;
                    }
                    ESC_INDEX => {
                        let idx = stack.pop_int()?;
                        let size = stack.count();
                        if size > 0 {
                            let gr_idx = if idx < 0 {
                                size - 1
                            } else if idx as usize >= size {
                                0
                            } else {
                                size - 1 - idx as usize
                            };
                            let v = stack.get_real(gr_idx)?;
                            stack.push_fixed(v)?;
                        }
                    }
                    ESC_ROLL => {
                        let idx = stack.pop_int()?;
                        let count = stack.pop_int()?;
                        stack.roll(count, idx)?;
                    }

                    ESC_SETCURRENTPT => {
                        if initial_map_ready {
                            cur.1 = stack.pop_fixed()?;
                            cur.0 = stack.pop_fixed()?;
                            d.flex_state = false;
                        }
                        stack.clear();
                    }

                    _ => stack.clear(),
                }
            }

            CMD_HSBW => {
                if is_t1 {
                    let adv_x = stack.pop_fixed()?;
                    let lsb_x = stack.pop_fixed()?;
                    d.advance = (adv_x, 0);
                    d.left_bearing.0 = d.left_bearing.0.wrapping_add(lsb_x);
                    have_width = true;
                    if initial_map_ready {
                        cur.0 = cur.0.wrapping_add(lsb_x);
                    }
                }
                stack.clear();
            }

            CMD_ENDCHAR => {
                if is_t1 && !initial_map_ready {
                    // Build the initial hint map, then read the charstring
                    // again from its start for the outline.
                    path.move_to(d, &mut mask, stem_count, cur.0, cur.1)?;
                    initial_map_ready = true;
                    stem_count = 0;
                    mask = HintMask::NONE;
                    // Some charstrings use endchar from a final subroutine
                    // call without returning.
                    frames.truncate(1);
                    if let Some(top) = frames.last_mut() {
                        top.pos = 0;
                    }
                    stack.clear();
                    continue;
                }

                if (stack.count() == 1 || stack.count() == 5) && !have_width {
                    width = stack.get_real(0)?.wrapping_add(nominal_width_x);
                }

                // Close the path if it is still open.
                path.close_open_path(d, &mut mask, stem_count)?;

                // A charstring ending with operands on the stack: the
                // (deprecated) implied `seac' operator of Type 2.
                if !is_t1 && !is_cff2 && stack.count() > 1 {
                    if doing_seac {
                        // Nested seac.
                        return Err(CharstringError);
                    }
                    let achar = stack.pop_int()?;
                    let bchar = stack.pop_int()?;
                    let ady = stack.pop_fixed()?;
                    let adx = stack.pop_fixed()?;

                    let accent = source.seac_component(achar).ok_or(CharstringError)?;
                    interpret(d, accent, true, adx, ady)?;
                    let base = source.seac_component(bchar).ok_or(CharstringError)?;
                    interpret(d, base, true, 0, 0)?;
                }
                return Ok(width);
            }

            CMD_CNTRMASK | CMD_HINTMASK => {
                // Never add hints after the mask is computed.
                if !(stack.count() > 1 && mask.is_valid) {
                    // Operands on the stack are an implied vstemhm.
                    let w = if is_t1 || have_width { None } else { Some((&mut width, nominal_width_x)) };
                    do_stems(&mut stack, &mut stem_count, w, None);
                    have_width = true;

                    // The mask bytes follow the operator: one bit a stem.
                    if stem_count > MAX_HINTS {
                        return Err(CharstringError);
                    }
                    let byte_count = stem_count.div_ceil(8);
                    let top = frames.last_mut().ok_or(CharstringError)?;
                    let mut bits = [0; MAX_HINTS / 8];
                    bits[..byte_count].fill_with(|| top.read_byte());
                    if op1 == CMD_HINTMASK {
                        mask = HintMask { is_valid: true, is_new: true, bits };
                    } else {
                        path.place_counters(d, bits);
                    }
                }
                stack.clear();
            }

            CMD_RLINECURVE => {
                let count = stack.count();
                let mut idx = 0;
                while idx + 6 < count {
                    cur.0 = cur.0.wrapping_add(stack.get_real(idx)?);
                    cur.1 = cur.1.wrapping_add(stack.get_real(idx + 1)?);
                    path.line_to(d, &mut mask, stem_count, cur.0, cur.1)?;
                    idx += 2;
                }
                while idx < count {
                    let x1 = stack.get_real(idx)?.wrapping_add(cur.0);
                    let y1 = stack.get_real(idx + 1)?.wrapping_add(cur.1);
                    let x2 = stack.get_real(idx + 2)?.wrapping_add(x1);
                    let y2 = stack.get_real(idx + 3)?.wrapping_add(y1);
                    let x3 = stack.get_real(idx + 4)?.wrapping_add(x2);
                    let y3 = stack.get_real(idx + 5)?.wrapping_add(y2);
                    path.curve_to(d, &mut mask, stem_count, (x1, y1), (x2, y2), (x3, y3))?;
                    cur = (x3, y3);
                    idx += 6;
                }
                stack.clear();
            }

            CMD_VVCURVETO | CMD_HHCURVETO => {
                let count1 = stack.count();
                // If the count is not of the form 4n or 4n+1, it is enforced
                // by clearing the second bit.
                let count = count1 & !2;
                let mut idx = count1 - count;
                while idx < count {
                    let (x1, y1);
                    if (count - idx) & 1 == 1 {
                        if op1 == CMD_VVCURVETO {
                            x1 = stack.get_real(idx)?.wrapping_add(cur.0);
                            y1 = cur.1;
                        } else {
                            x1 = cur.0;
                            y1 = stack.get_real(idx)?.wrapping_add(cur.1);
                        }
                        idx += 1;
                    } else {
                        x1 = cur.0;
                        y1 = cur.1;
                    }
                    let (p1, p2, p3);
                    if op1 == CMD_VVCURVETO {
                        let y1 = stack.get_real(idx)?.wrapping_add(y1);
                        let x2 = stack.get_real(idx + 1)?.wrapping_add(x1);
                        let y2 = stack.get_real(idx + 2)?.wrapping_add(y1);
                        let x3 = x2;
                        let y3 = stack.get_real(idx + 3)?.wrapping_add(y2);
                        (p1, p2, p3) = ((x1, y1), (x2, y2), (x3, y3));
                    } else {
                        let x1 = stack.get_real(idx)?.wrapping_add(x1);
                        let x2 = stack.get_real(idx + 1)?.wrapping_add(x1);
                        let y2 = stack.get_real(idx + 2)?.wrapping_add(y1);
                        let x3 = stack.get_real(idx + 3)?.wrapping_add(x2);
                        let y3 = y2;
                        (p1, p2, p3) = ((x1, y1), (x2, y2), (x3, y3));
                    }
                    path.curve_to(d, &mut mask, stem_count, p1, p2, p3)?;
                    cur = p3;
                    idx += 4;
                }
                stack.clear();
            }

            CMD_VHCURVETO | CMD_HVCURVETO => {
                let count1 = stack.count();
                // If the count is not of the form 8n, 8n+1, 8n+4 or 8n+5, it
                // is enforced by clearing the second bit.
                let count = count1 & !2;
                let mut idx = count1 - count;
                let mut alternate = op1 == CMD_HVCURVETO;
                while idx < count {
                    let (x1, y1, x2, y2, x3, y3);
                    if alternate {
                        x1 = stack.get_real(idx)?.wrapping_add(cur.0);
                        y1 = cur.1;
                        x2 = stack.get_real(idx + 1)?.wrapping_add(x1);
                        y2 = stack.get_real(idx + 2)?.wrapping_add(y1);
                        y3 = stack.get_real(idx + 3)?.wrapping_add(y2);
                        if count - idx == 5 {
                            x3 = stack.get_real(idx + 4)?.wrapping_add(x2);
                            idx += 1;
                        } else {
                            x3 = x2;
                        }
                        alternate = false;
                    } else {
                        x1 = cur.0;
                        y1 = stack.get_real(idx)?.wrapping_add(cur.1);
                        x2 = stack.get_real(idx + 1)?.wrapping_add(x1);
                        y2 = stack.get_real(idx + 2)?.wrapping_add(y1);
                        x3 = stack.get_real(idx + 3)?.wrapping_add(x2);
                        if count - idx == 5 {
                            y3 = stack.get_real(idx + 4)?.wrapping_add(y2);
                            idx += 1;
                        } else {
                            y3 = y2;
                        }
                        alternate = true;
                    }
                    path.curve_to(d, &mut mask, stem_count, (x1, y1), (x2, y2), (x3, y3))?;
                    cur = (x3, y3);
                    idx += 4;
                }
                stack.clear();
            }

            CMD_EXTENDEDNMBR => {
                let top = frames.last_mut().ok_or(CharstringError)?;
                stack.push_int(i32::from(i16::from_be_bytes([top.read_byte(), top.read_byte()])))?;
            }

            _ => {
                if op1 == 255 {
                    let top = frames.last_mut().ok_or(CharstringError)?;
                    let v =
                        i32::from_be_bytes([top.read_byte(), top.read_byte(), top.read_byte(), top.read_byte()]);
                    if is_t1 {
                        // A 32-bit integer. According to the specification,
                        // values beyond 32000 must be followed by a `div' to
                        // bring the result into range.
                        if !(-32000..=32000).contains(&v) {
                            large_int = true;
                        }
                        stack.push_int(v)?;
                    } else {
                        stack.push_fixed(v)?;
                    }
                } else if (247..=250).contains(&op1) || (251..=254).contains(&op1) {
                    let b = i32::from(frames.last_mut().ok_or(CharstringError)?.read_byte());
                    let v = if op1 <= 250 {
                        (i32::from(op1) - 247) * 256 + b + 108
                    } else {
                        -(i32::from(op1) - 251) * 256 - b - 108
                    };
                    stack.push_int(v)?;
                } else if op1 >= 32 {
                    stack.push_int(i32::from(op1) - 139)?;
                } else if is_cff2 && op1 == CMD_VSINDEX {
                    // Not allowed after `blend`.
                    if used_blend {
                        return Err(CharstringError);
                    }
                    let index = stack.pop_int()?;
                    if index >= 0 {
                        vsindex = index as u32;
                    }
                    stack.clear();
                } else if is_cff2 && op1 == CMD_BLEND {
                    // `cf2_doBlend` for the font as it is designed, where
                    // every delta counts for nothing: of each group of a
                    // value and its deltas the value stays.
                    let regions = source.blend_region_count(vsindex).ok_or(CharstringError)?;
                    let num_blends = usize::try_from(stack.pop_int()?).map_err(|_| CharstringError)?;
                    let num_operands = num_blends.checked_mul(regions + 1).ok_or(CharstringError)?;
                    let base = stack.count().checked_sub(num_operands).ok_or(CharstringError)?;
                    for i in 0..num_blends {
                        let value = stack.get_real(base + i)?;
                        stack.set_real(base + i, value)?;
                    }
                    stack.pop_n(num_operands - num_blends)?;
                    used_blend = true;
                } else {
                    // Reserved operators (0, 2, 15, 16, 17).
                    stack.clear();
                }
            }
        }
    }
}

/// The hints of a CFF font at a size. `scale_x` is 26.6 pixels in a unit of
/// the charstring, 16.16, divided by 64; `blues` has the same for heights.
#[derive(Clone, Copy)]
pub(crate) struct Hinting<'a> {
    pub scale_x: i32,
    pub blues: &'a Blues,
}

/// Runs the charstring of a glyph and gives its outline and advance, as the
/// Adobe engine does for an unhinted, unscaled load. `None` where FreeType
/// reports an error.
pub(crate) fn run_charstring(source: &dyn CharstringSource, charstring: &[u8]) -> Option<GlyphProgramResult> {
    run_charstring_hinted(source, charstring, None)
}

/// [`run_charstring`] with hints: then the outline is in 26.6 pixels. The
/// advance stays in units of the charstring. Hints of Type 1 fonts are not
/// supported.
pub(crate) fn run_charstring_hinted(
    source: &dyn CharstringSource,
    charstring: &[u8],
    hinting: Option<Hinting>,
) -> Option<GlyphProgramResult> {
    let mut d = Decoder {
        source,
        builder: Builder { outline: Outline::new(), path_begun: false },
        advance: (0, 0),
        left_bearing: (0, 0),
        flex_state: false,
        num_flex_vectors: 0,
        buildchar: vec![0; source.len_buildchar().min(4096)],
        scale_x: hinting.map_or(UNITY_SCALE, |h| h.scale_x),
        scale_y: UNITY_SCALE,
        blues: hinting.map(|h| h.blues),
        operations: 0,
    };
    let width = interpret(&mut d, charstring, false, 0, 0).ok()?;
    // `cf2_outline_close`
    d.builder.close_contour();
    let advance_x = if source.is_type1() { d.advance.0 } else { width };
    Some(GlyphProgramResult { outline: d.builder.outline, advance_x })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Src {
        t1: bool,
        subrs: Vec<Vec<u8>>,
        weights: Vec<i32>,
    }

    impl CharstringSource for Src {
        fn is_type1(&self) -> bool {
            self.t1
        }
        fn local_subr(&self, number: i32) -> Option<&[u8]> {
            self.subrs.get(usize::try_from(number).ok()?).map(Vec::as_slice)
        }
        fn global_subr(&self, _number: i32) -> Option<&[u8]> {
            None
        }
        fn seac_component(&self, _code: i32) -> Option<&[u8]> {
            None
        }
        fn nominal_width_x(&self) -> i32 {
            100 << 16
        }
        fn default_width_x(&self) -> i32 {
            500 << 16
        }
        fn weight_vector(&self) -> &[i32] {
            &self.weights
        }
    }

    fn n(v: i32) -> Vec<u8> {
        if (-107..=107).contains(&v) {
            vec![(v + 139) as u8]
        } else if (108..=1131).contains(&v) {
            let w = v - 108;
            vec![(w / 256 + 247) as u8, (w % 256) as u8]
        } else if (-1131..=-108).contains(&v) {
            let w = -v - 108;
            vec![(w / 256 + 251) as u8, (w % 256) as u8]
        } else {
            let mut o = vec![255];
            o.extend_from_slice(&v.to_be_bytes());
            o
        }
    }

    fn prog(parts: &[&[u8]]) -> Vec<u8> {
        parts.concat()
    }

    fn pts(o: &Outline) -> Vec<(i64, i64)> {
        o.points.iter().map(|p| (p.x, p.y)).collect()
    }

    #[test]
    fn type2_square_with_width() {
        let src = Src { t1: false, subrs: vec![], weights: vec![] };
        // 50 (width) 10 20 rmoveto 100 hlineto 100 vlineto -100 hlineto endchar
        let cs = prog(&[&n(50), &n(10), &n(20), &[21], &n(100), &[6], &n(100), &[7], &n(-100), &[6], &[14]]);
        let r = run_charstring(&src, &cs).unwrap();
        assert_eq!(r.advance_x, 150 << 16);
        assert_eq!(pts(&r.outline), vec![(10, 20), (110, 20), (110, 120), (10, 120)]);
        assert_eq!(r.outline.contours, vec![3]);
        // Without a width operand the default applies.
        let cs = prog(&[&n(10), &n(20), &[21], &n(100), &[6], &n(100), &[7], &[14]]);
        let r = run_charstring(&src, &cs).unwrap();
        assert_eq!(r.advance_x, 500 << 16);
        assert_eq!(r.outline.points.len(), 3);
    }

    #[test]
    fn type2_curves_and_closing_point() {
        let src = Src { t1: false, subrs: vec![], weights: vec![] };
        // 0 0 rmoveto 10 0 10 10 0 10 rrcurveto -20 -20 rlineto endchar: the
        // closing line ends on the first point and is dropped.
        let cs = prog(&[&n(0), &n(0), &[21], &n(10), &n(0), &n(10), &n(10), &n(0), &n(10), &[8], &n(-20), &n(-20), &[5], &[14]]);
        let r = run_charstring(&src, &cs).unwrap();
        assert_eq!(pts(&r.outline), vec![(0, 0), (10, 0), (20, 10), (20, 20)]);
        assert_eq!(
            r.outline.tags,
            vec![PointTag::On, PointTag::Cubic, PointTag::Cubic, PointTag::On]
        );
    }

    #[test]
    fn type2_errors() {
        let src = Src { t1: false, subrs: vec![], weights: vec![] };
        // Stack underflow in an arithmetic operator.
        assert!(run_charstring(&src, &[12, 10, 14]).is_none());
        // A subroutine that is not there.
        assert!(run_charstring(&src, &prog(&[&n(5), &[10], &[14]])).is_none());
        // return at the top level.
        assert!(run_charstring(&src, &[11]).is_none());
        // An empty charstring is an empty glyph.
        let r = run_charstring(&src, &[]).unwrap();
        assert!(r.outline.is_empty());
        // Truncated numbers: what is missing is zero.
        assert!(run_charstring(&src, &[255, 0, 0]).unwrap().outline.is_empty());
        let r = run_charstring(&src, &[28, 1]).unwrap();
        assert_eq!(r.advance_x, 356 << 16);
    }

    #[test]
    fn subr_recursion_is_bounded() {
        // Subr 0 calls itself: depth limit. Subr 1 calls subr 1 twice: the
        // depth limit again.
        let src = Src { t1: true, subrs: vec![prog(&[&n(0), &[10]]), prog(&[&n(1), &[10], &n(1), &[10]])], weights: vec![] };
        assert!(run_charstring(&src, &prog(&[&n(0), &[10], &[14]])).is_none());
        assert!(run_charstring(&src, &prog(&[&n(1), &[10], &[14]])).is_none());
    }

    #[test]
    fn type1_hsbw_closepath_and_div() {
        let src = Src { t1: true, subrs: vec![], weights: vec![] };
        // 20 600 hsbw 0 0 rmoveto 100 hlineto 100 vlineto closepath endchar
        let cs = prog(&[&n(20), &n(600), &[13], &n(0), &n(0), &[21], &n(100), &[6], &n(100), &[7], &[9], &[14]]);
        let r = run_charstring(&src, &cs).unwrap();
        assert_eq!(r.advance_x, 600 << 16);
        // The path starts at the left side bearing.
        assert_eq!(pts(&r.outline), vec![(20, 0), (120, 0), (120, 100)]);

        // 0 7 2 div (3.5) hsbw: the advance keeps its fraction.
        let cs = prog(&[&n(0), &n(7), &n(2), &[12, 12], &[13], &[14]]);
        let r = run_charstring(&src, &cs).unwrap();
        assert_eq!(r.advance_x, 0x38000);
        // A large integer divided: 100000 4 div = 25000.
        let cs = prog(&[&n(0), &n(100_000), &n(4), &[12, 12], &[13], &[14]]);
        let r = run_charstring(&src, &cs).unwrap();
        assert_eq!(r.advance_x, 25000 << 16);
    }

    #[test]
    fn type1_multiple_master_blend() {
        // Two designs, the second weighing a quarter: 100 with delta 40 is
        // 110.
        let src = Src { t1: true, subrs: vec![], weights: vec![0xC000, 0x4000] };
        // 0 [100 40 2 14 callothersubr pop] hsbw endchar
        let cs = prog(&[&n(0), &n(100), &n(40), &n(2), &n(14), &[12, 16], &[12, 17], &[13], &[14]]);
        let r = run_charstring(&src, &cs).unwrap();
        assert_eq!(r.advance_x, 110 << 16);
        // The wrong number of arguments is an error.
        let cs = prog(&[&n(0), &n(100), &n(1), &n(14), &[12, 16], &[12, 17], &[13], &[14]]);
        assert!(run_charstring(&src, &cs).is_none());
    }

    #[test]
    fn type1_flex() {
        let src = Src {
            t1: true,
            // Subrs 0 to 2 as every Type 1 font has them.
            subrs: vec![
                prog(&[&n(3), &n(0), &[12, 16], &[12, 17], &[12, 17], &[12, 33], &[11]]),
                prog(&[&n(0), &n(1), &[12, 16], &[11]]),
                prog(&[&n(0), &n(2), &[12, 16], &[11]]),
            ],
            weights: vec![],
        };
        let mv = |x: i32, y: i32| prog(&[&n(x), &n(y), &[21], &n(2), &[10]]);
        let cs = prog(&[
            &n(0),
            &n(500),
            &[13],
            &n(0),
            &n(0),
            &[21],
            &n(1),
            &[10],
            &mv(50, 5),
            &mv(-40, -5),
            &mv(30, 5),
            &mv(10, 0),
            &mv(10, 0),
            &mv(30, -5),
            &mv(10, 0),
            &n(50),
            &n(100),
            &n(0),
            &n(0),
            &[10],
            &n(0),
            &n(100),
            &[5],
            &[9],
            &[14],
        ]);
        let r = run_charstring(&src, &cs).unwrap();
        assert_eq!(
            pts(&r.outline),
            vec![(0, 0), (10, 0), (40, 5), (50, 5), (60, 5), (90, 0), (100, 0), (100, 100)]
        );
    }
}
