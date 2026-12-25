// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_meshstream.cpp,
// cpdf_meshstream.h

//! The data of a mesh shading (types 4 to 7): flags, coordinates and
//! colours, as bits.

use std::rc::Rc;

use fxcrt::bitstream::BitStream;
use fxcrt::{Matrix, PointF};
use parser::{Stream, StreamAcc};

use crate::colorspace::ColorSpace;
use crate::function::Function;
use crate::fxge_standin::RgbStruct;
use crate::shadingpattern::ShadingType;

/// `ShouldCheckBPC`. See PDF Reference 1.7, page 315, table 4.32. (Also
/// table 4.33 and 4.34)
fn should_check_bpc(shading_type: ShadingType) -> bool {
    matches!(
        shading_type,
        ShadingType::FreeFormGouraudTriangleMesh
            | ShadingType::LatticeFormGouraudTriangleMesh
            | ShadingType::CoonsPatchMesh
            | ShadingType::TensorProductPatchMesh
    )
}

/// `IsValidBitsPerComponent`. Same references as `should_check_bpc` above.
fn is_valid_bits_per_component(x: u32) -> bool {
    matches!(x, 1 | 2 | 4 | 8 | 12 | 16)
}

/// `IsValidBitsPerCoordinate`. Same references as `should_check_bpc` above.
fn is_valid_bits_per_coordinate(x: u32) -> bool {
    matches!(x, 1 | 2 | 4 | 8 | 12 | 16 | 24 | 32)
}

/// `ShouldCheckBitsPerFlag`. See PDF Reference 1.7, page 315, table 4.32.
/// (Also table 4.34)
fn should_check_bits_per_flag(shading_type: ShadingType) -> bool {
    matches!(
        shading_type,
        ShadingType::FreeFormGouraudTriangleMesh
            | ShadingType::CoonsPatchMesh
            | ShadingType::TensorProductPatchMesh
    )
}

/// `IsValidBitsPerFlag`. Same references as `should_check_bits_per_flag`
/// above.
fn is_valid_bits_per_flag(x: u32) -> bool {
    matches!(x, 2 | 4 | 8)
}

/// `CPDF_MeshVertex`
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MeshVertex {
    pub position: PointF,
    pub rgb: RgbStruct<f32>,
}

/// `CPDF_MeshStream::kMaxComponents`
const MAX_COMPONENTS: u32 = 8;

/// `CPDF_MeshStream`
#[derive(Debug)]
pub struct MeshStream {
    type_: ShadingType,
    /// Whether the shading has no function: the colours of the vertices are
    /// then colours of the colour space, else one parameter of the
    /// functions.
    funcs_empty: bool,
    shading_stream: Rc<Stream>,
    cs: Rc<ColorSpace>,
    coord_bits: u32,
    component_bits: u32,
    flag_bits: u32,
    components: u32,
    coord_max: u32,
    component_max: u32,
    xmin: f32,
    xmax: f32,
    ymin: f32,
    ymax: f32,
    stream: StreamAcc,
    /// The position of `bit_stream_` in the data of `stream`.
    bit_pos: usize,
    color_min: [f32; MAX_COMPONENTS as usize],
    color_max: [f32; MAX_COMPONENTS as usize],
}

impl MeshStream {
    /// `CPDF_MeshStream(ShadingType type, const
    /// std::vector<std::unique_ptr<CPDF_Function>>& funcs,
    /// RetainPtr<const CPDF_Stream> pShadingStream,
    /// RetainPtr<CPDF_ColorSpace> pCS)`. Of the functions only whether
    /// there are any is used.
    pub fn new(
        shading_type: ShadingType,
        funcs: &[Option<Function>],
        shading_stream: Rc<Stream>,
        cs: Rc<ColorSpace>,
    ) -> Self {
        MeshStream {
            type_: shading_type,
            funcs_empty: funcs.is_empty(),
            stream: StreamAcc::new(Rc::clone(&shading_stream)),
            shading_stream,
            cs,
            coord_bits: 0,
            component_bits: 0,
            flag_bits: 0,
            components: 0,
            coord_max: 0,
            component_max: 0,
            xmin: 0.0,
            xmax: 0.0,
            ymin: 0.0,
            ymax: 0.0,
            bit_pos: 0,
            color_min: [0.0; MAX_COMPONENTS as usize],
            color_max: [0.0; MAX_COMPONENTS as usize],
        }
    }

