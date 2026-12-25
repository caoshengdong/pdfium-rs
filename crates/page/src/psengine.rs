// Copyright 2017 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_psengine.cpp, cpdf_psengine.h

//! The PostScript calculator of type 4 functions.
//!
//! A program is a procedure, `{ ... }`, of numbers, operators and nested
//! procedures. The engine has a stack of 100 floats; a push on a full stack
//! is dropped and a pop from an empty one gives 0, so no program fails once
//! it has been parsed. Integers are floats converted with saturation.

use fxcrt::string::string_to_float;
use parser::SimpleParser;

/// `PDF_PSOP`: the operators, `Proc` for a nested procedure and `Const` for
/// a number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PdfPsOp {
    Add,
    Sub,
    Mul,
    Div,
    Idiv,
    Mod,
    Neg,
    Abs,
    Ceiling,
    Floor,
    Round,
    Truncate,
    Sqrt,
    Sin,
    Cos,
    Atan,
    Exp,
    Ln,
    Log,
    Cvi,
    Cvr,
    Eq,
    Ne,
    Gt,
    Ge,
    Lt,
    Le,
    And,
    Or,
    Xor,
    Not,
    Bitshift,
    True,
    False,
    If,
    Ifelse,
    Pop,
    Exch,
    Dup,
    Copy,
    Index,
    Roll,
    Proc,
    Const,
}

/// `kPsOpNames`: the operators by name, in the order of the names.
const PS_OP_NAMES: [(&[u8], PdfPsOp); 42] = [
    (b"abs", PdfPsOp::Abs),
    (b"add", PdfPsOp::Add),
    (b"and", PdfPsOp::And),
    (b"atan", PdfPsOp::Atan),
    (b"bitshift", PdfPsOp::Bitshift),
    (b"ceiling", PdfPsOp::Ceiling),
    (b"copy", PdfPsOp::Copy),
    (b"cos", PdfPsOp::Cos),
    (b"cvi", PdfPsOp::Cvi),
    (b"cvr", PdfPsOp::Cvr),
    (b"div", PdfPsOp::Div),
    (b"dup", PdfPsOp::Dup),
    (b"eq", PdfPsOp::Eq),
    (b"exch", PdfPsOp::Exch),
    (b"exp", PdfPsOp::Exp),
    (b"false", PdfPsOp::False),
    (b"floor", PdfPsOp::Floor),
    (b"ge", PdfPsOp::Ge),
    (b"gt", PdfPsOp::Gt),
    (b"idiv", PdfPsOp::Idiv),
    (b"if", PdfPsOp::If),
    (b"ifelse", PdfPsOp::Ifelse),
    (b"index", PdfPsOp::Index),
    (b"le", PdfPsOp::Le),
    (b"ln", PdfPsOp::Ln),
    (b"log", PdfPsOp::Log),
    (b"lt", PdfPsOp::Lt),
    (b"mod", PdfPsOp::Mod),
    (b"mul", PdfPsOp::Mul),
    (b"ne", PdfPsOp::Ne),
    (b"neg", PdfPsOp::Neg),
    (b"not", PdfPsOp::Not),
    (b"or", PdfPsOp::Or),
    (b"pop", PdfPsOp::Pop),
    (b"roll", PdfPsOp::Roll),
    (b"round", PdfPsOp::Round),
    (b"sin", PdfPsOp::Sin),
    (b"sqrt", PdfPsOp::Sqrt),
    (b"sub", PdfPsOp::Sub),
    (b"true", PdfPsOp::True),
    (b"truncate", PdfPsOp::Truncate),
    (b"xor", PdfPsOp::Xor),
];

/// `FXSYS_PI`
const FXSYS_PI: f32 = std::f32::consts::PI;

/// `RoundHalfUp`: round half up is a nearest integer round with half-way
/// numbers always rounded up. Example: -5.5 rounds to -5.
fn round_half_up(f: f32) -> f32 {
    if f.is_nan() {
        return 0.0;
    }
    if f > f32::MAX - 0.5 {
        return f32::MAX;
    }
    (f + 0.5).floor()
}

/// `CheckedLshOp` of `FX_SAFE_INT32`, for a positive `shift`: defined for a
/// value that is not negative and a result that fits.
fn checked_lsh(x: i32, shift: i32) -> Option<i32> {
    // 31 is `std::numeric_limits<int>::digits`.
    if x >= 0 && (shift as u32) < 31 {
        // Shift as unsigned to avoid undefined behavior.
        let result = ((x as u32) << shift) as i32;
        // If the shift can be reversed, we know it was valid.
        return (result >> shift == x).then_some(result);
    }
    // Handle the legal corner-case of a full-width signed shift of zero.
    (x == 0 && shift == 31).then_some(0)
}

/// `CheckedRshOp` of `FX_SAFE_INT32`, for a `shift` that is not negative.
fn checked_rsh(x: i32, shift: i32) -> Option<i32> {
    // 32 is `kIntegerBitsPlusSign<int>`.
    ((shift as u32) < 32).then(|| x >> shift)
}

/// `CPDF_PSOP`: one element of a procedure.
#[derive(Debug, Clone)]
pub struct PsOp {
    op: PdfPsOp,
    value: f32,
    proc: Option<Box<PsProc>>,
}

impl PsOp {
    /// `CPDF_PSOP()`: a nested procedure, empty until it is parsed.
    pub fn new_proc() -> Self {
        PsOp {
            op: PdfPsOp::Proc,
            value: 0.0,
            proc: Some(Box::default()),
        }
    }

    /// `CPDF_PSOP(PDF_PSOP op)`: an operator, which is neither `Const` nor
    /// `Proc`.
    pub fn new_op(op: PdfPsOp) -> Self {
        debug_assert!(op != PdfPsOp::Const);
        debug_assert!(op != PdfPsOp::Proc);
        PsOp {
            op,
            value: 0.0,
            proc: None,
        }
    }

