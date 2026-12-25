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
// Ported from Little CMS 2.19.1 as PDFium carries it: third_party/lcms/src/src/cmsio0.c

//! Profiles: the header, the directory of tags, and the reading of a tag.

use std::cell::RefCell;
use std::rc::Rc;

use crate::gamma::ToneCurve;
use crate::lut::Pipeline;
use crate::pcs::CieXyz;
use crate::plugin::Reader;
use crate::types::read_tag_at;

/// Four characters that name a tag, a type or something else in a profile.
pub(crate) type Signature = u32;

/// `cmsMagicNumber`
const MAGIC_NUMBER: Signature = u32::from_be_bytes(*b"acsp");
/// `MAX_TABLE_TAG`
const MAX_TABLE_TAG: u32 = 100;
/// The size of `cmsICCHeader`.
const HEADER_SIZE: usize = 128;

/// `cmsTagSignature`, for the tags that a transform to sRGB reads.
pub(crate) mod tag {
    use super::Signature;

    pub(crate) const A_TO_B0: Signature = u32::from_be_bytes(*b"A2B0");
    pub(crate) const A_TO_B1: Signature = u32::from_be_bytes(*b"A2B1");
    pub(crate) const A_TO_B2: Signature = u32::from_be_bytes(*b"A2B2");
    pub(crate) const D_TO_B0: Signature = u32::from_be_bytes(*b"D2B0");
    pub(crate) const D_TO_B1: Signature = u32::from_be_bytes(*b"D2B1");
    pub(crate) const D_TO_B2: Signature = u32::from_be_bytes(*b"D2B2");
    pub(crate) const RED_COLORANT: Signature = u32::from_be_bytes(*b"rXYZ");
    pub(crate) const GREEN_COLORANT: Signature = u32::from_be_bytes(*b"gXYZ");
    pub(crate) const BLUE_COLORANT: Signature = u32::from_be_bytes(*b"bXYZ");
    pub(crate) const RED_TRC: Signature = u32::from_be_bytes(*b"rTRC");
    pub(crate) const GREEN_TRC: Signature = u32::from_be_bytes(*b"gTRC");
    pub(crate) const BLUE_TRC: Signature = u32::from_be_bytes(*b"bTRC");
    pub(crate) const GRAY_TRC: Signature = u32::from_be_bytes(*b"kTRC");
}

/// `cmsColorSpaceSignature`: the signature of a colour space, which may be one
/// that nobody knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColorSpace(pub u32);

impl ColorSpace {
    /// `cmsSigXYZData`
    pub const XYZ: ColorSpace = ColorSpace(u32::from_be_bytes(*b"XYZ "));
    /// `cmsSigLabData`
    pub const LAB: ColorSpace = ColorSpace(u32::from_be_bytes(*b"Lab "));
    /// `cmsSigLuvData`
    pub const LUV: ColorSpace = ColorSpace(u32::from_be_bytes(*b"Luv "));
    /// `cmsSigYCbCrData`
    pub const YCBCR: ColorSpace = ColorSpace(u32::from_be_bytes(*b"YCbr"));
    /// `cmsSigYxyData`
    pub const YXY: ColorSpace = ColorSpace(u32::from_be_bytes(*b"Yxy "));
    /// `cmsSigRgbData`
    pub const RGB: ColorSpace = ColorSpace(u32::from_be_bytes(*b"RGB "));
    /// `cmsSigGrayData`
    pub const GRAY: ColorSpace = ColorSpace(u32::from_be_bytes(*b"GRAY"));
    /// `cmsSigHsvData`
    pub const HSV: ColorSpace = ColorSpace(u32::from_be_bytes(*b"HSV "));
    /// `cmsSigHlsData`
    pub const HLS: ColorSpace = ColorSpace(u32::from_be_bytes(*b"HLS "));
    /// `cmsSigCmykData`
    pub const CMYK: ColorSpace = ColorSpace(u32::from_be_bytes(*b"CMYK"));
    /// `cmsSigCmyData`
    pub const CMY: ColorSpace = ColorSpace(u32::from_be_bytes(*b"CMY "));
    /// `cmsSigLuvKData`
    pub const LUVK: ColorSpace = ColorSpace(u32::from_be_bytes(*b"LuvK"));
}

