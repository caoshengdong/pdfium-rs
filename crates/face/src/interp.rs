// Copyright 2019 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Not a port: an interpreter for the instructions of TrueType fonts, written
// from the instruction set in the OpenType specification and Apple's
// TrueType Reference Manual. Where they leave something open (points and
// values a font does not have, the twilight zone, limits, the arithmetic),
// and in what moves along x are ignored, it does what FreeType is seen to do
// as interpreter version 40, the one PDFium uses.

//! The TrueType bytecode interpreter: the font program (`fpgm`), the control
//! value program (`prep`) and the instructions of glyphs.
//!
//! A [`Hinter`] keeps what lives longer than a glyph: the functions, the
//! control values and the storage area for a pixel size, and the twilight
//! zone. FreeType keeps the same in `TT_Size` and `TT_ExecContext`, whose
//! names the fields have.
//!
//! Version 40 of FreeType's interpreter runs most fonts in *backward
//! compatibility mode*: as in ClearType, instructions do not move points
//! along x, and nothing moves after `IUP` has been done for both axes. A
//! font can turn it off with `INSTCTRL`.

use crate::fixed::{div_fix, hypot, mul_div, mul_fix, vector_norm_len};
use crate::outline::Vector;

/// The point is on the curve.
pub(crate) const TAG_ON: u8 = 0x01;
/// An instruction has moved the point along x.
const TOUCH_X: u8 = 0x08;
/// An instruction has moved the point along y.
const TOUCH_Y: u8 = 0x10;
const TOUCH_BOTH: u8 = TOUCH_X | TOUCH_Y;

/// The version `GETINFO` gives.
const INTERPRETER_VERSION: i64 = 40;
/// `TT_CONFIG_OPTION_MAX_RUNNABLE_OPCODES`: how many instructions one
/// program may run.
const MAX_RUNNABLE_OPCODES: u32 = 1_000_000;
/// The depth of nested calls.
const CALL_STACK_SIZE: usize = 32;
/// How many instructions and moved points the programs of one glyph may
/// take in all. FreeType has no such limit; no font that means well comes
/// near it.
const MAX_WORK: u64 = 30_000_000;
/// How much work may be lost in programs that fail before the font is no
/// longer hinted.
const MAX_WASTED_WORK: u64 = 100_000_000;

/// 1.0 as a 2.14 number.
const ONE_2DOT14: i64 = 0x4000;

/// The program did something it must not do. Which mistake it was makes no
/// difference to PDFium.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HintError;

type Result<T = ()> = std::result::Result<T, HintError>;

/// `TT_MaxProfile`: the fields of `maxp` that concern instructions.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct MaxProfile {
    pub max_twilight_points: u16,
    pub max_storage: u16,
    pub max_function_defs: u16,
    pub max_instruction_defs: u16,
    pub max_stack_elements: u16,
}

/// What a font has for its instructions.
#[derive(Clone, Copy)]
pub(crate) struct Programs<'a> {
    /// `fpgm`
    pub font_program: &'a [u8],
    /// `prep`
    pub cvt_program: &'a [u8],
    /// `cvt `: big-endian 16-bit numbers in font units.
    pub cvt: &'a [u8],
    /// `gasp`: how the font wants to be smoothed at which size.
    pub smoothing: &'a [u8],
    pub max_profile: MaxProfile,
    pub num_glyphs: u32,
    /// The font cannot be shown without its instructions; they get the full
    /// say.
    pub is_tricky: bool,
}

impl Programs<'_> {
    /// What `GETINFO` says about smoothing along y ("symmetrical
    /// smoothing"): what `gasp` wants, or else yes above 20 pixels, as
    /// DirectWrite has it.
    fn is_smooth_along_y(&self, y_ppem: i64) -> bool {
        const SYMMETRIC_GRIDFIT: u16 = 4;
        const SYMMETRIC_SMOOTHING: u16 = 8;
        let word = |at: usize| Some(u16::from_be_bytes(*self.smoothing.get(at..)?.first_chunk::<2>()?));
        let count = usize::from(word(2).unwrap_or(0));
        let flags = if self.smoothing.len() < 4 + count * 4 {
            None
        } else {
            (0..count)
                .find(|i| word(4 + i * 4).is_some_and(|max| y_ppem <= i64::from(max)))
                .and_then(|i| word(6 + i * 4))
        };
        match flags {
            Some(flags) if flags & (SYMMETRIC_GRIDFIT | SYMMETRIC_SMOOTHING) != 0 => flags & SYMMETRIC_SMOOTHING != 0,
            _ => y_ppem > 20,
        }
    }
}

/// `FT_Size_Metrics`: what a glyph is scaled by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SizeMetrics {
    pub x_ppem: i64,
    pub y_ppem: i64,
    /// 16.16 factors from font units to 26.6 pixels.
    pub x_scale: i64,
    pub y_scale: i64,
}

/// `TT_GlyphZoneRec`: a set of points an instruction can name.
#[derive(Debug, Default)]
pub(crate) struct Zone {
    /// The points as they are scaled.
    pub org: Vec<Vector>,
    /// The points as they are moved.
    pub cur: Vec<Vector>,
    /// The points in font units.
    pub orus: Vec<Vector>,
    pub tags: Vec<u8>,
    /// The last point of each contour.
    pub contours: Vec<usize>,
}

/// A program an instruction is in: `tt_coderange_*`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CodeRange {
    Font = 0,
    Cvt = 1,
    Glyph = 2,
}

/// `TT_DefRecord`: a function (`FDEF`) or an instruction (`IDEF`) the font
/// defines.
#[derive(Clone, Copy, Debug)]
struct DefRecord {
    range: CodeRange,
    opc: i64,
    start: usize,
    /// Where its `ENDF` is.
    end: usize,
}

/// `TT_CallRec`: a call that has not returned.
#[derive(Clone, Copy, Debug)]
struct CallRecord {
    caller_range: CodeRange,
    caller_ip: usize,
    /// How often the function is still to be run.
    count: i64,
    def: DefRecord,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RoundState {
    ToHalfGrid,
    ToGrid,
    ToDoubleGrid,
    DownToGrid,
    UpToGrid,
    Off,
    Super,
    Super45,
}

/// `TT_GraphicsState`
#[derive(Clone, Copy, Debug)]
struct GraphicsState {
    rp0: usize,
    rp1: usize,
    rp2: usize,
    dual_vector: Vector,
    proj_vector: Vector,
    free_vector: Vector,
    loop_: i64,
    minimum_distance: i64,
    round_state: RoundState,
    auto_flip: bool,
    control_value_cutin: i64,
    single_width_cutin: i64,
    single_width_value: i64,
    delta_base: i64,
    delta_shift: u32,
    instruct_control: u8,
    scan_control: bool,
    scan_type: i64,
    /// The zones the zone pointers point to: 0 is the twilight zone.
    gep0: u8,
    gep1: u8,
    gep2: u8,
}

const X_AXIS: Vector = Vector::new(ONE_2DOT14, 0);

impl Default for GraphicsState {
    /// `tt_default_graphics_state`
    fn default() -> Self {
        Self {
            rp0: 0,
            rp1: 0,
            rp2: 0,
            dual_vector: X_AXIS,
            proj_vector: X_AXIS,
            free_vector: X_AXIS,
            loop_: 1,
            minimum_distance: 64,
            round_state: RoundState::ToGrid,
            auto_flip: true,
            // 17/16 of a pixel
            control_value_cutin: 68,
            single_width_cutin: 0,
            single_width_value: 0,
            delta_base: 9,
            delta_shift: 3,
            instruct_control: 0,
            scan_control: false,
            scan_type: 0,
            gep0: 1,
            gep1: 1,
            gep2: 1,
        }
    }
}

/// Which strokes thinner than a pixel a monochrome bitmap of a glyph keeps
/// (drop-out control), as the font asks with `SCANCTRL` and `SCANTYPE`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DropOutMode {
    /// FreeType's default, for glyphs that are not hinted: simple drop-out
    /// control without stubs (scan type 1).
    #[default]
    Simple,
    /// Simple drop-out control, stubs included (scan type 0).
    SimpleWithStubs,
    /// Smart drop-out control without stubs (scan type 5).
    Smart,
    /// Smart drop-out control, stubs included (scan type 4).
    SmartWithStubs,
    /// None (`SCANCTRL` off, or any other scan type).
    None,
}

/// `TT_Size` with its `TT_ExecContext`: the instructions of a font at a
/// pixel size.
pub(crate) struct Hinter {
    metrics: SizeMetrics,
    ppem: i64,
    scale: i64,
    x_ratio: i64,
    y_ratio: i64,

    /// How the font program went; `None` before it has run.
    font_program_result: Option<Result>,
    /// How the control value program went.
    cvt_program_result: Option<Result>,

    function_defs: Vec<DefRecord>,
    max_function_defs: usize,
    max_function: i64,
    instruction_defs: Vec<DefRecord>,
    max_instruction_defs: usize,

    cvt: Vec<i64>,
    storage: Vec<i64>,
    /// What `cvt` and `storage` were before a glyph program wrote to them:
    /// that is only for its own glyph.
    size_cvt: Option<Vec<i64>>,
    size_storage: Option<Vec<i64>>,
    /// Zone 0; it keeps what one glyph leaves in it for the next.
    twilight: Zone,

    /// The graphics state the control value program leaves.
    gs: GraphicsState,
    period: i64,
    phase: i64,
    threshold: i64,

    stack: Vec<i64>,

    // For the glyph being loaded:
    pedantic: bool,
    backward_compatibility: bool,
    /// The points of the twilight zone that can be used.
    twilight_points: usize,
    /// `scan_control` and `scan_type` as the last program left them.
    scan: (bool, i64),
    work: u64,
    wasted_work: u64,
}

impl Hinter {
    /// `tt_size_init` and `tt_size_reset`.
    pub(crate) fn new(metrics: SizeMetrics) -> Self {
        let mut hinter = Self {
            metrics,
            ppem: 0,
            scale: 0,
            x_ratio: 0x10000,
            y_ratio: 0x10000,
            font_program_result: None,
            cvt_program_result: None,
            function_defs: Vec::new(),
            max_function_defs: 0,
            max_function: 0,
            instruction_defs: Vec::new(),
            max_instruction_defs: 0,
            cvt: Vec::new(),
            storage: Vec::new(),
            size_cvt: None,
            size_storage: None,
            twilight: Zone::default(),
            gs: GraphicsState::default(),
            period: 64,
            phase: 0,
            threshold: 0,
            stack: Vec::new(),
            pedantic: false,
            backward_compatibility: false,
            twilight_points: 0,
            scan: (false, 0),
            work: 0,
            wasted_work: 0,
        };
        hinter.set_metrics(metrics);
        hinter
    }

    /// Makes the hinter one for this size: `tt_size_reset`.
    pub(crate) fn set_metrics(&mut self, metrics: SizeMetrics) {
        self.metrics = metrics;
        if metrics.x_ppem >= metrics.y_ppem {
            self.scale = metrics.x_scale;
            self.ppem = metrics.x_ppem;
            self.x_ratio = 0x10000;
            self.y_ratio = div_fix(metrics.y_ppem, metrics.x_ppem);
        } else {
            self.scale = metrics.y_scale;
            self.ppem = metrics.y_ppem;
            self.x_ratio = div_fix(metrics.x_ppem, metrics.y_ppem);
            self.y_ratio = 0x10000;
        }
        self.cvt_program_result = None;
    }

