// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcrt/fx_bidi.cpp, fx_bidi.h

//! Grouping the characters of a line into segments by text direction.
//!
//! Positions and counts are in characters (`char`s, PDFium's `wchar_t`), not
//! in bytes of the UTF-8 string.

use crate::unicode::{BidiClass, get_bidi_class};

/// `CFX_BidiChar::Direction`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Direction {
    /// `kNeutral`
    Neutral,
    /// `kLeft`
    Left,
    /// `kRight`
    Right,
    /// `kLeftWeak`
    LeftWeak,
}

/// `CFX_BidiChar::Segment`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Segment {
    /// Start position.
    pub start: usize,
    /// Character count.
    pub count: usize,
    /// Segment direction.
    pub direction: Direction,
}

/// `CFX_BidiChar`: processes characters and groups them into segments based
/// on text direction.
#[derive(Debug, Clone)]
pub struct BidiChar {
    current_segment: Segment,
    last_segment: Segment,
}

impl Default for BidiChar {
    fn default() -> Self {
        Self::new()
    }
}

impl BidiChar {
    /// `CFX_BidiChar::CFX_BidiChar`
    pub const fn new() -> Self {
        const EMPTY: Segment = Segment {
            start: 0,
            count: 0,
            direction: Direction::Neutral,
        };
        BidiChar {
            current_segment: EMPTY,
            last_segment: EMPTY,
        }
    }

    /// `CFX_BidiChar::AppendChar`: appends a character and classifies it as
    /// left, left-weak, right, or neutral.
    ///
    /// Returns true if the character has a different direction than the
    /// existing direction, to indicate there is a segment to process.
    pub fn append_char(&mut self, wch: char) -> bool {
        let direction = match get_bidi_class(wch) {
            BidiClass::L => Direction::Left,
            BidiClass::An
            | BidiClass::En
            | BidiClass::Nsm
            | BidiClass::Cs
            | BidiClass::Es
            | BidiClass::Et
            | BidiClass::Bn => Direction::LeftWeak,
            BidiClass::R | BidiClass::Al => Direction::Right,
            _ => Direction::Neutral,
        };

        let change_direction = direction != self.current_segment.direction;
        if change_direction {
            self.start_new_segment(direction);
        }

        self.current_segment.count += 1;
        change_direction
    }

    /// `CFX_BidiChar::EndChar`: call this after the last character has been
    /// appended. [`append_char`](Self::append_char) must not be called after
    /// this.
    ///
    /// Returns true if there is still a segment to process.
    pub fn end_char(&mut self) -> bool {
        self.start_new_segment(Direction::Neutral);
        self.last_segment.count > 0
    }

    /// `CFX_BidiChar::GetSegmentInfo`: call after a change in direction is
    /// indicated by the above to get information about the segment to
    /// process.
    pub fn get_segment_info(&self) -> &Segment {
        &self.last_segment
    }

    /// `CFX_BidiChar::StartNewSegment`
    fn start_new_segment(&mut self, direction: Direction) {
        self.last_segment = self.current_segment;
        self.current_segment.start += self.current_segment.count;
        self.current_segment.count = 0;
        self.current_segment.direction = direction;
    }
}

/// `CFX_BidiString`: the segments of a string, in the order in which they
/// are to be read.
///
/// Unlike the original it does not keep a reference to the string, which the
/// original does not use after its constructor either.
#[derive(Debug, Clone)]
pub struct BidiString {
    order: Vec<Segment>,
    overall_direction: Direction,
}

impl BidiString {
    /// `CFX_BidiString::CFX_BidiString`: constructs a `BidiString` with
    /// configurable automatic bidi ordering.
    ///
    /// When `auto_order` is true, the overall reading direction of the line
    /// and its internal segment order are automatically flipped to
    /// right-to-left if the number of R2L segments strictly exceeds the
    /// number of L2R segments. When `auto_order` is false, this heuristic is
    /// skipped, and segments remain in their logical input order unless
    /// [`set_overall_direction_right`](Self::set_overall_direction_right) is
    /// called.
    pub fn new(str: &str, auto_order: bool) -> Self {
        let mut this = BidiString {
            order: Vec::new(),
            overall_direction: Direction::Left,
        };
        let mut bidi = BidiChar::new();
        for c in str.chars() {
            if bidi.append_char(c) {
                this.order.push(*bidi.get_segment_info());
            }
        }
        if bidi.end_char() {
            this.order.push(*bidi.get_segment_info());
        }

        if !auto_order {
            return this;
        }

        let count = |direction: Direction| {
            this.order
                .iter()
                .filter(|seg| seg.direction == direction)
                .count()
        };
        let r2l = count(Direction::Right);
        let l2r = count(Direction::Left);

        if r2l > l2r {
            this.set_overall_direction_right();
        }
        this
    }

