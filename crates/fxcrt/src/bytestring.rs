// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcrt/bytestring.cpp, bytestring.h,
// string_template.cpp, string_template.h, string_view_template.h, and
// `FloatToDecimal` of stream_write_utils.cpp

//! Byte strings: PDF names, dictionary keys and string objects are bytes, not
//! text.
//!
//! `ByteString` owns its bytes. PDFium's copy-on-write sharing of the buffer
//! is not kept (`clone` copies), and neither is the NUL terminator.
//! `ByteStringView` is `&[u8]`; what it has beyond a slice is in
//! [`ByteStringViewExt`]. Everything that PDFium converts to a view without
//! saying so (a string, a literal, one character) implements
//! [`AsByteStringView`], so that `find(b'/')`, `find("ab")` and `find(&other)`
//! all work as they do in C++.
//!
//! Left out: `ByteString::Format` and `FormatV` (use `format!`), `GetBuffer`
//! and `ReleaseBuffer`, `c_str` and the spans with a terminator, the
//! reference count, and `ByteStringPool`.

use std::borrow::Borrow;
use std::cmp::Ordering;
use std::fmt;
use std::ops::{Add, AddAssign, Deref};

use crate::extension::fxsys_towlower;

/// `ByteStringView` (`StringViewTemplate<char>`): a borrowed byte string.
pub type ByteStringView<'a> = &'a [u8];

/// `kTrimChars`: what `TrimWhitespace` removes.
pub const TRIM_CHARS: &[u8] = b"\x09\x0a\x0b\x0c\x0d\x20";

/// What can be passed where PDFium takes a `ByteStringView`: PDFium's
/// implicit conversions to a view. One byte is a view of length one.
pub trait AsByteStringView {
    fn as_byte_string_view(&self) -> &[u8];
}

impl AsByteStringView for u8 {
    #[inline]
    fn as_byte_string_view(&self) -> &[u8] {
        std::slice::from_ref(self)
    }
}

impl AsByteStringView for [u8] {
    #[inline]
    fn as_byte_string_view(&self) -> &[u8] {
        self
    }
}

impl<const N: usize> AsByteStringView for [u8; N] {
    #[inline]
    fn as_byte_string_view(&self) -> &[u8] {
        self
    }
}

impl AsByteStringView for str {
    #[inline]
    fn as_byte_string_view(&self) -> &[u8] {
        self.as_bytes()
    }
}

impl AsByteStringView for String {
    #[inline]
    fn as_byte_string_view(&self) -> &[u8] {
        self.as_bytes()
    }
}

impl AsByteStringView for Vec<u8> {
    #[inline]
    fn as_byte_string_view(&self) -> &[u8] {
        self
    }
}

impl AsByteStringView for ByteString {
    #[inline]
    fn as_byte_string_view(&self) -> &[u8] {
        &self.0
    }
}

impl<T: AsByteStringView + ?Sized> AsByteStringView for &T {
    #[inline]
    fn as_byte_string_view(&self) -> &[u8] {
        (**self).as_byte_string_view()
    }
}