    pub(crate) fn metrics(&self) -> SizeMetrics {
        self.metrics
    }

    /// Whether instructions are kept from moving points along x.
    pub(crate) fn backward_compatibility(&self) -> bool {
        self.backward_compatibility
    }

    /// The drop-out mode for contours without one of their own, once a glyph
    /// is loaded.
    pub(crate) fn drop_out_mode(&self) -> DropOutMode {
        let (scan_control, scan_type) = self.scan;
        if scan_control { drop_out_mode(scan_type) } else { DropOutMode::None }
    }

    /// `tt_size_init_bytecode`: forgets everything and runs the font
    /// program.
    fn run_font_program(&mut self, programs: &Programs, pedantic: bool) -> Result {
        let profile = &programs.max_profile;
        self.function_defs.clear();
        self.instruction_defs.clear();
        self.max_function_defs = usize::from(profile.max_function_defs);
        self.max_instruction_defs = usize::from(profile.max_instruction_defs);
        self.max_function = 0;
        self.size_cvt = None;
        self.size_storage = None;
        self.cvt.clear();
        self.cvt.resize(programs.cvt.len() / 2, 0);
        self.storage.clear();
        self.storage.resize(usize::from(profile.max_storage), 0);
        // Four more for phantom points.
        let n_twilight = usize::from(profile.max_twilight_points).min(0xFFFF - 4) + 4;
        self.twilight = Zone {
            org: vec![Vector::default(); n_twilight],
            cur: vec![Vector::default(); n_twilight],
            orus: vec![Vector::default(); n_twilight],
            tags: vec![0; n_twilight],
            contours: Vec::new(),
        };
        self.stack.clear();
        // Fonts are known to ask for too little.
        let stack_size = usize::from(profile.max_stack_elements);
        self.stack.resize(stack_size + (stack_size / 2).max(128), 0);
        self.gs = GraphicsState::default();
        self.period = 64;
        self.phase = 0;
        self.threshold = 0;
        if programs.font_program.is_empty() {
            return Ok(());
        }
        // FreeType only looks here how the font is to be taken. So this stays
        // as it is for the first glyph, and has no effect in a font without
        // a font program.
        self.pedantic = pedantic;

        // The font program does not know the size.
        let (metrics, ppem, scale) = (self.metrics, self.ppem, self.scale);
        let (x_ratio, y_ratio) = (self.x_ratio, self.y_ratio);
        self.metrics = SizeMetrics { x_ppem: 0, y_ppem: 0, x_scale: 0, y_scale: 0 };
        self.ppem = 0;
        self.scale = 0;
        self.x_ratio = 0x10000;
        self.y_ratio = 0x10000;
        self.twilight_points = n_twilight;
        let mut zone = Zone::default();
        let result = Exec::new(self, programs, &mut zone, &[], CodeRange::Font).run();
        self.metrics = metrics;
        self.ppem = ppem;
        self.scale = scale;
        self.x_ratio = x_ratio;
        self.y_ratio = y_ratio;
        result
    }

    /// `tt_size_run_prep`: scales the control values and runs the control
    /// value program.
    fn run_cvt_program(&mut self, programs: &Programs) -> Result {
        self.size_cvt = None;
        self.size_storage = None;
        for list in [&mut self.twilight.org, &mut self.twilight.cur] {
            list.fill(Vector::default());
        }
        self.storage.fill(0);
        self.gs = GraphicsState::default();
        let scale = self.scale;
        for (value, bytes) in self.cvt.iter_mut().zip(programs.cvt.as_chunks::<2>().0) {
            *value = mul_fix(i64::from(i16::from_be_bytes([bytes[0], bytes[1]])), scale);
        }
        if programs.cvt_program.is_empty() {
            return Ok(());
        }

        self.twilight_points = self.twilight.cur.len();
        let mut zone = Zone::default();
        let mut exec = Exec::new(self, programs, &mut zone, &[], CodeRange::Cvt);
        exec.run()?;
        let gs = exec.gs;
        // The program cannot change these for the glyphs.
        let default = GraphicsState::default();
        self.gs = GraphicsState {
            dual_vector: default.dual_vector,
            proj_vector: default.proj_vector,
            free_vector: default.free_vector,
            rp0: default.rp0,
            rp1: default.rp1,
            rp2: default.rp2,
            gep0: default.gep0,
            gep1: default.gep1,
            gep2: default.gep2,
            loop_: default.loop_,
            ..gs
        };
        Ok(())
    }

    /// `tt_loader_init` for a hinted glyph: runs the font's own programs if
    /// they have not run for this size. Gives whether the font wants its
    /// glyphs hinted at this size.
    pub(crate) fn start_glyph(&mut self, programs: &Programs, pedantic: bool) -> Result<bool> {
        if self.wasted_work > MAX_WASTED_WORK {
            return Err(HintError);
        }
        self.backward_compatibility = false;
        self.work = 0;
        let result = match self.font_program_result {
            Some(result) => result,
            None => {
                self.cvt_program_result = None;
                let result = self.run_font_program(programs, pedantic);
                *self.font_program_result.insert(result)
            }
        };
        if result.is_err() {
            return result.map(|()| false);
        }
        let result = match self.cvt_program_result {
            Some(result) => result,
            None => {
                let result = self.run_cvt_program(programs);
                *self.cvt_program_result.insert(result)
            }
        };
        result?;

        if let Some(cvt) = self.size_cvt.take() {
            self.cvt = cvt;
        }
        if let Some(storage) = self.size_storage.take() {
            self.storage = storage;
        }
        self.twilight_points = self.twilight.cur.len();
        self.work = 0;
        // Fonts made for ClearType can ask for full control; tricky fonts
        // need it.
        self.backward_compatibility = !programs.is_tricky && self.gs.instruct_control & 4 == 0;
        self.scan = (self.gs.scan_control, self.gs.scan_type);
        Ok(self.gs.instruct_control & 1 == 0)
    }

    /// `TT_Hint_Glyph`: runs the instructions of a glyph. The last four
    /// points of the zone are the phantom points. `Ok` has the drop-out mode
    /// for the contours of the glyph, if instructions have run.
    ///
    /// Without pedantic hinting the points are left where a failing program
    /// has them.
    pub(crate) fn hint_glyph(
        &mut self,
        programs: &Programs,
        zone: &mut Zone,
        instructions: &[u8],
        is_composite: bool,
    ) -> Result<Option<DropOutMode>> {
        if !instructions.is_empty() {
            zone.org.clone_from(&zone.cur);
        }
        // The instructions of a composite glyph work on the components as
        // they were hinted.
        if is_composite {
            zone.orus.clone_from(&zone.cur);
        }

        self.scan = (self.gs.scan_control, self.gs.scan_type);

        // The phantom points are rounded.
        let n_points = zone.cur.len();
        if let Some([pp1, pp2, pp3, pp4]) =
            n_points.checked_sub(4).and_then(|first| zone.cur[first..].first_chunk_mut::<4>())
        {
            pp1.x = pix_round(pp1.x);
            pp2.x = pix_round(pp2.x);
            pp3.y = pix_round(pp3.y);
            pp4.y = pix_round(pp4.y);
        }
        if instructions.is_empty() {
            return Ok(None);
        }

        let mut exec = Exec::new(self, programs, zone, instructions, CodeRange::Glyph);
        exec.is_composite = is_composite;
        if is_composite {
            exec.x_scale = 0x10000;
            exec.y_scale = 0x10000;
        }
        let result = exec.run();
        let (scan_control, scan_type) = (exec.gs.scan_control, exec.gs.scan_type);
        self.scan = (scan_control, scan_type);
        if let Err(error) = result {
            self.wasted_work += self.work;
            if self.pedantic || self.work > MAX_WORK {
                return Err(error);
            }
        }
        Ok(Some(drop_out_mode(scan_type)))
    }
}

fn drop_out_mode(scan_type: i64) -> DropOutMode {
    match scan_type {
        0 => DropOutMode::SimpleWithStubs,
        1 => DropOutMode::Simple,
        4 => DropOutMode::SmartWithStubs,
        5 => DropOutMode::Smart,
        _ => DropOutMode::None,
    }
}

// ---- Arithmetic ------------------------------------------------------------

fn pix_floor(x: i64) -> i64 {
    x & !63
}

fn pix_round(x: i64) -> i64 {
    x.wrapping_add(32) & !63
}

fn pix_ceil(x: i64) -> i64 {
    x.wrapping_add(63) & !63
}

fn sub(a: Vector, b: Vector) -> Vector {
    Vector::new(a.x.wrapping_sub(b.x), a.y.wrapping_sub(b.y))
}

/// `TT_MulFix14`: a product with a 2.14 number, rounded to nearest.
fn mul_fix14(a: i64, b: i64) -> i64 {
    dot_fix14(a, 0, b, 0)
}

/// `TT_DotFix14`: a scalar product with a 2.14 vector, rounded to nearest.
fn dot_fix14(ax: i64, ay: i64, bx: i64, by: i64) -> i64 {
    let sum = i64::from(ax as i32)
        .wrapping_mul(i64::from(bx as i32))
        .wrapping_add(i64::from(ay as i32).wrapping_mul(i64::from(by as i32)));
    i64::from((sum.wrapping_add(0x2000 + (sum >> 63)) >> 14) as i32)
}

/// `FT_MulDiv_No_Round`
fn mul_div_no_round(a: i64, b: i64, c: i64) -> i64 {
    let negative = ((a < 0) != (b < 0)) != (c < 0);
    let product = a.unsigned_abs().wrapping_mul(b.unsigned_abs());
    let d = product.checked_div(c.unsigned_abs()).unwrap_or(0x7FFF_FFFF) as i64;
    if negative { d.wrapping_neg() } else { d }
}

/// `Normalize`: the 2.14 vector of length 1 in a direction; `None` if there
/// is no direction.
fn normalize(x: i64, y: i64) -> Option<Vector> {
    if x == 0 && y == 0 {
        return None;
    }
    let mut v = Vector::new(x, y);
    vector_norm_len(&mut v.x, &mut v.y);
    Some(Vector::new(i64::from((v.x / 4) as i16), i64::from((v.y / 4) as i16)))
}

// ---- Instructions ----------------------------------------------------------

