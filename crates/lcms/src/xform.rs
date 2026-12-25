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
// Ported from Little CMS 2.19.1 as PDFium carries it: third_party/lcms/src/src/cmsxform.c, cmspack.c

//! Transforms: a pipeline between two profiles with the formats of its input
//! and output.
//!
//! The formats of Little CMS are bit fields, for each of which it looks up a
//! function in a table. Here are those of PDFium's transforms, and of the
//! ones that Little CMS makes on the way there.

use crate::cnvrt::link_profiles;
use crate::intrp::MAX_CHANNELS;
use crate::io0::{ColorSpace, Profile, ProfileClass};
use crate::lut::Pipeline;
use crate::opt::{Eval16, Words, fast_evaluate_curves8, fast_identity16};
use crate::pcs::{channels_of, channels_of_color_space, lcms_color_space};
use crate::plugin::{from_8_to_16, from_16_to_8, quick_saturate_word};

/// The rendering intents. Absolute colorimetric is not supported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Intent {
    /// `INTENT_PERCEPTUAL`
    Perceptual = 0,
    /// `INTENT_RELATIVE_COLORIMETRIC`
    RelativeColorimetric = 1,
    /// `INTENT_SATURATION`
    Saturation = 2,
}

/// The format of colours on one side of a transform.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Format {
    /// `COLORSPACE_SH(PT_ANY) | CHANNELS_SH(n) | BYTES_SH(1)`
    Bytes(u32),
    /// `TYPE_Lab_FLT`, `TYPE_Lab_DBL`
    Lab,
    /// `cmsFormatterForColorspaceOfProfile` for two bytes: all components of
    /// a colour space in 16 bits.
    Words(ColorSpace),
    /// `TYPE_BGR_8`
    Bgr8,
}

impl Format {
    /// `IsProperColorSpace`
    fn is_proper_color_space(self, check: ColorSpace) -> bool {
        match self {
            Format::Bytes(channels) => channels == channels_of(check),
            Format::Lab => check == ColorSpace::LAB,
            Format::Words(space) => lcms_color_space(space) == lcms_color_space(check),
            Format::Bgr8 => check == ColorSpace::RGB,
        }
    }
}

/// `GetXFormColorSpaces`: the colour spaces at both ends of a chain of
/// profiles.
fn get_xform_color_spaces(profiles: [&Profile; 2]) -> (ColorSpace, ColorSpace) {
    let mut input = None;
    let mut post_color_space = profiles[0].color_space();
    for profile in profiles {
        let is_input = post_color_space != ColorSpace::XYZ && post_color_space != ColorSpace::LAB;
        let (color_space_in, color_space_out) =
            if is_input || profile.device_class() == ProfileClass::LINK {
                (profile.color_space(), profile.pcs())
            } else {
                (profile.pcs(), profile.color_space())
            };
        input.get_or_insert(color_space_in);
        post_color_space = color_space_out;
    }
    (input.unwrap_or(post_color_space), post_color_space)
}

/// The first part of `cmsCreateExtendedTransform`: checks the formats and
/// links the profiles.
pub(crate) fn link_transform(
    input: &Profile,
    input_format: Format,
    output: &Profile,
    output_format: Format,
    intent: Intent,
) -> Option<Pipeline> {
    // Mark entry/exit spaces
    let profiles = [input, output];
    let (entry_color_space, exit_color_space) = get_xform_color_spaces(profiles);

    // Check if proper colorspaces
    if !input_format.is_proper_color_space(entry_color_space)
        || !output_format.is_proper_color_space(exit_color_space)
    {
        return None;
    }

    // Create a pipeline with all transformations
    let lut = link_profiles(profiles, intent)?;

    // Check channel count
    if channels_of_color_space(entry_color_space) != Some(lut.input_channels as u32)
        || channels_of_color_space(exit_color_space) != Some(lut.output_channels as u32)
    {
        return None;
    }
    Some(lut)
}

