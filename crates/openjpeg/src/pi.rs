// The copyright in this software is being made available under the 2-clauses
// BSD License, included below. This software may be subject to other third
// party and contributor rights, including patent rights, and no such rights
// are granted under this license.
//
// Copyright (c) 2002-2014, Universite catholique de Louvain (UCL), Belgium
// Copyright (c) 2002-2014, Professor Benoit Macq
// Copyright (c) 2001-2003, David Janssens
// Copyright (c) 2002-2003, Yannick Verschueren
// Copyright (c) 2003-2007, Francois-Olivier Devaux
// Copyright (c) 2003-2014, Antonin Descampe
// Copyright (c) 2005, Herve Drolon, FreeImage Team
// Copyright (c) 2006-2007, Parvatha Elangovan
// All rights reserved.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions
// are met:
// 1. Redistributions of source code must retain the above copyright
//    notice, this list of conditions and the following disclaimer.
// 2. Redistributions in binary form must reproduce the above copyright
//    notice, this list of conditions and the following disclaimer in the
//    documentation and/or other materials provided with the distribution.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS `AS IS'
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
// ARE DISCLAIMED.  IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE
// LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
// CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
// SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
// INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
// CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
// ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
// POSSIBILITY OF SUCH DAMAGE.
//
// Ported from PDFium: third_party/libopenjpeg/src/pi.c
// Ported from PDFium: third_party/libopenjpeg/src/pi.h

//! The packet iterator: the order of the packets in a tile.

use crate::image::Image;
use crate::intmath::{
    allocation_fits, uint_adds, uint_ceildiv, uint_ceildivpow2, uint64_ceildiv_res_uint32,
};
use crate::j2k::{CodingParameters, ProgressionOrder, TileCodingParameters};

/// `opj_pi_resolution_t`: the exponents of the precinct size, and the number of precincts.
#[derive(Debug, Clone, Copy, Default)]
struct PiResolution {
    pdx: u32,
    pdy: u32,
    pw: u32,
    ph: u32,
}

/// `opj_pi_comp_t`.
#[derive(Debug, Clone)]
struct PiComponent {
    dx: u32,
    dy: u32,
    resolutions: Vec<PiResolution>,
}

impl PiComponent {
    fn numresolutions(&self) -> u32 {
        self.resolutions.len() as u32
    }
}

/// The part of `opj_poc_t` that the iterator uses.
#[derive(Debug, Clone, Copy)]
struct Bounds {
    order: ProgressionOrder,
    resno0: u32,
    compno0: u32,
    layno1: u32,
    resno1: u32,
    compno1: u32,
}

/// What became of a position in the progression orders that go by position.
enum Visit {
    Packet,
    Nothing,
    End,
}

/// `opj_pi_iterator_t`: goes through the packets. The C code has one iterator for each
/// progression order change; here [`PacketIterator::select`] starts the next one.
#[derive(Debug)]
pub(crate) struct PacketIterator {
    comps: Vec<PiComponent>,
    bounds: Vec<Bounds>,
    current: Bounds,
    /// Tells for each layer, resolution, component and precinct if the packet was returned.
    include: Vec<bool>,
    step_l: u32,
    step_r: u32,
    step_c: u32,
    /// The packet that was returned.
    pub(crate) compno: u32,
    pub(crate) resno: u32,
    pub(crate) precno: u32,
    pub(crate) layno: u32,
    first: bool,
    tx0: u32,
    ty0: u32,
    tx1: u32,
    ty1: u32,
    x: u32,
    y: u32,
    dx: u32,
    dy: u32,
    /// The number of steps that are left before the iterator gives up. Not in the C code.
    steps: u64,
}