/// How many values an instruction takes from the stack (high four bits) and
/// puts there.
const POP_PUSH_COUNT: [u8; 256] = {
    let mut table = [0u8; 256];
    let mut i = 0;
    while i < 256 {
        table[i] = match i as u8 {
            0x06..=0x0B => 0x20,
            0x0C | 0x0D => 0x02,
            0x0F => 0x50,
            0x10..=0x17 | 0x1A | 0x1C..=0x1F => 0x10,
            0x20 => 0x12,
            0x21 => 0x10,
            0x23 => 0x22,
            0x24 => 0x01,
            0x25 => 0x11,
            0x26 => 0x10,
            0x27 | 0x2A => 0x20,
            0x29 | 0x2B | 0x2C | 0x2E | 0x2F => 0x10,
            0x34..=0x38 => 0x10,
            0x3A | 0x3B | 0x3E | 0x3F => 0x20,
            0x42 | 0x44 | 0x48 => 0x20,
            0x43 | 0x45..=0x47 => 0x11,
            0x49 | 0x4A => 0x21,
            0x4B | 0x4C => 0x01,
            0x4F => 0x10,
            0x50..=0x55 | 0x5A | 0x5B => 0x21,
            0x56 | 0x57 | 0x5C => 0x11,
            0x58 | 0x5D..=0x5F => 0x10,
            0x60..=0x63 => 0x21,
            0x64..=0x6F => 0x11,
            0x70 | 0x78 | 0x79 => 0x20,
            0x71..=0x77 | 0x7E | 0x7F => 0x10,
            0x81 | 0x82 | 0x86 | 0x87 | 0x8E => 0x20,
            0x85 | 0x89 | 0x8D => 0x10,
            0x88 => 0x11,
            0x8A => 0x33,
            0x8B | 0x8C => 0x21,
            0x92 => 0x01,
            0xB0..=0xBF => (i as u8 & 7) + 1,
            0xC0..=0xDF => 0x10,
            0xE0..=0xFF => 0x20,
            _ => 0,
        };
        i += 1;
    }
    table
};

const OP_ELSE: u8 = 0x1B;
const OP_FDEF: u8 = 0x2C;
const OP_ENDF: u8 = 0x2D;
const OP_NPUSHB: u8 = 0x40;
const OP_NPUSHW: u8 = 0x41;
const OP_IF: u8 = 0x58;
const OP_EIF: u8 = 0x59;
const OP_IDEF: u8 = 0x89;

/// Which coordinates of a point a movement can change.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Along {
    X,
    Y,
    Both,
}

/// A program that runs: `TT_ExecContext`.
struct Exec<'a> {
    hinter: &'a mut Hinter,
    code: [&'a [u8]; 3],
    /// Zone 1: the points of the glyph.
    pts: &'a mut Zone,
    num_glyphs: u32,
    gs: GraphicsState,
    is_composite: bool,
    is_tricky: bool,
    is_smooth_along_y: bool,

    x_scale: i64,
    y_scale: i64,

    initial_range: CodeRange,
    range: CodeRange,
    ip: usize,
    opcode: u8,
    /// The length of the instruction with its data.
    length: usize,
    step_ins: bool,

    top: usize,
    new_top: usize,
    /// Where the arguments of the instruction start in the stack.
    args: usize,
    stack_size: usize,
    call_stack: Vec<CallRecord>,

    /// How far a point moves for each unit along the projection vector:
    /// 16.16 numbers.
    move_vector: Vector,
    moves_along: Along,
    /// The factor for control values and sizes along the projection vector,
    /// if it is known.
    ratio: Option<i64>,

    iupx_called: bool,
    iupy_called: bool,
    loopcall_counter: u64,
    loopcall_counter_max: u64,
    neg_jump_counter: u64,
}

impl<'a> Exec<'a> {
    /// `TT_Load_Context` and `TT_Run_Context`.
    fn new(
        hinter: &'a mut Hinter,
        programs: &Programs<'a>,
        pts: &'a mut Zone,
        instructions: &'a [u8],
        range: CodeRange,
    ) -> Self {
        Self {
            code: [programs.font_program, programs.cvt_program, instructions],
            num_glyphs: programs.num_glyphs,
            gs: hinter.gs,
            is_composite: false,
            is_tricky: programs.is_tricky,
            is_smooth_along_y: programs.is_smooth_along_y(hinter.metrics.y_ppem),
            x_scale: hinter.metrics.x_scale,
            y_scale: hinter.metrics.y_scale,
            initial_range: range,
            range,
            ip: 0,
            opcode: 0,
            length: 0,
            step_ins: true,
            top: 0,
            new_top: 0,
            args: 0,
            stack_size: hinter.stack.len(),
            call_stack: Vec::new(),
            move_vector: Vector::default(),
            moves_along: Along::Both,
            ratio: None,
            iupx_called: false,
            iupy_called: false,
            loopcall_counter: 0,
            loopcall_counter_max: 0,
            neg_jump_counter: 0,
            hinter,
            pts,
        }
    }

    /// `TT_RunIns`
    fn run(&mut self) -> Result {
        if self.initial_range == CodeRange::Glyph {
            self.gs.gep0 = 1;
            self.gs.gep1 = 1;
            self.gs.gep2 = 1;
            self.gs.proj_vector = X_AXIS;
            self.gs.free_vector = X_AXIS;
            self.gs.dual_vector = X_AXIS;
            self.gs.round_state = RoundState::ToGrid;
            self.gs.loop_ = 1;
        }

        // Limits from the size of the glyph and of the font.
        let n_points = self.pts.cur.len();
        let cvt_size = self.hinter.cvt.len();
        let num_twilight_points = (2 * (n_points + cvt_size)).clamp(30, 0xFFFF);
        self.hinter.twilight_points = self.hinter.twilight_points.min(num_twilight_points);
        let limit = if n_points > 0 {
            (10 * n_points).max(50) + (cvt_size / 10).max(50)
        } else {
            300 + 22 * cvt_size
        };
        self.loopcall_counter_max = (limit as u64).min(100 * u64::from(self.num_glyphs));

        self.compute_funcs();

        let mut ins_counter = 0u32;
        loop {
            let code = self.code[self.range as usize];
            if self.ip >= code.len() {
                // The end of the program, unless it is in a function.
                return if self.call_stack.is_empty() { Ok(()) } else { Err(HintError) };
            }
            self.fetch(code)?;

            let counts = POP_PUSH_COUNT[usize::from(self.opcode)];
            let pops = usize::from(counts >> 4);
            // Too few arguments count as zeros.
            match self.top.checked_sub(pops) {
                Some(args) => self.args = args,
                None if self.hinter.pedantic => return Err(HintError),
                None => {
                    self.hinter.stack.iter_mut().take(pops).for_each(|value| *value = 0);
                    self.args = 0;
                }
            }
            self.new_top = self.args + usize::from(counts & 15);
            if self.new_top > self.stack_size {
                return Err(HintError);
            }

            self.step_ins = true;
            self.execute()?;

            self.top = self.new_top;
            if self.step_ins {
                self.ip += self.length;
            }
            ins_counter += 1;
            if ins_counter > MAX_RUNNABLE_OPCODES {
                return Err(HintError);
            }
            self.count_work(1)?;
        }
    }

    fn count_work(&mut self, amount: usize) -> Result {
        self.hinter.work += amount as u64;
        if self.hinter.work > MAX_WORK { Err(HintError) } else { Ok(()) }
    }

    /// Reads the opcode at `ip` and how long the instruction is.
    fn fetch(&mut self, code: &[u8]) -> Result {
        self.opcode = *code.get(self.ip).ok_or(HintError)?;
        self.length = match self.opcode {
            OP_NPUSHB => 2 + usize::from(*code.get(self.ip + 1).ok_or(HintError)?),
            OP_NPUSHW => 2 + 2 * usize::from(*code.get(self.ip + 1).ok_or(HintError)?),
            0xB0..=0xB7 => 2 + usize::from(self.opcode & 7),
            0xB8..=0xBF => 3 + 2 * usize::from(self.opcode & 7),
            _ => 1,
        };
        if self.ip + self.length > code.len() { Err(HintError) } else { Ok(()) }
    }

    /// `SkipCode`: goes to the next instruction.
    fn skip_code(&mut self) -> Result {
        self.ip += self.length;
        self.fetch(self.code[self.range as usize])
    }

    /// `Ins_Goto_CodeRange`. The end of a program is a valid place to go to:
    /// the last instruction may be a call.
    fn goto(&mut self, range: CodeRange, ip: usize) -> Result {
        if ip > self.code[range as usize].len() {
            return Err(HintError);
        }
        self.range = range;
        self.ip = ip;
        Ok(())
    }

    /// An argument that does not exist: an error if the caller wants to know
    /// of every mistake.
    fn invalid_reference(&self) -> Result {
        if self.hinter.pedantic { Err(HintError) } else { Ok(()) }
    }

    // ---- Stack ----

    fn arg(&self, index: usize) -> i64 {
        self.hinter.stack[self.args + index]
    }

    fn set_arg(&mut self, index: usize, value: i64) {
        let index = self.args + index;
        self.hinter.stack[index] = value;
    }

    /// An argument that names a point: a 16-bit number.
    fn point_arg(&self, index: usize) -> usize {
        usize::from(self.arg(index) as u16)
    }

    /// Takes one more value from the stack.
    fn pop_more(&mut self) -> i64 {
        self.args -= 1;
        self.hinter.stack[self.args]
    }

    // ---- Zones ----

    fn zone(&self, gep: u8) -> &Zone {
        if gep == 0 { &self.hinter.twilight } else { self.pts }
    }

    fn zone_mut(&mut self, gep: u8) -> &mut Zone {
        if gep == 0 { &mut self.hinter.twilight } else { self.pts }
    }

    fn n_points(&self, gep: u8) -> usize {
        if gep == 0 { self.hinter.twilight_points } else { self.pts.cur.len() }
    }

    fn cur(&self, gep: u8, point: usize) -> Vector {
        self.zone(gep).cur[point]
    }

    fn org(&self, gep: u8, point: usize) -> Vector {
        self.zone(gep).org[point]
    }

    fn orus(&self, gep: u8, point: usize) -> Vector {
        self.zone(gep).orus[point]
    }

    // ---- Vectors ----

    /// `Compute_Funcs`
    fn compute_funcs(&mut self) {
        let (free, proj) = (self.gs.free_vector, self.gs.proj_vector);
        let mut f_dot_p = (proj.x * free.x + proj.y * free.y + 0x2000) >> 14;
        // The vectors may be a bit shorter than 1.
        if f_dot_p > ONE_2DOT14 - 3 {
            f_dot_p = ONE_2DOT14;
        }
        self.moves_along = match f_dot_p {
            ONE_2DOT14 if free.x == ONE_2DOT14 => Along::X,
            ONE_2DOT14 if free.y == ONE_2DOT14 => Along::Y,
            _ => Along::Both,
        };
        // Nothing moves if the freedom vector is so far off the projection
        // vector that points would go more than three times as far.
        self.move_vector = if f_dot_p.abs() < ONE_2DOT14 / 3 {
            Vector::default()
        } else {
            Vector::new((free.x << 16) / f_dot_p, (free.y << 16) / f_dot_p)
        };
        self.ratio = None;
    }

    fn project_on(v: Vector, axis: Vector) -> i64 {
        if axis.x == ONE_2DOT14 {
            v.x
        } else if axis.y == ONE_2DOT14 {
            v.y
        } else {
            dot_fix14(v.x, v.y, axis.x, axis.y)
        }
    }

    fn project(&self, v: Vector) -> i64 {
        Self::project_on(v, self.gs.proj_vector)
    }

    fn dual_project(&self, v: Vector) -> i64 {
        Self::project_on(v, self.gs.dual_vector)
    }

    /// The distance of two points of the font along the dual projection
    /// vector: from the unscaled outline, which is exact, unless a point is
    /// in the twilight zone, which only has scaled ones.
    fn original_distance(&self, gep_a: u8, a: usize, gep_b: u8, b: usize, twilight: bool) -> i64 {
        if twilight {
            self.dual_project(sub(self.org(gep_a, a), self.org(gep_b, b)))
        } else {
            let v = sub(self.orus(gep_a, a), self.orus(gep_b, b));
            if self.x_scale == self.y_scale {
                mul_fix(self.dual_project(v), self.x_scale)
            } else {
                self.dual_project(Vector::new(mul_fix(v.x, self.x_scale), mul_fix(v.y, self.y_scale)))
            }
        }
    }