    /// `CFX_BidiString::OverallDirection`: the overall direction is always
    /// [`Direction::Left`] or [`Direction::Right`], never neutral.
    pub fn overall_direction(&self) -> Direction {
        debug_assert_ne!(self.overall_direction, Direction::Neutral);
        debug_assert_ne!(self.overall_direction, Direction::LeftWeak);
        self.overall_direction
    }

    /// `CFX_BidiString::SetOverallDirectionRight`: forces the overall
    /// direction to be R2L regardless of what was detected.
    pub fn set_overall_direction_right(&mut self) {
        if self.overall_direction != Direction::Right {
            self.order.reverse();
            self.overall_direction = Direction::Right;
        }
    }

    /// `CFX_BidiString::begin` to `CFX_BidiString::end`: the segments in
    /// reading order.
    pub fn segments(&self) -> &[Segment] {
        &self.order
    }

    /// `CFX_BidiString::begin`: an iterator over the segments in reading
    /// order.
    pub fn iter(&self) -> std::slice::Iter<'_, Segment> {
        self.order.iter()
    }
}

impl<'a> IntoIterator for &'a BidiString {
    type Item = &'a Segment;
    type IntoIter = std::slice::Iter<'a, Segment>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fxcrt/fx_bidi_unittest.cpp

    use super::*;

    const NEUTRAL_CHAR: char = ' '; // 32
    const LEFT_CHAR: char = 'A'; // 65
    const RIGHT_CHAR: char = 'א'; // 1488
    const LEFT_WEAK_CHAR: char = '.'; // 46

    const _: () = {
        assert!(NEUTRAL_CHAR as u32 == 32);
        assert!(LEFT_CHAR as u32 == 65);
        assert!(RIGHT_CHAR as u32 == 1488);
        assert!(LEFT_WEAK_CHAR as u32 == 46);
    };

    fn string(chars: &[char]) -> String {
        chars.iter().collect()
    }