impl PacketIterator {
    /// `opj_pi_create_decode`: none when the packets cannot be counted.
    pub(crate) fn new(
        image: &Image,
        cp: &CodingParameters,
        tcp: &TileCodingParameters,
        tileno: u32,
    ) -> Option<PacketIterator> {
        // opj_get_all_encoding_parameters
        let (p, q) = (tileno % cp.tw, tileno / cp.tw);
        // Not greater than the image, so these do not overflow.
        let l_tx0 = cp.tx0.wrapping_add(p.wrapping_mul(cp.tdx));
        let l_ty0 = cp.ty0.wrapping_add(q.wrapping_mul(cp.tdy));
        let tx0 = l_tx0.max(image.x0);
        let tx1 = uint_adds(l_tx0, cp.tdx).min(image.x1);
        let ty0 = l_ty0.max(image.y0);
        let ty1 = uint_adds(l_ty0, cp.tdy).min(image.y1);
        let mut max_prec = 0;
        let mut max_res = 0;
        let mut comps = Vec::with_capacity(image.comps.len());
        for (comp, tccp) in image.comps.iter().zip(tcp.tccps.iter()) {
            let tcx0 = uint_ceildiv(tx0, comp.dx);
            let tcy0 = uint_ceildiv(ty0, comp.dy);
            let tcx1 = uint_ceildiv(tx1, comp.dx);
            let tcy1 = uint_ceildiv(ty1, comp.dy);
            max_res = max_res.max(tccp.numresolutions);
            let mut resolutions = Vec::with_capacity(tccp.numresolutions as usize);
            for resno in 0..tccp.numresolutions {
                let level_no = tccp.numresolutions - 1 - resno;
                let pdx = tccp.prcw.get(resno as usize).copied()?;
                let pdy = tccp.prch.get(resno as usize).copied()?;
                let count = |tc0: u32, tc1: u32, pd: u32| {
                    let r0 = uint_ceildivpow2(tc0, level_no);
                    let r1 = uint_ceildivpow2(tc1, level_no);
                    if r0 == r1 {
                        return 0;
                    }
                    let p0 = (r0 >> pd) << pd;
                    let p1 = uint_ceildivpow2(r1, pd) << pd;
                    p1.wrapping_sub(p0) >> pd
                };
                let pw = count(tcx0, tcx1, pdx);
                let ph = count(tcy0, tcy1, pdy);
                // Wraps, as in the C code.
                max_prec = max_prec.max(pw.wrapping_mul(ph));
                resolutions.push(PiResolution { pdx, pdy, pw, ph });
            }
            comps.push(PiComponent {
                dx: comp.dx,
                dy: comp.dy,
                resolutions,
            });
        }

        // The products of the steps wrap, as in the C code. The test in `mark` keeps the
        // accesses inside.
        let step_c = max_prec;
        let step_r = (comps.len() as u32).wrapping_mul(step_c);
        let step_l = max_res.wrapping_mul(step_r);
        let include_size = (tcp.numlayers + 1).checked_mul(step_l)?;
        // The C code has two bytes for each packet.
        if !allocation_fits(u64::from(include_size) * 2) {
            return None;
        }

        // opj_pi_update_decode_poc and opj_pi_update_decode_not_poc
        let bounds: Vec<Bounds> = (0..=tcp.numpocs as usize)
            .map(|pino| {
                if tcp.poc {
                    let poc = tcp.pocs.get(pino).copied().unwrap_or_default();
                    Bounds {
                        order: poc.order,
                        resno0: poc.resno0,
                        compno0: poc.compno0,
                        layno1: poc.layno1.min(tcp.numlayers),
                        resno1: poc.resno1,
                        compno1: poc.compno1,
                    }
                } else {
                    Bounds {
                        order: tcp.order,
                        resno0: 0,
                        compno0: 0,
                        layno1: tcp.numlayers,
                        resno1: max_res,
                        compno1: comps.len() as u32,
                    }
                }
            })
            .collect();

        Some(PacketIterator {
            comps,
            current: *bounds.first()?,
            bounds,
            include: vec![false; include_size as usize],
            step_l,
            step_r,
            step_c,
            compno: 0,
            resno: 0,
            precno: 0,
            layno: 0,
            first: true,
            tx0,
            ty0,
            tx1,
            ty1,
            x: 0,
            y: 0,
            dx: 0,
            dy: 0,
            steps: u64::MAX,
        })
    }