    /// Nothing may move any more: backward compatibility after both `IUP`s.
    fn is_done(&self) -> bool {
        self.hinter.backward_compatibility && self.iupx_called && self.iupy_called
    }

    /// `func_move`: moves a point along the freedom vector by a distance
    /// along the projection vector.
    fn move_point(&mut self, gep: u8, point: usize, distance: i64) {
        let (free, proj) = (self.gs.free_vector, self.gs.proj_vector);
        let by = self.move_vector;
        if by == Vector::default() {
            return;
        }
        // Backward compatibility is for movements along x alone, or measured
        // with a part along y; FreeType lets others happen.
        let along = self.moves_along;
        let is_free = proj.y == 0 && along == Along::Both;
        let moves_x = is_free || !self.hinter.backward_compatibility;
        let moves_y = is_free || !self.is_done();
        let zone = self.zone_mut(gep);
        if free.x != 0 && along != Along::Y {
            if moves_x {
                zone.cur[point].x = zone.cur[point].x.wrapping_add(mul_fix(distance, by.x));
            }
            zone.tags[point] |= TOUCH_X;
        }
        if free.y != 0 && along != Along::X {
            if moves_y {
                zone.cur[point].y = zone.cur[point].y.wrapping_add(mul_fix(distance, by.y));
            }
            zone.tags[point] |= TOUCH_Y;
        }
    }

    /// `func_move_orig`: the same for the original position of a point of
    /// the twilight zone.
    fn move_original(&mut self, gep: u8, point: usize, distance: i64) {
        let (by, along) = (self.move_vector, self.moves_along);
        let org = &mut self.zone_mut(gep).org[point];
        if along != Along::Y {
            org.x = org.x.wrapping_add(mul_fix(distance, by.x));
        }
        if along != Along::X {
            org.y = org.y.wrapping_add(mul_fix(distance, by.y));
        }
    }

    /// `Move_Zp2_Point`
    fn move_zp2_point(&mut self, point: usize, dx: i64, dy: i64, touch: bool) {
        self.shift_point(self.gs.gep2, point, dx, dy, touch);
    }

    fn shift_point(&mut self, gep: u8, point: usize, dx: i64, dy: i64, touch: bool) {
        let free = self.gs.free_vector;
        let moves_x = !self.hinter.backward_compatibility;
        let moves_y = !self.is_done();
        let zone = self.zone_mut(gep);
        if free.x != 0 {
            if moves_x {
                zone.cur[point].x = zone.cur[point].x.wrapping_add(dx);
            }
            if touch {
                zone.tags[point] |= TOUCH_X;
            }
        }
        if free.y != 0 {
            if moves_y {
                zone.cur[point].y = zone.cur[point].y.wrapping_add(dy);
            }
            if touch {
                zone.tags[point] |= TOUCH_Y;
            }
        }
    }

    // ---- Rounding ----

    /// Whether a glyph with full control over its points is hinting along x,
    /// where there are more samples than pixels: FreeType does not round
    /// there, and takes other distances to be small.
    fn is_fine_along_x(&self) -> bool {
        self.initial_range == CodeRange::Glyph
            && !self.hinter.backward_compatibility
            && !self.is_tricky
            && self.gs.free_vector.y == 0
            && self.gs.proj_vector.y == 0
    }

    fn control_value_cutin(&self) -> i64 {
        if self.is_fine_along_x() { self.gs.control_value_cutin >> 4 } else { self.gs.control_value_cutin }
    }

    /// `func_round`. FreeType's engine compensation is always 0.
    fn round(&self, distance: i64) -> i64 {
        if self.is_fine_along_x() {
            return distance;
        }
        // Rounds away from the sign's side only: the sign stays.
        let symmetric = |least: i64, round: &dyn Fn(i64) -> i64| {
            if distance >= 0 {
                let value = round(distance);
                if value < 0 { least } else { value }
            } else {
                let value = round(distance.wrapping_neg()).wrapping_neg();
                if value > 0 { -least } else { value }
            }
        };
        let (period, phase, threshold) = (self.hinter.period, self.hinter.phase, self.hinter.threshold);
        match self.gs.round_state {
            RoundState::Off => distance,
            RoundState::ToGrid => symmetric(0, &pix_round),
            RoundState::ToHalfGrid => symmetric(32, &|d| pix_floor(d).wrapping_add(32)),
            RoundState::DownToGrid => symmetric(0, &pix_floor),
            RoundState::UpToGrid => symmetric(0, &pix_ceil),
            RoundState::ToDoubleGrid => symmetric(0, &|d| d.wrapping_add(16) & !31),
            RoundState::Super => {
                symmetric(phase, &|d| (d.wrapping_add(threshold - phase) & -period).wrapping_add(phase))
            }
            RoundState::Super45 => symmetric(phase, &|d| {
                (d.wrapping_add(threshold - phase).checked_div(period).unwrap_or(0) * period).wrapping_add(phase)
            }),
        }
    }

    /// `SetSuperRound`
    fn set_super_round(&mut self, grid_period: i64, selector: i64) {
        let mut period = match selector & 0xC0 {
            0x00 => grid_period / 2,
            0x80 => grid_period * 2,
            _ => grid_period,
        };
        let mut phase = match selector & 0x30 {
            0x00 => 0,
            0x10 => period / 4,
            0x20 => period / 2,
            _ => period * 3 / 4,
        };
        let mut threshold = if selector & 0x0F == 0 { period - 1 } else { ((selector & 0x0F) - 4) * period / 8 };
        // From 2.14 to 26.6.
        period >>= 8;
        phase >>= 8;
        threshold >>= 8;
        self.hinter.period = period;
        self.hinter.phase = phase;
        self.hinter.threshold = threshold;
    }

    // ---- Control values ----

    fn is_stretched(&self) -> bool {
        self.hinter.metrics.x_ppem != self.hinter.metrics.y_ppem
    }

    /// `Current_Ratio`
    fn current_ratio(&mut self) -> i64 {
        if let Some(ratio) = self.ratio {
            return ratio;
        }
        let proj = self.gs.proj_vector;
        let ratio = if proj.y == 0 {
            self.hinter.x_ratio
        } else if proj.x == 0 {
            self.hinter.y_ratio
        } else {
            hypot(mul_fix14(self.hinter.x_ratio, proj.x), mul_fix14(self.hinter.y_ratio, proj.y))
        };
        self.ratio = Some(ratio);
        ratio
    }

    fn current_ppem(&mut self) -> i64 {
        if self.is_stretched() {
            let ratio = self.current_ratio();
            mul_fix(self.hinter.ppem, ratio)
        } else {
            self.hinter.ppem
        }
    }

    fn read_cvt(&mut self, index: usize) -> i64 {
        let value = self.hinter.cvt[index];
        if self.is_stretched() { mul_fix(value, self.current_ratio()) } else { value }
    }

    /// `Modify_CVT_Check`: a glyph program changes a copy.
    fn cvt_mut(&mut self) -> &mut [i64] {
        if self.initial_range == CodeRange::Glyph && self.hinter.size_cvt.is_none() {
            self.hinter.size_cvt = Some(self.hinter.cvt.clone());
        }
        &mut self.hinter.cvt
    }

    /// What a distance along the projection vector is as a control value.
    fn cvt_from(&mut self, value: i64) -> i64 {
        if self.is_stretched() { div_fix(value, self.current_ratio()) } else { value }
    }

    /// The index `value` in a table with `len` entries.
    fn table_index(value: i64, len: usize) -> Option<usize> {
        usize::try_from(value).ok().filter(|&index| index < len)
    }

    // ---- Functions ----

    /// Enters a function.
    fn call(&mut self, def: DefRecord, count: i64) -> Result {
        if self.call_stack.len() >= CALL_STACK_SIZE {
            return Err(HintError);
        }
        self.call_stack.push(CallRecord { caller_range: self.range, caller_ip: self.ip + 1, count, def });
        self.goto(def.range, def.start)?;
        self.step_ins = false;
        Ok(())
    }

    fn find_function(&self, number: i64) -> Result<DefRecord> {
        let hinter = &self.hinter;
        if number < 0 || number > hinter.max_function {
            return Err(HintError);
        }
        // Mostly functions are defined in order.
        if let Some(def) = hinter.function_defs.get(number as usize)
            && def.opc == number
        {
            return Ok(*def);
        }
        hinter.function_defs.iter().find(|def| def.opc == number).copied().ok_or(HintError)
    }

    /// `FDEF` and `IDEF`: notes where the definition is and skips it.
    fn define(&mut self, is_function: bool) -> Result {
        // Only the font's own programs can define something.
        if self.initial_range == CodeRange::Glyph {
            return Err(HintError);
        }
        let opc = self.arg(0);
        let (limit, greatest) = (self.max_definitions(is_function), if is_function { 0xFFFF } else { 0xFF });
        let defs = if is_function { &self.hinter.function_defs } else { &self.hinter.instruction_defs };
        // A new definition takes the place of an old one.
        let index = defs.iter().position(|def| def.opc == opc).unwrap_or(defs.len());
        if index >= limit || !(0..=greatest).contains(&opc) {
            return Err(HintError);
        }
        let mut record = DefRecord { range: self.range, opc, start: self.ip + 1, end: 0 };
        loop {
            self.skip_code()?;
            match self.opcode {
                OP_FDEF | OP_IDEF => return Err(HintError),
                OP_ENDF => break,
                _ => {}
            }
        }
        record.end = self.ip;
        if is_function {
            self.hinter.max_function = self.hinter.max_function.max(opc);
        }
        let defs = if is_function { &mut self.hinter.function_defs } else { &mut self.hinter.instruction_defs };
        match defs.get_mut(index) {
            Some(def) => *def = record,
            None => defs.push(record),
        }
        Ok(())
    }

    fn max_definitions(&self, is_function: bool) -> usize {
        if is_function { self.hinter.max_function_defs } else { self.hinter.max_instruction_defs }
    }

    /// `JMPR`
    fn jump(&mut self, offset: i64) -> Result {
        if offset == 0 && self.args == 0 {
            return Err(HintError);
        }
        let ip = usize::try_from((self.ip as i64).wrapping_add(offset)).map_err(|_| HintError)?;
        if self.call_stack.last().is_some_and(|call| ip > call.def.end) {
            return Err(HintError);
        }
        self.ip = ip;
        self.step_ins = false;
        if offset < 0 {
            self.neg_jump_counter += 1;
            if self.neg_jump_counter > self.loopcall_counter_max {
                return Err(HintError);
            }
        }
        Ok(())
    }

    /// Skips the branch of an `IF` that is not taken.
    fn skip_branch(&mut self, stops_at_else: bool) -> Result {
        let mut depth = 1;
        while depth != 0 {
            self.skip_code()?;
            match self.opcode {
                OP_IF => depth += 1,
                OP_ELSE if stops_at_else && depth == 1 => break,
                OP_EIF => depth -= 1,
                _ => {}
            }
        }
        Ok(())
    }