    /// `CPDF_PSOP(float value)`: a number.
    pub fn new_const(value: f32) -> Self {
        PsOp {
            op: PdfPsOp::Const,
            value,
            proc: None,
        }
    }

    /// `CPDF_PSOP::Parse`: for a procedure, reads it up to its `}`.
    pub fn parse(&mut self, parser: &mut SimpleParser<'_>, depth: i32) -> bool {
        match &mut self.proc {
            Some(proc) => proc.parse(parser, depth),
            None => false,
        }
    }

    /// `CPDF_PSOP::Execute`: for a procedure, runs it.
    pub fn execute(&self, engine: &mut PsEngine) {
        if let Some(proc) = &self.proc {
            proc.execute(engine);
        }
    }

    /// `CPDF_PSOP::GetFloatValue`: the value of a number.
    pub fn get_float_value(&self) -> f32 {
        self.value
    }

    /// `CPDF_PSOP::GetOp`
    pub fn get_op(&self) -> PdfPsOp {
        self.op
    }
}

/// `CPDF_PSProc`: a procedure.
#[derive(Debug, Clone, Default)]
pub struct PsProc {
    operators: Vec<PsOp>,
}

impl PsProc {
    /// `CPDF_PSProc::kMaxDepth`
    const MAX_DEPTH: i32 = 128;

    /// `CPDF_PSProc()`
    pub fn new() -> Self {
        Self::default()
    }

    /// `CPDF_PSProc::Parse`: reads the words after a `{` up to the `}` that
    /// closes it. False when the input ends first or procedures are nested
    /// more than 128 deep.
    pub fn parse(&mut self, parser: &mut SimpleParser<'_>, depth: i32) -> bool {
        if depth > Self::MAX_DEPTH {
            return false;
        }

        loop {
            let word = parser.get_word();
            if word.is_empty() {
                return false;
            }

            if word == b"}" {
                return true;
            }

            if word == b"{" {
                let mut op = PsOp::new_proc();
                let parsed = op.parse(parser, depth + 1);
                self.operators.push(op);
                if !parsed {
                    return false;
                }
                continue;
            }

            self.add_operator(word);
        }
    }

    /// `CPDF_PSProc::Execute`. False when an `if` or `ifelse` does not
    /// follow its procedures; the stack then stays as it was at that point.
    pub fn execute(&self, engine: &mut PsEngine) -> bool {
        for (i, operator) in self.operators.iter().enumerate() {
            let op = operator.get_op();
            if op == PdfPsOp::Proc {
                continue;
            }

            if op == PdfPsOp::Const {
                engine.push(operator.get_float_value());
                continue;
            }

            if op == PdfPsOp::If {
                if i == 0 || self.operators[i - 1].get_op() != PdfPsOp::Proc {
                    return false;
                }

                if engine.pop_int() != 0 {
                    self.operators[i - 1].execute(engine);
                }
            } else if op == PdfPsOp::Ifelse {
                if i < 2
                    || self.operators[i - 1].get_op() != PdfPsOp::Proc
                    || self.operators[i - 2].get_op() != PdfPsOp::Proc
                {
                    return false;
                }
                let offset = if engine.pop_int() != 0 { 2 } else { 1 };
                self.operators[i - offset].execute(engine);
            } else {
                engine.do_operator(op);
            }
        }
        true
    }

    /// `CPDF_PSProc::AddOperatorForTesting`
    pub fn add_operator_for_testing(&mut self, word: &[u8]) {
        self.add_operator(word);
    }

    /// `CPDF_PSProc::last_operator`
    pub fn last_operator(&self) -> Option<&PsOp> {
        self.operators.last()
    }

    /// `CPDF_PSProc::AddOperator`: an operator if `word` is the name of
    /// one, else the number `word` starts with, which is 0 if it is none.
    fn add_operator(&mut self, word: &[u8]) {
        let found = PS_OP_NAMES.binary_search_by(|(name, _)| (*name).cmp(word));
        match found {
            Ok(index) => self.operators.push(PsOp::new_op(PS_OP_NAMES[index].1)),
            Err(_) => self.operators.push(PsOp::new_const(string_to_float(word))),
        }
    }
}

/// `CPDF_PSEngine::kPSEngineStackSize`
const PS_ENGINE_STACK_SIZE: u32 = 100;

/// `CPDF_PSEngine`: a program and the stack it runs on.
#[derive(Debug, Clone)]
pub struct PsEngine {
    stack_count: u32,
    main_proc: PsProc,
    stack: [f32; PS_ENGINE_STACK_SIZE as usize],
}

impl Default for PsEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl PsEngine {
    /// `CPDF_PSEngine()`
    pub fn new() -> Self {
        PsEngine {
            stack_count: 0,
            main_proc: PsProc::new(),
            stack: [0.0; PS_ENGINE_STACK_SIZE as usize],
        }
    }

    /// `CPDF_PSEngine::Parse`: reads a program, which is one procedure.
    pub fn parse(&mut self, input: &[u8]) -> bool {
        let mut parser = SimpleParser::new(input);
        parser.get_word() == b"{" && self.main_proc.parse(&mut parser, 0)
    }

    /// `CPDF_PSEngine::Execute`: runs the program on the stack as it is.
    pub fn execute(&mut self) -> bool {
        // The procedure runs on the engine it belongs to; it is taken out
        // while it does, since nothing it runs can reach it.
        let main_proc = std::mem::take(&mut self.main_proc);
        let result = main_proc.execute(self);
        self.main_proc = main_proc;
        result
    }

    /// `CPDF_PSEngine::Reset`: empties the stack.
    pub fn reset(&mut self) {
        self.stack_count = 0;
    }

    /// `CPDF_PSEngine::Push`. Nothing happens when the stack is full.
    pub fn push(&mut self, v: f32) {
        if self.stack_count < PS_ENGINE_STACK_SIZE {
            self.stack[self.stack_count as usize] = v;
            self.stack_count += 1;
        }
    }