/// `cmsHTRANSFORM`, `_cmsTRANSFORM`: a transform of the colours of a profile to
/// those of sRGB, as three bytes with blue first (`TYPE_BGR_8`).
#[derive(Debug)]
pub struct Transform {
    /// The number of components of an input colour in bytes; `None` for a
    /// transform of Lab colours in floating point.
    channels: Option<usize>,
    lut: Pipeline,
    /// `_cmsCACHE`: what zero is transformed to, if the transform is to
    /// remember the last colour.
    cache: Option<Words>,
}

impl Transform {
    /// `cmsCreateTransform` from the profile `input` to the built-in profile
    /// `srgb` ([`Profile::create_srgb`]), for colours of `channels` bytes in
    /// the order of the profile's colour space, whatever that is (`PT_ANY`).
    pub fn new(
        input: &Profile,
        channels: u32,
        srgb: &Profile,
        intent: Intent,
    ) -> Option<Transform> {
        let format = Format::Bytes(channels);
        let mut lut = link_transform(input, format, srgb, Format::Bgr8, intent)?;
        let channels = channels as usize;

        // `AllocEmptyTransform`
        let no_cache = lut.optimize_8bit(channels);
        let mut transform = Transform {
            channels: Some(channels),
            lut,
            cache: None,
        };

        // If this is a cached transform, init first value, which is zero
        if !no_cache {
            let mut cache_out = [0; MAX_CHANNELS];
            transform.with_eval16(Single(&mut cache_out));
            transform.cache = Some(cache_out);
        }
        Some(transform)
    }

    /// `cmsCreateTransform` with the input format `TYPE_Lab_FLT`: from a
    /// profile whose colour space is Lab to the built-in profile `srgb`, for
    /// colours of three `f32`.
    pub fn new_lab_float(input: &Profile, srgb: &Profile, intent: Intent) -> Option<Transform> {
        let mut lut = link_transform(input, Format::Lab, srgb, Format::Bgr8, intent)?;
        lut.optimize_lossless();
        Some(Transform {
            channels: None,
            lut,
            cache: None,
        })
    }

    /// Calls `run` with the function that evaluates the pipeline in 16 bits,
    /// so that a loop over pixels chooses it only once.
    fn with_eval16<T: Eval16User>(&self, run: T) {
        match &self.lut.eval16_fn {
            Eval16::Default => run.run(|i, o| self.lut.lut_eval16(i, o)),
            Eval16::Identity => run.run(|i, o| fast_identity16(self.lut.input_channels, i, o)),
            Eval16::Curves8(curves) => run.run(|i, o| fast_evaluate_curves8(curves, i, o)),
            Eval16::MatShaper(shaper) => run.run(|i, o| shaper.eval16(i, o)),
        }
    }

    /// `cmsDoTransform` for colours in bytes: as many pixels as both slices
    /// have room for. Does nothing for a transform of Lab colours in floating
    /// point.
    pub fn do_transform(&self, input: &[u8], output: &mut [u8]) {
        match self.channels {
            Some(1) => self.do_transform_bytes::<1>(input, output),
            Some(3) => self.do_transform_bytes::<3>(input, output),
            Some(4) => self.do_transform_bytes::<4>(input, output),
            _ => {}
        }
    }

    fn do_transform_bytes<const N: usize>(&self, input: &[u8], output: &mut [u8]) {
        self.with_eval16(Pixels::<N> {
            input: input.as_chunks().0,
            output: output.as_chunks_mut().0,
            cache: self.cache.as_ref(),
        });
    }

    /// `cmsDoTransform` for a transform of Lab colours in floating point, L
    /// from 0 to 100, a and b from -128 to 127: `FloatXFORM`. Does nothing for
    /// a transform of bytes.
    pub fn do_transform_lab(&self, input: &[[f32; 3]], output: &mut [[u8; 3]]) {
        if self.channels.is_some() {
            return;
        }
        for (pixel, out) in input.iter().zip(output) {
            // `UnrollLabFloatToFloat`
            let mut values = [0.0; MAX_CHANNELS];
            values[0] = (f64::from(pixel[0]) / 100.0) as f32;
            values[1] = (f64::from(pixel[1] + 128.0) / 255.0) as f32;
            values[2] = (f64::from(pixel[2] + 128.0) / 255.0) as f32;
            let values = self.lut.eval_float(&values);
            // `PackBytesFromFloat`
            let byte = |v: f32| from_16_to_8(quick_saturate_word(f64::from(v) * 65535.0));
            *out = [byte(values[2]), byte(values[1]), byte(values[0])];
        }
    }
}