    // ---- The instructions one by one ----

    fn execute(&mut self) -> Result {
        let opcode = self.opcode;
        match opcode {
            // SVTCA, SPVTCA, SFVTCA
            0x00..=0x05 => {
                let axis = if opcode & 1 != 0 { X_AXIS } else { Vector::new(0, ONE_2DOT14) };
                if opcode < 4 {
                    self.gs.proj_vector = axis;
                    self.gs.dual_vector = axis;
                }
                if opcode & 2 == 0 {
                    self.gs.free_vector = axis;
                }
                self.compute_funcs();
            }
            // SPVTL
            0x06 | 0x07 => {
                if let Some(v) = self.vector_to_line()? {
                    self.gs.proj_vector = v;
                    self.gs.dual_vector = v;
                    self.compute_funcs();
                }
            }
            // SFVTL
            0x08 | 0x09 => {
                if let Some(v) = self.vector_to_line()? {
                    self.gs.free_vector = v;
                    self.compute_funcs();
                }
            }
            // SPVFS, SFVFS
            0x0A | 0x0B => {
                let (x, y) = (self.arg(0) as i16, self.arg(1) as i16);
                let v = normalize(i64::from(x), i64::from(y));
                if opcode == 0x0A {
                    self.gs.proj_vector = v.unwrap_or(self.gs.proj_vector);
                    self.gs.dual_vector = self.gs.proj_vector;
                } else {
                    self.gs.free_vector = v.unwrap_or(self.gs.free_vector);
                }
                self.compute_funcs();
            }
            // GPV, GFV
            0x0C | 0x0D => {
                let v = if opcode == 0x0C { self.gs.proj_vector } else { self.gs.free_vector };
                self.set_arg(0, v.x);
                self.set_arg(1, v.y);
            }
            // SFVTPV
            0x0E => {
                self.gs.free_vector = self.gs.proj_vector;
                self.compute_funcs();
            }
            0x0F => self.ins_isect()?,
            // SRP0, SRP1, SRP2
            0x10 => self.gs.rp0 = self.point_arg(0),
            0x11 => self.gs.rp1 = self.point_arg(0),
            0x12 => self.gs.rp2 = self.point_arg(0),
            // SZP0, SZP1, SZP2, SZPS
            0x13..=0x16 => {
                let gep = match self.arg(0) {
                    0 => 0,
                    1 => 1,
                    _ => return self.invalid_reference(),
                };
                if matches!(opcode, 0x13 | 0x16) {
                    self.gs.gep0 = gep;
                }
                if matches!(opcode, 0x14 | 0x16) {
                    self.gs.gep1 = gep;
                }
                if matches!(opcode, 0x15 | 0x16) {
                    self.gs.gep2 = gep;
                }
            }
            // SLOOP
            0x17 => {
                if self.arg(0) < 0 {
                    return Err(HintError);
                }
                self.gs.loop_ = self.arg(0).min(0xFFFF);
            }
            0x18 => self.gs.round_state = RoundState::ToGrid,
            0x19 => self.gs.round_state = RoundState::ToHalfGrid,
            // SMD
            0x1A => self.gs.minimum_distance = self.arg(0),
            OP_ELSE => self.skip_branch(false)?,
            // JMPR
            0x1C => self.jump(self.arg(0))?,
            // SCVTCI, SSWCI, SSW
            0x1D => self.gs.control_value_cutin = self.arg(0),
            0x1E => self.gs.single_width_cutin = self.arg(0),
            0x1F => self.gs.single_width_value = mul_fix(self.arg(0), self.hinter.scale),
            // DUP
            0x20 => self.set_arg(1, self.arg(0)),
            // POP
            0x21 => {}
            // CLEAR
            0x22 => self.new_top = 0,
            // SWAP
            0x23 => {
                let (a, b) = (self.arg(0), self.arg(1));
                self.set_arg(0, b);
                self.set_arg(1, a);
            }
            // DEPTH
            0x24 => self.set_arg(0, self.top as i64),
            // CINDEX
            0x25 => match usize::try_from(self.arg(0)) {
                Ok(index) if index > 0 && index <= self.args => {
                    self.set_arg(0, self.hinter.stack[self.args - index]);
                }
                _ => {
                    self.invalid_reference()?;
                    self.set_arg(0, 0);
                }
            },
            // MINDEX
            0x26 => match usize::try_from(self.arg(0)) {
                Ok(index) if index > 0 && index <= self.args => {
                    self.count_work(index / 8)?;
                    self.hinter.stack[self.args - index..self.args].rotate_left(1);
                }
                _ => self.invalid_reference()?,
            },
            // ALIGNPTS
            0x27 => {
                let (p1, p2) = (self.point_arg(0), self.point_arg(1));
                let (gep0, gep1) = (self.gs.gep0, self.gs.gep1);
                if p1 >= self.n_points(gep1) || p2 >= self.n_points(gep0) {
                    return self.invalid_reference();
                }
                let distance = self.project(sub(self.cur(gep0, p2), self.cur(gep1, p1))) / 2;
                self.move_point(gep1, p1, distance);
                self.move_point(gep0, p2, distance.wrapping_neg());
            }
            // UTP
            0x29 => {
                let point = self.point_arg(0);
                if point >= self.n_points(self.gs.gep0) {
                    return self.invalid_reference();
                }
                let free = self.gs.free_vector;
                let mut mask = 0xFF;
                if free.x != 0 {
                    mask &= !TOUCH_X;
                }
                if free.y != 0 {
                    mask &= !TOUCH_Y;
                }
                self.zone_mut(self.gs.gep0).tags[point] &= mask;
            }
            // LOOPCALL
            0x2A => {
                let def = self.find_function(self.arg(1))?;
                if self.call_stack.len() >= CALL_STACK_SIZE {
                    return Err(HintError);
                }
                let count = self.arg(0);
                if count > 0 {
                    self.call(def, count)?;
                    self.loopcall_counter = self.loopcall_counter.saturating_add(count as u64);
                    if self.loopcall_counter > self.loopcall_counter_max {
                        return Err(HintError);
                    }
                }
            }
            // CALL
            0x2B => {
                let def = self.find_function(self.arg(0))?;
                self.call(def, 1)?;
            }
            OP_FDEF => self.define(true)?,
            OP_ENDF => {
                let call = self.call_stack.last_mut().ok_or(HintError)?;
                call.count -= 1;
                let call = *call;
                self.step_ins = false;
                if call.count > 0 {
                    self.ip = call.def.start;
                } else {
                    self.call_stack.pop();
                    self.goto(call.caller_range, call.caller_ip)?;
                }
            }
            // MDAP
            0x2E | 0x2F => {
                let point = self.point_arg(0);
                let gep0 = self.gs.gep0;
                if point >= self.n_points(gep0) {
                    return self.invalid_reference();
                }
                let distance = if opcode & 1 != 0 {
                    let cur_dist = self.project(self.cur(gep0, point));
                    self.round(cur_dist).wrapping_sub(cur_dist)
                } else {
                    0
                };
                self.move_point(gep0, point, distance);
                self.gs.rp0 = point;
                self.gs.rp1 = point;
            }
            // IUP
            0x30 | 0x31 => self.ins_iup()?,
            0x32 | 0x33 => self.ins_shp()?,
            0x34 | 0x35 => self.ins_shc()?,
            0x36 | 0x37 => self.ins_shz()?,
            0x38 => self.ins_shpix()?,
            0x39 => self.ins_ip()?,
            0x3A | 0x3B => self.ins_msirp()?,
            0x3C => self.ins_alignrp()?,
            0x3D => self.gs.round_state = RoundState::ToDoubleGrid,
            0x3E | 0x3F => self.ins_miap()?,
            OP_NPUSHB => self.push_bytes(2, self.length - 2)?,
            OP_NPUSHW => self.push_words(2, (self.length - 2) / 2)?,
            // WS
            0x42 => {
                let value = self.arg(1);
                match Self::table_index(self.arg(0), self.hinter.storage.len()) {
                    Some(index) => {
                        // A glyph program changes a copy.
                        if self.initial_range == CodeRange::Glyph && self.hinter.size_storage.is_none() {
                            self.hinter.size_storage = Some(self.hinter.storage.clone());
                        }
                        self.hinter.storage[index] = value;
                    }
                    None => self.invalid_reference()?,
                }
            }
            // RS
            0x43 => {
                let value = match Self::table_index(self.arg(0), self.hinter.storage.len()) {
                    Some(index) => self.hinter.storage[index],
                    None => {
                        self.invalid_reference()?;
                        0
                    }
                };
                self.set_arg(0, value);
            }
            // WCVTP, WCVTF
            0x44 | 0x70 => match Self::table_index(self.arg(0), self.hinter.cvt.len()) {
                Some(index) => {
                    let value = self.arg(1);
                    let value =
                        if opcode == 0x44 { self.cvt_from(value) } else { mul_fix(value, self.hinter.scale) };
                    self.cvt_mut()[index] = value;
                }
                None => self.invalid_reference()?,
            },
            // RCVT
            0x45 => {
                let value = match Self::table_index(self.arg(0), self.hinter.cvt.len()) {
                    Some(index) => self.read_cvt(index),
                    None => {
                        self.invalid_reference()?;
                        0
                    }
                };
                self.set_arg(0, value);
            }
            // GC
            0x46 | 0x47 => {
                let gep2 = self.gs.gep2;
                let value = match Self::table_index(self.arg(0), self.n_points(gep2)) {
                    Some(point) if opcode & 1 != 0 => self.dual_project(self.org(gep2, point)),
                    Some(point) => self.project(self.cur(gep2, point)),
                    None => {
                        self.invalid_reference()?;
                        0
                    }
                };
                self.set_arg(0, value);
            }
            // SCFS
            0x48 => {
                let point = self.point_arg(0);
                let gep2 = self.gs.gep2;
                if point >= self.n_points(gep2) {
                    return self.invalid_reference();
                }
                let distance = self.arg(1).wrapping_sub(self.project(self.cur(gep2, point)));
                self.move_point(gep2, point, distance);
                // A point of the twilight zone is where it is put.
                if gep2 == 0 {
                    let twilight = &mut self.hinter.twilight;
                    twilight.org[point] = twilight.cur[point];
                }
            }
            // MD
            0x49 | 0x4A => {
                let (k, l) = (self.point_arg(1), self.point_arg(0));
                let (gep0, gep1) = (self.gs.gep0, self.gs.gep1);
                let distance = if l >= self.n_points(gep0) || k >= self.n_points(gep1) {
                    self.invalid_reference()?;
                    0
                } else if opcode & 1 != 0 {
                    self.project(sub(self.cur(gep0, l), self.cur(gep1, k)))
                } else {
                    self.original_distance(gep0, l, gep1, k, gep0 == 0 || gep1 == 0)
                };
                self.set_arg(0, distance);
            }
            // MPPEM
            0x4B => {
                let ppem = self.current_ppem();
                self.set_arg(0, ppem);
            }
            // MPS: the point size, for 72 dots per inch.
            // MPS. FreeType keeps the last value for a size that the font has
            // embedded bitmaps for; that is not followed.
            0x4C => self.set_arg(0, self.hinter.ppem * 64),
            0x4D => self.gs.auto_flip = true,
            0x4E => self.gs.auto_flip = false,
            // DEBUG
            0x4F => return Err(HintError),
            // LT, LTEQ, GT, GTEQ, EQ, NEQ, AND, OR
            0x50..=0x55 | 0x5A | 0x5B => {
                let (a, b) = (self.arg(0), self.arg(1));
                let value = match opcode {
                    0x50 => a < b,
                    0x51 => a <= b,
                    0x52 => a > b,
                    0x53 => a >= b,
                    0x54 => a == b,
                    0x55 => a != b,
                    0x5A => a != 0 && b != 0,
                    _ => a != 0 || b != 0,
                };
                self.set_arg(0, i64::from(value));
            }
            // ODD, EVEN
            0x56 | 0x57 => {
                let is_odd = self.round(self.arg(0)) & 64 != 0;
                self.set_arg(0, i64::from(is_odd == (opcode == 0x56)));
            }
            OP_IF => {
                if self.arg(0) == 0 {
                    self.skip_branch(true)?;
                }
            }
            OP_EIF => {}
            // NOT
            0x5C => self.set_arg(0, i64::from(self.arg(0) == 0)),
            0x5D | 0x71 | 0x72 => self.ins_deltap()?,
            // SDB, SDS
            0x5E => self.gs.delta_base = i64::from(self.arg(0) as u16),
            0x5F => match self.arg(0) {
                shift @ 0..=6 => self.gs.delta_shift = shift as u32,
                _ => return Err(HintError),
            },
            // ADD, SUB, DIV, MUL
            0x60 => self.set_arg(0, self.arg(0).wrapping_add(self.arg(1))),
            0x61 => self.set_arg(0, self.arg(0).wrapping_sub(self.arg(1))),
            0x62 => {
                if self.arg(1) == 0 {
                    return Err(HintError);
                }
                self.set_arg(0, mul_div_no_round(self.arg(0), 64, self.arg(1)));
            }
            0x63 => self.set_arg(0, mul_div(self.arg(0), self.arg(1), 64)),
            // ABS, NEG, FLOOR, CEILING
            0x64 => self.set_arg(0, self.arg(0).wrapping_abs()),
            0x65 => self.set_arg(0, self.arg(0).wrapping_neg()),
            0x66 => self.set_arg(0, pix_floor(self.arg(0))),
            0x67 => self.set_arg(0, pix_ceil(self.arg(0))),
            // ROUND
            0x68..=0x6B => self.set_arg(0, self.round(self.arg(0))),
            // NROUND: only the engine compensation, which is 0.
            0x6C..=0x6F => {}
            0x73..=0x75 => self.ins_deltac()?,
            // SROUND, S45ROUND
            0x76 => {
                self.set_super_round(0x4000, self.arg(0));
                self.gs.round_state = RoundState::Super;
            }
            0x77 => {
                self.set_super_round(0x2D41, self.arg(0));
                self.gs.round_state = RoundState::Super45;
            }
            // JROT, JROF
            0x78 | 0x79 => {
                if (self.arg(1) != 0) == (opcode == 0x78) {
                    self.jump(self.arg(0))?;
                }
            }
            0x7A => self.gs.round_state = RoundState::Off,
            0x7C => self.gs.round_state = RoundState::UpToGrid,
            0x7D => self.gs.round_state = RoundState::DownToGrid,
            // SANGW, AA: nothing any more.
            0x7E | 0x7F => {}
            0x80 => self.ins_flippt()?,
            // FLIPRGON, FLIPRGOFF
            0x81 | 0x82 => {
                if self.is_done() {
                    return Ok(());
                }
                let (last, first) = (self.point_arg(1), self.point_arg(0));
                let n_points = self.pts.cur.len();
                if last >= n_points || first >= n_points {
                    return self.invalid_reference();
                }
                if first <= last {
                    self.count_work(last - first)?;
                    for tag in &mut self.pts.tags[first..=last] {
                        if opcode == 0x81 {
                            *tag |= TAG_ON;
                        } else {
                            *tag &= !TAG_ON;
                        }
                    }
                }
            }
            // SCANCTRL. The glyph never counts as rotated or stretched.
            0x85 => {
                let flags = self.arg(0);
                let threshold = flags & 0xFF;
                match threshold {
                    0xFF => self.gs.scan_control = true,
                    0 => self.gs.scan_control = false,
                    _ => {
                        if flags & 0x100 != 0 && self.hinter.ppem <= threshold {
                            self.gs.scan_control = true;
                        }
                        if flags & 0x800 != 0 && self.hinter.ppem > threshold {
                            self.gs.scan_control = false;
                        }
                    }
                }
            }
            // SDPVTL
            0x86 | 0x87 => {
                let (p1, p2) = (self.point_arg(1), self.point_arg(0));
                let (gep1, gep2) = (self.gs.gep1, self.gs.gep2);
                if p2 >= self.n_points(gep1) || p1 >= self.n_points(gep2) {
                    return self.invalid_reference();
                }
                let mut turns = opcode & 1 != 0;
                let v = Self::line_direction(sub(self.org(gep1, p2), self.org(gep2, p1)), &mut turns);
                self.gs.dual_vector = v.unwrap_or(self.gs.dual_vector);
                let v = Self::line_direction(sub(self.cur(gep1, p2), self.cur(gep2, p1)), &mut turns);
                self.gs.proj_vector = v.unwrap_or(self.gs.proj_vector);
                self.compute_funcs();
            }
            // GETINFO
            0x88 => {
                let selector = self.arg(0);
                let mut info = 0;
                if selector & 1 != 0 {
                    info = INTERPRETER_VERSION;
                }
                // Hinting for subpixels, with subpixel positions,
                // symmetrical smoothing and gray pixels. The glyph is never
                // said to be rotated or stretched.
                for (asked, answer, is_so) in
                    [(6, 13, true), (10, 17, true), (11, 18, self.is_smooth_along_y), (12, 19, true)]
                {
                    if is_so && selector & (1 << asked) != 0 {
                        info |= 1 << answer;
                    }
                }
                self.set_arg(0, info);
            }
            OP_IDEF => self.define(false)?,
            // ROLL
            0x8A => {
                let (a, b, c) = (self.arg(2), self.arg(1), self.arg(0));
                self.set_arg(2, c);
                self.set_arg(1, a);
                self.set_arg(0, b);
            }
            // MAX, MIN
            0x8B => self.set_arg(0, self.arg(0).max(self.arg(1))),
            0x8C => self.set_arg(0, self.arg(0).min(self.arg(1))),
            // SCANTYPE
            0x8D => {
                if self.arg(0) >= 0 {
                    self.gs.scan_type = self.arg(0) & 0xFFFF;
                }
            }
            0x8E => self.ins_instctrl()?,
            0xB0..=0xB7 => self.push_bytes(1, self.length - 1)?,
            0xB8..=0xBF => self.push_words(1, (self.length - 1) / 2)?,
            0xC0..=0xDF => self.ins_mdrp()?,
            0xE0..=0xFF => self.ins_mirp()?,
            // Not an instruction, unless the font has defined it.
            _ => {
                let opc = i64::from(opcode);
                let def = self.hinter.instruction_defs.iter().find(|def| def.opc == opc);
                let def = *def.ok_or(HintError)?;
                self.call(def, 1)?;
            }
        }
        Ok(())
    }