/// `cmsProfileClassSignature`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ProfileClass(Signature);

impl ProfileClass {
    pub(crate) const DISPLAY: ProfileClass = ProfileClass(u32::from_be_bytes(*b"mntr"));
    pub(crate) const LINK: ProfileClass = ProfileClass(u32::from_be_bytes(*b"link"));
    pub(crate) const ABSTRACT: ProfileClass = ProfileClass(u32::from_be_bytes(*b"abst"));
    pub(crate) const NAMED_COLOR: ProfileClass = ProfileClass(u32::from_be_bytes(*b"nmcl"));

    /// `validDeviceClass`
    fn is_valid(self) -> bool {
        // We allow zero because older lcms versions defaulted to that.
        self.0 == 0
            || [
                b"scnr", b"mntr", b"prtr", b"link", b"abst", b"spac", b"nmcl", b"cenc", b"mid ",
                b"mlnk", b"mvis",
            ]
            .iter()
            .any(|class| u32::from_be_bytes(**class) == self.0)
    }
}

/// The value of a tag.
#[derive(Debug, Clone)]
pub(crate) enum TagObject {
    Xyz(CieXyz),
    Curve(Rc<ToneCurve>),
    Pipeline(Rc<Pipeline>),
}

/// An entry of the directory: `TagNames`, `TagOffsets`, `TagTypeHandlers` and
/// `TagPtrs` of `_cmsICCPROFILE`.
#[derive(Debug)]
struct TagEntry {
    sig: Signature,
    offset: u32,
    size: u32,
    /// The type of the tag and its value, once it has been read.
    object: RefCell<Option<(Signature, TagObject)>>,
}

/// `cmsHPROFILE`, `_cmsICCPROFILE`: an ICC profile.
#[derive(Debug)]
pub struct Profile {
    /// Empty for a built-in profile.
    data: Rc<[u8]>,
    version: u32,
    device_class: ProfileClass,
    color_space: ColorSpace,
    pcs: ColorSpace,
    rendering_intent: u32,
    tags: Vec<TagEntry>,
}

/// `_validatedVersion`: enforces that the profile version is per. spec. Byte 0
/// is BCD major version, so max 9. Byte 1 is 2 BCD digits, one per nibble.
/// Reserved bytes 2 & 3 must be 0.
fn validated_version(version: u32) -> u32 {
    let [major, minor, _, _] = version.to_be_bytes();
    let high = (minor & 0xf0).min(0x90);
    let low = (minor & 0x0f).min(0x09);
    u32::from_be_bytes([major.min(9), high | low, 0, 0])
}

