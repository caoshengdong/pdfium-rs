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
// Ported from Little CMS 2.19.1 as PDFium carries it: third_party/lcms/src/src/cmsplugin.c, cmsio0.c

//! Reading of the big-endian values of a profile, and the profile's bytes in
//! memory (`cmsOpenIOhandlerFromMem`).

/// The memory IO handler of `cmsio0.c` (`FILEMEM`), for reading only.
///
/// A profile can make several elements share one piece of its data, so that a
/// small file describes an enormous pipeline. Little CMS builds it; the
/// reader here carries an allowance, taken from by [`Reader::charge`], that no
/// honest profile comes near.
#[derive(Debug)]
pub(crate) struct Reader<'a> {
    data: &'a [u8],
    pointer: usize,
    allowance: usize,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Reader<'a> {
        Reader {
            data,
            pointer: 0,
            allowance: data.len().saturating_mul(16).saturating_add(32 << 20),
        }
    }

    /// Takes `cost`, in bytes of memory, from the allowance.
    pub(crate) fn charge(&mut self, cost: usize) -> Option<()> {
        self.allowance = self.allowance.checked_sub(cost)?;
        Some(())
    }

    /// `MemorySeek`
    pub(crate) fn seek(&mut self, offset: u32) -> Option<()> {
        let offset = offset as usize;
        if offset > self.data.len() {
            return None;
        }
        self.pointer = offset;
        Some(())
    }

    /// `MemoryTell`
    pub(crate) fn tell(&self) -> u32 {
        self.pointer as u32
    }

    /// The bytes after the current position.
    pub(crate) fn remaining(&self) -> usize {
        self.data.len() - self.pointer
    }

    /// `MemoryRead`
    pub(crate) fn read(&mut self, len: usize) -> Option<&'a [u8]> {
        let end = self.pointer.checked_add(len)?;
        let bytes = self.data.get(self.pointer..end)?;
        self.pointer = end;
        Some(bytes)
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.read(N)?.try_into().ok()
    }

    /// `_cmsReadUInt8Number`
    pub(crate) fn u8(&mut self) -> Option<u8> {
        self.array().map(|[b]: [u8; 1]| b)
    }

    /// `_cmsReadUInt16Number`
    pub(crate) fn u16(&mut self) -> Option<u16> {
        self.array().map(u16::from_be_bytes)
    }

    /// `_cmsReadUInt32Number`
    pub(crate) fn u32(&mut self) -> Option<u32> {
        self.array().map(u32::from_be_bytes)
    }

    /// `_cmsReadUInt16Array`
    pub(crate) fn u16_array(&mut self, n: usize) -> Option<Vec<u16>> {
        let bytes = self.read(n.checked_mul(2)?)?;
        self.charge(bytes.len())?;
        let (values, _) = bytes.as_chunks();
        Some(values.iter().map(|b| u16::from_be_bytes(*b)).collect())
    }

    /// `_cmsReadFloat32Number`. Infinities, not-a-numbers, denormal and absurd
    /// values are refused.
    pub(crate) fn f32(&mut self) -> Option<f32> {
        let n = f32::from_bits(self.u32()?);
        if n > 1E+20 || n < -1E+20 {
            return None;
        }
        (n == 0.0 || n.is_normal()).then_some(n)
    }

    /// `_cmsRead15Fixed16Number`
    pub(crate) fn s15_fixed16(&mut self) -> Option<f64> {
        Some(f64::from(self.u32()? as i32) / 65536.0)
    }

    /// `_cmsReadXYZNumber`
    pub(crate) fn xyz(&mut self) -> Option<crate::pcs::CieXyz> {
        Some(crate::pcs::CieXyz {
            x: self.s15_fixed16()?,
            y: self.s15_fixed16()?,
            z: self.s15_fixed16()?,
        })
    }

    /// `_cmsReadTypeBase`: the signature of a type, without the four reserved
    /// bytes behind it.
    pub(crate) fn type_base(&mut self) -> Option<u32> {
        let sig = self.array::<8>()?;
        Some(u32::from_be_bytes([sig[0], sig[1], sig[2], sig[3]]))
    }

    /// `_cmsReadAlignment`: skips to the next multiple of four.
    pub(crate) fn alignment(&mut self) -> Option<()> {
        let bytes = self.pointer.next_multiple_of(4) - self.pointer;
        self.read(bytes).map(|_| ())
    }
}

/// `_cms8Fixed8toDouble`
pub(crate) fn fixed8_to_double(fixed8: u16) -> f64 {
    f64::from(fixed8) / 256.0
}

/// `FROM_8_TO_16`
pub(crate) const fn from_8_to_16(value: u8) -> u16 {
    ((value as u16) << 8) | value as u16
}

/// `FROM_16_TO_8`
pub(crate) const fn from_16_to_8(value: u16) -> u8 {
    ((value as u32 * 65281).wrapping_add(8388608) >> 24) as u8
}

/// `_cmsQuickSaturateWord`, with the floor taken on a value moved down by
/// 32767 as the original does it.
pub(crate) fn quick_saturate_word(d: f64) -> u16 {
    let d = d + 0.5;
    if d <= 0.0 {
        return 0;
    }
    if d >= 65535.0 {
        return 0xffff;
    }
    (((d - 32767.0).floor() as i32) as u16).wrapping_add(32767)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eight_and_sixteen_bits() {
        for i in 0..=255u8 {
            assert_eq!(from_16_to_8(from_8_to_16(i)), i);
        }
        assert_eq!(from_16_to_8(0x7fff), 127);
        assert_eq!(from_16_to_8(0xffff), 255);
    }

    #[test]
    fn saturate() {
        assert_eq!(quick_saturate_word(-1e30), 0);
        assert_eq!(quick_saturate_word(1e30), 0xffff);
        assert_eq!(quick_saturate_word(0.49), 0);
        assert_eq!(quick_saturate_word(0.5), 1);
        assert_eq!(quick_saturate_word(65534.4), 65534);
        for i in 0..=65535u16 {
            assert_eq!(quick_saturate_word(f64::from(i)), i);
        }
    }

    #[test]
    fn reader_stays_inside() {
        let mut io = Reader::new(&[0, 1, 0, 0, 0x7f, 0xc0, 0, 0, 9]);
        assert_eq!(io.s15_fixed16(), Some(1.0));
        assert_eq!(io.f32(), None);
        assert_eq!(io.u16(), None);
        assert_eq!(io.alignment(), Some(()));
        assert_eq!(io.u8(), Some(9));
        assert_eq!(io.alignment(), None);
        assert_eq!(io.seek(10), None);
        assert_eq!(io.seek(9), Some(()));
        assert_eq!(io.remaining(), 0);
    }
}