    /// Pushes `count` bytes of the instruction, from byte `offset` of it.
    fn push_bytes(&mut self, offset: usize, count: usize) -> Result {
        let code = self.code[self.range as usize];
        let data = &code[self.ip + offset..self.ip + offset + count];
        let target = self.hinter.stack.get_mut(self.args..self.args + count).ok_or(HintError)?;
        for (value, &byte) in target.iter_mut().zip(data) {
            *value = i64::from(byte);
        }
        self.new_top = self.args + count;
        Ok(())
    }

    /// The same for signed 16-bit numbers.
    fn push_words(&mut self, offset: usize, count: usize) -> Result {
        let code = self.code[self.range as usize];
        let data = &code[self.ip + offset..self.ip + offset + 2 * count];
        let target = self.hinter.stack.get_mut(self.args..self.args + count).ok_or(HintError)?;
        for (value, bytes) in target.iter_mut().zip(data.as_chunks::<2>().0) {
            *value = i64::from(i16::from_be_bytes([bytes[0], bytes[1]]));
        }
        self.new_top = self.args + count;
        Ok(())
    }

    /// The direction from one point to another, or, if `turns`, a quarter
    /// turn against the clock from it. Points in the same place have the
    /// direction of the x axis, and nothing turns after them.
    fn line_direction(v: Vector, turns: &mut bool) -> Option<Vector> {
        if v == Vector::default() {
            *turns = false;
            return Some(X_AXIS);
        }
        if *turns { normalize(v.y.wrapping_neg(), v.x) } else { normalize(v.x, v.y) }
    }

    /// `Ins_SxVTL`
    fn vector_to_line(&mut self) -> Result<Option<Vector>> {
        let (p1, p2) = (self.point_arg(1), self.point_arg(0));
        let (gep1, gep2) = (self.gs.gep1, self.gs.gep2);
        if p1 >= self.n_points(gep2) || p2 >= self.n_points(gep1) {
            self.invalid_reference()?;
            return Ok(None);
        }
        let v = sub(self.cur(gep1, p2), self.cur(gep2, p1));
        Ok(Self::line_direction(v, &mut (self.opcode & 1 != 0)))
    }

    /// `ISECT`: puts a point where two lines meet.
    fn ins_isect(&mut self) -> Result {
        let point = self.point_arg(0);
        let (a0, a1) = (self.point_arg(1), self.point_arg(2));
        let (b0, b1) = (self.point_arg(3), self.point_arg(4));
        let (gep0, gep1, gep2) = (self.gs.gep0, self.gs.gep1, self.gs.gep2);
        if b0.max(b1) >= self.n_points(gep0)
            || a0.max(a1) >= self.n_points(gep1)
            || point >= self.n_points(gep2)
        {
            return self.invalid_reference();
        }
        let (a0, a1) = (self.cur(gep1, a0), self.cur(gep1, a1));
        let (b0, b1) = (self.cur(gep0, b0), self.cur(gep0, b1));
        let (da, db, d) = (sub(a1, a0), sub(b1, b0), sub(b0, a0));
        let product = |a: i64, b: i64| mul_div(a, b, 0x40);
        let discriminant = product(da.x, db.y.wrapping_neg()).wrapping_add(product(da.y, db.x));
        let dot_product = product(da.x, db.x).wrapping_add(product(da.y, db.y));

        // Lines that differ by less than about 3 degrees count as parallel.
        let result = if discriminant.wrapping_abs().wrapping_mul(19) > dot_product.wrapping_abs() {
            let val = product(d.x, db.y.wrapping_neg()).wrapping_add(product(d.y, db.x));
            Vector::new(
                a0.x.wrapping_add(mul_div(val, da.x, discriminant)),
                a0.y.wrapping_add(mul_div(val, da.y, discriminant)),
            )
        } else {
            // The middle of all.
            let middle = |a0: i64, a1: i64, b0: i64, b1: i64| {
                a0.wrapping_add(a1).wrapping_add(b0.wrapping_add(b1)) / 4
            };
            Vector::new(middle(a0.x, a1.x, b0.x, b1.x), middle(a0.y, a1.y, b0.y, b1.y))
        };
        let zone = self.zone_mut(gep2);
        zone.cur[point] = result;
        zone.tags[point] |= TOUCH_BOTH;
        Ok(())
    }