/// `fxcrt::spanpos`: the position of the first occurrence of `needle` in
/// `haystack`. An empty needle is never found.
fn spanpos(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// The methods of `ByteStringView` (`StringViewTemplate<char>`) that a slice
/// does not have. `IsEmpty`, `GetLength`, the comparisons and the iterators
/// are those of the slice.
pub trait ByteStringViewExt {
    /// `GetID`: the first four bytes as a big-endian number, padded with
    /// zero bytes at the end.
    fn get_id(&self) -> u32;

    /// `Front`: the first byte, or NUL when the view is empty.
    fn front(&self) -> u8;

    /// `Back`: the last byte, or NUL when the view is empty.
    fn back(&self) -> u8;

    /// `Find(CharType ch)`
    fn find_char(&self, ch: u8) -> Option<usize>;

    /// `Substr(size_t first, size_t count)`: `count` bytes from `first`. Out
    /// of range arguments give an empty view; the count is not clamped.
    fn substr(&self, first: usize, count: usize) -> &[u8];

    /// `Substr(size_t offset)`: the view from `offset` on, or an empty view
    /// when `offset` is not in the view.
    fn substr_from(&self, offset: usize) -> &[u8];

    /// `First`: the first `count` bytes, or an empty view when there are
    /// fewer. (A slice's own `first` is something else.)
    fn first_n(&self, count: usize) -> &[u8];

    /// `Last`: the last `count` bytes, or an empty view when there are fewer.
    fn last_n(&self, count: usize) -> &[u8];

    /// `TrimmedRight`: the view without the bytes `ch` at its end.
    fn trimmed_right(&self, ch: u8) -> &[u8];

    /// `EqualsASCII`: equal to `that`, and all ASCII.
    fn equals_ascii(&self, that: &[u8]) -> bool;

    /// `EqualsASCIINoCase`: equal to `that` when the case of ASCII letters
    /// is ignored, and all ASCII.
    fn equals_ascii_no_case(&self, that: &[u8]) -> bool;
}

impl ByteStringViewExt for [u8] {
    fn get_id(&self) -> u32 {
        if self.is_empty() {
            return 0;
        }
        let size = self.len().min(4);
        let mut strid: u32 = 0;
        for &b in &self[..size] {
            strid = strid * 256 + b as u32;
        }
        strid << ((4 - size) * 8)
    }

    #[inline]
    fn front(&self) -> u8 {
        self.first().copied().unwrap_or(0)
    }

    #[inline]
    fn back(&self) -> u8 {
        self.last().copied().unwrap_or(0)
    }

    #[inline]
    fn find_char(&self, ch: u8) -> Option<usize> {
        self.iter().position(|&b| b == ch)
    }

    fn substr(&self, first: usize, count: usize) -> &[u8] {
        if first >= self.len() {
            return &[];
        }
        if count == 0 || count > self.len() {
            return &[];
        }
        // `!IsValidIndex(first + count - 1)`
        match first.checked_add(count) {
            Some(end) if end <= self.len() => &self[first..end],
            _ => &[],
        }
    }

    #[inline]
    fn substr_from(&self, offset: usize) -> &[u8] {
        // Unsigned underflow is well-defined and out-of-range is handled by
        // substr().
        self.substr(offset, self.len().wrapping_sub(offset))
    }

    #[inline]
    fn first_n(&self, count: usize) -> &[u8] {
        self.substr(0, count)
    }

    #[inline]
    fn last_n(&self, count: usize) -> &[u8] {
        // Unsigned underflow is well-defined and out-of-range is handled by
        // substr().
        self.substr(self.len().wrapping_sub(count), count)
    }

    fn trimmed_right(&self, ch: u8) -> &[u8] {
        let mut pos = self.len();
        while pos > 0 && self[pos - 1] == ch {
            pos -= 1;
        }
        &self[..pos]
    }

    fn equals_ascii(&self, that: &[u8]) -> bool {
        self.len() == that.len() && self.iter().zip(that).all(|(&c, &t)| c <= 127 && c == t)
    }

    fn equals_ascii_no_case(&self, that: &[u8]) -> bool {
        self.len() == that.len()
            && self
                .iter()
                .zip(that)
                .all(|(&c, &t)| c <= 127 && c.eq_ignore_ascii_case(&t))
    }
}

/// `ByteString`: an owned string of bytes.
///
/// The order is that of `Compare` and `operator<`: byte by byte as unsigned
/// values, a prefix before the longer string. With `Borrow<[u8]>` a map keyed
/// by `ByteString` can be searched with a `&[u8]`.
#[derive(Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ByteString(Vec<u8>);

impl ByteString {
    /// `ByteString()`: the empty string.
    #[inline]
    pub const fn new() -> Self {
        ByteString(Vec::new())
    }

    /// `ByteString(char ch)`: a string of one byte.
    #[inline]
    pub fn from_char(ch: u8) -> Self {
        ByteString(vec![ch])
    }

    /// `ByteString(const std::initializer_list<ByteStringView>& list)`: the
    /// views one after the other.
    pub fn from_views(list: &[&[u8]]) -> Self {
        ByteString(list.concat())
    }

    /// `FormatInteger`: the number in decimal (`%d`).
    pub fn format_integer(i: i32) -> Self {
        ByteString(i.to_string().into_bytes())
    }

    /// `WriteFloat` and `FloatToDecimal` (stream_write_utils.cpp), which is
    /// what `CPDF_Number::GetString` writes a real number with; this version
    /// of PDFium has no `ByteString::FormatFloat`.
    ///
    /// The result is the shortest decimal that reads back as the same float,
    /// in the form `[-]?([0-9]*\.)?[0-9]+`: no exponent and no zero before
    /// the point. Infinities become the largest finite floats and NaN
    /// becomes 0.
    ///
    /// PDFium takes the digits from dragonbox, this port from Rust's float
    /// formatting. Both give the shortest digits that round-trip and, among
    /// those, the closest to the value. If two are, dragonbox takes the even
    /// one.
    pub fn format_float(value: f32) -> Self {
        // `kMaximumFloatToDecimalLength`, with the terminating NUL.
        const MAXIMUM_FLOAT_TO_DECIMAL_LENGTH: usize = 49;

        if value.is_nan() || value == 0.0 {
            // NAN is unsupported in PDF. Always output a valid number.
            // Also catch zero here, as a special case.
            return ByteString::from("0");
        }
        let mut value = value;
        if value == f32::INFINITY {
            value = f32::MAX;
        } else if value == f32::NEG_INFINITY {
            value = f32::MIN;
        }

        let mut output = Vec::with_capacity(MAXIMUM_FLOAT_TO_DECIMAL_LENGTH);
        if value < 0.0 {
            output.push(b'-');
            value = -value;
        }

        // `jkj::dragonbox::to_decimal` with trailing zeros removed: the
        // significand's digits and the decimal exponent of its last digit.
        // The shortest form of Rust rounds up between two that are as close;
        // with a number of digits it takes the even one.
        let shortest = format!("{value:e}");
        let num_decimals = shortest.split_once('.').map_or(0, |(_, rest)| {
            rest.bytes().take_while(u8::is_ascii_digit).count()
        });
        let scientific = format!("{value:.num_decimals$e}");
        let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
        let digits: Vec<u8> = mantissa.bytes().filter(u8::is_ascii_digit).collect();
        let num_digits = digits.len() as i32;
        let exponent = exponent.parse::<i32>().unwrap_or(0) - (num_digits - 1);

        if exponent >= 0 {
            output.extend_from_slice(&digits);
            output.extend(std::iter::repeat_n(b'0', exponent as usize));
        } else {
            let places_before_decimal = num_digits + exponent;
            if places_before_decimal > 0 {
                let (before, after) = digits.split_at(places_before_decimal as usize);
                output.extend_from_slice(before);
                output.push(b'.');
                output.extend_from_slice(after);
            } else {
                output.push(b'.');
                output.extend(std::iter::repeat_n(b'0', (-places_before_decimal) as usize));
                for &digit in &digits {
                    output.push(digit);
                    if output.len() + 1 >= MAXIMUM_FLOAT_TO_DECIMAL_LENGTH {
                        break;
                    }
                }
            }
        }
        ByteString(output)
    }

    /// `AsStringView`, `span`, `unsigned_span`: the bytes.
    #[inline]
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// The bytes, giving up the string.
    #[inline]
    pub fn into_bytes(self) -> Vec<u8> {
        self.0
    }

    /// `GetLength`
    #[inline]
    pub fn get_length(&self) -> usize {
        self.0.len()
    }

    /// `IsEmpty`
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// `IsValidIndex`
    #[inline]
    pub fn is_valid_index(&self, index: usize) -> bool {
        index < self.0.len()
    }

    /// `IsValidLength`
    #[inline]
    pub fn is_valid_length(&self, length: usize) -> bool {
        length <= self.0.len()
    }

    /// `Front`: the first byte, or NUL when the string is empty.
    #[inline]
    pub fn front(&self) -> u8 {
        self.0.front()
    }

    /// `Back`: the last byte, or NUL when the string is empty.
    #[inline]
    pub fn back(&self) -> u8 {
        self.0.back()
    }

    /// `Compare`: the order of the two strings, byte by byte as unsigned
    /// values.
    pub fn compare(&self, str: impl AsByteStringView) -> Ordering {
        self.0.as_slice().cmp(str.as_byte_string_view())
    }

    /// `EqualNoCase`: equal when the case of ASCII letters is ignored.
    pub fn equal_no_case(&self, str: impl AsByteStringView) -> bool {
        self.0.eq_ignore_ascii_case(str.as_byte_string_view())
    }

    /// `EqualsASCII`: equal to `that`, and all ASCII.
    pub fn equals_ascii(&self, that: impl AsByteStringView) -> bool {
        self.0.equals_ascii(that.as_byte_string_view())
    }

    /// `EqualsASCIINoCase`: equal to `that` when the case of ASCII letters
    /// is ignored, and all ASCII.
    pub fn equals_ascii_no_case(&self, that: impl AsByteStringView) -> bool {
        self.0.equals_ascii_no_case(that.as_byte_string_view())
    }

    /// `GetID`: the first four bytes as a big-endian number, padded with
    /// zero bytes at the end.
    #[inline]
    pub fn get_id(&self) -> u32 {
        self.0.get_id()
    }

    /// `clear`
    #[inline]
    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// `Reserve`: makes room for a string of `len` bytes.
    pub fn reserve(&mut self, len: usize) {
        self.0.reserve(len.saturating_sub(self.0.len()));
    }

    /// `Insert`: puts `ch` at `index` and returns the new length. An index
    /// past the end changes nothing.
    pub fn insert(&mut self, index: usize, ch: u8) -> usize {
        if !self.is_valid_length(index) {
            return self.0.len();
        }
        self.0.insert(index, ch);
        self.0.len()
    }

    /// `InsertAtFront`
    pub fn insert_at_front(&mut self, ch: u8) -> usize {
        self.insert(0, ch)
    }

    /// `InsertAtBack`
    pub fn insert_at_back(&mut self, ch: u8) -> usize {
        let len = self.0.len();
        self.insert(len, ch)
    }

    /// `Remove`: removes every `ch` and returns how many there were.
    pub fn remove(&mut self, ch: u8) -> usize {
        let before = self.0.len();
        self.0.retain(|&b| b != ch);
        before - self.0.len()
    }

    /// `Delete`: removes `count` bytes at `index` and returns the new
    /// length. A range that is not all inside the string changes nothing.
    pub fn delete(&mut self, index: usize, count: usize) -> usize {
        let old_length = self.0.len();
        if count == 0 || index > old_length {
            return old_length;
        }
        match index.checked_add(count) {
            Some(removal_length) if removal_length <= old_length => {
                self.0.drain(index..removal_length);
                self.0.len()
            }
            _ => old_length,
        }
    }

    /// `SetAt`: overwrites the byte at `index`. PDFium stops the process
    /// when the index is out of range; here nothing is changed.
    pub fn set_at(&mut self, index: usize, ch: u8) {
        if let Some(b) = self.0.get_mut(index) {
            *b = ch;
        }
    }

    /// `Find(StringView str, size_t start)` and `Find(T ch, size_t start)`
    /// with `start` 0: the position of the first occurrence. An empty
    /// needle is never found.
    pub fn find(&self, str: impl AsByteStringView) -> Option<usize> {
        self.find_at(str, 0)
    }

    /// `Find(StringView str, size_t start)` and `Find(T ch, size_t start)`:
    /// the position of the first occurrence at or after `start`.
    pub fn find_at(&self, str: impl AsByteStringView, start: usize) -> Option<usize> {
        if !self.is_valid_index(start) {
            return None;
        }
        spanpos(&self.0[start..], str.as_byte_string_view()).map(|pos| start + pos)
    }

    /// `ReverseFind`: the position of the last `ch`.
    pub fn reverse_find(&self, ch: u8) -> Option<usize> {
        self.0.iter().rposition(|&b| b == ch)
    }

    /// `Contains(StringView str, size_t start)` and `Contains(T ch, size_t
    /// start)` with `start` 0.
    pub fn contains(&self, str: impl AsByteStringView) -> bool {
        self.find(str).is_some()
    }

    /// `Contains(StringView str, size_t start)` and `Contains(T ch, size_t
    /// start)`.
    pub fn contains_at(&self, str: impl AsByteStringView, start: usize) -> bool {
        self.find_at(str, start).is_some()
    }

    /// `Replace`: replaces every occurrence of `oldstr` with `newstr`, from
    /// the left and without overlaps, and returns how many there were.
    pub fn replace(
        &mut self,
        oldstr: impl AsByteStringView,
        newstr: impl AsByteStringView,
    ) -> usize {
        let oldstr = oldstr.as_byte_string_view();
        let newstr = newstr.as_byte_string_view();
        if self.0.is_empty() || oldstr.is_empty() {
            return 0;
        }
        let mut count = 0;
        let mut result = Vec::new();
        let mut search = self.0.as_slice();
        while let Some(found) = spanpos(search, oldstr) {
            count += 1;
            result.extend_from_slice(&search[..found]);
            result.extend_from_slice(newstr);
            search = &search[found + oldstr.len()..];
        }
        if count == 0 {
            return 0;
        }
        result.extend_from_slice(search);
        self.0 = result;
        count
    }

    /// `Substr(size_t first, size_t count)`: `count` bytes from `first`. Out
    /// of range arguments give an empty string; the count is not clamped.
    pub fn substr(&self, first: usize, count: usize) -> ByteString {
        ByteString(self.0.substr(first, count).to_vec())
    }

    /// `Substr(size_t offset)`: the string from `offset` on.
    pub fn substr_from(&self, offset: usize) -> ByteString {
        ByteString(self.0.substr_from(offset).to_vec())
    }

    /// `First`: the first `count` bytes, or an empty string when there are
    /// fewer.
    pub fn first(&self, count: usize) -> ByteString {
        ByteString(self.0.first_n(count).to_vec())
    }

    /// `Last`: the last `count` bytes, or an empty string when there are
    /// fewer.
    pub fn last(&self, count: usize) -> ByteString {
        ByteString(self.0.last_n(count).to_vec())
    }

    /// `MakeLower` (`FXSYS_strlwr`): ASCII letters to lower case. As the C
    /// function does, it stops at the first NUL byte.
    pub fn make_lower(&mut self) {
        for b in self.0.iter_mut().take_while(|b| **b != 0) {
            b.make_ascii_lowercase();
        }
    }

    /// `MakeUpper` (`FXSYS_strupr`): ASCII letters to upper case. As the C
    /// function does, it stops at the first NUL byte.
    pub fn make_upper(&mut self) {
        for b in self.0.iter_mut().take_while(|b| **b != 0) {
            b.make_ascii_uppercase();
        }
    }

    /// `Trim(T ch)` and `Trim(StringView targets)`: removes the bytes that
    /// are in `targets` from both ends.
    pub fn trim(&mut self, targets: impl AsByteStringView) {
        let targets = targets.as_byte_string_view();
        self.trim_front(targets);
        self.trim_back(targets);
    }

    /// `TrimFront(T ch)` and `TrimFront(StringView targets)`
    pub fn trim_front(&mut self, targets: impl AsByteStringView) {
        let targets = targets.as_byte_string_view();
        let pos = self
            .0
            .iter()
            .position(|b| !targets.contains(b))
            .unwrap_or(self.0.len());
        self.0.drain(..pos);
    }

    /// `TrimBack(T ch)` and `TrimBack(StringView targets)`
    pub fn trim_back(&mut self, targets: impl AsByteStringView) {
        let targets = targets.as_byte_string_view();
        let pos = self
            .0
            .iter()
            .rposition(|b| !targets.contains(b))
            .map_or(0, |last| last + 1);
        self.0.truncate(pos);
    }

    /// `TrimWhitespace`: removes tab, line feed, vertical tab, form feed,
    /// carriage return and space from both ends.
    pub fn trim_whitespace(&mut self) {
        self.trim_whitespace_back();
        self.trim_whitespace_front();
    }

    /// `TrimWhitespaceFront`
    pub fn trim_whitespace_front(&mut self) {
        self.trim_front(TRIM_CHARS);
    }

    /// `TrimWhitespaceBack`
    pub fn trim_whitespace_back(&mut self) {
        self.trim_back(TRIM_CHARS);
    }
}

impl Deref for ByteString {
    type Target = [u8];

    #[inline]
    fn deref(&self) -> &[u8] {
        &self.0
    }
}

impl AsRef<[u8]> for ByteString {
    #[inline]
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

impl Borrow<[u8]> for ByteString {
    #[inline]
    fn borrow(&self) -> &[u8] {
        &self.0
    }
}

impl From<&[u8]> for ByteString {
    #[inline]
    fn from(bytes: &[u8]) -> Self {
        ByteString(bytes.to_vec())
    }
}

impl<const N: usize> From<&[u8; N]> for ByteString {
    #[inline]
    fn from(bytes: &[u8; N]) -> Self {
        ByteString(bytes.to_vec())
    }
}

impl From<Vec<u8>> for ByteString {
    #[inline]
    fn from(bytes: Vec<u8>) -> Self {
        ByteString(bytes)
    }
}

impl From<&str> for ByteString {
    #[inline]
    fn from(str: &str) -> Self {
        ByteString(str.as_bytes().to_vec())
    }
}

impl From<String> for ByteString {
    #[inline]
    fn from(str: String) -> Self {
        ByteString(str.into_bytes())
    }
}

impl From<ByteString> for Vec<u8> {
    #[inline]
    fn from(str: ByteString) -> Self {
        str.0
    }
}

impl FromIterator<u8> for ByteString {
    fn from_iter<I: IntoIterator<Item = u8>>(iter: I) -> Self {
        ByteString(iter.into_iter().collect())
    }
}

impl Extend<u8> for ByteString {
    fn extend<I: IntoIterator<Item = u8>>(&mut self, iter: I) {
        self.0.extend(iter);
    }
}

/// `operator+=` with a character, a string or a view.
impl<T: AsByteStringView> AddAssign<T> for ByteString {
    #[inline]
    fn add_assign(&mut self, rhs: T) {
        self.0.extend_from_slice(rhs.as_byte_string_view());
    }
}

/// `operator+`
impl<T: AsByteStringView> Add<T> for ByteString {
    type Output = ByteString;

    #[inline]
    fn add(mut self, rhs: T) -> ByteString {
        self += rhs;
        self
    }
}

/// `operator+`
impl<T: AsByteStringView> Add<T> for &ByteString {
    type Output = ByteString;

    fn add(self, rhs: T) -> ByteString {
        let rhs = rhs.as_byte_string_view();
        let mut result = Vec::with_capacity(self.0.len() + rhs.len());
        result.extend_from_slice(&self.0);
        result.extend_from_slice(rhs);
        ByteString(result)
    }
}

macro_rules! impl_eq {
    ($($t:ty => |$v:ident| $bytes:expr;)*) => {$(
        impl PartialEq<$t> for ByteString {
            #[inline]
            fn eq(&self, $v: &$t) -> bool {
                self.0.as_slice() == $bytes
            }
        }

        impl PartialEq<ByteString> for $t {
            #[inline]
            fn eq(&self, other: &ByteString) -> bool {
                let $v = self;
                other.0.as_slice() == $bytes
            }
        }
    )*};
}

impl_eq! {
    [u8] => |v| v;
    &[u8] => |v| *v;
    Vec<u8> => |v| v.as_slice();
    str => |v| v.as_bytes();
    &str => |v| v.as_bytes();
}

impl<const N: usize> PartialEq<[u8; N]> for ByteString {
    #[inline]
    fn eq(&self, other: &[u8; N]) -> bool {
        self.0.as_slice() == other.as_slice()
    }
}

impl<const N: usize> PartialEq<&[u8; N]> for ByteString {
    #[inline]
    fn eq(&self, other: &&[u8; N]) -> bool {
        self.0.as_slice() == other.as_slice()
    }
}

/// The bytes as text, with escapes for what is not printable ASCII.
impl fmt::Debug for ByteString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "\"{}\"", self.0.escape_ascii())
    }
}

