// Copyright 2019 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from FreeType, which PDFium uses for this: src/psaux/pshints.c and
// src/psaux/psblues.c, with src/outline/cff/hint.rs of the skrifa crate, a
// port of the same files, as a guide.
//
// Copyright 2007-2014 Adobe Systems Incorporated.
// Copyright 2019 Fontations Developers.
//
// The FreeType License is in licenses/FTL.TXT; skrifa is used
// under the Apache License, Version 2.0, whose text is in LICENSE.

//! The hints of CFF fonts: how FreeType's Adobe engine moves the horizontal
//! stems of a glyph to whole pixels. Only heights change; nothing is moved
//! sideways, and stems are not darkened, which is FreeType's default.
//!
//! Positions are 16.16 values, in the space of the charstring (`cs`) or in
//! pixels (`ds`). Damaged fonts can make them overflow; they wrap, as in
//! FreeType.

use crate::fixed::{div_fix32, mul_div, mul_fix32};

/// The most stem hints a hint mask can cover.
pub(crate) const MAX_HINTS: usize = 96;
const MAX_HINT_EDGES: usize = MAX_HINTS * 2;

/// The bits of a hint mask, the first stem in the highest bit.
pub(crate) type MaskBits = [u8; MAX_HINTS / 8];

const ONE: i32 = 0x10000;
/// Half a pixel: the least that is left between two stems.
const MIN_COUNTER: i32 = 0x8000;
/// The em box that ideographs are taken to have.
const ICF_TOP: i32 = 880 * ONE;
const ICF_BOTTOM: i32 = -120 * ONE;

/// `cf2_fixedRound`.
fn round(v: i32) -> i32 {
    v.wrapping_add(0x8000) & !0xFFFF
}

/// `cf2_fixedFraction`.
fn fraction(v: i32) -> i32 {
    v & 0xFFFF
}

/// What the Private DICT says about hints.
#[derive(Clone, Debug, Default)]
pub(crate) struct HintDict {
    /// Pairs of edges, 16.16: `BlueValues`, `OtherBlues`, `FamilyBlues` and
    /// `FamilyOtherBlues`.
    pub blue_values: Vec<(i32, i32)>,
    pub other_blues: Vec<(i32, i32)>,
    pub family_blues: Vec<(i32, i32)>,
    pub family_other_blues: Vec<(i32, i32)>,
    /// `BlueScale`, 16.16.
    pub blue_scale: i32,
    /// `BlueShift` and `BlueFuzz`, 16.16.
    pub blue_shift: i32,
    pub blue_fuzz: i32,
    pub language_group: i64,
}

impl HintDict {
    /// The values of a Private DICT that does not give them. A font without
    /// a Private DICT has zeros instead ([`HintDict::default`]).
    pub(crate) fn of_private_dict() -> Self {
        Self { blue_scale: 2597, blue_shift: 7 * ONE, blue_fuzz: ONE, ..Self::default() }
    }
}

/// `CF2_BlueRec`: an alignment zone.
#[derive(Clone, Copy, Debug, Default)]
struct BlueZone {
    is_bottom: bool,
    cs_bottom_edge: i32,
    cs_top_edge: i32,
    cs_flat_edge: i32,
    ds_flat_edge: i32,
}

/// `CF2_BluesRec`: the hints of a Private DICT at a size.
#[derive(Clone, Debug)]
pub(crate) struct Blues {
    /// Pixels in a unit of the charstring, 16.16.
    scale: i32,
    blue_shift: i32,
    blue_fuzz: i32,
    suppress_overshoot: bool,
    /// The bottom and the top of the em box, for ideographs without
    /// alignment zones.
    em_box: Option<(Hint, Hint)>,
    zones: Vec<BlueZone>,
}