    /// Does `each` for as many points of the stack as `SLOOP` said. False if
    /// the stack has fewer. `extra` arguments are above the points.
    fn for_each_point(&mut self, extra: usize, gep: u8, mut each: impl FnMut(&mut Self, usize)) -> Result {
        let count = self.gs.loop_ as usize;
        if self.top < count + extra {
            self.invalid_reference()?;
        } else {
            self.count_work(count)?;
            let n_points = self.n_points(gep);
            for _ in 0..count {
                let point = usize::from(self.pop_more() as u16);
                if point < n_points {
                    each(self, point);
                } else {
                    self.invalid_reference()?;
                }
            }
        }
        self.gs.loop_ = 1;
        self.new_top = self.args;
        Ok(())
    }

    /// `FLIPPT`
    /// Leaves the points `SLOOP` has asked for where they are, but takes
    /// them from the stack if it has as many.
    fn skip_points(&mut self) -> Result {
        self.invalid_reference()?;
        self.args = self.args.checked_sub(self.gs.loop_ as usize).unwrap_or(self.args);
        self.gs.loop_ = 1;
        self.new_top = self.args;
        Ok(())
    }

    fn ins_flippt(&mut self) -> Result {
        if self.is_done() {
            if (self.top as i64) < self.gs.loop_ {
                self.invalid_reference()?;
            }
            // Only takes the points from the stack.
            self.args = self.args.checked_sub(self.gs.loop_ as usize).unwrap_or(self.args);
            self.gs.loop_ = 1;
            self.new_top = self.args;
            return Ok(());
        }
        self.for_each_point(0, 1, |exec, point| exec.pts.tags[point] ^= TAG_ON)
    }

    /// `Compute_Point_Displacement`: how far the reference point of a shift
    /// has moved. `None` if there is no such point.
    fn point_displacement(&self) -> Result<Option<(i64, i64, u8, usize)>> {
        let (gep, point) =
            if self.opcode & 1 != 0 { (self.gs.gep0, self.gs.rp1) } else { (self.gs.gep1, self.gs.rp2) };
        if point >= self.n_points(gep) {
            self.invalid_reference()?;
            return Ok(None);
        }
        let d = self.project(sub(self.cur(gep, point), self.org(gep, point)));
        Ok(Some((mul_fix(d, self.move_vector.x), mul_fix(d, self.move_vector.y), gep, point)))
    }

    /// `SHP`
    fn ins_shp(&mut self) -> Result {
        let Some((dx, dy, ..)) = self.point_displacement()? else {
            // FreeType keeps the loop count in this case, if the stack has
            // the points.
            let count = self.gs.loop_;
            let has_points = self.top as i64 >= count;
            self.skip_points()?;
            if has_points {
                self.gs.loop_ = count;
            }
            return Ok(());
        };
        self.for_each_point(0, self.gs.gep2, |exec, point| exec.move_zp2_point(point, dx, dy, true))
    }

    /// Moves a run of points of zone 2, but not the reference point.
    fn shift_points(&mut self, gep2: u8, points: std::ops::Range<usize>, touch: bool) -> Result {
        let Some((dx, dy, gep, reference)) = self.point_displacement()? else {
            return Ok(());
        };
        let points = points.start..points.end.min(self.n_points(gep2));
        self.count_work(points.len())?;
        for point in points {
            if gep != gep2 || point != reference {
                self.shift_point(gep2, point, dx, dy, touch);
            }
        }
        Ok(())
    }

    /// `SHC`
    fn ins_shc(&mut self) -> Result {
        let contour = usize::from(self.arg(0) as u16);
        let gep2 = self.gs.gep2;
        // The twilight zone has no contours; all its points count as one.
        let bounds = if gep2 == 0 { 1 } else { self.pts.contours.len() };
        if contour >= bounds {
            return self.invalid_reference();
        }
        let start = if contour == 0 { 0 } else { self.pts.contours[contour - 1] + 1 };
        let limit = if gep2 == 0 { self.n_points(0) } else { self.pts.contours[contour] + 1 };
        self.shift_points(gep2, start..limit, true)
    }

    /// `SHZ`: moves the points of the zone it names, wherever `SZP2` points,
    /// but no phantom points. Does not touch the points.
    fn ins_shz(&mut self) -> Result {
        let zone = match self.arg(0) {
            0 => 0,
            1 => 1,
            _ => return self.invalid_reference(),
        };
        let limit = if zone == 0 { self.n_points(0) } else { self.pts.contours.last().map_or(0, |last| last + 1) };
        self.shift_points(zone, 0..limit, false)
    }

    /// Whether a `SHPIX` or `DELTAP` may move a point in backward
    /// compatibility mode: before both `IUP`s, if the point has been moved
    /// along y already, or in a composite glyph along y.
    fn may_adjust(&self, gep: u8, point: usize) -> bool {
        !(self.iupx_called && self.iupy_called)
            && ((self.is_composite && self.gs.free_vector.y != 0) || self.zone(gep).tags[point] & TOUCH_Y != 0)
    }

    /// `SHPIX`
    fn ins_shpix(&mut self) -> Result {
        let gs = &self.gs;
        let in_twilight = gs.gep0 == 0 || gs.gep1 == 0 || gs.gep2 == 0;
        let amount = self.arg(0);
        let (dx, dy) = (mul_fix14(amount, gs.free_vector.x), mul_fix14(amount, gs.free_vector.y));
        let gep2 = gs.gep2;
        self.for_each_point(1, gep2, |exec, point| {
            if exec.hinter.backward_compatibility {
                if in_twilight || exec.may_adjust(gep2, point) {
                    exec.move_zp2_point(point, 0, dy, true);
                }
            } else {
                exec.move_zp2_point(point, dx, dy, true);
            }
        })
    }

    /// `MSIRP`
    fn ins_msirp(&mut self) -> Result {
        let (point, amount) = (self.point_arg(0), self.arg(1));
        let (gep0, gep1, rp0) = (self.gs.gep0, self.gs.gep1, self.gs.rp0);
        if point >= self.n_points(gep1) || rp0 >= self.n_points(gep0) {
            return self.invalid_reference();
        }
        // A point of the twilight zone is made from the reference point.
        if gep1 == 0 {
            self.hinter.twilight.org[point] = self.org(gep0, rp0);
            self.move_original(gep1, point, amount);
            self.hinter.twilight.cur[point] = self.hinter.twilight.org[point];
        }
        let distance = self.project(sub(self.cur(gep1, point), self.cur(gep0, rp0)));
        self.move_point(gep1, point, amount.wrapping_sub(distance));
        self.gs.rp1 = rp0;
        self.gs.rp2 = point;
        if self.opcode & 1 != 0 {
            self.gs.rp0 = point;
        }
        Ok(())
    }

    /// `ALIGNRP`
    fn ins_alignrp(&mut self) -> Result {
        let (gep0, gep1, rp0) = (self.gs.gep0, self.gs.gep1, self.gs.rp0);
        if rp0 >= self.n_points(gep0) {
            return self.skip_points();
        }
        self.for_each_point(0, gep1, |exec, point| {
            let distance = exec.project(sub(exec.cur(gep1, point), exec.cur(gep0, rp0)));
            exec.move_point(gep1, point, distance.wrapping_neg());
        })
    }

    /// `MIAP`
    fn ins_miap(&mut self) -> Result {
        let point = self.point_arg(0);
        let gep0 = self.gs.gep0;
        let cvt_entry = Self::table_index(self.arg(1), self.hinter.cvt.len());
        if let Some(cvt_entry) = cvt_entry.filter(|_| point < self.n_points(gep0)) {
            let mut distance = self.read_cvt(cvt_entry);
            if gep0 == 0 {
                let free = self.gs.free_vector;
                let position = Vector::new(mul_fix14(distance, free.x), mul_fix14(distance, free.y));
                self.hinter.twilight.org[point] = position;
                self.hinter.twilight.cur[point] = position;
            }
            let org_dist = self.project(self.cur(gep0, point));
            if self.opcode & 1 != 0 {
                if distance.wrapping_sub(org_dist).wrapping_abs() > self.control_value_cutin() {
                    distance = org_dist;
                }
                distance = self.round(distance);
            }
            self.move_point(gep0, point, distance.wrapping_sub(org_dist));
        } else {
            self.invalid_reference()?;
        }
        self.gs.rp0 = point;
        self.gs.rp1 = point;
        Ok(())
    }

    /// Keeps a distance from getting smaller than the minimum distance.
    fn keep_minimum(&self, distance: i64, org_dist: i64) -> i64 {
        let minimum = if self.is_fine_along_x() { self.gs.minimum_distance >> 1 } else { self.gs.minimum_distance };
        if org_dist >= 0 { distance.max(minimum) } else { distance.min(minimum.wrapping_neg()) }
    }

    /// `MDRP`
    fn ins_mdrp(&mut self) -> Result {
        let point = self.point_arg(0);
        let (gep0, gep1, rp0) = (self.gs.gep0, self.gs.gep1, self.gs.rp0);
        if point < self.n_points(gep1) && rp0 < self.n_points(gep0) {
            let mut org_dist = self.original_distance(gep1, point, gep0, rp0, gep0 == 0 || gep1 == 0);
            let (width, cutin) = (self.gs.single_width_value, self.gs.single_width_cutin);
            if cutin > 0 && org_dist < width.wrapping_add(cutin) && org_dist > width.wrapping_sub(cutin) {
                org_dist = if org_dist >= 0 { width } else { width.wrapping_neg() };
            }
            let mut distance = if self.opcode & 4 != 0 { self.round(org_dist) } else { org_dist };
            if self.opcode & 8 != 0 {
                distance = self.keep_minimum(distance, org_dist);
            }
            let cur_dist = self.project(sub(self.cur(gep1, point), self.cur(gep0, rp0)));
            self.move_point(gep1, point, distance.wrapping_sub(cur_dist));
        } else {
            self.invalid_reference()?;
        }
        self.gs.rp1 = rp0;
        self.gs.rp2 = point;
        if self.opcode & 16 != 0 {
            self.gs.rp0 = point;
        }
        Ok(())
    }