/// What [`Transform::with_eval16`] calls: a closure with a type parameter.
trait Eval16User {
    fn run(self, eval: impl Fn(&Words, &mut Words));
}

/// `CacheInit`: a single evaluation.
struct Single<'a>(&'a mut Words);

impl Eval16User for Single<'_> {
    fn run(self, eval: impl Fn(&Words, &mut Words)) {
        eval(&[0; MAX_CHANNELS], self.0);
    }
}

/// `PrecalculatedXFORM` and `CachedXFORM`: a line of pixels.
struct Pixels<'a, const N: usize> {
    input: &'a [[u8; N]],
    output: &'a mut [[u8; 3]],
    cache: Option<&'a Words>,
}

/// `Unroll1Byte`, `Unroll3Bytes` and `Unroll4Bytes`
#[inline(always)]
fn unroll<const N: usize>(pixel: &[u8; N], words: &mut Words) {
    for (word, byte) in words.iter_mut().zip(pixel) {
        *word = from_8_to_16(*byte);
    }
    if N == 1 {
        words[1] = words[0];
        words[2] = words[0];
    }
}

/// `Pack3BytesSwap`
#[inline(always)]
fn pack_swap(words: &Words) -> [u8; 3] {
    [
        from_16_to_8(words[2]),
        from_16_to_8(words[1]),
        from_16_to_8(words[0]),
    ]
}

impl<const N: usize> Eval16User for Pixels<'_, N> {
    fn run(self, eval: impl Fn(&Words, &mut Words)) {
        // Empty buffers for quick memcmp
        let mut words_in = [0; MAX_CHANNELS];
        let mut words_out = [0; MAX_CHANNELS];
        let pixels = self.input.iter().zip(self.output);
        let Some(cache) = self.cache else {
            for (pixel, out) in pixels {
                unroll(pixel, &mut words_in);
                eval(&words_in, &mut words_out);
                *out = pack_swap(&words_out);
            }
            return;
        };
        // The cache belongs to the call, not to the transform, which gives
        // the same results.
        let mut last = [0; N];
        let mut last_out = pack_swap(cache);
        for (pixel, out) in pixels {
            if *pixel != last {
                unroll(pixel, &mut words_in);
                eval(&words_in, &mut words_out);
                last = *pixel;
                last_out = pack_swap(&words_out);
            }
            *out = last_out;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn srgb_to_srgb() {
        let srgb = Profile::create_srgb().unwrap();
        let transform = Transform::new(&srgb, 3, &srgb, Intent::Perceptual).unwrap();
        let mut input = Vec::new();
        for i in 0..=255u8 {
            input.extend([i, i.wrapping_mul(3), 255 - i]);
        }
        let mut output = vec![0; input.len()];
        transform.do_transform(&input, &mut output);
        for (a, b) in input.chunks(3).zip(output.chunks(3)) {
            for i in 0..3 {
                assert!(a[i].abs_diff(b[2 - i]) <= 1, "{a:?} {b:?}");
            }
        }
        // Nothing for the other kind, and lengths that do not fit.
        transform.do_transform_lab(&[[1.0; 3]], &mut [[0; 3]]);
        transform.do_transform(&[1, 2], &mut [0; 3]);
        transform.do_transform(&[], &mut []);
    }

    #[test]
    fn wrong_number_of_channels() {
        let srgb = Profile::create_srgb().unwrap();
        for channels in [0, 1, 2, 4, 5, u32::MAX] {
            assert!(Transform::new(&srgb, channels, &srgb, Intent::Perceptual).is_none());
        }
        assert!(Transform::new_lab_float(&srgb, &srgb, Intent::Perceptual).is_none());
    }
}