    /// `CPDF_PSEngine::Pop`. 0 when the stack is empty.
    pub fn pop(&mut self) -> f32 {
        if self.stack_count > 0 {
            self.stack_count -= 1;
            self.stack[self.stack_count as usize]
        } else {
            0.0
        }
    }

    /// `CPDF_PSEngine::PopInt`: `pdfium::saturated_cast<int>` of the popped
    /// value, 0 for a NaN.
    pub fn pop_int(&mut self) -> i32 {
        // `as` saturates and turns a NaN into 0, as `saturated_cast` does.
        self.pop() as i32
    }

    /// `CPDF_PSEngine::GetStackSize`
    pub fn get_stack_size(&self) -> u32 {
        self.stack_count
    }

    fn push_int(&mut self, v: i32) {
        self.push(v as f32);
    }

    fn push_bool(&mut self, v: bool) {
        self.push(if v { 1.0 } else { 0.0 });
    }

    /// `CPDF_PSEngine::DoOperator`
    pub fn do_operator(&mut self, op: PdfPsOp) -> bool {
        match op {
            PdfPsOp::Add => {
                let d1 = self.pop();
                let d2 = self.pop();
                self.push(d1 + d2);
            }
            PdfPsOp::Sub => {
                let d2 = self.pop();
                let d1 = self.pop();
                self.push(d1 - d2);
            }
            PdfPsOp::Mul => {
                let d1 = self.pop();
                let d2 = self.pop();
                self.push(d1 * d2);
            }
            PdfPsOp::Div => {
                let d2 = self.pop();
                let d1 = self.pop();
                // `d2 ? d1 / d2 : 0`: a NaN divisor divides.
                self.push(if d2 != 0.0 { d1 / d2 } else { 0.0 });
            }
            PdfPsOp::Idiv => {
                let i2 = self.pop_int();
                let i1 = self.pop_int();
                // `FX_SAFE_INT32`: 0 where the quotient does not fit.
                self.push_int(if i2 != 0 {
                    i1.checked_div(i2).unwrap_or(0)
                } else {
                    0
                });
            }
            PdfPsOp::Mod => {
                let i2 = self.pop_int();
                let i1 = self.pop_int();
                // `CheckedModOp`: the remainder of the least int by -1 is 0.
                self.push_int(if i2 != 0 {
                    i1.checked_rem(i2).unwrap_or(0)
                } else {
                    0
                });
            }
            PdfPsOp::Neg => {
                let d1 = self.pop();
                self.push(-d1);
            }
            PdfPsOp::Abs => {
                let d1 = self.pop();
                self.push(d1.abs());
            }
            PdfPsOp::Ceiling => {
                let d1 = self.pop();
                self.push(d1.ceil());
            }
            PdfPsOp::Floor => {
                let d1 = self.pop();
                self.push(d1.floor());
            }
            PdfPsOp::Round => {
                let d1 = self.pop();
                self.push(round_half_up(d1));
            }
            PdfPsOp::Truncate => {
                let i1 = self.pop_int();
                self.push_int(i1);
            }
            PdfPsOp::Sqrt => {
                let d1 = self.pop();
                self.push(d1.sqrt());
            }
            PdfPsOp::Sin => {
                let d1 = self.pop();
                self.push((d1 * FXSYS_PI / 180.0).sin());
            }
            PdfPsOp::Cos => {
                let d1 = self.pop();
                self.push((d1 * FXSYS_PI / 180.0).cos());
            }
            PdfPsOp::Atan => {
                let d2 = self.pop();
                let d1 = self.pop();
                // `atan2(d1, d2) * 180.0 / FXSYS_PI`: the arc tangent of
                // floats, then doubles.
                let mut d1 = (f64::from(d1.atan2(d2)) * 180.0 / f64::from(FXSYS_PI)) as f32;
                if d1 < 0.0 {
                    d1 += 360.0;
                }
                self.push(d1);
            }
            PdfPsOp::Exp => {
                let d2 = self.pop();
                let d1 = self.pop();
                self.push(d1.powf(d2));
            }
            PdfPsOp::Ln => {
                let d1 = self.pop();
                self.push(d1.ln());
            }
            PdfPsOp::Log => {
                let d1 = self.pop();
                self.push(d1.log10());
            }
            PdfPsOp::Cvi => {
                let i1 = self.pop_int();
                self.push_int(i1);
            }
            PdfPsOp::Cvr => {}
            PdfPsOp::Eq => {
                let d2 = self.pop();
                let d1 = self.pop();
                self.push_bool(d1 == d2);
            }
            PdfPsOp::Ne => {
                let d2 = self.pop();
                let d1 = self.pop();
                self.push_bool(d1 != d2);
            }
            PdfPsOp::Gt => {
                let d2 = self.pop();
                let d1 = self.pop();
                self.push_bool(d1 > d2);
            }
            PdfPsOp::Ge => {
                let d2 = self.pop();
                let d1 = self.pop();
                self.push_bool(d1 >= d2);
            }
            PdfPsOp::Lt => {
                let d2 = self.pop();
                let d1 = self.pop();
                self.push_bool(d1 < d2);
            }
            PdfPsOp::Le => {
                let d2 = self.pop();
                let d1 = self.pop();
                self.push_bool(d1 <= d2);
            }
            PdfPsOp::And => {
                let i1 = self.pop_int();
                let i2 = self.pop_int();
                self.push_int(i1 & i2);
            }
            PdfPsOp::Or => {
                let i1 = self.pop_int();
                let i2 = self.pop_int();
                self.push_int(i1 | i2);
            }
            PdfPsOp::Xor => {
                let i1 = self.pop_int();
                let i2 = self.pop_int();
                self.push_int(i1 ^ i2);
            }
            PdfPsOp::Not => {
                let i1 = self.pop_int();
                self.push_bool(i1 == 0);
            }
            PdfPsOp::Bitshift => {
                let shift = self.pop_int();
                let value = self.pop_int();
                let result = if shift > 0 {
                    checked_lsh(value, shift)
                } else {
                    // Avoids unsafe negation of INT_MIN, for which the
                    // shift is by 0.
                    checked_rsh(value, shift.checked_neg().unwrap_or(0))
                };
                self.push_int(result.unwrap_or(0));
            }
            PdfPsOp::True => self.push(1.0),
            PdfPsOp::False => self.push(0.0),
            PdfPsOp::Pop => {
                self.pop();
            }
            PdfPsOp::Exch => {
                let d2 = self.pop();
                let d1 = self.pop();
                self.push(d2);
                self.push(d1);
            }
            PdfPsOp::Dup => {
                let d1 = self.pop();
                self.push(d1);
                self.push(d1);
            }
            PdfPsOp::Copy => {
                let n = self.pop_int();
                if n < 0
                    || self.stack_count + n as u32 > PS_ENGINE_STACK_SIZE
                    || n > self.stack_count as i32
                {
                    return true;
                }
                let count = self.stack_count as usize;
                let n = n as usize;
                self.stack.copy_within(count - n..count, count);
                self.stack_count += n as u32;
            }
            PdfPsOp::Index => {
                let n = self.pop_int();
                if n < 0 || n >= self.stack_count as i32 {
                    return true;
                }
                self.push(self.stack[(self.stack_count as i32 - n - 1) as usize]);
            }
            PdfPsOp::Roll => {
                let j = self.pop_int();
                let n = self.pop_int();
                if j == 0 || n == 0 || self.stack_count == 0 {
                    return true;
                }
                if n < 0 || n > self.stack_count as i32 {
                    return true;
                }

                let mut j = j % n;
                if j > 0 {
                    j -= n;
                }
                // `std::rotate(begin, begin - j, end)`: `j` is not positive
                // now, and more than `-n`.
                let count = self.stack_count as usize;
                self.stack[count - n as usize..count].rotate_left((-j) as usize);
            }
            // `If`, `Ifelse`, `Proc` and `Const` are for the procedure.
            _ => {}
        }
        true
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fpdfapi/page/cpdf_psengine_unittest.cpp
    // (Copyright 2017 The PDFium Authors), and tests of the limits.

    use super::*;

    /// `EXPECT_FLOAT_EQ`: equal within 4 units in the last place.
    #[track_caller]
    fn assert_float_eq(expected: f32, actual: f32) {
        assert!(
            crate::test_support::float_eq(expected, actual),
            "expected {expected}, got {actual}"
        );
    }

    fn do_operator0(engine: &mut PsEngine, op: PdfPsOp) -> f32 {
        assert_eq!(0, engine.get_stack_size());
        engine.do_operator(op);
        let ret = engine.pop();
        assert_eq!(0, engine.get_stack_size());
        ret
    }

    fn do_operator1(engine: &mut PsEngine, v1: f32, op: PdfPsOp) -> f32 {
        assert_eq!(0, engine.get_stack_size());
        engine.push(v1);
        engine.do_operator(op);
        let ret = engine.pop();
        assert_eq!(0, engine.get_stack_size());
        ret
    }

    fn do_operator2(engine: &mut PsEngine, v1: f32, v2: f32, op: PdfPsOp) -> f32 {
        assert_eq!(0, engine.get_stack_size());
        engine.push(v1);
        engine.push(v2);
        engine.do_operator(op);
        let ret = engine.pop();
        assert_eq!(0, engine.get_stack_size());
        ret
    }

    #[test]
    fn names_are_sorted() {
        assert!(PS_OP_NAMES.windows(2).all(|pair| pair[0].0 < pair[1].0));
    }

    #[test]
    fn add_operator() {
        use PdfPsOp::*;
        let test_data: [(&str, PdfPsOp); 46] = [
            ("add", Add),
            ("sub", Sub),
            ("mul", Mul),
            ("div", Div),
            ("idiv", Idiv),
            ("mod", Mod),
            ("neg", Neg),
            ("abs", Abs),
            ("ceiling", Ceiling),
            ("floor", Floor),
            ("round", Round),
            ("truncate", Truncate),
            ("sqrt", Sqrt),
            ("sin", Sin),
            ("cos", Cos),
            ("atan", Atan),
            ("exp", Exp),
            ("ln", Ln),
            ("log", Log),
            ("cvi", Cvi),
            ("cvr", Cvr),
            ("eq", Eq),
            ("ne", Ne),
            ("gt", Gt),
            ("ge", Ge),
            ("lt", Lt),
            ("le", Le),
            ("and", And),
            ("or", Or),
            ("xor", Xor),
            ("not", Not),
            ("bitshift", Bitshift),
            ("true", True),
            ("false", False),
            ("if", If),
            ("ifelse", Ifelse),
            ("pop", Pop),
            ("exch", Exch),
            ("dup", Dup),
            ("copy", Copy),
            ("index", Index),
            ("roll", Roll),
            ("55", Const),
            ("123.4", Const),
            ("-5", Const),
            ("invalid", Const),
        ];

        let mut proc = PsProc::new();
        for (name, op) in test_data {
            proc.add_operator_for_testing(name.as_bytes());
            let new_psop = proc.last_operator().unwrap();
            let new_op = new_psop.get_op();
            assert_eq!(op, new_op, "{name}");
            if new_op == Const {
                let fv = new_psop.get_float_value();
                match name {
                    "55" => assert_float_eq(55.0, fv),
                    "123.4" => assert_float_eq(123.4, fv),
                    "-5" => assert_float_eq(-5.0, fv),
                    "invalid" => assert_float_eq(0.0, fv),
                    _ => unreachable!(),
                }
            }
        }
    }

    #[test]
    fn basic() {
        let mut engine = PsEngine::new();

        assert_float_eq(300.0, do_operator2(&mut engine, 100.0, 200.0, PdfPsOp::Add));
        assert_float_eq(-50.0, do_operator2(&mut engine, 100.0, 150.0, PdfPsOp::Sub));
        assert_float_eq(600.0, do_operator2(&mut engine, 5.0, 120.0, PdfPsOp::Mul));
        assert_float_eq(1.5, do_operator2(&mut engine, 15.0, 10.0, PdfPsOp::Div));
        assert_float_eq(1.0, do_operator2(&mut engine, 15.0, 10.0, PdfPsOp::Idiv));
        assert_float_eq(5.0, do_operator2(&mut engine, 15.0, 10.0, PdfPsOp::Mod));
        assert_float_eq(5.0, do_operator1(&mut engine, -5.0, PdfPsOp::Neg));
        assert_float_eq(5.0, do_operator1(&mut engine, -5.0, PdfPsOp::Abs));
    }

    #[test]
    fn div_by_zero() {
        let mut engine = PsEngine::new();

        // Integer divide by zero is defined as resulting in 0.
        assert_float_eq(0.0, do_operator2(&mut engine, 100.0, 0.0, PdfPsOp::Idiv));
        assert_float_eq(0.0, do_operator2(&mut engine, 100.0, 0.0, PdfPsOp::Mod));

        // floating divide by zero is defined as resulting in 0.
        assert_float_eq(0.0, do_operator2(&mut engine, 100.0, 0.0, PdfPsOp::Div));
    }

    #[test]
    fn ceiling() {
        let mut engine = PsEngine::new();

        // Smallest positive float value.
        let min_float = f32::MIN_POSITIVE;
        // Largest positive float value.
        let max_float = f32::MAX;
        let op = PdfPsOp::Ceiling;
        assert_float_eq(1.0, do_operator1(&mut engine, min_float, op));
        assert_float_eq(max_float, do_operator1(&mut engine, max_float, op));
        assert_float_eq(0.0, do_operator1(&mut engine, -min_float, op));
        assert_float_eq(-max_float, do_operator1(&mut engine, -max_float, op));
        assert_float_eq(0.0, do_operator1(&mut engine, -0.9, op));
        assert_float_eq(1.0, do_operator1(&mut engine, 0.0000000001, op));
        assert_float_eq(0.0, do_operator1(&mut engine, 0.0, op));
        assert_float_eq(3.0, do_operator1(&mut engine, 2.3, op));
        assert_float_eq(4.0, do_operator1(&mut engine, 3.8, op));
        assert_float_eq(6.0, do_operator1(&mut engine, 5.5, op));
        assert_float_eq(-2.0, do_operator1(&mut engine, -2.3, op));
        assert_float_eq(-3.0, do_operator1(&mut engine, -3.8, op));
        assert_float_eq(-5.0, do_operator1(&mut engine, -5.5, op));
    }

    #[test]
    fn floor() {
        let mut engine = PsEngine::new();

        // Smallest positive float value.
        let min_float = f32::MIN_POSITIVE;
        // Largest positive float value.
        let max_float = f32::MAX;
        let op = PdfPsOp::Floor;
        assert_float_eq(0.0, do_operator1(&mut engine, min_float, op));
        assert_float_eq(max_float, do_operator1(&mut engine, max_float, op));
        assert_float_eq(-1.0, do_operator1(&mut engine, -min_float, op));
        assert_float_eq(-max_float, do_operator1(&mut engine, -max_float, op));
        assert_float_eq(5.0, do_operator1(&mut engine, 5.9, op));
        assert_float_eq(-4.0, do_operator1(&mut engine, -4.0000000001, op));
        assert_float_eq(0.0, do_operator1(&mut engine, 0.0, op));
        assert_float_eq(-1.0, do_operator1(&mut engine, -0.9, op));
        assert_float_eq(0.0, do_operator1(&mut engine, 0.0000000001, op));
        assert_float_eq(0.0, do_operator1(&mut engine, 0.0, op));
        assert_float_eq(2.0, do_operator1(&mut engine, 2.3, op));
        assert_float_eq(3.0, do_operator1(&mut engine, 3.8, op));
        assert_float_eq(5.0, do_operator1(&mut engine, 5.5, op));
        assert_float_eq(-3.0, do_operator1(&mut engine, -2.3, op));
        assert_float_eq(-4.0, do_operator1(&mut engine, -3.8, op));
        assert_float_eq(-6.0, do_operator1(&mut engine, -5.5, op));
    }

    #[test]
    fn round() {
        let mut engine = PsEngine::new();

        let op = PdfPsOp::Round;
        assert_float_eq(6.0, do_operator1(&mut engine, 5.9, op));
        assert_float_eq(-4.0, do_operator1(&mut engine, -4.0000000001, op));
        assert_float_eq(0.0, do_operator1(&mut engine, 0.0, op));
        assert_float_eq(-1.0, do_operator1(&mut engine, -0.9, op));
        assert_float_eq(0.0, do_operator1(&mut engine, 0.0000000001, op));
        assert_float_eq(0.0, do_operator1(&mut engine, 0.0, op));
        // Smallest positive float value.
        let min_float = f32::MIN_POSITIVE;
        // Largest positive float value.
        let max_float = f32::MAX;
        assert_float_eq(0.0, do_operator1(&mut engine, min_float, op));
        assert_float_eq(0.0, do_operator1(&mut engine, -min_float, op));
        assert_float_eq(max_float, do_operator1(&mut engine, max_float, op));
        assert_float_eq(-max_float, do_operator1(&mut engine, -max_float, op));
        assert_float_eq(2.0, do_operator1(&mut engine, 2.3, op));
        assert_float_eq(4.0, do_operator1(&mut engine, 3.8, op));
        assert_float_eq(6.0, do_operator1(&mut engine, 5.5, op));
        assert_float_eq(-2.0, do_operator1(&mut engine, -2.3, op));
        assert_float_eq(-4.0, do_operator1(&mut engine, -3.8, op));
        assert_float_eq(-5.0, do_operator1(&mut engine, -5.5, op));
    }

    #[test]
    fn truncate() {
        let mut engine = PsEngine::new();

        let op = PdfPsOp::Truncate;
        assert_float_eq(0.0, do_operator1(&mut engine, -0.9, op));
        assert_float_eq(0.0, do_operator1(&mut engine, 0.0000000001, op));
        assert_float_eq(0.0, do_operator1(&mut engine, 0.0, op));
        // Smallest positive float value.
        let min_float = f32::MIN_POSITIVE;
        assert_float_eq(0.0, do_operator1(&mut engine, min_float, op));
        assert_float_eq(0.0, do_operator1(&mut engine, -min_float, op));
        assert_float_eq(2.0, do_operator1(&mut engine, 2.3, op));
        assert_float_eq(3.0, do_operator1(&mut engine, 3.8, op));
        assert_float_eq(5.0, do_operator1(&mut engine, 5.5, op));
        assert_float_eq(-2.0, do_operator1(&mut engine, -2.3, op));
        assert_float_eq(-3.0, do_operator1(&mut engine, -3.8, op));
        assert_float_eq(-5.0, do_operator1(&mut engine, -5.5, op));

        // Truncate does not behave according to the PostScript Language
        // Reference for values beyond the range of integers. This seems to
        // match Acrobat's behavior. See https://crbug.com/42270316.
        let max_int = i32::MAX as f32;
        assert_float_eq(-max_int, do_operator1(&mut engine, max_int * -1.5, op));
    }

    #[test]
    fn comparisons() {
        let mut engine = PsEngine::new();

        assert_float_eq(1.0, do_operator2(&mut engine, 0.0, 0.0, PdfPsOp::Eq));
        assert_float_eq(0.0, do_operator2(&mut engine, 0.0, 1.0, PdfPsOp::Eq));
        assert_float_eq(0.0, do_operator2(&mut engine, 255.0, 1.0, PdfPsOp::Eq));
        assert_float_eq(0.0, do_operator2(&mut engine, -1.0, 0.0, PdfPsOp::Eq));

        assert_float_eq(0.0, do_operator2(&mut engine, 0.0, 0.0, PdfPsOp::Ne));
        assert_float_eq(1.0, do_operator2(&mut engine, 0.0, 1.0, PdfPsOp::Ne));
        assert_float_eq(1.0, do_operator2(&mut engine, 255.0, 1.0, PdfPsOp::Ne));
        assert_float_eq(1.0, do_operator2(&mut engine, -1.0, 0.0, PdfPsOp::Ne));

        assert_float_eq(0.0, do_operator2(&mut engine, 0.0, 0.0, PdfPsOp::Gt));
        assert_float_eq(0.0, do_operator2(&mut engine, 0.0, 1.0, PdfPsOp::Gt));
        assert_float_eq(1.0, do_operator2(&mut engine, 255.0, 1.0, PdfPsOp::Gt));
        assert_float_eq(0.0, do_operator2(&mut engine, -1.0, 0.0, PdfPsOp::Gt));

        assert_float_eq(1.0, do_operator2(&mut engine, 0.0, 0.0, PdfPsOp::Ge));
        assert_float_eq(0.0, do_operator2(&mut engine, 0.0, 1.0, PdfPsOp::Ge));
        assert_float_eq(1.0, do_operator2(&mut engine, 255.0, 1.0, PdfPsOp::Ge));
        assert_float_eq(0.0, do_operator2(&mut engine, -1.0, 0.0, PdfPsOp::Ge));

        assert_float_eq(0.0, do_operator2(&mut engine, 0.0, 0.0, PdfPsOp::Lt));
        assert_float_eq(1.0, do_operator2(&mut engine, 0.0, 1.0, PdfPsOp::Lt));
        assert_float_eq(0.0, do_operator2(&mut engine, 255.0, 1.0, PdfPsOp::Lt));
        assert_float_eq(1.0, do_operator2(&mut engine, -1.0, 0.0, PdfPsOp::Lt));

        assert_float_eq(1.0, do_operator2(&mut engine, 0.0, 0.0, PdfPsOp::Le));
        assert_float_eq(1.0, do_operator2(&mut engine, 0.0, 1.0, PdfPsOp::Le));
        assert_float_eq(0.0, do_operator2(&mut engine, 255.0, 1.0, PdfPsOp::Le));
        assert_float_eq(1.0, do_operator2(&mut engine, -1.0, 0.0, PdfPsOp::Le));
    }

    #[test]
    fn logic() {
        let mut engine = PsEngine::new();

        assert_float_eq(1.0, do_operator0(&mut engine, PdfPsOp::True));
        assert_float_eq(0.0, do_operator0(&mut engine, PdfPsOp::False));

        assert_float_eq(0.0, do_operator2(&mut engine, 0.0, 0.0, PdfPsOp::And));
        assert_float_eq(0.0, do_operator2(&mut engine, 0.0, 1.0, PdfPsOp::And));
        assert_float_eq(0.0, do_operator2(&mut engine, 1.0, 0.0, PdfPsOp::And));
        assert_float_eq(1.0, do_operator2(&mut engine, 1.0, 1.0, PdfPsOp::And));

        assert_float_eq(0.0, do_operator2(&mut engine, 0.0, 0.0, PdfPsOp::Or));
        assert_float_eq(1.0, do_operator2(&mut engine, 0.0, 1.0, PdfPsOp::Or));
        assert_float_eq(1.0, do_operator2(&mut engine, 1.0, 0.0, PdfPsOp::Or));
        assert_float_eq(1.0, do_operator2(&mut engine, 1.0, 1.0, PdfPsOp::Or));

        assert_float_eq(0.0, do_operator2(&mut engine, 0.0, 0.0, PdfPsOp::Xor));
        assert_float_eq(1.0, do_operator2(&mut engine, 0.0, 1.0, PdfPsOp::Xor));
        assert_float_eq(1.0, do_operator2(&mut engine, 1.0, 0.0, PdfPsOp::Xor));
        assert_float_eq(0.0, do_operator2(&mut engine, 1.0, 1.0, PdfPsOp::Xor));

        assert_float_eq(1.0, do_operator1(&mut engine, 0.0, PdfPsOp::Not));
        assert_float_eq(0.0, do_operator1(&mut engine, 1.0, PdfPsOp::Not));
    }

    #[test]
    fn math_functions() {
        let mut engine = PsEngine::new();

        // PDFium's test has the numbers: 1.4142135f here, 2.302585f below.
        assert_float_eq(
            std::f32::consts::SQRT_2,
            do_operator1(&mut engine, 2.0, PdfPsOp::Sqrt),
        );
        assert_float_eq(0.8660254, do_operator1(&mut engine, 60.0, PdfPsOp::Sin));
        assert_float_eq(0.5, do_operator1(&mut engine, 60.0, PdfPsOp::Cos));
        assert_float_eq(45.0, do_operator2(&mut engine, 1.0, 1.0, PdfPsOp::Atan));
        assert_float_eq(1000.0, do_operator2(&mut engine, 10.0, 3.0, PdfPsOp::Exp));
        assert_float_eq(3.0, do_operator1(&mut engine, 1000.0, PdfPsOp::Log));
        assert_float_eq(
            std::f32::consts::LN_10,
            do_operator1(&mut engine, 10.0, PdfPsOp::Ln),
        );
    }

    // The tests below are not PDFium's.

    /// Runs `program` on `inputs` and returns the stack, bottom first.
    fn run(program: &str, inputs: &[f32]) -> Option<Vec<f32>> {
        let mut engine = PsEngine::new();
        if !engine.parse(program.as_bytes()) {
            return None;
        }
        for input in inputs {
            engine.push(*input);
        }
        engine.execute();
        let mut stack = Vec::new();
        while engine.get_stack_size() > 0 {
            stack.push(engine.pop());
        }
        stack.reverse();
        Some(stack)
    }

    #[test]
    fn parse_needs_a_whole_procedure() {
        assert!(run("", &[]).is_none());
        assert!(run("1 2 add", &[]).is_none());
        assert!(run("{ 1 2 add", &[]).is_none());
        assert!(run("{ { 1 } ", &[]).is_none());
        assert_eq!(run("{}", &[]).unwrap(), []);
        assert_eq!(run("{ 1 2 add }", &[]).unwrap(), [3.0]);
        // What follows the procedure is not read.
        assert_eq!(run("{ 1 } } garbage", &[]).unwrap(), [1.0]);
    }

    #[test]
    fn nesting_limit() {
        // The main procedure is at depth 0 and may hold 128 more levels.
        let nested = |levels: usize| format!("{}{}", "{".repeat(levels), "}".repeat(levels));
        assert!(run(&nested(129), &[]).is_some());
        assert!(run(&nested(130), &[]).is_none());
    }

    #[test]
    fn if_and_ifelse() {
        assert_eq!(run("{ 1 { 7 } if }", &[]).unwrap(), [7.0]);
        assert_eq!(run("{ 0 { 7 } if }", &[]).unwrap(), []);
        assert_eq!(run("{ 1 { 7 } { 8 } ifelse }", &[]).unwrap(), [7.0]);
        assert_eq!(run("{ 0 { 7 } { 8 } ifelse }", &[]).unwrap(), [8.0]);
        assert_eq!(
            run("{ dup 0.5 gt { 1 exch sub } { 2 mul } ifelse }", &[0.75]).unwrap(),
            [0.25]
        );
        // An `if` without a procedure before it stops the program there.
        assert_eq!(run("{ 5 1 if 6 }", &[]).unwrap(), [5.0, 1.0]);
        assert_eq!(run("{ 5 1 { 2 } ifelse 6 }", &[]).unwrap(), [5.0, 1.0]);
        // A procedure that is not followed by `if` is not run.
        assert_eq!(run("{ { 2 } 3 }", &[]).unwrap(), [3.0]);
    }

    #[test]
    fn stack_limits() {
        // A push on a full stack is dropped.
        let mut engine = PsEngine::new();
        for i in 0..150 {
            engine.push(i as f32);
        }
        assert_eq!(engine.get_stack_size(), 100);
        assert_eq!(engine.pop(), 99.0);
        // A pop from an empty stack is 0.
        engine.reset();
        assert_eq!(engine.pop(), 0.0);
        assert_eq!(engine.pop_int(), 0);
        assert_eq!(engine.get_stack_size(), 0);
    }

    #[test]
    fn stack_operators() {
        assert_eq!(run("{ exch }", &[1.0, 2.0]).unwrap(), [2.0, 1.0]);
        assert_eq!(run("{ dup }", &[4.0]).unwrap(), [4.0, 4.0]);
        assert_eq!(run("{ pop }", &[4.0, 5.0]).unwrap(), [4.0]);
        assert_eq!(
            run("{ 2 copy }", &[1.0, 2.0, 3.0]).unwrap(),
            [1.0, 2.0, 3.0, 2.0, 3.0]
        );
        // A count that is negative or more than there is copies nothing.
        assert_eq!(
            run("{ 4 copy }", &[1.0, 2.0, 3.0]).unwrap(),
            [1.0, 2.0, 3.0]
        );
        assert_eq!(run("{ -1 copy }", &[1.0, 2.0]).unwrap(), [1.0, 2.0]);
        assert_eq!(run("{ 0 index }", &[1.0, 2.0]).unwrap(), [1.0, 2.0, 2.0]);
        assert_eq!(run("{ 1 index }", &[1.0, 2.0]).unwrap(), [1.0, 2.0, 1.0]);
        assert_eq!(run("{ 2 index }", &[1.0, 2.0]).unwrap(), [1.0, 2.0]);
        assert_eq!(
            run("{ 3 1 roll }", &[1.0, 2.0, 3.0]).unwrap(),
            [3.0, 1.0, 2.0]
        );
        assert_eq!(
            run("{ 3 -1 roll }", &[1.0, 2.0, 3.0]).unwrap(),
            [2.0, 3.0, 1.0]
        );
        assert_eq!(
            run("{ 3 4 roll }", &[1.0, 2.0, 3.0]).unwrap(),
            [3.0, 1.0, 2.0]
        );
        assert_eq!(
            run("{ 3 3 roll }", &[1.0, 2.0, 3.0]).unwrap(),
            [1.0, 2.0, 3.0]
        );
        assert_eq!(
            run("{ 4 1 roll }", &[1.0, 2.0, 3.0]).unwrap(),
            [1.0, 2.0, 3.0]
        );
        assert_eq!(
            run("{ 2 1 roll }", &[1.0, 2.0, 3.0]).unwrap(),
            [1.0, 3.0, 2.0]
        );
    }

    #[test]
    fn copy_stops_at_the_stack_size() {
        let mut engine = PsEngine::new();
        for i in 0..60 {
            engine.push(i as f32);
        }
        engine.push(50.0);
        engine.do_operator(PdfPsOp::Copy);
        // 60 + 50 is more than the stack holds: nothing is copied.
        assert_eq!(engine.get_stack_size(), 60);
        engine.push(40.0);
        engine.do_operator(PdfPsOp::Copy);
        assert_eq!(engine.get_stack_size(), 100);
        assert_eq!(engine.pop(), 59.0);
    }

    #[test]
    fn integer_operators() {
        let mut engine = PsEngine::new();
        let min = i32::MIN as f32;
        // The quotient of the least int by -1 does not fit: 0.
        assert_eq!(do_operator2(&mut engine, min, -1.0, PdfPsOp::Idiv), 0.0);
        assert_eq!(do_operator2(&mut engine, min, -1.0, PdfPsOp::Mod), 0.0);
        assert_eq!(do_operator2(&mut engine, -7.0, 2.0, PdfPsOp::Idiv), -3.0);
        assert_eq!(do_operator2(&mut engine, -7.0, 2.0, PdfPsOp::Mod), -1.0);
        assert_eq!(do_operator2(&mut engine, 7.9, 2.9, PdfPsOp::Idiv), 3.0);
        // Out of range values saturate, a NaN is 0.
        assert_eq!(
            do_operator1(&mut engine, 1e20, PdfPsOp::Cvi),
            i32::MAX as f32
        );
        assert_eq!(do_operator1(&mut engine, -1e20, PdfPsOp::Cvi), min);
        assert_eq!(do_operator1(&mut engine, f32::NAN, PdfPsOp::Cvi), 0.0);
        assert_eq!(do_operator1(&mut engine, 2.5, PdfPsOp::Cvr), 2.5);
        assert_eq!(do_operator2(&mut engine, 12.0, 10.0, PdfPsOp::And), 8.0);
        assert_eq!(do_operator2(&mut engine, 12.0, 10.0, PdfPsOp::Or), 14.0);
        assert_eq!(do_operator2(&mut engine, 12.0, 10.0, PdfPsOp::Xor), 6.0);
        assert_eq!(do_operator1(&mut engine, 5.0, PdfPsOp::Not), 0.0);
    }

    #[test]
    fn bitshift() {
        let mut engine = PsEngine::new();
        let op = PdfPsOp::Bitshift;
        assert_eq!(do_operator2(&mut engine, 1.0, 4.0, op), 16.0);
        assert_eq!(do_operator2(&mut engine, 16.0, -4.0, op), 1.0);
        assert_eq!(do_operator2(&mut engine, 16.0, 0.0, op), 16.0);
        assert_eq!(do_operator2(&mut engine, -16.0, -2.0, op), -4.0);
        // A left shift of a negative value, one that loses bits and one by
        // the width or more are not valid: 0.
        assert_eq!(do_operator2(&mut engine, -1.0, 1.0, op), 0.0);
        assert_eq!(do_operator2(&mut engine, 3.0, 30.0, op), 0.0);
        assert_eq!(do_operator2(&mut engine, 1.0, 30.0, op), 1073741824.0);
        assert_eq!(do_operator2(&mut engine, 1.0, 31.0, op), 0.0);
        assert_eq!(do_operator2(&mut engine, 1.0, 32.0, op), 0.0);
        assert_eq!(do_operator2(&mut engine, 0.0, 31.0, op), 0.0);
        // A right shift by the width or more is not valid either.
        assert_eq!(do_operator2(&mut engine, 256.0, -31.0, op), 0.0);
        assert_eq!(do_operator2(&mut engine, 256.0, -32.0, op), 0.0);
        // The least int cannot be negated: the shift is by 0.
        assert_eq!(do_operator2(&mut engine, 256.0, -1e20, op), 256.0);
    }

    #[test]
    fn math_edge_cases() {
        let mut engine = PsEngine::new();
        // The float nearest to pi, times 180, by the float nearest to pi:
        // not quite 180. PDFium gives the same (tests/reference.rs).
        assert_eq!(
            do_operator2(&mut engine, 0.0, -1.0, PdfPsOp::Atan),
            f32::from_bits(0x4333_ffff)
        );
        assert_eq!(do_operator2(&mut engine, -1.0, 0.0, PdfPsOp::Atan), 270.0);
        assert_eq!(do_operator2(&mut engine, 0.0, 0.0, PdfPsOp::Atan), 0.0);
        assert!(do_operator1(&mut engine, -1.0, PdfPsOp::Sqrt).is_nan());
        assert_eq!(
            do_operator1(&mut engine, 0.0, PdfPsOp::Ln),
            f32::NEG_INFINITY
        );
        assert_eq!(do_operator1(&mut engine, f32::NAN, PdfPsOp::Round), 0.0);
        assert_eq!(do_operator1(&mut engine, -0.5, PdfPsOp::Round), 0.0);
        // A NaN divisor divides.
        assert!(do_operator2(&mut engine, 1.0, f32::NAN, PdfPsOp::Div).is_nan());
    }
}