    /// `CPDF_MeshStream::Load`: decodes the stream and reads the sizes in
    /// bits and /Decode from its dictionary. False for sizes the type of
    /// the shading does not allow, a colour space of more than 8
    /// components and a /Decode of the wrong length.
    pub fn load(&mut self) -> bool {
        self.stream.load_all_data_filtered();
        self.bit_pos = 0;
        let dict = self.shading_stream.get_dict();
        self.coord_bits = dict.get_integer_for("BitsPerCoordinate") as u32;
        self.component_bits = dict.get_integer_for("BitsPerComponent") as u32;
        if should_check_bpc(self.type_) {
            if !is_valid_bits_per_coordinate(self.coord_bits) {
                return false;
            }
            if !is_valid_bits_per_component(self.component_bits) {
                return false;
            }
        }

        self.flag_bits = dict.get_integer_for("BitsPerFlag") as u32;
        if should_check_bits_per_flag(self.type_) && !is_valid_bits_per_flag(self.flag_bits) {
            return false;
        }

        let components = self.cs.component_count();
        if components > MAX_COMPONENTS {
            return false;
        }

        self.components = if self.funcs_empty { components } else { 1 };
        let Some(decode) = dict.get_array_for("Decode") else {
            return false;
        };
        if decode.size() != 4 + self.components as usize * 2 {
            return false;
        }

        self.xmin = decode.get_float_at(0);
        self.xmax = decode.get_float_at(1);
        self.ymin = decode.get_float_at(2);
        self.ymax = decode.get_float_at(3);
        for i in 0..self.components as usize {
            self.color_min[i] = decode.get_float_at(i * 2 + 4);
            self.color_max[i] = decode.get_float_at(i * 2 + 5);
        }
        if should_check_bpc(self.type_) {
            self.coord_max = if self.coord_bits == 32 {
                u32::MAX
            } else {
                (1 << self.coord_bits) - 1
            };
            self.component_max = (1 << self.component_bits) - 1;
        }
        true
    }

