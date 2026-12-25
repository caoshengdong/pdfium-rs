// Copyright 2017 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_sampledfunc.cpp,
// cpdf_sampledfunc.h

//! Type 0 functions: a table of samples, interpolated.

use fxcrt::bitstream::BitStream;
use fxcrt::safe_types::{FxSafeInt32, FxSafeUint32};
use parser::{Object, StreamAcc};

use crate::function::{FunctionBase, VisitedSet};

/// `IsValidBitsPerSample`. See PDF Reference 1.7, page 170, table 3.36.
fn is_valid_bits_per_sample(x: u32) -> bool {
    matches!(x, 1 | 2 | 4 | 8 | 12 | 16 | 24 | 32)
}

/// `CPDF_SampledFunc::SampleEncodeInfo`: for one input, the number of
/// samples and what the domain is mapped to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SampleEncodeInfo {
    pub encode_max: f32,
    pub encode_min: f32,
    pub sizes: u32,
}

/// `CPDF_SampledFunc::SampleDecodeInfo`: for one output, what the samples
/// are mapped to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SampleDecodeInfo {
    pub decode_max: f32,
    pub decode_min: f32,
}

/// `CPDF_SampledFunc`
#[derive(Debug)]
pub struct SampledFunc {
    encode_info: Vec<SampleEncodeInfo>,
    decode_info: Vec<SampleDecodeInfo>,
    bits_per_sample: u32,
    sample_max: u32,
    sample_stream: StreamAcc,
}

impl SampledFunc {
    /// `CPDF_SampledFunc::v_Init`
    pub(crate) fn v_init(
        base: &mut FunctionBase,
        obj: &Object,
        _visited: &mut VisitedSet,
    ) -> Option<SampledFunc> {
        let stream = obj.as_stream()?.clone();

        let dict = stream.get_dict();
        let size = dict.get_array_for("Size")?;
        if size.is_empty() {
            return None;
        }

        // An `int` in an `uint32_t`: a negative number is not a valid one.
        let bits_per_sample = dict.get_integer_for("BitsPerSample") as u32;
        if !is_valid_bits_per_sample(bits_per_sample) {
            return None;
        }

        let mut total_sample_bits = FxSafeUint32::new(bits_per_sample);
        total_sample_bits *= base.outputs;
        let encode = dict.get_array_for("Encode");
        let mut encode_info = Vec::with_capacity(base.inputs as usize);
        for i in 0..base.inputs as usize {
            let size = size.get_integer_at(i);
            if size <= 0 {
                return None;
            }

            let sizes = size as u32;
            total_sample_bits *= sizes;
            let (encode_min, encode_max) = match &encode {
                Some(encode) => (encode.get_float_at(i * 2), encode.get_float_at(i * 2 + 1)),
                None => (0.0, if sizes == 1 { 1.0 } else { (sizes - 1) as f32 }),
            };
            encode_info.push(SampleEncodeInfo {
                encode_max,
                encode_min,
                sizes,
            });
        }
        // `fxcrt::CeilDiv(nTotalSampleBits, 8)`
        let total_sample_bytes = total_sample_bits
            .value()
            .map(|bits| bits / 8 + u32::from(bits % 8 > 0))?;
        if total_sample_bytes == 0 {
            return None;
        }

        let sample_max = 0xffff_ffff_u32 >> (32 - bits_per_sample);
        let mut sample_stream = StreamAcc::new(stream);
        sample_stream.load_all_data_filtered();
        if total_sample_bytes > sample_stream.get_size() {
            return None;
        }

        let decode = dict.get_array_for("Decode");
        let mut decode_info = Vec::with_capacity(base.outputs as usize);
        for i in 0..base.outputs as usize {
            let (decode_min, decode_max) = match &decode {
                Some(decode) => (decode.get_float_at(2 * i), decode.get_float_at(2 * i + 1)),
                // A sampled function has a range.
                None => (
                    base.ranges.get(i * 2).copied().unwrap_or(0.0),
                    base.ranges.get(i * 2 + 1).copied().unwrap_or(0.0),
                ),
            };
            decode_info.push(SampleDecodeInfo {
                decode_max,
                decode_min,
            });
        }
        Some(SampledFunc {
            encode_info,
            decode_info,
            bits_per_sample,
            sample_max,
            sample_stream,
        })
    }