/// `operator<<`: PDFium writes the bytes as they are. Here they are read as
/// UTF-8, with U+FFFD in place of what is not valid.
impl fmt::Display for ByteString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&String::from_utf8_lossy(&self.0))
    }
}

/// `FX_HashCode_GetA`
pub fn fx_hash_code_get_a(str: &[u8]) -> u32 {
    str.iter().fold(0u32, |hash, &c| {
        hash.wrapping_mul(31).wrapping_add(c as u32)
    })
}

/// `FX_HashCode_GetLoweredA`: with ASCII letters in lower case.
pub fn fx_hash_code_get_lowered_a(str: &[u8]) -> u32 {
    str.iter().fold(0u32, |hash, &c| {
        hash.wrapping_mul(31)
            .wrapping_add(c.to_ascii_lowercase() as u32)
    })
}

/// `FX_HashCode_GetAsIfW`: the hash `FX_HashCode_GetW` gives for the same
/// string in Latin-1.
pub fn fx_hash_code_get_as_if_w(str: &[u8]) -> u32 {
    str.iter().fold(0u32, |hash, &c| {
        hash.wrapping_mul(1313).wrapping_add(c as u32)
    })
}

/// `FX_HashCode_GetLoweredAsIfW`: the hash `FX_HashCode_GetLoweredW` gives
/// for the same string in Latin-1.
pub fn fx_hash_code_get_lowered_as_if_w(str: &[u8]) -> u32 {
    str.iter().fold(0u32, |hash, &c| {
        hash.wrapping_mul(1313)
            .wrapping_add(fxsys_towlower(char::from(c)) as u32)
    })
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fxcrt/bytestring_unittest.cpp, and the
    // `WriteFloat` test of stream_write_utils_unittest.cpp.
    //
    // Not ported, because they test what this port does not have: the
    // sharing of buffers (`Construct`, `Assign`, `RemoveCopies`,
    // `TrimFrontCopies`, `TrimBackCopies`), `Reserve`, `GetBuffer` and
    // `ReleaseBuffer`, `Format` (`FormatWidth`, `FormatPrecision`), and the
    // iterator tests, which would test the slice.

    #![allow(clippy::excessive_precision)]

    use std::collections::{BTreeMap, BTreeSet};

    use super::*;
    use crate::string::fxbstr_id;

    fn bs(s: &str) -> ByteString {
        ByteString::from(s)
    }

    #[test]
    fn byte_string_element_access() {
        let empty = ByteString::new();
        assert_eq!(0, empty.as_bytes().len());

        let abc = bs("abc");
        assert_eq!(b'a', abc[0]);
        assert_eq!(b'b', abc[1]);
        assert_eq!(b'c', abc[2]);
        assert_eq!(None, abc.get(3));
        assert_eq!(3, abc.as_bytes().len());
        assert_eq!(b"abc", abc.as_bytes());

        let mut mutable_abc = abc.clone();
        assert_eq!(b'a', mutable_abc[0]);
        assert_eq!(b'b', mutable_abc[1]);
        assert_eq!(b'c', mutable_abc[2]);
        assert_eq!("abc", abc);

        mutable_abc.set_at(0, b'd');
        assert_eq!("abc", abc);
        assert_eq!("dbc", mutable_abc);

        mutable_abc.set_at(1, b'e');
        assert_eq!("abc", abc);
        assert_eq!("dec", mutable_abc);

        mutable_abc.set_at(2, b'f');
        assert_eq!("abc", abc);
        assert_eq!("def", mutable_abc);

        // Out of range: a crash in PDFium, nothing here.
        mutable_abc.set_at(3, b'g');
        assert_eq!("def", mutable_abc);
    }

    #[test]
    fn byte_string_operator_lt() {
        let empty = ByteString::new();
        let a = bs("a");
        let abc = bs("abc");
        let def = bs("def");
        let v_empty: &[u8] = b"";
        let v_a: &[u8] = b"a";
        let v_abc: &[u8] = b"abc";
        let v_def: &[u8] = b"def";

        let lt = |lhs: &ByteString, rhs: &[u8]| lhs.compare(rhs) == Ordering::Less;
        let gt = |lhs: &ByteString, rhs: &[u8]| lhs.compare(rhs) == Ordering::Greater;

        assert!(empty >= empty);
        assert!(a >= a);
        assert!(abc >= abc);
        assert!(def >= def);
        assert!(!gt(&empty, v_empty));
        assert!(!gt(&a, v_a));
        assert!(!gt(&abc, v_abc));
        assert!(!gt(&def, v_def));
        assert!(!lt(&empty, v_empty));
        assert!(!lt(&a, v_a));
        assert!(!lt(&abc, v_abc));
        assert!(!lt(&def, v_def));

        assert!(empty < a);
        assert!(a >= empty);
        assert!(gt(&a, v_empty));
        assert!(lt(&empty, v_a));
        assert!(!lt(&a, v_empty));

        assert!(empty < abc);
        assert!(abc >= empty);
        assert!(gt(&abc, v_empty));
        assert!(lt(&empty, v_abc));
        assert!(!lt(&abc, v_empty));

        assert!(empty < def);
        assert!(def >= empty);
        assert!(gt(&def, v_empty));
        assert!(lt(&empty, v_def));
        assert!(!lt(&def, v_empty));

        assert!(a < abc);
        assert!(abc >= a);
        assert!(gt(&abc, v_a));
        assert!(lt(&a, v_abc));
        assert!(!lt(&abc, v_a));

        assert!(a < def);
        assert!(def >= a);
        assert!(gt(&def, v_a));
        assert!(lt(&a, v_def));
        assert!(!lt(&def, v_a));

        assert!(abc < def);
        assert!(def >= abc);
        assert!(gt(&def, v_abc));
        assert!(lt(&abc, v_def));
        assert!(!lt(&def, v_abc));

        assert!(v_empty < a.as_bytes());

        // Bytes compare as unsigned values.
        assert!(bs("a").compare(b"\x80") == Ordering::Less);

        let mut str_set = BTreeSet::new();
        let inserted = str_set.insert(bs("hello"));
        assert!(inserted);
        assert!(str_set.contains(&bs("hello")));
        assert!(str_set.contains(b"hello".as_slice()));
        assert!(str_set.contains("hello".as_bytes()));
        assert!(!str_set.contains(&bs("goodbye")));
        assert!(!str_set.contains(b"goodbye".as_slice()));
        assert!(!str_set.contains("goodbye".as_bytes()));
    }

    #[test]
    fn byte_string_compare_stops_at_mismatch() {
        // In PDFium this shows that `Compare(const char*)` does not read
        // past a mismatch. The order is what is left to test here.
        let unterminated: &[u8] = b"b";
        assert_eq!(Ordering::Less, ByteString::new().compare(unterminated));
        assert_eq!(Ordering::Less, bs("a").compare(unterminated));
        assert_eq!(Ordering::Less, bs("abc").compare(unterminated));

        let unterminated2: &[u8] = b"ac";
        assert_eq!(Ordering::Less, bs("abc").compare(unterminated2));
    }

    #[test]
    fn byte_string_operator_eq() {
        let null_string = ByteString::new();
        assert!(null_string == null_string);

        let empty_string = bs("");
        assert!(empty_string == empty_string);
        assert!(empty_string == null_string);
        assert!(null_string == empty_string);

        let mut deleted_string = bs("hello");
        deleted_string.delete(0, 5);
        assert!(deleted_string == deleted_string);
        assert!(deleted_string == null_string);
        assert!(deleted_string == empty_string);
        assert!(null_string == deleted_string);
        assert!(empty_string == deleted_string);

        let byte_string = bs("hello");
        assert!(byte_string == byte_string);
        assert!(byte_string != null_string);
        assert!(byte_string != empty_string);
        assert!(byte_string != deleted_string);
        assert!(null_string != byte_string);
        assert!(empty_string != byte_string);
        assert!(deleted_string != byte_string);

        let byte_string_same1 = bs("hello");
        assert!(byte_string == byte_string_same1);
        assert!(byte_string_same1 == byte_string);

        let byte_string_same2 = byte_string.clone();
        assert!(byte_string == byte_string_same2);
        assert!(byte_string_same2 == byte_string);

        let byte_string1 = bs("he");
        let byte_string2 = bs("hellp");
        let byte_string3 = bs("hellod");
        assert!(byte_string != byte_string1);
        assert!(byte_string != byte_string2);
        assert!(byte_string != byte_string3);
        assert!(byte_string1 != byte_string);
        assert!(byte_string2 != byte_string);
        assert!(byte_string3 != byte_string);

        let empty_string_c: &[u8] = b"";
        assert!(null_string == empty_string_c);
        assert!(empty_string == empty_string_c);
        assert!(deleted_string == empty_string_c);
        assert!(empty_string_c == null_string);
        assert!(empty_string_c == empty_string);
        assert!(empty_string_c == deleted_string);

        let byte_string_c_same1: &[u8] = b"hello";
        assert!(byte_string == byte_string_c_same1);
        assert!(byte_string_c_same1 == byte_string);

        let byte_string_c1: &[u8] = b"he";
        let byte_string_c2: &[u8] = b"hellp";
        let byte_string_c3: &[u8] = b"hellod";
        assert!(byte_string != byte_string_c1);
        assert!(byte_string != byte_string_c2);
        assert!(byte_string != byte_string_c3);
        assert!(byte_string_c1 != byte_string);
        assert!(byte_string_c2 != byte_string);
        assert!(byte_string_c3 != byte_string);

        let c_empty_string = "";
        assert!(null_string == c_empty_string);
        assert!(empty_string == c_empty_string);
        assert!(deleted_string == c_empty_string);
        assert!(c_empty_string == null_string);
        assert!(c_empty_string == empty_string);
        assert!(c_empty_string == deleted_string);

        let c_string_same1 = "hello";
        assert!(byte_string == c_string_same1);
        assert!(c_string_same1 == byte_string);

        let c_string1 = "he";
        let c_string2 = "hellp";
        let c_string3 = "hellod";
        assert!(byte_string != c_string1);
        assert!(byte_string != c_string2);
        assert!(byte_string != c_string3);
        assert!(c_string1 != byte_string);
        assert!(c_string2 != byte_string);
        assert!(c_string3 != byte_string);

        // Not in PDFium: the other types a string compares with.
        assert!(byte_string == b"hello");
        assert!(byte_string == *b"hello");
        assert!(byte_string == b"hello".to_vec());
        assert!(byte_string != b"hellp");
    }

    #[test]
    fn byte_string_operator_plus() {
        assert_eq!("I like dogs", bs("I like ") + bs("dogs"));
        assert_eq!("Dogs like me", bs("Dogs") + " like me");
        assert_eq!(
            "Oh no, error number 42",
            bs("Oh no, error number ") + ByteString::format_integer(42)
        );
        assert_eq!("ab", &bs("a") + b'b');
        assert_eq!("abc", &bs("a") + b"bc");

        let mut str = bs("ABCDEFGHIJKLMN");
        for _ in 0..10000 {
            str += "!";
        }
        assert_eq!(10014, str.get_length());
        str += b'?';
        str += &bs("ab");
        str += b"cd".as_slice();
        assert_eq!(b"!?abcd", str.last(6).as_bytes());
    }

    #[test]
    fn byte_string_concat() {
        let mut fred = ByteString::new();
        fred += "FRED";
        assert_eq!("FRED", fred);

        fred += "DY";
        assert_eq!("FREDDY", fred);

        fred.delete(3, 3);
        assert_eq!("FRE", fred);

        fred += "D";
        assert_eq!("FRED", fred);

        let copy = fred.clone();
        fred += "DY";
        assert_eq!("FREDDY", fred);
        assert_eq!("FRED", copy);
    }

    #[test]
    fn byte_string_remove() {
        let mut freed = bs("FREED");
        assert_eq!(2, freed.remove(b'E'));
        assert_eq!("FRD", freed);
        freed.remove(b'F');
        assert_eq!("RD", freed);
        freed.remove(b'D');
        assert_eq!("R", freed);
        assert_eq!(0, freed.remove(b'X'));
        assert_eq!("R", freed);
        freed.remove(b'R');
        assert_eq!("", freed);

        let mut empty = ByteString::new();
        empty.remove(b'X');
        assert_eq!("", empty);
    }

    #[test]
    fn byte_string_replace() {
        let mut empty = ByteString::new();
        empty.replace("", "CLAMS");
        empty.replace("xx", "CLAMS");
        assert_eq!("", empty);

        let mut fred = bs("FRED");
        fred.replace("", "");
        assert_eq!("FRED", fred);
        fred.replace("", "CLAMS");
        assert_eq!("FRED", fred);
        fred.replace("FR", "BL");
        assert_eq!("BLED", fred);
        fred.replace("D", "DDY");
        assert_eq!("BLEDDY", fred);
        fred.replace("LEDD", "");
        assert_eq!("BY", fred);
        fred.replace("X", "CLAMS");
        assert_eq!("BY", fred);
        fred.replace("BY", "HI");
        assert_eq!("HI", fred);
        fred.replace("I", "IHIHI");
        assert_eq!("HIHIHI", fred);
        assert_eq!(3, fred.replace("HI", "HO"));
        assert_eq!("HOHOHO", fred);
        fred.replace("HO", "");
        assert_eq!("", fred);

        let mut five_xs = bs("xxxxx");
        five_xs.replace("xx", "xxx");
        assert_eq!("xxxxxxx", five_xs);

        let mut five_ys = bs("yyyyy");
        five_ys.replace("yy", "y");
        assert_eq!("yyy", five_ys);
    }

    #[test]
    fn byte_string_insert() {
        let mut fred = bs("FRED");
        assert_eq!(5, fred.insert(0, b'S'));
        assert_eq!("SFRED", fred);
        assert_eq!(6, fred.insert(1, b'T'));
        assert_eq!("STFRED", fred);
        assert_eq!(7, fred.insert(4, b'U'));
        assert_eq!("STFRUED", fred);
        assert_eq!(8, fred.insert(7, b'V'));
        assert_eq!("STFRUEDV", fred);
        assert_eq!(8, fred.insert(12, b'P'));
        assert_eq!("STFRUEDV", fred);
        {
            let mut empty = ByteString::new();
            assert_eq!(1, empty.insert(0, b'X'));
            assert_eq!("X", empty);
        }
        {
            let mut empty = ByteString::new();
            assert_eq!(0, empty.insert(5, b'X'));
            assert_ne!("X", empty);
        }
    }

    #[test]
    fn byte_string_insert_at_front_and_insert_at_back() {
        {
            let mut empty = ByteString::new();
            assert_eq!(1, empty.insert_at_front(b'D'));
            assert_eq!("D", empty);
            assert_eq!(2, empty.insert_at_front(b'E'));
            assert_eq!("ED", empty);
            assert_eq!(3, empty.insert_at_front(b'R'));
            assert_eq!("RED", empty);
            assert_eq!(4, empty.insert_at_front(b'F'));
            assert_eq!("FRED", empty);
        }
        {
            let mut empty = ByteString::new();
            assert_eq!(1, empty.insert_at_back(b'F'));
            assert_eq!("F", empty);
            assert_eq!(2, empty.insert_at_back(b'R'));
            assert_eq!("FR", empty);
            assert_eq!(3, empty.insert_at_back(b'E'));
            assert_eq!("FRE", empty);
            assert_eq!(4, empty.insert_at_back(b'D'));
            assert_eq!("FRED", empty);
        }
        {
            let mut empty = ByteString::new();
            assert_eq!(1, empty.insert_at_back(b'E'));
            assert_eq!("E", empty);
            assert_eq!(2, empty.insert_at_front(b'R'));
            assert_eq!("RE", empty);
            assert_eq!(3, empty.insert_at_back(b'D'));
            assert_eq!("RED", empty);
            assert_eq!(4, empty.insert_at_front(b'F'));
            assert_eq!("FRED", empty);
        }
    }

    #[test]
    fn byte_string_delete() {
        let mut fred = bs("FRED");
        assert_eq!(4, fred.delete(0, 0));
        assert_eq!("FRED", fred);
        assert_eq!(2, fred.delete(0, 2));
        assert_eq!("ED", fred);
        assert_eq!(1, fred.delete(1, 1));
        assert_eq!("E", fred);
        assert_eq!(0, fred.delete(0, 1));
        assert_eq!("", fred);
        assert_eq!(0, fred.delete(0, 1));
        assert_eq!("", fred);

        let mut empty = ByteString::new();
        assert_eq!(0, empty.delete(0, 1));
        assert_eq!("", empty);
        assert_eq!(0, empty.delete(1, 1));
        assert_eq!("", empty);

        // Not in PDFium: a range that ends past the string.
        let mut fred = bs("FRED");
        assert_eq!(4, fred.delete(3, 2));
        assert_eq!(4, fred.delete(5, 1));
        assert_eq!(4, fred.delete(1, usize::MAX));
        assert_eq!("FRED", fred);
    }

    #[test]
    fn byte_string_one_arg_substr() {
        let fred = bs("FRED");
        assert_eq!("FRED", fred.substr_from(0));
        assert_eq!("RED", fred.substr_from(1));
        assert_eq!("ED", fred.substr_from(2));
        assert_eq!("D", fred.substr_from(3));
        assert_eq!("", fred.substr_from(4));

        let empty = ByteString::new();
        assert_eq!("", empty.substr_from(0));
        assert_eq!("", empty.substr_from(1));
    }

    #[test]
    fn byte_string_two_arg_substr() {
        let fred = bs("FRED");
        assert_eq!("", fred.substr(0, 0));
        assert_eq!("", fred.substr(3, 0));
        assert_eq!("FRED", fred.substr(0, 4));
        assert_eq!("RED", fred.substr(1, 3));
        assert_eq!("ED", fred.substr(2, 2));
        assert_eq!("D", fred.substr(3, 1));
        assert_eq!("F", fred.substr(0, 1));
        assert_eq!("R", fred.substr(1, 1));
        assert_eq!("E", fred.substr(2, 1));
        assert_eq!("D", fred.substr(3, 1));
        assert_eq!("FR", fred.substr(0, 2));
        assert_eq!("FRED", fred.substr(0, 4));
        assert_eq!("", fred.substr(0, 10));

        assert_eq!("RED", fred.substr(1, 3));
        assert_eq!("", fred.substr(4, 1));

        let empty = ByteString::new();
        assert_eq!("", empty.substr(0, 0));
    }

    #[test]
    fn byte_string_first() {
        let fred = bs("FRED");
        assert_eq!("", fred.first(0));
        assert_eq!("F", fred.first(1));
        assert_eq!("FR", fred.first(2));
        assert_eq!("FRE", fred.first(3));
        assert_eq!("FRED", fred.first(4));

        assert_eq!("", fred.first(5));

        let empty = ByteString::new();
        assert_eq!("", empty.first(0));
        assert_eq!("", empty.first(1));
    }

    #[test]
    fn byte_string_last() {
        let fred = bs("FRED");
        assert_eq!("", fred.last(0));
        assert_eq!("D", fred.last(1));
        assert_eq!("ED", fred.last(2));
        assert_eq!("RED", fred.last(3));
        assert_eq!("FRED", fred.last(4));

        assert_eq!("", fred.last(5));

        let empty = ByteString::new();
        assert_eq!("", empty.last(0));
        assert_eq!("", empty.last(1));
    }

    #[test]
    fn byte_string_find() {
        let null_string = ByteString::new();
        assert!(null_string.find(b'a').is_none());
        assert!(null_string.find(b'\0').is_none());

        let empty_string = bs("");
        assert!(empty_string.find(b'a').is_none());
        assert!(empty_string.find(b'\0').is_none());

        let single_string = bs("a");
        assert_eq!(Some(0), single_string.find(b'a'));
        assert!(single_string.find(b'b').is_none());
        assert!(single_string.find(b'\0').is_none());

        let longer_string = bs("abccc");
        assert_eq!(Some(0), longer_string.find(b'a'));
        assert_eq!(Some(2), longer_string.find(b'c'));
        assert_eq!(Some(3), longer_string.find_at(b'c', 3));
        assert!(longer_string.find(b'd').is_none());
        assert!(longer_string.find(b'\0').is_none());

        assert_eq!(Some(0), longer_string.find("ab"));
        assert_eq!(Some(2), longer_string.find("ccc"));
        assert_eq!(Some(3), longer_string.find_at("cc", 3));
        assert!(longer_string.find("d").is_none());

        let hibyte_string = ByteString::from(b"ab\x8cdef");
        assert_eq!(Some(2), hibyte_string.find(b'\x8c'));

        // Not in PDFium: the start is checked, and an empty needle is never
        // found.
        assert!(longer_string.find_at(b'c', 5).is_none());
        assert!(longer_string.find_at("c", usize::MAX).is_none());
        assert!(longer_string.find("").is_none());
        assert!(longer_string.contains("bc"));
        assert!(longer_string.contains(b'b'));
        assert!(!longer_string.contains_at(b'b', 2));
    }

    #[test]
    fn byte_string_reverse_find() {
        let null_string = ByteString::new();
        assert!(null_string.reverse_find(b'a').is_none());
        assert!(null_string.reverse_find(b'\0').is_none());

        let empty_string = bs("");
        assert!(empty_string.reverse_find(b'a').is_none());
        assert!(empty_string.reverse_find(b'\0').is_none());

        let single_string = bs("a");
        assert_eq!(Some(0), single_string.reverse_find(b'a'));
        assert!(single_string.reverse_find(b'b').is_none());
        assert!(single_string.reverse_find(b'\0').is_none());

        let longer_string = bs("abccc");
        assert_eq!(Some(0), longer_string.reverse_find(b'a'));
        assert_eq!(Some(4), longer_string.reverse_find(b'c'));
        assert!(longer_string.reverse_find(b'\0').is_none());

        let hibyte_string = ByteString::from(b"ab\x8cdef");
        assert_eq!(Some(2), hibyte_string.reverse_find(b'\x8c'));
    }

    #[test]
    fn byte_string_upper_lower() {
        let mut fred = bs("F-Re.42D");
        fred.make_lower();
        assert_eq!("f-re.42d", fred);
        fred.make_upper();
        assert_eq!("F-RE.42D", fred);

        let mut empty = ByteString::new();
        empty.make_lower();
        assert_eq!("", empty);
        empty.make_upper();
        assert_eq!("", empty);

        // Not in PDFium: only ASCII letters change, and only up to a NUL.
        let mut high = ByteString::from(b"A\xc0\xe0Z\0AZ");
        high.make_lower();
        assert_eq!(b"a\xc0\xe0z\0AZ", high.as_bytes());
        high.make_upper();
        assert_eq!(b"A\xc0\xe0Z\0AZ", high.as_bytes());
    }

    #[test]
    fn byte_string_trim() {
        let mut fred = bs("  FRED  ");
        fred.trim_whitespace();
        assert_eq!("FRED", fred);
        fred.trim(b'E');
        assert_eq!("FRED", fred);
        fred.trim(b'F');
        assert_eq!("RED", fred);
        fred.trim("ERP");
        assert_eq!("D", fred);

        let mut blank = bs("   ");
        blank.trim("ERP");
        assert_eq!("   ", blank);
        blank.trim(b'E');
        assert_eq!("   ", blank);
        blank.trim_whitespace();
        assert_eq!("", blank);

        let mut empty = ByteString::new();
        empty.trim("ERP");
        assert_eq!("", empty);
        empty.trim(b'E');
        assert_eq!("", empty);
        empty.trim_whitespace();
        assert_eq!("", empty);

        let mut abc = bs("  ABCCBA  ");
        abc.trim("A");
        assert_eq!("  ABCCBA  ", abc);
        abc.trim(" A");
        assert_eq!("BCCB", abc);

        // Not in PDFium: the whole canonical set, and nothing else.
        let mut all = ByteString::from(b"\t\n\x0b\x0c\r \0x\0 \r\x0c\x0b\n\t");
        all.trim_whitespace();
        assert_eq!(b"\0x\0", all.as_bytes());
    }

    #[test]
    fn byte_string_trim_front() {
        let mut fred = bs("  FRED  ");
        fred.trim_whitespace_front();
        assert_eq!("FRED  ", fred);
        fred.trim_front(b'E');
        assert_eq!("FRED  ", fred);
        fred.trim_front(b'F');
        assert_eq!("RED  ", fred);
        fred.trim_front("ERP");
        assert_eq!("D  ", fred);

        let mut blank = bs("   ");
        blank.trim_front("ERP");
        assert_eq!("   ", blank);
        blank.trim_front(b'E');
        assert_eq!("   ", blank);
        blank.trim_whitespace_front();
        assert_eq!("", blank);

        let mut empty = ByteString::new();
        empty.trim_front("ERP");
        assert_eq!("", empty);
        empty.trim_front(b'E');
        assert_eq!("", empty);
        empty.trim_whitespace_front();
        assert_eq!("", empty);
    }

    #[test]
    fn byte_string_trim_back() {
        let mut fred = bs("  FRED  ");
        fred.trim_whitespace_back();
        assert_eq!("  FRED", fred);
        fred.trim_back(b'E');
        assert_eq!("  FRED", fred);
        fred.trim_back(b'D');
        assert_eq!("  FRE", fred);
        fred.trim_back("ERP");
        assert_eq!("  F", fred);

        let mut blank = bs("   ");
        blank.trim_back("ERP");
        assert_eq!("   ", blank);
        blank.trim_back(b'E');
        assert_eq!("   ", blank);
        blank.trim_whitespace_back();
        assert_eq!("", blank);

        let mut empty = ByteString::new();
        empty.trim_back("ERP");
        assert_eq!("", empty);
        empty.trim_back(b'E');
        assert_eq!("", empty);
        empty.trim_whitespace_back();
        assert_eq!("", empty);
    }

    #[test]
    fn byte_string_view_get_id() {
        let null_string: &[u8] = &[];
        assert_eq!(0, null_string.get_id());

        let empty_string: &[u8] = b"";
        assert_eq!(0, empty_string.get_id());

        let short_string: &[u8] = b"ab";
        assert_eq!(fxbstr_id(b'a', b'b', 0, 0), short_string.get_id());

        let longer_string: &[u8] = b"abcdef";
        assert_eq!(fxbstr_id(b'a', b'b', b'c', b'd'), longer_string.get_id());
        assert_eq!(fxbstr_id(b'a', b'b', b'c', b'd'), bs("abcdef").get_id());
    }

    #[test]
    fn byte_string_view_find() {
        let null_string: &[u8] = &[];
        assert!(null_string.find_char(b'a').is_none());
        assert!(null_string.find_char(b'\0').is_none());

        let single_string: &[u8] = b"a";
        assert_eq!(Some(0), single_string.find_char(b'a'));
        assert!(single_string.find_char(b'b').is_none());
        assert!(single_string.find_char(b'\0').is_none());

        let longer_string: &[u8] = b"abccc";
        assert_eq!(Some(0), longer_string.find_char(b'a'));
        assert_eq!(Some(2), longer_string.find_char(b'c'));
        assert!(longer_string.find_char(b'd').is_none());
        assert!(longer_string.find_char(b'\0').is_none());

        let hibyte_string: &[u8] = b"ab\x8cdef";
        assert_eq!(Some(2), hibyte_string.find_char(b'\x8c'));
    }

    #[test]
    fn byte_string_view_one_arg_substr() {
        let null_string: &[u8] = &[];
        assert_eq!(null_string, null_string.substr_from(0));
        assert_eq!(null_string, null_string.substr_from(1));

        let single_character: &[u8] = b"a";
        assert_eq!(single_character, single_character.substr_from(0));
        assert_eq!(b"", single_character.substr_from(1));

        let longer_string: &[u8] = b"abcdef";
        assert_eq!(longer_string, longer_string.substr_from(0));
        assert_eq!(b"", longer_string.substr_from(187));

        let trailing_substring: &[u8] = b"ef";
        assert_eq!(trailing_substring, longer_string.substr_from(4));
    }

    #[test]
    fn byte_string_view_two_arg_substr() {
        let null_string: &[u8] = &[];
        assert_eq!(null_string, null_string.substr(0, 1));
        assert_eq!(null_string, null_string.substr(1, 1));

        let single_character: &[u8] = b"a";
        assert_eq!(b"", single_character.substr(0, 0));
        assert_eq!(single_character, single_character.substr(0, 1));
        assert_eq!(b"", single_character.substr(1, 0));
        assert_eq!(b"", single_character.substr(1, 1));

        let longer_string: &[u8] = b"abcdef";
        assert_eq!(longer_string, longer_string.substr(0, 6));
        assert_eq!(b"", longer_string.substr(0, 187));

        let leading_substring: &[u8] = b"ab";
        assert_eq!(leading_substring, longer_string.substr(0, 2));

        let middle_substring: &[u8] = b"bcde";
        assert_eq!(middle_substring, longer_string.substr(1, 4));

        let trailing_substring: &[u8] = b"ef";
        assert_eq!(trailing_substring, longer_string.substr(4, 2));
        assert_eq!(b"", longer_string.substr(4, 3));

        // Not in PDFium: `First` and `Last` of a view, and the ends.
        assert_eq!(b"ab", longer_string.first_n(2));
        assert_eq!(b"ef", longer_string.last_n(2));
        assert_eq!(b"", longer_string.first_n(7));
        assert_eq!(b"", longer_string.last_n(7));
        assert_eq!(b"", longer_string.substr(usize::MAX, usize::MAX));
        assert_eq!(b'a', longer_string.front());
        assert_eq!(b'f', longer_string.back());
        assert_eq!(0, null_string.front());
        assert_eq!(0, null_string.back());
    }

    #[test]
    fn byte_string_view_trimmed_right() {
        let fred: &[u8] = b"FRED";
        assert_eq!(b"FRED", fred.trimmed_right(b'E'));
        assert_eq!(b"FRE", fred.trimmed_right(b'D'));
        let fredd: &[u8] = b"FREDD";
        assert_eq!(b"FRE", fredd.trimmed_right(b'D'));
        assert_eq!(b"", b"DD".trimmed_right(b'D'));
    }

    #[test]
    fn byte_string_view_operator_lt() {
        // A view is a slice, whose order is the one PDFium defines.
        let empty: &[u8] = b"";
        let a: &[u8] = b"a";
        let abc: &[u8] = b"abc";
        let def: &[u8] = b"def";
        assert!(empty >= empty);
        assert!(a >= a);
        assert!(empty < a);
        assert!(a >= empty);
        assert!(empty < abc);
        assert!(a < abc);
        assert!(abc >= a);
        assert!(a < def);
        assert!(abc < def);
        assert!(def >= abc);
    }

    #[test]
    #[allow(clippy::manual_contains)]
    fn byte_string_any_all_none_of() {
        let str = bs("aaaaaaaaaaaaaaaaab");
        assert!(!str.iter().all(|&c| c == b'a'));
        assert!(str.iter().any(|&c| c == b'a'));

        assert!(str.contains(b'a'));
        assert!(str.contains(b'b'));
        assert!(!str.contains(b'z'));
    }

    #[test]
    fn byte_string_empty() {
        let empty_str = ByteString::new();
        assert!(empty_str.is_empty());
        assert_eq!(0, empty_str.get_length());
        assert!(empty_str.as_bytes().is_empty());
        assert_eq!(empty_str, ByteString::default());
        assert_eq!(0, empty_str.front());
        assert_eq!(0, empty_str.back());
    }

    #[test]
    fn byte_string_initializer_list() {
        let many_str = ByteString::from_views(&[b"clams", b" and ", b"oysters"]);
        assert_eq!("clams and oysters", many_str);
        let many_str = ByteString::from_views(&[b"fish", b" and ", b"chips", b" and ", b"soda"]);
        assert_eq!("fish and chips and soda", many_str);
    }

    #[test]
    fn byte_string_equal_no_case() {
        let str = bs("aaa");
        assert!(str.equal_no_case("aaa"));
        assert!(str.equal_no_case("AAA"));
        assert!(str.equal_no_case("aaA"));
        assert!(str.equal_no_case("Aaa"));
        assert!(!str.equal_no_case("aab"));
        assert!(!str.equal_no_case("aaaa"));
        assert!(!str.equal_no_case("BBBB"));
        assert!(!str.equal_no_case("a"));
        assert!(!str.equal_no_case(""));
        assert!(ByteString::new().equal_no_case(""));
    }

    // Not in PDFium for byte strings: the same cases as `WideString`'s
    // `EqualsASCII` and `EqualsASCIINoCase`.
    #[test]
    fn byte_string_equals_ascii() {
        assert!(bs("").equals_ascii(""));
        assert!(!bs("A").equals_ascii(""));
        assert!(!bs("").equals_ascii("A"));
        assert!(!bs("A").equals_ascii("B"));
        assert!(bs("ABC").equals_ascii("ABC"));
        assert!(!bs("ABC").equals_ascii("AEC"));
        assert!(!ByteString::from(b"\xc1").equals_ascii(b"\xc1"));

        assert!(bs("").equals_ascii_no_case(""));
        assert!(!bs("A").equals_ascii_no_case("b"));
        assert!(bs("AbC").equals_ascii_no_case("aBc"));
        assert!(!bs("ABc").equals_ascii_no_case("AeC"));
        assert!(!ByteString::from(b"\xc1").equals_ascii_no_case(b"\xc1"));
    }

    #[test]
    fn byte_string_o_stream_overload() {
        // Basic case, empty string
        let mut str = ByteString::new();
        assert_eq!("", format!("{str}"));

        // Basic case, non-empty string
        str = bs("def");
        assert_eq!("abcdefghi", format!("abc{str}ghi"));

        // A string with NULs is written whole.
        str = ByteString::from(b"xy\0z");
        assert_eq!(4, str.get_length());
        assert_eq!(4, format!("{str}").len());

        // << operators can be chained.
        let str1 = bs("abc");
        let str2 = bs("def");
        assert_eq!("abcdef", format!("{str1}{str2}"));

        // Not in PDFium: bytes that are not UTF-8, and `Debug`.
        assert_eq!("a\u{fffd}b", format!("{}", ByteString::from(b"a\x8cb")));
        assert_eq!(
            r#""a\x8cb\"\n""#,
            format!("{:?}", ByteString::from(b"a\x8cb\"\n"))
        );
    }

    #[test]
    fn byte_string_format_integer() {
        // Base case of 0.
        assert_eq!("0", ByteString::format_integer(0));

        // Positive ordinary number.
        assert_eq!("123456", ByteString::format_integer(123456));

        // Negative ordinary number.
        assert_eq!("-123456", ByteString::format_integer(-123456));

        // int limits.
        assert_eq!("2147483647", ByteString::format_integer(i32::MAX));
        assert_eq!("-2147483648", ByteString::format_integer(i32::MIN));
    }

    #[test]
    fn byte_string_fx_hash_code_ascii() {
        assert_eq!(0, fx_hash_code_get_a(b""));
        assert_eq!(65, fx_hash_code_get_a(b"A"));
        assert_eq!(97, fx_hash_code_get_lowered_a(b"A"));
        assert_eq!(31 * 65 + 66, fx_hash_code_get_a(b"AB"));
        assert_eq!(31 * 65 + 255, fx_hash_code_get_a(b"A\xff"));
        assert_eq!(31 * 97 + 255, fx_hash_code_get_lowered_a(b"A\xff"));
    }

    #[test]
    fn byte_string_fx_hash_code_wide() {
        assert_eq!(0, fx_hash_code_get_as_if_w(b""));
        assert_eq!(65, fx_hash_code_get_as_if_w(b"A"));
        assert_eq!(97, fx_hash_code_get_lowered_as_if_w(b"A"));
        assert_eq!(1313 * 65 + 66, fx_hash_code_get_as_if_w(b"AB"));
        assert_eq!(1313 * 65 + 255, fx_hash_code_get_as_if_w(b"A\xff"));
        assert_eq!(1313 * 97 + 255, fx_hash_code_get_lowered_as_if_w(b"A\xff"));
    }

    // stream_write_utils_unittest.cpp
    #[test]
    fn cpdf_contentstream_write_utils_write_float() {
        let write_float_to_string = ByteString::format_float;
        assert_eq!("0", write_float_to_string(0.0));
        assert_eq!("0", write_float_to_string(-0.0));
        assert_eq!("1", write_float_to_string(1.0));
        assert_eq!("-1", write_float_to_string(-1.0));
        assert_eq!(".5", write_float_to_string(0.5));
        assert_eq!("-.5", write_float_to_string(-0.5));
        assert_eq!(".00125", write_float_to_string(0.00125));
        assert_eq!("123.45", write_float_to_string(123.45));
        assert_eq!("-7.5", write_float_to_string(-7.5));
        assert_eq!("38.895287", write_float_to_string(38.895285));
        assert_eq!("-77.03723", write_float_to_string(-77.037232));
        assert_eq!(
            "340282350000000000000000000000000000000",
            write_float_to_string(f32::MAX)
        );
        assert_eq!(
            "-340282350000000000000000000000000000000",
            write_float_to_string(-f32::MAX)
        );
        assert_eq!(
            ".000000000000000000000000000000000000011754944",
            write_float_to_string(f32::MIN_POSITIVE)
        );
        assert_eq!(
            "-.000000000000000000000000000000000000011754944",
            write_float_to_string(-f32::MIN_POSITIVE)
        );
        assert_eq!(
            "340282350000000000000000000000000000000",
            write_float_to_string(f32::INFINITY)
        );
        assert_eq!(
            "-340282350000000000000000000000000000000",
            write_float_to_string(f32::NEG_INFINITY)
        );
        assert_eq!("0", write_float_to_string(f32::NAN));

        // Not in PDFium: whole numbers with zeros, and the smallest float.
        assert_eq!("100", write_float_to_string(100.0));
        assert_eq!("1200000", write_float_to_string(1.2e6));
        assert_eq!("16777216", write_float_to_string(16777216.0));
        // Not in PDFium: between 7.3320312 and 7.3320313.
        assert_eq!("7.3320312", write_float_to_string(7.332_031_25));
        assert_eq!(
            ".000000000000000000000000000000000000000000001",
            write_float_to_string(f32::from_bits(1))
        );
    }

    // Not in PDFium: what is written is read back as the same float, and
    // never longer than PDFium's buffer.
    #[test]
    fn format_float_round_trips() {
        let mut state: u32 = 0x1234_5678;
        for _ in 0..200_000 {
            // xorshift32
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            let value = f32::from_bits(state);
            if !value.is_finite() {
                continue;
            }
            let text = ByteString::format_float(value);
            assert!(text.get_length() <= 48, "{text}");
            assert!(!text.contains(b'e'), "{text}");
            let parsed = crate::string::string_to_float(&text);
            assert_eq!(
                value.to_bits() & 0x7fff_ffff,
                parsed.to_bits() & 0x7fff_ffff,
                "{text}"
            );
            if value != 0.0 {
                assert_eq!(
                    value.is_sign_negative(),
                    parsed.is_sign_negative(),
                    "{text}"
                );
            }
        }
    }

    // Not in PDFium: the string as a map key, looked up with a view, as
    // `CPDF_Dictionary` does.
    #[test]
    fn byte_string_as_map_key() {
        let mut map = BTreeMap::new();
        map.insert(bs("Type"), 1);
        map.insert(bs("Kids"), 2);
        map.insert(ByteString::from(b"\xff"), 3);
        assert_eq!(Some(&1), map.get(b"Type".as_slice()));
        assert_eq!(Some(&2), map.get("Kids".as_bytes()));
        assert_eq!(None, map.get(b"Count".as_slice()));
        let keys: Vec<&ByteString> = map.keys().collect();
        assert_eq!(
            vec![&bs("Kids"), &bs("Type"), &ByteString::from(b"\xff")],
            keys
        );

        let mut hashed = std::collections::HashMap::new();
        hashed.insert(bs("Type"), 1);
        assert_eq!(Some(&1), hashed.get(b"Type".as_slice()));
    }
}