    /// `bit_stream_`: the bit stream at the position this is at.
    fn bit_stream(&self) -> BitStream<'_> {
        let mut bit_stream = BitStream::new(self.stream.get_span());
        bit_stream.skip_bits(self.bit_pos);
        bit_stream
    }

    /// `bit_stream_->GetBits`
    fn get_bits(&mut self, n_bits: u32) -> u32 {
        let mut bit_stream = self.bit_stream();
        let bits = bit_stream.get_bits(n_bits);
        self.bit_pos = bit_stream.get_pos();
        bits
    }

    /// `CPDF_MeshStream::SkipBits`
    pub fn skip_bits(&mut self, nbits: u32) {
        let mut bit_stream = self.bit_stream();
        bit_stream.skip_bits(nbits as usize);
        self.bit_pos = bit_stream.get_pos();
    }

    /// `CPDF_MeshStream::ByteAlign`
    pub fn byte_align(&mut self) {
        let mut bit_stream = self.bit_stream();
        bit_stream.byte_align();
        self.bit_pos = bit_stream.get_pos();
    }

    /// `CPDF_MeshStream::IsEOF`
    pub fn is_eof(&self) -> bool {
        self.bit_stream().is_eof()
    }

    /// `CPDF_MeshStream::CanReadFlag`
    pub fn can_read_flag(&self) -> bool {
        self.bit_stream().bits_remaining() >= self.flag_bits as usize
    }

    /// `CPDF_MeshStream::CanReadCoords`
    pub fn can_read_coords(&self) -> bool {
        self.bit_stream().bits_remaining() / 2 >= self.coord_bits as usize
    }

    /// `CPDF_MeshStream::CanReadColor`. False when there are no bits to a
    /// component, which PDFium divides by: that can only be for a shading
    /// that is not a mesh.
    pub fn can_read_color(&self) -> bool {
        if self.component_bits == 0 {
            return false;
        }
        self.bit_stream().bits_remaining() / self.component_bits as usize
            >= self.components as usize
    }

    /// `CPDF_MeshStream::ReadFlag`: the edge flag of a vertex or a patch,
    /// 0 to 3.
    pub fn read_flag(&mut self) -> u32 {
        debug_assert!(should_check_bits_per_flag(self.type_));
        self.get_bits(self.flag_bits) & 0x03
    }

    /// `CPDF_MeshStream::ReadCoords`: a point, mapped to the first two
    /// ranges of /Decode.
    pub fn read_coords(&mut self) -> PointF {
        debug_assert!(should_check_bpc(self.type_));
        let x = self.get_bits(self.coord_bits);
        let y = self.get_bits(self.coord_bits);
        if self.coord_bits == 32 {
            // The product is of floats, the quotient and the sum of doubles.
            let coord_max = f64::from(self.coord_max);
            PointF::new(
                (f64::from(self.xmin) + f64::from(x as f32 * (self.xmax - self.xmin)) / coord_max)
                    as f32,
                (f64::from(self.ymin) + f64::from(y as f32 * (self.ymax - self.ymin)) / coord_max)
                    as f32,
            )
        } else {
            let coord_max = self.coord_max as f32;
            PointF::new(
                self.xmin + x as f32 * (self.xmax - self.xmin) / coord_max,
                self.ymin + y as f32 * (self.ymax - self.ymin) / coord_max,
            )
        }
    }

    /// `CPDF_MeshStream::ReadColor`: the colour of a vertex. With functions
    /// it is the parameter of the functions, in `red`.
    pub fn read_color(&mut self) -> RgbStruct<f32> {
        debug_assert!(should_check_bpc(self.type_));

        // PDFium leaves the values after the components as they are; here
        // they are 0.
        let mut color_value = [0.0_f32; MAX_COMPONENTS as usize];
        for i in 0..(self.components as usize).min(MAX_COMPONENTS as usize) {
            color_value[i] = self.color_min[i]
                + self.get_bits(self.component_bits) as f32
                    * (self.color_max[i] - self.color_min[i])
                    / self.component_max as f32;
        }

        if self.funcs_empty {
            return self.cs.get_rgb_or_zeros_on_error(&color_value);
        }

        RgbStruct {
            red: color_value[0],
            green: 0.0,
            blue: 0.0,
        }
    }

    /// `CPDF_MeshStream::ReadVertex`: a flag, a point (transformed by
    /// `object2bitmap`) and a colour, then on to the next byte. `None` when
    /// the data ends before that.
    pub fn read_vertex(&mut self, object2bitmap: &Matrix) -> Option<(MeshVertex, u32)> {
        if !self.can_read_flag() {
            return None;
        }
        let flag = self.read_flag();

        if !self.can_read_coords() {
            return None;
        }
        let position = object2bitmap.transform(self.read_coords());

        if !self.can_read_color() {
            return None;
        }
        let rgb = self.read_color();
        self.byte_align();
        Some((MeshVertex { position, rgb }, flag))
    }

    /// `CPDF_MeshStream::ReadVertexRow`: `count` vertices of a lattice
    /// mesh, each a point (transformed by `object2bitmap`) and a colour
    /// that ends at a byte. Empty when the data ends before that.
    pub fn read_vertex_row(&mut self, object2bitmap: &Matrix, count: i32) -> Vec<MeshVertex> {
        let mut vertices = Vec::new();
        for _ in 0..count {
            if self.is_eof() || !self.can_read_coords() {
                return Vec::new();
            }

            let position = object2bitmap.transform(self.read_coords());
            if !self.can_read_color() {
                return Vec::new();
            }

            let rgb = self.read_color();
            vertices.push(MeshVertex { position, rgb });
            self.byte_align();
        }
        vertices
    }

    /// `CPDF_MeshStream::ComponentBits`
    pub fn component_bits(&self) -> u32 {
        self.component_bits
    }

    /// `CPDF_MeshStream::Components`: the number of values in the colour of
    /// a vertex: one with functions, else the components of the colour
    /// space.
    pub fn components(&self) -> u32 {
        self.components
    }

    /// `CPDF_MeshStream::component_min`: the lower end of the range of
    /// /Decode for a component. 0 for a component there is none of (PDFium
    /// `CHECK`s).
    pub fn component_min(&self, component_index: usize) -> f32 {
        self.color_min.get(component_index).copied().unwrap_or(0.0)
    }

    /// `CPDF_MeshStream::component_max`: the upper end of the range of
    /// /Decode for a component. 0 for a component there is none of (PDFium
    /// `CHECK`s).
    pub fn component_max(&self, component_index: usize) -> f32 {
        self.color_max.get(component_index).copied().unwrap_or(0.0)
    }
}