impl Blues {
    /// `cf2_blues_init`.
    pub(crate) fn new(dict: &HintDict, scale: i32) -> Self {
        let mut blues = Self {
            scale,
            blue_shift: dict.blue_shift,
            blue_fuzz: dict.blue_fuzz,
            suppress_overshoot: false,
            em_box: None,
            zones: Vec::new(),
        };

        // Ideographs without real alignment zones are aligned to the em box.
        // Adobe's tools write zones at -250 and 1100 where there are none.
        let no_real_zones = match dict.blue_values[..] {
            [] => true,
            [(a, b), (c, d)] => a < ICF_BOTTOM && b < ICF_BOTTOM && c > ICF_TOP && d > ICF_TOP,
            _ => false,
        };
        if dict.language_group == 1 && no_real_zones {
            // Just outside of the em box, where a hint of the font may be.
            let edge = |cs_coord: i32, counter: i32, flag: u8| Hint {
                flags: flag | LOCKED | SYNTHETIC,
                index: 0,
                cs_coord,
                ds_coord: round(mul_fix32(cs_coord, scale)).wrapping_add(counter),
                scale,
            };
            blues.em_box =
                Some((edge(ICF_BOTTOM - 1, -MIN_COUNTER, GHOST_BOTTOM), edge(ICF_TOP + 1, MIN_COUNTER, GHOST_TOP)));
            return blues;
        }

        // The first of the `BlueValues' is a bottom zone, the others are top
        // zones; all `OtherBlues' are bottom zones.
        let mut max_zone_height = 0;
        let values = dict.blue_values.iter().enumerate().map(|(i, v)| (i == 0, v));
        for (is_bottom, &(bottom, top)) in values.chain(dict.other_blues.iter().map(|v| (true, v))) {
            let height = top.wrapping_sub(bottom);
            if height < 0 {
                continue;
            }
            max_zone_height = max_zone_height.max(height);
            blues.zones.push(BlueZone {
                is_bottom,
                cs_bottom_edge: bottom,
                cs_top_edge: top,
                cs_flat_edge: if is_bottom { top } else { bottom },
                ds_flat_edge: 0,
            });
        }

        // A zone of the family takes the place of one that is less than a
        // pixel away.
        let cs_units_per_pixel = div_fix32(ONE, scale);
        for zone in &mut blues.zones {
            let flat_edge = zone.cs_flat_edge;
            let mut min_diff = i32::MAX;
            let mut look_at = |family_edge: i32| {
                let diff = flat_edge.wrapping_sub(family_edge).wrapping_abs();
                if diff < min_diff && diff < cs_units_per_pixel {
                    zone.cs_flat_edge = family_edge;
                    min_diff = diff;
                }
            };
            if zone.is_bottom {
                dict.family_other_blues.iter().for_each(|v| look_at(v.1));
                dict.family_blues.iter().take(1).for_each(|v| look_at(v.1));
            } else {
                dict.family_blues.iter().skip(1).for_each(|v| look_at(v.0));
            }
        }

        let mut blue_scale = dict.blue_scale;
        if max_zone_height > 0 {
            blue_scale = blue_scale.min(div_fix32(ONE, max_zone_height));
        }

        // At small sizes there is no overshoot, and the zones are pushed
        // outward, by up to half a pixel.
        let mut boost = 0;
        if scale < blue_scale {
            blues.suppress_overshoot = true;
            // 0.6
            const MOST: i32 = 39322;
            let less = mul_div(i64::from(MOST), i64::from(scale), i64::from(blue_scale)) as i32;
            boost = MOST.wrapping_sub(less).min(0x7FFF);
        }
        for zone in &mut blues.zones {
            let edge = mul_fix32(zone.cs_flat_edge, scale);
            zone.ds_flat_edge = round(edge.wrapping_add(if zone.is_bottom { -boost } else { boost }));
        }
        blues
    }

    /// `cf2_blues_capture`: moves a stem to the alignment zone it is in, if
    /// any.
    fn capture(&self, bottom: &mut Hint, top: &mut Hint) -> bool {
        let is_in = |zone: &BlueZone, edge: &Hint| {
            zone.cs_bottom_edge.wrapping_sub(self.blue_fuzz) <= edge.cs_coord
                && edge.cs_coord <= zone.cs_top_edge.wrapping_add(self.blue_fuzz)
        };
        let ds_move = self.zones.iter().find_map(|zone| {
            if zone.is_bottom && bottom.is_bottom() && is_in(zone, bottom) {
                let ds_new = if self.suppress_overshoot {
                    zone.ds_flat_edge
                } else if zone.cs_top_edge.wrapping_sub(bottom.cs_coord) >= self.blue_shift {
                    // An overshoot of at least a pixel.
                    round(bottom.ds_coord).min(zone.ds_flat_edge.wrapping_sub(ONE))
                } else {
                    round(bottom.ds_coord)
                };
                Some(ds_new.wrapping_sub(bottom.ds_coord))
            } else if !zone.is_bottom && top.is_top() && is_in(zone, top) {
                let ds_new = if self.suppress_overshoot {
                    zone.ds_flat_edge
                } else if top.cs_coord.wrapping_sub(zone.cs_bottom_edge) >= self.blue_shift {
                    round(top.ds_coord).max(zone.ds_flat_edge.wrapping_add(ONE))
                } else {
                    round(top.ds_coord)
                };
                Some(ds_new.wrapping_sub(top.ds_coord))
            } else {
                None
            }
        });
        let Some(ds_move) = ds_move else {
            return false;
        };
        for edge in [bottom, top] {
            if edge.is_valid() {
                edge.ds_coord = edge.ds_coord.wrapping_add(ds_move);
                edge.flags |= LOCKED;
            }
        }
        true
    }
}