    /// The number of progression orders of the tile.
    pub(crate) fn len(&self) -> usize {
        self.bounds.len()
    }

    /// Starts a progression order. False when the file has a wrong order.
    pub(crate) fn select(&mut self, pino: usize) -> bool {
        self.current = self.bounds[pino];
        self.first = true;
        self.current.order != ProgressionOrder::Unknown
    }

    /// Gives up after this number of steps.
    pub(crate) fn limit_steps(&mut self, steps: u64) {
        self.steps = self.steps.min(steps);
    }

    /// Whether the iterator has given up.
    pub(crate) fn gave_up(&self) -> bool {
        self.steps == 0
    }

    /// The components and resolutions that the progression orders from `pino` on name.
    pub(crate) fn remaining(&self, pino: usize) -> impl Iterator<Item = (u32, u32)> + '_ {
        self.bounds[pino..].iter().flat_map(|bounds| {
            let comps = bounds.compno0..bounds.compno1.min(self.comps.len() as u32);
            comps.map(|compno| (compno, bounds.resno1))
        })
    }

    /// `opj_pi_next`: finds the next packet. False after the last one.
    pub(crate) fn next(&mut self) -> bool {
        let count = self.comps.len() as u32;
        if self.current.compno0 >= count || self.current.compno1 > count {
            return false;
        }
        match self.current.order {
            ProgressionOrder::Lrcp => self.next_lrcp(),
            ProgressionOrder::Rlcp => self.next_rlcp(),
            ProgressionOrder::Rpcl => self.next_rpcl(),
            ProgressionOrder::Pcrl => self.next_pcrl(),
            ProgressionOrder::Cprl => self.next_cprl(),
            ProgressionOrder::Unknown | ProgressionOrder::Invalid => false,
        }
    }

    fn step(&mut self) -> bool {
        self.steps = self.steps.saturating_sub(1);
        self.steps != 0
    }

    /// Marks the packet as returned: none when the index is wrong, false when the packet was
    /// returned before.
    fn mark(&mut self) -> Option<bool> {
        // Wraps, as in the C code.
        let index = (self.layno.wrapping_mul(self.step_l))
            .wrapping_add(self.resno.wrapping_mul(self.step_r))
            .wrapping_add(self.compno.wrapping_mul(self.step_c))
            .wrapping_add(self.precno);
        let include = self.include.get_mut(index as usize)?;
        Some(!std::mem::replace(include, true))
    }

    /// The loops over components and precincts of `opj_pi_next_lrcp` and `opj_pi_next_rlcp`.
    fn next_precinct(&mut self, resume: &mut bool) -> Visit {
        if !*resume {
            self.compno = self.current.compno0;
        }
        while self.compno < self.current.compno1 {
            let comp = &self.comps[self.compno as usize];
            if let Some(&res) = comp.resolutions.get(self.resno as usize) {
                // Wraps, as in the C code.
                let precno1 = res.pw.wrapping_mul(res.ph);
                self.precno = if *resume { self.precno + 1 } else { 0 };
                *resume = false;
                while self.precno < precno1 {
                    match self.mark() {
                        None => return Visit::End,
                        Some(true) => return Visit::Packet,
                        Some(false) => {}
                    }
                    if !self.step() {
                        return Visit::End;
                    }
                    self.precno += 1;
                }
            }
            if !self.step() {
                return Visit::End;
            }
            self.compno += 1;
        }
        Visit::Nothing
    }

    /// `opj_pi_next_lrcp`.
    fn next_lrcp(&mut self) -> bool {
        let mut resume = !std::mem::take(&mut self.first);
        if !resume {
            self.layno = 0;
        }
        while self.layno < self.current.layno1 {
            if !resume {
                self.resno = self.current.resno0;
            }
            while self.resno < self.current.resno1 {
                match self.next_precinct(&mut resume) {
                    Visit::Packet => return true,
                    Visit::End => return false,
                    Visit::Nothing => self.resno += 1,
                }
            }
            self.layno += 1;
        }
        false
    }

    /// `opj_pi_next_rlcp`.
    fn next_rlcp(&mut self) -> bool {
        let mut resume = !std::mem::take(&mut self.first);
        if !resume {
            self.resno = self.current.resno0;
        }
        while self.resno < self.current.resno1 {
            if !resume {
                self.layno = 0;
            }
            while self.layno < self.current.layno1 {
                match self.next_precinct(&mut resume) {
                    Visit::Packet => return true,
                    Visit::End => return false,
                    Visit::Nothing => self.layno += 1,
                }
            }
            self.resno += 1;
        }
        false
    }

    /// Finds the smallest precinct size of some components in the reference grid. False when
    /// all are too large.
    fn find_distances(&mut self, comps: std::ops::Range<usize>) -> bool {
        self.dx = 0;
        self.dy = 0;
        let smaller = |distance: &mut u32, d: u32, exponent: u32| {
            if exponent < 32 && d <= u32::MAX / (1 << exponent) {
                let d = d * (1 << exponent);
                *distance = if *distance == 0 { d } else { d.min(*distance) };
            }
        };
        for comp in &self.comps[comps] {
            for (resno, res) in comp.resolutions.iter().enumerate() {
                let levelno = comp.numresolutions() - 1 - resno as u32;
                smaller(&mut self.dx, comp.dx, res.pdx + levelno);
                smaller(&mut self.dy, comp.dy, res.pdy + levelno);
            }
        }
        self.dx != 0 && self.dy != 0
    }

    /// The inner part of the progression orders that go by position: the packets of the
    /// precinct of `compno` and `resno` that starts at `x` and `y`.
    fn visit(&mut self, resume: &mut bool) -> Visit {
        if !self.step() {
            return Visit::End;
        }
        let comp = &self.comps[self.compno as usize];
        let Some(&res) = comp.resolutions.get(self.resno as usize) else {
            return Visit::Nothing;
        };
        if !*resume {
            let levelno = comp.numresolutions() - 1 - self.resno;
            // The size of a sample is at most 255 and the exponents are at most 32 and 47, so
            // the shifts that the C code checks do not lose bits.
            let cdx = u64::from(comp.dx) << levelno;
            let cdy = u64::from(comp.dy) << levelno;
            let trx0 = uint64_ceildiv_res_uint32(self.tx0.into(), cdx);
            let try0 = uint64_ceildiv_res_uint32(self.ty0.into(), cdy);
            let trx1 = uint64_ceildiv_res_uint32(self.tx1.into(), cdx);
            let try1 = uint64_ceildiv_res_uint32(self.ty1.into(), cdy);
            let rpx = res.pdx + levelno;
            let rpy = res.pdy + levelno;
            let starts = |at: u32, d: u32, rp: u32, t0: u32, tr0: u32| {
                u64::from(at).is_multiple_of(u64::from(d) << rp)
                    || (at == t0 && !(u64::from(tr0) << levelno).is_multiple_of(1 << rp))
            };
            if !starts(self.y, comp.dy, rpy, self.ty0, try0)
                || !starts(self.x, comp.dx, rpx, self.tx0, trx0)
            {
                return Visit::Nothing;
            }
            if res.pw == 0 || res.ph == 0 || trx0 == trx1 || try0 == try1 {
                return Visit::Nothing;
            }
            let prci = (uint64_ceildiv_res_uint32(self.x.into(), cdx) >> res.pdx)
                .wrapping_sub(trx0 >> res.pdx);
            let prcj = (uint64_ceildiv_res_uint32(self.y.into(), cdy) >> res.pdy)
                .wrapping_sub(try0 >> res.pdy);
            // Wraps, as in the C code; then it is out of range.
            self.precno = prci.wrapping_add(prcj.wrapping_mul(res.pw));
            if self.precno >= res.pw.wrapping_mul(res.ph) {
                return Visit::End;
            }
        }
        self.layno = if *resume { self.layno + 1 } else { 0 };
        *resume = false;
        while self.layno < self.current.layno1 {
            match self.mark() {
                None => return Visit::End,
                Some(true) => return Visit::Packet,
                Some(false) => {}
            }
            if !self.step() {
                return Visit::End;
            }
            self.layno += 1;
        }
        Visit::Nothing
    }

    /// Moves to the next position in a row.
    fn advance_x(&mut self) {
        // Can wrap for a tile at the border of the grid, as in the C code.
        self.x = self.x.wrapping_add(self.dx - self.x % self.dx);
    }

    /// Moves to the next row.
    fn advance_y(&mut self) {
        // Can wrap for a tile at the border of the grid, as in the C code.
        self.y = self.y.wrapping_add(self.dy - self.y % self.dy);
    }

    /// `opj_pi_next_rpcl`.
    fn next_rpcl(&mut self) -> bool {
        let mut resume = !std::mem::take(&mut self.first);
        if !resume {
            if !self.find_distances(0..self.comps.len()) {
                return false;
            }
            self.resno = self.current.resno0;
        }
        while self.resno < self.current.resno1 {
            if !resume {
                self.y = self.ty0;
            }
            while self.y < self.ty1 {
                if !resume {
                    self.x = self.tx0;
                }
                while self.x < self.tx1 {
                    if !resume {
                        self.compno = self.current.compno0;
                    }
                    while self.compno < self.current.compno1 {
                        match self.visit(&mut resume) {
                            Visit::Packet => return true,
                            Visit::End => return false,
                            Visit::Nothing => self.compno += 1,
                        }
                    }
                    self.advance_x();
                }
                self.advance_y();
            }
            self.resno += 1;
        }
        false
    }

    /// The loop over the resolutions of `compno`.
    fn visit_resolutions(&mut self, resume: &mut bool) -> Visit {
        if !*resume {
            self.resno = self.current.resno0;
        }
        let comp = &self.comps[self.compno as usize];
        let resno1 = self.current.resno1.min(comp.numresolutions());
        while self.resno < resno1 {
            match self.visit(resume) {
                Visit::Nothing => self.resno += 1,
                found => return found,
            }
        }
        if self.step() {
            Visit::Nothing
        } else {
            Visit::End
        }
    }

    /// `opj_pi_next_pcrl`.
    fn next_pcrl(&mut self) -> bool {
        let mut resume = !std::mem::take(&mut self.first);
        if !resume {
            if !self.find_distances(0..self.comps.len()) {
                return false;
            }
            self.y = self.ty0;
        }
        while self.y < self.ty1 {
            if !resume {
                self.x = self.tx0;
            }
            while self.x < self.tx1 {
                if !resume {
                    self.compno = self.current.compno0;
                }
                while self.compno < self.current.compno1 {
                    match self.visit_resolutions(&mut resume) {
                        Visit::Packet => return true,
                        Visit::End => return false,
                        Visit::Nothing => self.compno += 1,
                    }
                }
                self.advance_x();
            }
            self.advance_y();
        }
        false
    }

    /// `opj_pi_next_cprl`.
    fn next_cprl(&mut self) -> bool {
        let mut resume = !std::mem::take(&mut self.first);
        if !resume {
            self.compno = self.current.compno0;
        }
        while self.compno < self.current.compno1 {
            if !resume {
                let compno = self.compno as usize;
                if !self.find_distances(compno..compno + 1) {
                    return false;
                }
                self.y = self.ty0;
            }
            while self.y < self.ty1 {
                if !resume {
                    self.x = self.tx0;
                }
                while self.x < self.tx1 {
                    match self.visit_resolutions(&mut resume) {
                        Visit::Packet => return true,
                        Visit::End => return false,
                        Visit::Nothing => self.advance_x(),
                    }
                }
                self.advance_y();
            }
            self.compno += 1;
        }
        false
    }
}