    /// The next segment, which the test expects to be there (`ASSERT_NE(it,
    /// bidi.end())` followed by `++it`).
    #[track_caller]
    fn next<'a>(it: &mut std::slice::Iter<'a, Segment>) -> &'a Segment {
        it.next().expect("a segment")
    }

    #[test]
    fn bidi_char_empty() {
        let mut bidi = BidiChar::new();

        let info = *bidi.get_segment_info();
        assert_eq!(Direction::Neutral, info.direction);
        assert_eq!(0, info.start);
        assert_eq!(0, info.count);
        assert!(!bidi.end_char());
    }

    #[test]
    fn bidi_char_left() {
        let mut bidi = BidiChar::new();

        assert!(bidi.append_char(LEFT_CHAR));
        let info = *bidi.get_segment_info();
        assert_eq!(0, info.start);
        assert_eq!(0, info.count);

        assert!(!bidi.append_char(LEFT_CHAR));
        assert!(!bidi.append_char(LEFT_CHAR));

        let info = *bidi.get_segment_info();
        assert_eq!(Direction::Neutral, info.direction);
        assert_eq!(0, info.start);
        assert_eq!(0, info.count);

        assert!(bidi.end_char());
        let info = *bidi.get_segment_info();
        assert_eq!(Direction::Left, info.direction);
        assert_eq!(0, info.start);
        assert_eq!(3, info.count);

        assert!(!bidi.end_char());
    }

    #[test]
    fn bidi_char_left_neutral_right() {
        let mut bidi = BidiChar::new();

        assert!(bidi.append_char(LEFT_CHAR));
        let info = *bidi.get_segment_info();
        assert_eq!(0, info.start);
        assert_eq!(0, info.count);

        assert!(!bidi.append_char(LEFT_CHAR));
        assert!(!bidi.append_char(LEFT_CHAR));
        assert!(bidi.append_char(NEUTRAL_CHAR));
        let info = *bidi.get_segment_info();
        assert_eq!(0, info.start);
        assert_eq!(3, info.count);

        assert!(!bidi.append_char(NEUTRAL_CHAR));
        assert!(!bidi.append_char(NEUTRAL_CHAR));
        assert!(!bidi.append_char(NEUTRAL_CHAR));
        assert!(bidi.append_char(RIGHT_CHAR));
        let info = *bidi.get_segment_info();
        assert_eq!(Direction::Neutral, info.direction);
        assert_eq!(3, info.start);
        assert_eq!(4, info.count);

        assert!(bidi.end_char());
        let info = *bidi.get_segment_info();
        assert_eq!(Direction::Right, info.direction);
        assert_eq!(7, info.start);
        assert_eq!(1, info.count);

        assert!(!bidi.end_char());
    }

    #[test]
    fn bidi_char_left_left_weak_right() {
        let mut bidi = BidiChar::new();

        assert!(bidi.append_char(LEFT_CHAR));
        let info = *bidi.get_segment_info();
        assert_eq!(0, info.start);
        assert_eq!(0, info.count);

        assert!(!bidi.append_char(LEFT_CHAR));
        assert!(!bidi.append_char(LEFT_CHAR));
        assert!(bidi.append_char(LEFT_WEAK_CHAR));
        let info = *bidi.get_segment_info();
        assert_eq!(0, info.start);
        assert_eq!(3, info.count);

        assert!(!bidi.append_char(LEFT_WEAK_CHAR));
        assert!(!bidi.append_char(LEFT_WEAK_CHAR));
        assert!(!bidi.append_char(LEFT_WEAK_CHAR));
        assert!(bidi.append_char(RIGHT_CHAR));
        let info = *bidi.get_segment_info();
        assert_eq!(Direction::LeftWeak, info.direction);
        assert_eq!(3, info.start);
        assert_eq!(4, info.count);

        assert!(bidi.end_char());
        let info = *bidi.get_segment_info();
        assert_eq!(Direction::Right, info.direction);
        assert_eq!(7, info.start);
        assert_eq!(1, info.count);

        assert!(!bidi.end_char());
    }

    #[test]
    fn bidi_char_left_right_left() {
        let mut bidi = BidiChar::new();

        assert!(bidi.append_char(LEFT_CHAR));
        let info = *bidi.get_segment_info();
        assert_eq!(0, info.start);
        assert_eq!(0, info.count);

        assert!(!bidi.append_char(LEFT_CHAR));
        assert!(!bidi.append_char(LEFT_CHAR));
        assert!(bidi.append_char(RIGHT_CHAR));
        let info = *bidi.get_segment_info();
        assert_eq!(0, info.start);
        assert_eq!(3, info.count);

        assert!(!bidi.append_char(RIGHT_CHAR));
        assert!(!bidi.append_char(RIGHT_CHAR));
        assert!(!bidi.append_char(RIGHT_CHAR));
        assert!(bidi.append_char(LEFT_CHAR));
        let info = *bidi.get_segment_info();
        assert_eq!(Direction::Right, info.direction);
        assert_eq!(3, info.start);
        assert_eq!(4, info.count);

        assert!(bidi.end_char());
        let info = *bidi.get_segment_info();
        assert_eq!(Direction::Left, info.direction);
        assert_eq!(7, info.start);
        assert_eq!(1, info.count);

        assert!(!bidi.end_char());
    }

    #[test]
    fn bidi_string_empty() {
        let bidi = BidiString::new("", /*auto_order=*/ true);
        assert_eq!(Direction::Left, bidi.overall_direction());
        assert!(bidi.iter().next().is_none());
        assert!(bidi.segments().is_empty());
    }

    #[test]
    fn bidi_string_all_neutral() {
        {
            let str = string(&[NEUTRAL_CHAR]);
            let bidi = BidiString::new(&str, /*auto_order=*/ true);
            assert_eq!(Direction::Left, bidi.overall_direction());

            let mut it = bidi.iter();
            let seg = next(&mut it);
            assert_eq!(0, seg.start);
            assert_eq!(1, seg.count);
            assert_eq!(Direction::Neutral, seg.direction);
            assert!(it.next().is_none());
        }
        {
            let str = string(&[NEUTRAL_CHAR, NEUTRAL_CHAR, NEUTRAL_CHAR]);
            let bidi = BidiString::new(&str, /*auto_order=*/ true);
            assert_eq!(Direction::Left, bidi.overall_direction());

            let mut it = bidi.iter();
            let seg = next(&mut it);
            assert_eq!(0, seg.start);
            assert_eq!(3, seg.count);
            assert_eq!(Direction::Neutral, seg.direction);
            assert!(it.next().is_none());
        }
    }

    #[test]
    fn bidi_string_all_left() {
        {
            let str = string(&[LEFT_CHAR]);
            let bidi = BidiString::new(&str, /*auto_order=*/ true);
            assert_eq!(Direction::Left, bidi.overall_direction());

            let mut it = bidi.iter();
            let seg = next(&mut it);
            assert_eq!(0, seg.start);
            assert_eq!(0, seg.count);
            assert_eq!(Direction::Neutral, seg.direction);

            let seg = next(&mut it);
            assert_eq!(0, seg.start);
            assert_eq!(1, seg.count);
            assert_eq!(Direction::Left, seg.direction);

            assert!(it.next().is_none());
        }
        {
            let str = string(&[LEFT_CHAR, LEFT_CHAR, LEFT_CHAR]);
            let bidi = BidiString::new(&str, /*auto_order=*/ true);
            assert_eq!(Direction::Left, bidi.overall_direction());

            let mut it = bidi.iter();
            let seg = next(&mut it);
            assert_eq!(0, seg.start);
            assert_eq!(0, seg.count);
            assert_eq!(Direction::Neutral, seg.direction);

            let seg = next(&mut it);
            assert_eq!(0, seg.start);
            assert_eq!(3, seg.count);
            assert_eq!(Direction::Left, seg.direction);

            assert!(it.next().is_none());
        }
    }

    #[test]
    fn bidi_string_all_left_weak() {
        {
            let str = string(&[LEFT_WEAK_CHAR]);
            let bidi = BidiString::new(&str, /*auto_order=*/ true);
            assert_eq!(Direction::Left, bidi.overall_direction());

            let mut it = bidi.iter();
            let seg = next(&mut it);
            assert_eq!(0, seg.start);
            assert_eq!(0, seg.count);
            assert_eq!(Direction::Neutral, seg.direction);

            let seg = next(&mut it);
            assert_eq!(0, seg.start);
            assert_eq!(1, seg.count);
            assert_eq!(Direction::LeftWeak, seg.direction);

            assert!(it.next().is_none());
        }
        {
            let str = string(&[LEFT_WEAK_CHAR, LEFT_WEAK_CHAR, LEFT_WEAK_CHAR]);
            let bidi = BidiString::new(&str, /*auto_order=*/ true);
            assert_eq!(Direction::Left, bidi.overall_direction());

            let mut it = bidi.iter();
            let seg = next(&mut it);
            assert_eq!(0, seg.start);
            assert_eq!(0, seg.count);
            assert_eq!(Direction::Neutral, seg.direction);

            let seg = next(&mut it);
            assert_eq!(0, seg.start);
            assert_eq!(3, seg.count);
            assert_eq!(Direction::LeftWeak, seg.direction);

            assert!(it.next().is_none());
        }
    }

    #[test]
    fn bidi_string_all_right() {
        {
            let str = string(&[RIGHT_CHAR]);
            let bidi = BidiString::new(&str, /*auto_order=*/ true);
            assert_eq!(Direction::Right, bidi.overall_direction());

            let mut it = bidi.iter();
            let seg = next(&mut it);
            assert_eq!(0, seg.start);
            assert_eq!(1, seg.count);
            assert_eq!(Direction::Right, seg.direction);

            let seg = next(&mut it);
            assert_eq!(0, seg.start);
            assert_eq!(0, seg.count);
            assert_eq!(Direction::Neutral, seg.direction);

            assert!(it.next().is_none());
        }
        {
            let str = string(&[RIGHT_CHAR, RIGHT_CHAR, RIGHT_CHAR]);
            let bidi = BidiString::new(&str, /*auto_order=*/ true);
            assert_eq!(Direction::Right, bidi.overall_direction());

            let mut it = bidi.iter();
            let seg = next(&mut it);
            assert_eq!(0, seg.start);
            assert_eq!(3, seg.count);
            assert_eq!(Direction::Right, seg.direction);

            let seg = next(&mut it);
            assert_eq!(0, seg.start);
            assert_eq!(0, seg.count);
            assert_eq!(Direction::Neutral, seg.direction);

            assert!(it.next().is_none());
        }
    }

    #[test]
    fn bidi_string_left_neutral_left_right() {
        let str = string(&[LEFT_CHAR, NEUTRAL_CHAR, LEFT_CHAR, RIGHT_CHAR]);
        let bidi = BidiString::new(&str, /*auto_order=*/ true);
        assert_eq!(Direction::Left, bidi.overall_direction());

        let mut it = bidi.iter();
        let seg = next(&mut it);
        assert_eq!(0, seg.start);
        assert_eq!(0, seg.count);
        assert_eq!(Direction::Neutral, seg.direction);

        let seg = next(&mut it);
        assert_eq!(0, seg.start);
        assert_eq!(1, seg.count);
        assert_eq!(Direction::Left, seg.direction);

        let seg = next(&mut it);
        assert_eq!(1, seg.start);
        assert_eq!(1, seg.count);
        assert_eq!(Direction::Neutral, seg.direction);

        let seg = next(&mut it);
        assert_eq!(2, seg.start);
        assert_eq!(1, seg.count);
        assert_eq!(Direction::Left, seg.direction);

        let seg = next(&mut it);
        assert_eq!(3, seg.start);
        assert_eq!(1, seg.count);
        assert_eq!(Direction::Right, seg.direction);

        assert!(it.next().is_none());
    }

    #[test]
    fn bidi_string_right_neutral_left_right() {
        let str = string(&[RIGHT_CHAR, NEUTRAL_CHAR, LEFT_CHAR, RIGHT_CHAR]);
        let bidi = BidiString::new(&str, /*auto_order=*/ true);
        assert_eq!(Direction::Right, bidi.overall_direction());

        let mut it = bidi.iter();
        let seg = next(&mut it);
        assert_eq!(3, seg.start);
        assert_eq!(1, seg.count);
        assert_eq!(Direction::Right, seg.direction);

        let seg = next(&mut it);
        assert_eq!(2, seg.start);
        assert_eq!(1, seg.count);
        assert_eq!(Direction::Left, seg.direction);

        let seg = next(&mut it);
        assert_eq!(1, seg.start);
        assert_eq!(1, seg.count);
        assert_eq!(Direction::Neutral, seg.direction);

        let seg = next(&mut it);
        assert_eq!(0, seg.start);
        assert_eq!(1, seg.count);
        assert_eq!(Direction::Right, seg.direction);

        let seg = next(&mut it);
        assert_eq!(0, seg.start);
        assert_eq!(0, seg.count);
        assert_eq!(Direction::Neutral, seg.direction);

        assert!(it.next().is_none());
    }

    #[test]
    fn bidi_string_right_left_weak_left_right() {
        let str = string(&[RIGHT_CHAR, LEFT_WEAK_CHAR, LEFT_CHAR, RIGHT_CHAR]);
        let bidi = BidiString::new(&str, /*auto_order=*/ true);
        assert_eq!(Direction::Right, bidi.overall_direction());

        let mut it = bidi.iter();
        let seg = next(&mut it);
        assert_eq!(3, seg.start);
        assert_eq!(1, seg.count);
        assert_eq!(Direction::Right, seg.direction);

        let seg = next(&mut it);
        assert_eq!(2, seg.start);
        assert_eq!(1, seg.count);
        assert_eq!(Direction::Left, seg.direction);

        let seg = next(&mut it);
        assert_eq!(1, seg.start);
        assert_eq!(1, seg.count);
        assert_eq!(Direction::LeftWeak, seg.direction);

        let seg = next(&mut it);
        assert_eq!(0, seg.start);
        assert_eq!(1, seg.count);
        assert_eq!(Direction::Right, seg.direction);

        let seg = next(&mut it);
        assert_eq!(0, seg.start);
        assert_eq!(0, seg.count);
        assert_eq!(Direction::Neutral, seg.direction);

        assert!(it.next().is_none());
    }

    #[test]
    fn bidi_string_reverse() {
        let str = string(&[
            LEFT_CHAR,
            NEUTRAL_CHAR,
            RIGHT_CHAR,
            LEFT_WEAK_CHAR,
            LEFT_CHAR,
        ]);
        let mut bidi = BidiString::new(&str, /*auto_order=*/ true);
        assert_eq!(Direction::Left, bidi.overall_direction());
        bidi.set_overall_direction_right();

        let mut it = bidi.iter();
        let seg = next(&mut it);
        assert_eq!(4, seg.start);
        assert_eq!(1, seg.count);
        assert_eq!(Direction::Left, seg.direction);

        let seg = next(&mut it);
        assert_eq!(3, seg.start);
        assert_eq!(1, seg.count);
        assert_eq!(Direction::LeftWeak, seg.direction);

        let seg = next(&mut it);
        assert_eq!(2, seg.start);
        assert_eq!(1, seg.count);
        assert_eq!(Direction::Right, seg.direction);

        let seg = next(&mut it);
        assert_eq!(1, seg.start);
        assert_eq!(1, seg.count);
        assert_eq!(Direction::Neutral, seg.direction);

        let seg = next(&mut it);
        assert_eq!(0, seg.start);
        assert_eq!(1, seg.count);
        assert_eq!(Direction::Left, seg.direction);

        let seg = next(&mut it);
        assert_eq!(0, seg.start);
        assert_eq!(0, seg.count);
        assert_eq!(Direction::Neutral, seg.direction);

        assert!(it.next().is_none());
    }

    #[test]
    fn bidi_string_left_right_equal() {
        let str = string(&[LEFT_CHAR, RIGHT_CHAR]);
        let bidi = BidiString::new(&str, /*auto_order=*/ true);
        assert_eq!(Direction::Left, bidi.overall_direction());

        let mut it = bidi.iter();
        let seg = next(&mut it);
        assert_eq!(0, seg.start);
        assert_eq!(0, seg.count);
        assert_eq!(Direction::Neutral, seg.direction);

        let seg = next(&mut it);
        assert_eq!(0, seg.start);
        assert_eq!(1, seg.count);
        assert_eq!(Direction::Left, seg.direction);

        let seg = next(&mut it);
        assert_eq!(1, seg.start);
        assert_eq!(1, seg.count);
        assert_eq!(Direction::Right, seg.direction);

        assert!(it.next().is_none());
    }

    #[test]
    fn bidi_string_no_auto_order() {
        // Line with 2 RTL and 1 LTR segments.
        let str = string(&[
            RIGHT_CHAR,
            RIGHT_CHAR,
            NEUTRAL_CHAR,
            LEFT_CHAR,
            NEUTRAL_CHAR,
            RIGHT_CHAR,
        ]);
        let bidi = BidiString::new(&str, /*auto_order=*/ false);
        assert_eq!(Direction::Left, bidi.overall_direction());

        let mut it = bidi.iter();
        let seg = next(&mut it);
        assert_eq!(0, seg.start);
        assert_eq!(0, seg.count);
        assert_eq!(Direction::Neutral, seg.direction);

        let seg = next(&mut it);
        assert_eq!(0, seg.start);
        assert_eq!(2, seg.count);
        assert_eq!(Direction::Right, seg.direction);

        let seg = next(&mut it);
        assert_eq!(2, seg.start);
        assert_eq!(1, seg.count);
        assert_eq!(Direction::Neutral, seg.direction);

        let seg = next(&mut it);
        assert_eq!(3, seg.start);
        assert_eq!(1, seg.count);
        assert_eq!(Direction::Left, seg.direction);

        let seg = next(&mut it);
        assert_eq!(4, seg.start);
        assert_eq!(1, seg.count);
        assert_eq!(Direction::Neutral, seg.direction);

        let seg = next(&mut it);
        assert_eq!(5, seg.start);
        assert_eq!(1, seg.count);
        assert_eq!(Direction::Right, seg.direction);

        assert!(it.next().is_none());
    }

    // Not in the original: positions count characters, not bytes, and a
    // `BidiString` can be walked with `for`.
    #[test]
    fn bidi_string_positions_are_characters() {
        let bidi = BidiString::new("אב é😀", /*auto_order=*/ false);
        let segments: Vec<Segment> = (&bidi).into_iter().copied().collect();
        assert_eq!(bidi.segments(), segments);
        let expected = [
            (0, 0, Direction::Neutral),
            (0, 2, Direction::Right),
            (2, 1, Direction::Neutral),
            (3, 1, Direction::Left),
            // Outside the Basic Multilingual Plane every character is ON.
            (4, 1, Direction::Neutral),
        ];
        assert_eq!(expected.len(), segments.len());
        for (seg, (start, count, direction)) in segments.iter().zip(expected) {
            assert_eq!(
                (start, count, direction),
                (seg.start, seg.count, seg.direction)
            );
        }
    }
}