    /// `MIRP`
    fn ins_mirp(&mut self) -> Result {
        let point = self.point_arg(0);
        let (gep0, gep1, rp0) = (self.gs.gep0, self.gs.gep1, self.gs.rp0);
        // Control value -1 is 0.
        let cvt_entry = Self::table_index(self.arg(1).wrapping_add(1), self.hinter.cvt.len() + 1);
        if let Some(cvt_entry) = cvt_entry.filter(|_| point < self.n_points(gep1) && rp0 < self.n_points(gep0)) {
            let mut cvt_dist = if cvt_entry == 0 { 0 } else { self.read_cvt(cvt_entry - 1) };
            let width = self.gs.single_width_value;
            if cvt_dist.wrapping_sub(width).wrapping_abs() < self.gs.single_width_cutin {
                cvt_dist = if cvt_dist >= 0 { width } else { width.wrapping_neg() };
            }
            // A point of the twilight zone is made from the reference point.
            if gep1 == 0 {
                let free = self.gs.free_vector;
                let from = self.org(gep0, rp0);
                let position = Vector::new(
                    from.x.wrapping_add(mul_fix14(cvt_dist, free.x)),
                    from.y.wrapping_add(mul_fix14(cvt_dist, free.y)),
                );
                self.hinter.twilight.org[point] = position;
                self.hinter.twilight.cur[point] = position;
            }
            let org_dist = self.dual_project(sub(self.org(gep1, point), self.org(gep0, rp0)));
            let cur_dist = self.project(sub(self.cur(gep1, point), self.cur(gep0, rp0)));
            if self.gs.auto_flip && (org_dist ^ cvt_dist) < 0 {
                cvt_dist = cvt_dist.wrapping_neg();
            }
            let mut distance = cvt_dist;
            if self.opcode & 4 != 0 {
                // The cut-in only counts for points of the same zone.
                if gep0 == gep1
                    && cvt_dist.wrapping_sub(org_dist).wrapping_abs() > self.control_value_cutin()
                {
                    distance = org_dist;
                }
                distance = self.round(distance);
            }
            if self.opcode & 8 != 0 {
                distance = self.keep_minimum(distance, org_dist);
            }
            self.move_point(gep1, point, distance.wrapping_sub(cur_dist));
        } else {
            self.invalid_reference()?;
        }
        self.gs.rp1 = rp0;
        if self.opcode & 16 != 0 {
            self.gs.rp0 = point;
        }
        self.gs.rp2 = point;
        Ok(())
    }

    /// `IP`: keeps points between the two reference points in proportion.
    fn ins_ip(&mut self) -> Result {
        let gs = self.gs;
        let twilight = gs.gep0 == 0 || gs.gep1 == 0 || gs.gep2 == 0;
        if (self.top as i64) < gs.loop_ || gs.rp1 >= self.n_points(gs.gep0) {
            return self.skip_points();
        }
        // Distances in font units are enough here, if the scale is the same
        // both ways.
        let is_scaled = twilight || self.x_scale != self.y_scale;
        let original = |exec: &Self, gep: u8, point: usize| {
            if is_scaled {
                exec.original_distance(gep, point, gs.gep0, gs.rp1, twilight)
            } else {
                exec.dual_project(sub(exec.orus(gep, point), exec.orus(gs.gep0, gs.rp1)))
            }
        };
        let cur_base = self.cur(gs.gep0, gs.rp1);
        let (mut old_range, mut cur_range) = (0, 0);
        // There are fonts that name a second point they do not have.
        if gs.rp2 < self.n_points(gs.gep1) {
            old_range = original(self, gs.gep1, gs.rp2);
            cur_range = self.project(sub(self.cur(gs.gep1, gs.rp2), cur_base));
        }
        self.for_each_point(0, gs.gep2, |exec, point| {
            let org_dist = original(exec, gs.gep2, point);
            let cur_dist = exec.project(sub(exec.cur(gs.gep2, point), cur_base));
            let new_dist = if org_dist == 0 {
                0
            } else if old_range != 0 {
                mul_div(org_dist, cur_range, old_range)
            } else {
                // FreeType adds the distance as it is, in font units too.
                org_dist
            };
            exec.move_point(gs.gep2, point, new_dist.wrapping_sub(cur_dist));
        })
    }

    /// `IUP`: moves the points that were not touched along with those that
    /// were.
    fn ins_iup(&mut self) -> Result {
        let is_x = self.opcode & 1 != 0;
        if self.hinter.backward_compatibility {
            if self.is_done() {
                return Ok(());
            }
            if is_x {
                self.iupx_called = true;
            } else {
                self.iupy_called = true;
            }
        }
        self.count_work(self.pts.cur.len())?;
        let mask = if is_x { TOUCH_X } else { TOUCH_Y };
        let n_points = self.pts.cur.len();
        let mut iup = Iup { zone: self.pts, is_x };
        let mut point = 0;
        for contour in 0..iup.zone.contours.len() {
            let end_point = iup.zone.contours[contour].min(n_points.saturating_sub(1));
            let first_point = point;
            let is_touched = |iup: &Iup, point: usize| iup.zone.tags[point] & mask != 0;
            while point <= end_point && !is_touched(&iup, point) {
                point += 1;
            }
            if point > end_point {
                continue;
            }
            let first_touched = point;
            let mut cur_touched = point;
            point += 1;
            while point <= end_point {
                if is_touched(&iup, point) {
                    iup.interpolate(cur_touched + 1..point, cur_touched, point);
                    cur_touched = point;
                }
                point += 1;
            }
            if cur_touched == first_touched {
                iup.shift(first_point..end_point + 1, cur_touched);
            } else {
                iup.interpolate(cur_touched + 1..end_point + 1, cur_touched, first_touched);
                iup.interpolate(first_point..first_touched, cur_touched, first_touched);
            }
        }
        Ok(())
    }

    /// The exceptions of a delta instruction, from the stack: the number of
    /// the point or control value and by how much it moves at this size.
    fn delta_exceptions(&mut self, extra_ppem: i64) -> Result<Vec<(i64, Option<i64>)>> {
        // Read as an unsigned number.
        let count = usize::try_from(self.arg(0)).unwrap_or(usize::MAX);
        // The size, counted from the first one the instruction is for.
        let ppem = self.current_ppem().wrapping_sub(self.gs.delta_base).wrapping_sub(extra_ppem);
        if !(0..16).contains(&ppem) {
            // Not for this size: the points are not even checked.
            self.args -= count.min(self.args / 2) * 2;
            self.new_top = self.args;
            return Ok(Vec::new());
        }
        let count = count.min(self.args / 2);
        let mut exceptions = Vec::with_capacity(count);
        for _ in 0..count {
            let what = self.pop_more();
            let exception = self.pop_more();
            let amount = ((exception & 0xF0) >> 4 == ppem).then(|| {
                let mut steps = (exception & 0xF) - 8;
                if steps >= 0 {
                    steps += 1;
                }
                steps * (1 << (6 - self.gs.delta_shift))
            });
            exceptions.push((what, amount));
        }
        self.count_work(exceptions.len())?;
        self.new_top = self.args;
        Ok(exceptions)
    }

    /// Whether the stack has as many exceptions as a delta instruction says.
    fn has_exceptions(&self) -> bool {
        usize::try_from(self.arg(0)).is_ok_and(|count| count <= self.args / 2)
    }

    /// `DELTAP1`, `DELTAP2`, `DELTAP3`
    fn ins_deltap(&mut self) -> Result {
        let extra_ppem = match self.opcode {
            0x5D => 0,
            0x71 => 16,
            _ => 32,
        };
        let gep0 = self.gs.gep0;
        if !self.has_exceptions() {
            self.invalid_reference()?;
        }
        for (point, amount) in self.delta_exceptions(extra_ppem)? {
            let point = usize::from(point as u16);
            if point >= self.n_points(gep0) {
                self.invalid_reference()?;
            } else if let Some(amount) = amount
                && (!self.hinter.backward_compatibility || self.may_adjust(gep0, point))
            {
                self.move_point(gep0, point, amount);
            }
        }
        Ok(())
    }

    /// `DELTAC1`, `DELTAC2`, `DELTAC3`
    fn ins_deltac(&mut self) -> Result {
        let extra_ppem = i64::from(self.opcode - 0x73) * 16;
        let has_exceptions = self.has_exceptions();
        let had_copy = self.hinter.size_cvt.is_some();
        for (index, amount) in self.delta_exceptions(extra_ppem)? {
            match (Self::table_index(index, self.hinter.cvt.len()), amount) {
                (Some(index), Some(amount)) => {
                    let amount = self.cvt_from(amount);
                    let value = &mut self.cvt_mut()[index];
                    *value = value.wrapping_add(amount);
                }
                (Some(_), None) => {}
                (None, _) => self.invalid_reference()?,
            }
        }
        // FreeType forgets the error when it copies the table for the first
        // change a glyph makes.
        let is_forgotten = !had_copy && self.hinter.size_cvt.is_some();
        if !has_exceptions && !is_forgotten {
            self.invalid_reference()?;
        }
        Ok(())
    }

    /// `INSTCTRL`
    fn ins_instctrl(&mut self) -> Result {
        let (selector, value) = (self.arg(1), self.arg(0));
        if !(1..=3).contains(&selector) {
            return self.invalid_reference();
        }
        let flag = 1i64 << (selector - 1);
        if value != 0 && value != flag {
            return self.invalid_reference();
        }
        if self.initial_range == CodeRange::Cvt {
            self.gs.instruct_control &= !(flag as u8);
            self.gs.instruct_control |= value as u8;
        } else if self.initial_range == CodeRange::Glyph && selector == 3 {
            // A single glyph can ask for full control.
            self.hinter.backward_compatibility = value != 4;
        } else {
            return self.invalid_reference();
        }
        Ok(())
    }
}

/// `IUP_WorkerRec`: `IUP` for one axis.
struct Iup<'a> {
    zone: &'a mut Zone,
    is_x: bool,
}

impl Iup<'_> {
    fn axis(&self, v: Vector) -> i64 {
        if self.is_x { v.x } else { v.y }
    }

    fn set_cur(&mut self, point: usize, value: i64) {
        let cur = &mut self.zone.cur[point];
        if self.is_x {
            cur.x = value;
        } else {
            cur.y = value;
        }
    }

    /// `iup_worker_shift_`: moves the points as `reference` has moved.
    fn shift(&mut self, points: std::ops::Range<usize>, reference: usize) {
        let delta = self.axis(self.zone.cur[reference]).wrapping_sub(self.axis(self.zone.org[reference]));
        if delta != 0 {
            for point in points {
                if point != reference {
                    self.set_cur(point, self.axis(self.zone.cur[point]).wrapping_add(delta));
                }
            }
        }
    }

    /// `iup_worker_interpolate_`: moves points between two that were
    /// touched.
    fn interpolate(&mut self, points: std::ops::Range<usize>, ref1: usize, ref2: usize) {
        if points.is_empty() {
            return;
        }
        let (mut ref1, mut ref2) = (ref1, ref2);
        let mut orus1 = self.axis(self.zone.orus[ref1]);
        let mut orus2 = self.axis(self.zone.orus[ref2]);
        if orus1 > orus2 {
            std::mem::swap(&mut orus1, &mut orus2);
            std::mem::swap(&mut ref1, &mut ref2);
        }
        let (org1, org2) = (self.axis(self.zone.org[ref1]), self.axis(self.zone.org[ref2]));
        let (cur1, cur2) = (self.axis(self.zone.cur[ref1]), self.axis(self.zone.cur[ref2]));
        let (delta1, delta2) = (cur1.wrapping_sub(org1), cur2.wrapping_sub(org2));
        let scale = (cur1 != cur2 && orus1 != orus2)
            .then(|| div_fix(cur2.wrapping_sub(cur1), orus2.wrapping_sub(orus1)));
        for point in points {
            let org = self.axis(self.zone.org[point]);
            let value = if org <= org1 {
                org.wrapping_add(delta1)
            } else if org >= org2 {
                org.wrapping_add(delta2)
            } else if let Some(scale) = scale {
                cur1.wrapping_add(mul_fix(self.axis(self.zone.orus[point]).wrapping_sub(orus1), scale))
            } else {
                cur1
            };
            self.set_cur(point, value);
        }
    }
}