/// `CF2_StemHintRec`: a horizontal stem of a charstring.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct StemHint {
    /// Whether a hint map had the stem. Then it stays where that put it.
    used: bool,
    min: i32,
    max: i32,
    min_ds: i32,
    max_ds: i32,
}

impl StemHint {
    pub(crate) fn new(min: i32, max: i32) -> Self {
        Self { min, max, ..Self::default() }
    }
}

const GHOST_BOTTOM: u8 = 0x1;
const GHOST_TOP: u8 = 0x2;
const PAIR_BOTTOM: u8 = 0x4;
const PAIR_TOP: u8 = 0x8;
/// The edge is where it is to be.
const LOCKED: u8 = 0x10;
/// The edge is not one of the font.
const SYNTHETIC: u8 = 0x20;

/// `CF2_HintRec`: an edge of a stem. Without flags it is none.
#[derive(Clone, Copy, Debug, Default)]
struct Hint {
    flags: u8,
    /// The stem it belongs to.
    index: u8,
    cs_coord: i32,
    ds_coord: i32,
    /// The scale from this edge to the next.
    scale: i32,
}

impl Hint {
    /// `cf2_hint_init`. `origin` is how far the accent of `seac` is moved
    /// up.
    fn new(stem: &StemHint, index: usize, origin: i32, scale: i32, bottom: bool) -> Self {
        let width = stem.max.wrapping_sub(stem.min);
        // Widths of -21 and -20 stand for a single edge, a bottom or a top.
        // Other negative widths have no meaning; the edges change places.
        let (cs_coord, flags) = if width == -21 * ONE {
            if bottom { (stem.max, GHOST_BOTTOM) } else { (0, 0) }
        } else if width == -20 * ONE {
            if bottom { (0, 0) } else { (stem.min, GHOST_TOP) }
        } else if bottom {
            (if width < 0 { stem.max } else { stem.min }, PAIR_BOTTOM)
        } else {
            (if width < 0 { stem.min } else { stem.max }, PAIR_TOP)
        };
        let cs_coord = cs_coord.wrapping_add(origin);
        let mut hint = Self { flags, index: index as u8, cs_coord, ds_coord: 0, scale };
        if flags != 0 && stem.used {
            hint.ds_coord = if hint.is_top() { stem.max_ds } else { stem.min_ds };
            hint.flags |= LOCKED;
        } else {
            hint.ds_coord = mul_fix32(cs_coord, scale);
        }
        hint
    }

    fn is_valid(&self) -> bool {
        self.flags != 0
    }
    fn is_pair(&self) -> bool {
        self.flags & (PAIR_BOTTOM | PAIR_TOP) != 0
    }
    fn is_top(&self) -> bool {
        self.flags & (PAIR_TOP | GHOST_TOP) != 0
    }
    fn is_bottom(&self) -> bool {
        self.flags & (PAIR_BOTTOM | GHOST_BOTTOM) != 0
    }
    fn is_locked(&self) -> bool {
        self.flags & LOCKED != 0
    }
}

/// `CF2_HintMapRec`: where the heights of a glyph go, given by edges with a
/// scale of their own from each to the next.
#[derive(Clone, Debug, Default)]
pub(crate) struct HintMap {
    scale: i32,
    edges: Vec<Hint>,
}

impl HintMap {
    /// `cf2_hintmap_init`.
    pub(crate) fn empty(blues: &Blues) -> Self {
        Self { scale: blues.scale, edges: Vec::new() }
    }