impl Profile {
    /// `cmsOpenProfileFromMem`: a profile from the bytes of a file. `None` if
    /// the header or the directory of tags cannot be used; the tags are only
    /// read when they are needed.
    pub fn open_from_mem(data: &[u8]) -> Option<Profile> {
        u32::try_from(data.len()).ok()?;

        // `_cmsReadHeader`
        let mut io = Reader::new(data);
        let header = io.read(HEADER_SIZE)?;
        let field = |offset: usize| -> Option<u32> {
            Some(u32::from_be_bytes(
                header.get(offset..offset + 4)?.try_into().ok()?,
            ))
        };

        // Validate file as an ICC profile
        if field(36)? != MAGIC_NUMBER {
            return None;
        }
        let version = validated_version(field(8)?);
        if version > 0x0500_0000 {
            return None;
        }
        let device_class = ProfileClass(field(12)?);
        if !device_class.is_valid() {
            return None;
        }

        // Get size as reported in header, and make sure it is not more than
        // the profile's.
        let header_size = field(0)?.min(data.len() as u32);

        // Read tag directory
        let tag_count = io.u32()?;
        if tag_count > MAX_TABLE_TAG {
            return None;
        }
        let mut tags: Vec<TagEntry> = Vec::new();
        for _ in 0..tag_count {
            let sig = io.u32()?;
            let offset = io.u32()?;
            let size = io.u32()?;

            // Perform some sanity check. Offset + size should fall inside
            // file.
            if size == 0 || offset == 0 {
                continue;
            }
            if offset.checked_add(size).is_none_or(|end| end > header_size) {
                continue;
            }

            // The original looks for links here, tags of the same name that
            // share their data, before it refuses all tags of the same name.
            tags.push(TagEntry {
                sig,
                offset,
                size,
                object: RefCell::new(None),
            });
        }

        // Tags cannot be duplicate
        for (i, tag) in tags.iter().enumerate() {
            if tags[..i].iter().any(|other| other.sig == tag.sig) {
                return None;
            }
        }
        Some(Profile {
            data: data.into(),
            version,
            device_class,
            color_space: ColorSpace(field(16)?),
            pcs: ColorSpace(field(20)?),
            rendering_intent: field(64)?,
            tags,
        })
    }

    /// `cmsCreateProfilePlaceholder` and `cmsWriteTag` for the tags of a
    /// built-in profile, given with their types.
    pub(crate) fn built_in(
        version: u32,
        device_class: ProfileClass,
        color_space: ColorSpace,
        pcs: ColorSpace,
        tags: Vec<(Signature, Signature, TagObject)>,
    ) -> Profile {
        let entry = |(sig, base_type, object)| TagEntry {
            sig,
            offset: 0,
            size: 0,
            object: RefCell::new(Some((base_type, object))),
        };
        Profile {
            data: Rc::new([]),
            version,
            device_class,
            color_space,
            pcs,
            rendering_intent: 0,
            tags: tags.into_iter().map(entry).collect(),
        }
    }

    /// `cmsGetColorSpace`: the colour space of the profile's device side.
    pub fn color_space(&self) -> ColorSpace {
        self.color_space
    }

    /// `cmsGetPCS`: the profile connection space.
    pub fn pcs(&self) -> ColorSpace {
        self.pcs
    }

    /// `cmsGetEncodedICCversion`
    pub(crate) fn encoded_icc_version(&self) -> u32 {
        self.version
    }

    /// `cmsGetDeviceClass`
    pub(crate) fn device_class(&self) -> ProfileClass {
        self.device_class
    }

    /// `cmsGetHeaderRenderingIntent`
    pub(crate) fn header_rendering_intent(&self) -> u32 {
        self.rendering_intent
    }

    /// `cmsIsTag`
    pub(crate) fn is_tag(&self, sig: Signature) -> bool {
        self.tags.iter().any(|tag| tag.sig == sig)
    }

    /// `cmsReadTag` and `_cmsGetTagTrueType`: the type of a tag and its value.
    /// `None` if there is no such tag or if it cannot be read.
    pub(crate) fn read_tag(&self, sig: Signature) -> Option<(Signature, TagObject)> {
        let tag = self.tags.iter().find(|tag| tag.sig == sig)?;
        // If the element is already in memory, return it.
        if let Some(object) = &*tag.object.borrow() {
            return Some(object.clone());
        }

        // We need to read it.
        if tag.size < 8 {
            return None;
        }
        let object = read_tag_at(&mut Reader::new(&self.data), sig, tag.offset)?;
        *tag.object.borrow_mut() = Some(object.clone());
        Some(object)
    }

    /// `cmsReadTag` for a tag of colorimetric values.
    pub(crate) fn read_xyz(&self, sig: Signature) -> Option<CieXyz> {
        match self.read_tag(sig)? {
            (_, TagObject::Xyz(xyz)) => Some(xyz),
            _ => None,
        }
    }

