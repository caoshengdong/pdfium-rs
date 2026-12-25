// Copyright 2017 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_iccprofile.cpp,
// cpdf_iccprofile.h

//! The ICC profile of an ICCBased colour space.
//!
//! A profile is either the standard sRGB profile, which is recognized by
//! its bytes and needs no transform, or one that
//! [`IccTransform`] can make a transform to sRGB for. `fxcodec` has no
//! colour management engine yet, so no transform is ever made: every
//! profile but sRGB is unsupported, and its colour space uses its alternate
//! space, as it does in PDFium for a profile that cannot be read.

use std::rc::Rc;

use fxcodec::icc::IccTransform;
use parser::StreamAcc;

/// `DetectSRGB`: the profile "sRGB IEC61966-2.1", by its size and the name
/// in it.
fn detect_srgb(span: &[u8]) -> bool {
    const SRGB: &[u8] = b"sRGB IEC61966-2.1";
    span.len() == 3144 && span.get(400..400 + SRGB.len()) == Some(SRGB)
}

/// `CPDF_IccProfile`
#[derive(Debug)]
pub struct IccProfile {
    /// Keeps the data of the stream for the lifetime of this object.
    stream_acc: Rc<StreamAcc>,
    transform: Option<IccTransform>,
    is_srgb: bool,
    src_components: u32,
}

impl IccProfile {
    /// `CPDF_IccProfile(RetainPtr<const CPDF_StreamAcc> stream_acc,
    /// uint32_t expected_components)`: the profile of a stream that has
    /// been loaded, for a colour space of `expected_components` components.
    pub fn new(stream_acc: Rc<StreamAcc>, expected_components: u32) -> Self {
        let is_srgb = expected_components == 3 && detect_srgb(stream_acc.get_span());
        let mut profile = IccProfile {
            stream_acc,
            transform: None,
            is_srgb,
            src_components: 0,
        };
        if is_srgb {
            profile.src_components = 3;
            return profile;
        }

        let Some(transform) = IccTransform::create_transform_srgb(profile.stream_acc.get_span())
        else {
            return profile;
        };

        let Ok(components) = u32::try_from(transform.components()) else {
            return profile;
        };
        if components != expected_components {
            return profile;
        }

        profile.src_components = components;
        profile.transform = Some(transform);
        profile
    }

    /// `CPDF_IccProfile::IsValid`
    pub fn is_valid(&self) -> bool {
        self.is_srgb() || self.is_supported()
    }

    /// `CPDF_IccProfile::IsSRGB`
    pub fn is_srgb(&self) -> bool {
        self.is_srgb
    }

    /// `CPDF_IccProfile::IsSupported`: whether there is a transform.
    pub fn is_supported(&self) -> bool {
        self.transform.is_some()
    }

    /// `CPDF_IccProfile::GetComponents`: 0 for a profile that is not valid.
    pub fn get_components(&self) -> u32 {
        self.src_components
    }

    /// `CPDF_IccProfile::IsNormal`. Only for a profile that is supported;
    /// false otherwise.
    pub fn is_normal(&self) -> bool {
        self.transform.as_ref().is_some_and(IccTransform::is_normal)
    }

    /// `CPDF_IccProfile::Translate`. Only for a profile that is supported;
    /// zeros otherwise.
    pub fn translate(&self, src_values: &[f32], dest_values: &mut [f32; 3]) {
        match &self.transform {
            Some(transform) => transform.translate(src_values, dest_values),
            None => *dest_values = [0.0; 3],
        }
    }

    /// `CPDF_IccProfile::TranslateScanline`. Only for a profile that is
    /// supported; nothing happens otherwise.
    pub fn translate_scanline(&self, dest: &mut [u8], src: &[u8], pixels: i32) {
        if let Some(transform) = &self.transform {
            transform.translate_scanline(dest, src, pixels);
        }
    }

    /// `CPDF_IccProfile::GetStreamAcc`
    pub fn get_stream_acc(&self) -> Rc<StreamAcc> {
        Rc::clone(&self.stream_acc)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use parser::Stream;

    use super::*;

    /// Bytes that `detect_srgb` takes for the sRGB profile.
    pub(crate) fn fake_srgb_profile() -> Vec<u8> {
        let mut data = vec![0_u8; 3144];
        data[400..417].copy_from_slice(b"sRGB IEC61966-2.1");
        data
    }

    fn profile_of(data: Vec<u8>, components: u32) -> IccProfile {
        let mut acc = StreamAcc::new(Stream::from_span(&data));
        acc.load_all_data_filtered();
        IccProfile::new(Rc::new(acc), components)
    }

    #[test]
    fn srgb_is_detected_by_size_and_name() {
        assert!(detect_srgb(&fake_srgb_profile()));
        let mut longer = fake_srgb_profile();
        longer.push(0);
        assert!(!detect_srgb(&longer));
        let mut other_name = fake_srgb_profile();
        other_name[416] = b'2';
        assert!(!detect_srgb(&other_name));
        assert!(!detect_srgb(&[]));
        assert!(!detect_srgb(b"sRGB IEC61966-2.1"));
    }

    #[test]
    fn srgb_profile() {
        let profile = profile_of(fake_srgb_profile(), 3);
        assert!(profile.is_srgb());
        assert!(profile.is_valid());
        assert!(!profile.is_supported());
        assert_eq!(profile.get_components(), 3);
        assert_eq!(profile.get_stream_acc().get_span().len(), 3144);
    }

    #[test]
    fn srgb_profile_needs_three_components() {
        let profile = profile_of(fake_srgb_profile(), 4);
        assert!(!profile.is_srgb());
        assert!(!profile.is_valid());
        assert_eq!(profile.get_components(), 0);
    }

    #[test]
    fn other_profiles_are_not_supported() {
        let profile = profile_of(vec![0; 128], 3);
        assert!(!profile.is_srgb());
        assert!(!profile.is_supported());
        assert!(!profile.is_valid());
        assert!(!profile.is_normal());
        assert_eq!(profile.get_components(), 0);
        let mut rgb = [1.0; 3];
        profile.translate(&[0.5, 0.5, 0.5], &mut rgb);
        assert_eq!(rgb, [0.0; 3]);
    }
}