    /// `cf2_hintmap_map`.
    pub(crate) fn map(&self, cs_coord: i32) -> i32 {
        let Some(first) = self.edges.first() else {
            return mul_fix32(cs_coord, self.scale);
        };
        // The last edge that is not above the point; below the first one the
        // scale is uniform.
        let above = self.edges.partition_point(|edge| edge.cs_coord <= cs_coord);
        let (edge, scale) = match above.checked_sub(1) {
            Some(i) => (&self.edges[i], self.edges[i].scale),
            None => (first, self.scale),
        };
        mul_fix32(cs_coord.wrapping_sub(edge.cs_coord), scale).wrapping_add(edge.ds_coord)
    }

    /// `cf2_hintmap_adjustHints`: moves the edges that are not locked so
    /// that one of the two of a stem is at a whole pixel, and sets the
    /// scales.
    fn adjust_hints(&mut self) {
        let edges = &mut self.edges;
        let count = edges.len();
        // Edges that had no room to go up, with how far they still would.
        let mut moves: Vec<(usize, i32)> = Vec::new();

        let set_scale = |edges: &mut [Hint], i: usize| {
            let (below, edge) = (edges[i - 1], edges[i]);
            if edge.cs_coord != below.cs_coord {
                edges[i - 1].scale = div_fix32(
                    edge.ds_coord.wrapping_sub(below.ds_coord),
                    edge.cs_coord.wrapping_sub(below.cs_coord),
                );
            }
        };

        let mut i = 0;
        while i < count {
            let is_pair = edges[i].is_pair();
            // The upper edge.
            let j = if is_pair && i + 1 < count { i + 1 } else { i };

            if !edges[i].is_locked() {
                let up = |v: i32| if v == 0 { 0 } else { ONE - v };
                let frac_down = fraction(edges[i].ds_coord);
                let frac_up = fraction(edges[j].ds_coord);
                let move_up = up(frac_down).min(up(frac_up));
                let move_down = (-frac_down).max(-frac_up);

                let room_up = j + 1 >= count
                    || edges[j + 1].ds_coord >= edges[j].ds_coord.wrapping_add(move_up + MIN_COUNTER);
                let room_down =
                    i == 0 || edges[i - 1].ds_coord <= edges[i].ds_coord.wrapping_add(move_down - MIN_COUNTER);
                let (by, not_best) = match (room_up, room_down) {
                    (true, true) => (if -move_down < move_up { move_down } else { move_up }, false),
                    (true, false) => (move_up, false),
                    (false, true) => (move_down, move_up < -move_down),
                    (false, false) => (0, true),
                };
                // Try again later if the edge above can still move.
                if not_best && j + 1 < count && !edges[j + 1].is_locked() {
                    moves.push((j, move_up - by));
                }
                edges[i].ds_coord = edges[i].ds_coord.wrapping_add(by);
                if j != i {
                    edges[j].ds_coord = edges[j].ds_coord.wrapping_add(by);
                }
            }

            if i > 0 {
                set_scale(edges, i);
            }
            if j != i {
                set_scale(edges, j);
            }
            i = j + 1;
        }

        for &(j, by) in moves.iter().rev() {
            if edges[j + 1].ds_coord >= edges[j].ds_coord.wrapping_add(by + MIN_COUNTER) {
                edges[j].ds_coord = edges[j].ds_coord.wrapping_add(by);
                if edges[j].is_pair() && j > 0 {
                    edges[j - 1].ds_coord = edges[j - 1].ds_coord.wrapping_add(by);
                }
            }
        }
    }