    /// `CPDF_SampledFunc::v_Call`
    pub(crate) fn v_call(&self, base: &FunctionBase, inputs: &[f32], results: &mut [f32]) -> bool {
        let n_inputs = base.inputs as usize;
        if inputs.len() < n_inputs
            || self.encode_info.len() < n_inputs
            || base.domains.len() < n_inputs * 2
            || self.decode_info.len() < base.outputs as usize
            || results.len() < base.outputs as usize
        {
            return false;
        }

        // An `int` that unsigned numbers are added to: it wraps.
        let mut pos: i32 = 0;
        let mut encoded_input = vec![0.0_f32; n_inputs];
        let mut index = vec![0_u32; n_inputs];
        let mut blocksize = vec![0_u32; n_inputs];
        for i in 0..n_inputs {
            if i == 0 {
                blocksize[i] = 1;
            } else {
                blocksize[i] = blocksize[i - 1].wrapping_mul(self.encode_info[i - 1].sizes);
            }
            encoded_input[i] = FunctionBase::interpolate(
                inputs[i],
                base.domains[i * 2],
                base.domains[i * 2 + 1],
                self.encode_info[i].encode_min,
                self.encode_info[i].encode_max,
            );
            // `static_cast<uint32_t>` of a float: what no `uint32_t` holds
            // is undefined in C++; here it is the nearest one, and 0 for a
            // NaN, which is also what the arm64 instruction gives.
            index[i] = (encoded_input[i] as u32).clamp(0, self.encode_info[i].sizes - 1);
            pos = (pos as u32).wrapping_add(index[i].wrapping_mul(blocksize[i])) as i32;
        }
        let mut bits_to_output = FxSafeInt32::from_value(base.outputs);
        bits_to_output *= self.bits_per_sample;
        let Some(bits_to_output) = bits_to_output.value() else {
            return false;
        };

        let bits_to_skip;
        {
            let mut bitpos = FxSafeInt32::new(pos);
            bitpos *= bits_to_output;
            bits_to_skip = bitpos.value_or_default(-1);
            if bits_to_skip < 0 {
                return false;
            }

            let mut range_check = bitpos;
            range_check += bits_to_output;
            if !range_check.is_valid() {
                return false;
            }
        }

        let sample_data = self.sample_stream.get_span();
        if sample_data.is_empty() {
            return false;
        }

        let mut bitstream = BitStream::new(sample_data);
        bitstream.skip_bits(bits_to_skip as usize);
        for i in 0..base.outputs as usize {
            let sample = bitstream.get_bits(self.bits_per_sample);
            let mut encoded = sample as f32;
            for j in 0..n_inputs {
                if index[j] == self.encode_info[j].sizes - 1 {
                    if index[j] == 0 {
                        encoded = encoded_input[j] * sample as f32;
                    }
                } else {
                    let mut bitpos2 = FxSafeInt32::from_value(blocksize[j]);
                    bitpos2 += pos;
                    bitpos2 *= base.outputs;
                    bitpos2 += i;
                    bitpos2 *= self.bits_per_sample;
                    let bits_to_skip2 = bitpos2.value_or_default(-1);
                    if bits_to_skip2 < 0 {
                        return false;
                    }

                    let mut bitstream2 = BitStream::new(sample_data);
                    bitstream2.skip_bits(bits_to_skip2 as usize);
                    let sample2 = bitstream2.get_bits(self.bits_per_sample) as f32;
                    encoded += (encoded_input[j] - index[j] as f32) * (sample2 - sample as f32);
                }
            }
            results[i] = FunctionBase::interpolate(
                encoded,
                0.0,
                self.sample_max as f32,
                self.decode_info[i].decode_min,
                self.decode_info[i].decode_max,
            );
        }
        true
    }

    /// `CPDF_SampledFunc::GetEncodeInfo`
    pub fn get_encode_info(&self) -> &[SampleEncodeInfo] {
        &self.encode_info
    }

    /// `CPDF_SampledFunc::GetBitsPerSample`
    pub fn get_bits_per_sample(&self) -> u32 {
        self.bits_per_sample
    }

    /// `CPDF_SampledFunc::GetSampleStream`
    pub fn get_sample_stream(&self) -> &StreamAcc {
        &self.sample_stream
    }
}