    /// `cmsReadTag` for a tag with a curve.
    pub(crate) fn read_curve(&self, sig: Signature) -> Option<Rc<ToneCurve>> {
        match self.read_tag(sig)? {
            (_, TagObject::Curve(curve)) => Some(curve),
            _ => None,
        }
    }

    /// `cmsReadTag` for a tag with a table, with the type of the tag.
    pub(crate) fn read_pipeline(&self, sig: Signature) -> Option<(Signature, Pipeline)> {
        match self.read_tag(sig)? {
            (base_type, TagObject::Pipeline(lut)) => Some((base_type, (*lut).clone())),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A profile with nothing but its header and a directory.
    fn profile(tags: &[(&[u8; 4], u32, u32)]) -> Vec<u8> {
        let mut data = vec![0; HEADER_SIZE];
        data[8..12].copy_from_slice(&[4, 0x40, 0, 0]);
        data[12..24].copy_from_slice(b"mntrRGB XYZ ");
        data[36..40].copy_from_slice(b"acsp");
        data.extend((tags.len() as u32).to_be_bytes());
        for (sig, offset, size) in tags {
            data.extend(*sig);
            data.extend(offset.to_be_bytes());
            data.extend(size.to_be_bytes());
        }
        let size = data.len() as u32;
        data[..4].copy_from_slice(&size.to_be_bytes());
        data
    }

    #[test]
    fn header() {
        let good = profile(&[]);
        let opened = Profile::open_from_mem(&good).unwrap();
        assert_eq!(opened.color_space(), ColorSpace::RGB);
        assert_eq!(opened.pcs(), ColorSpace::XYZ);
        assert_eq!(opened.encoded_icc_version(), 0x0440_0000);

        for (offset, value) in [(36, b'x'), (8, 5), (12, b'x')] {
            let mut bad = good.clone();
            bad[offset] = value;
            assert!(Profile::open_from_mem(&bad).is_none());
        }
        assert!(Profile::open_from_mem(&good[..131]).is_none());
        assert!(Profile::open_from_mem(&good[..127]).is_none());
        assert!(Profile::open_from_mem(&[]).is_none());
    }

    #[test]
    fn versions() {
        assert_eq!(validated_version(0x0210_0000), 0x0210_0000);
        assert_eq!(validated_version(0xffff_ffff), 0x0999_0000);
        assert_eq!(validated_version(0x04a3_1234), 0x0493_0000);
        // 5.0 is still taken, 5.1 is not.
        let mut data = profile(&[]);
        data[8..12].copy_from_slice(&[5, 0, 0, 0]);
        assert!(Profile::open_from_mem(&data).is_some());
        data[9] = 0x10;
        assert!(Profile::open_from_mem(&data).is_none());
    }

    #[test]
    fn directory() {
        let data = profile(&[
            (b"rTRC", 128, 8),
            (b"gTRC", 0, 8),
            (b"bTRC", 128, 0),
            (b"kTRC", 128, 5000),
            (b"A2B0", 0xffff_fff0, 0x20),
        ]);
        let opened = Profile::open_from_mem(&data).unwrap();
        assert!(opened.is_tag(tag::RED_TRC));
        for sig in [tag::GREEN_TRC, tag::BLUE_TRC, tag::GRAY_TRC, tag::A_TO_B0] {
            assert!(!opened.is_tag(sig));
        }
        assert!(opened.read_curve(tag::RED_TRC).is_none());

        let twice = profile(&[(b"rTRC", 128, 8), (b"rTRC", 132, 8)]);
        assert!(Profile::open_from_mem(&twice).is_none());
        let many = profile(&[(b"rTRC", 0, 8); 101]);
        assert!(Profile::open_from_mem(&many).is_none());
        let less = profile(&[(b"rTRC", 0, 8); 100]);
        assert!(Profile::open_from_mem(&less).is_some());
    }
}