    /// `cf2_hintmap_insertHint`: adds the edges of a stem that are valid,
    /// unless they overlap what is there. `initial` says where edges go that
    /// are not locked.
    fn insert_hint(&mut self, bottom: &Hint, top: &Hint, initial: Option<&HintMap>) {
        let is_pair = bottom.is_valid() && top.is_valid();
        let mut first = if bottom.is_valid() { *bottom } else { *top };
        let mut second = *top;
        if is_pair && second.cs_coord < first.cs_coord {
            return;
        }

        let index = self.edges.partition_point(|edge| edge.cs_coord < first.cs_coord);
        let next = self.edges.get(index).copied();

        // Nothing may overlap or touch in the space of the charstring.
        if let Some(next) = next
            && (next.cs_coord == first.cs_coord
                || is_pair && next.cs_coord <= second.cs_coord
                || next.flags & PAIR_TOP != 0)
        {
            return;
        }

        if let Some(initial) = initial
            && !first.is_locked()
        {
            if is_pair {
                // The middle goes where the initial map has it; the width
                // stays.
                let width = second.cs_coord.wrapping_sub(first.cs_coord);
                let middle = initial.map(first.cs_coord.wrapping_add(width / 2));
                let half_width = mul_fix32(width / 2, self.scale);
                first.ds_coord = middle.wrapping_sub(half_width);
                second.ds_coord = middle.wrapping_add(half_width);
            } else {
                first.ds_coord = initial.map(first.cs_coord);
            }
        }

        // Nor may it in pixels, now that stems were moved to zones.
        if index > 0 && first.ds_coord < self.edges[index - 1].ds_coord {
            return;
        }
        let last = if is_pair { second } else { first };
        if next.is_some_and(|next| last.ds_coord > next.ds_coord) {
            return;
        }

        if self.edges.len() + 1 + usize::from(is_pair) > MAX_HINT_EDGES {
            return;
        }
        self.edges.insert(index, first);
        if is_pair {
            self.edges.insert(index + 1, second);
        }
    }

    /// `cf2_hintmap_build` for the initial map, which has the stems in
    /// alignment zones only.
    pub(crate) fn initial(blues: &Blues, stems: &[StemHint], origin: i32) -> Self {
        let mut map = Self::empty(blues);
        map.insert_captured(blues, &mut [0xFF; MAX_HINTS / 8], stems, origin, None);
        // The baseline stays at zero in a glyph that has no hint for it.
        if map.edges.first().is_none_or(|edge| edge.cs_coord > 0)
            || map.edges.last().is_none_or(|edge| edge.cs_coord < 0)
        {
            let baseline = Hint { flags: GHOST_BOTTOM | LOCKED | SYNTHETIC, scale: blues.scale, ..Hint::default() };
            map.insert_hint(&baseline, &Hint::default(), None);
        }
        map.adjust_hints();
        map
    }

    /// `cf2_hintmap_build`: makes this the map of the stems in `mask`, and
    /// notes in them where they went.
    pub(crate) fn build(
        &mut self,
        blues: &Blues,
        mut mask: MaskBits,
        stems: &mut [StemHint],
        origin: i32,
        initial: &HintMap,
    ) {
        self.scale = blues.scale;
        self.edges.clear();
        self.insert_captured(blues, &mut mask, stems, origin, Some(initial));
        for (i, stem) in stems.iter().enumerate().take(MAX_HINTS) {
            if mask[i / 8] & 0x80 >> (i % 8) != 0 {
                let bottom = Hint::new(stem, i, origin, self.scale, true);
                let top = Hint::new(stem, i, origin, self.scale, false);
                self.insert_hint(&bottom, &top, Some(initial));
            }
        }
        self.adjust_hints();

        for edge in &self.edges {
            if edge.flags & SYNTHETIC != 0 {
                continue;
            }
            if let Some(stem) = stems.get_mut(usize::from(edge.index)) {
                if edge.is_top() {
                    stem.max_ds = edge.ds_coord;
                } else {
                    stem.min_ds = edge.ds_coord;
                }
                stem.used = true;
            }
        }
    }

    /// The first part of `cf2_hintmap_build`: the em box, and the stems that
    /// are locked or in an alignment zone, which are taken out of the mask.
    fn insert_captured(
        &mut self,
        blues: &Blues,
        mask: &mut MaskBits,
        stems: &[StemHint],
        origin: i32,
        initial: Option<&HintMap>,
    ) {
        if let Some((bottom, top)) = &blues.em_box {
            self.insert_hint(bottom, &Hint::default(), initial);
            self.insert_hint(&Hint::default(), top, initial);
        }
        for (i, stem) in stems.iter().enumerate().take(MAX_HINTS) {
            let bit = 0x80 >> (i % 8);
            if mask[i / 8] & bit == 0 {
                continue;
            }
            let mut bottom = Hint::new(stem, i, origin, self.scale, true);
            let mut top = Hint::new(stem, i, origin, self.scale, false);
            if bottom.is_locked() || top.is_locked() || blues.capture(&mut bottom, &mut top) {
                self.insert_hint(&bottom, &top, initial);
                mask[i / 8] &= !bit;
            }
        }
    }
}
