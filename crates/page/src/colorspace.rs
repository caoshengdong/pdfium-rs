// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_colorspace.cpp,
// cpdf_colorspace.h, cpdf_basedcs.cpp, cpdf_basedcs.h

//! Colour spaces.
//!
//! PDFium has a class for each kind of colour space under `CPDF_ColorSpace`.
//! Here a [`ColorSpace`] has the members of the base class and one of the
//! kinds: the device spaces ([`devicecs`]), CalGray,
//! CalRGB, Lab, ICCBased, Separation and DeviceN (this module), Indexed
//! ([`indexedcs`](crate::indexedcs)) and Pattern
//! ([`patterncs`](crate::patterncs)). The base colour space that
//! `CPDF_BasedCS` adds is a member of the kinds that have one.
//!
//! A colour space is made from a PDF object by [`ColorSpace::load`], and in
//! a document through the cache of
//! [`DocPageData::get_color_space`](crate::docpagedata::DocPageData::get_color_space),
//! which also looks names up in the resources. The four stock spaces
//! (DeviceGray, DeviceRGB, DeviceCMYK and Pattern without a base) are made
//! once per thread; PDFium's `InitializeGlobals` and `DestroyGlobals` are
//! not needed.

use std::rc::Rc;

use fxcodec::fx_codec::reverse_rgb;
use fxcodec::icc::IccTransform;
use parser::utility::read_array_elements_to_vector;
use parser::{Array, Dictionary, Document, Object};

use crate::devicecs;
use crate::docpagedata::DocPageData;
use crate::function::Function;
use crate::fxge_standin::{LabStruct, RgbStruct, decode_lab};
use crate::iccprofile::IccProfile;
use crate::indexedcs::IndexedCs;
use crate::pattern::Pattern;
use crate::patterncs::PatternCs;
use crate::util::{AddrSet, clamp, object_addr, rc_addr};

/// `kSRGBSamples1`
const SRGB_SAMPLES1: [u8; 192] = [
    0, 3, 6, 10, 13, 15, 18, 20, 22, 23, 25, 27, 28, 30, 31, 32, 34, 35, 36, 37, 38, 39, 40, 41,
    42, 43, 44, 45, 46, 47, 48, 49, 49, 50, 51, 52, 53, 53, 54, 55, 56, 56, 57, 58, 58, 59, 60, 61,
    61, 62, 62, 63, 64, 64, 65, 66, 66, 67, 67, 68, 68, 69, 70, 70, 71, 71, 72, 72, 73, 73, 74, 74,
    75, 76, 76, 77, 77, 78, 78, 79, 79, 79, 80, 80, 81, 81, 82, 82, 83, 83, 84, 84, 85, 85, 85, 86,
    86, 87, 87, 88, 88, 88, 89, 89, 90, 90, 91, 91, 91, 92, 92, 93, 93, 93, 94, 94, 95, 95, 95, 96,
    96, 97, 97, 97, 98, 98, 98, 99, 99, 99, 100, 100, 101, 101, 101, 102, 102, 102, 103, 103, 103,
    104, 104, 104, 105, 105, 106, 106, 106, 107, 107, 107, 108, 108, 108, 109, 109, 109, 110, 110,
    110, 110, 111, 111, 111, 112, 112, 112, 113, 113, 113, 114, 114, 114, 115, 115, 115, 115, 116,
    116, 116, 117, 117, 117, 118, 118, 118, 118, 119, 119, 119, 120,
];

/// `kSRGBSamples2`
const SRGB_SAMPLES2: [u8; 208] = [
    120, 121, 122, 124, 125, 126, 127, 128, 129, 130, 131, 132, 133, 134, 135, 136, 137, 138, 139,
    140, 141, 142, 143, 144, 145, 146, 147, 148, 148, 149, 150, 151, 152, 153, 154, 155, 155, 156,
    157, 158, 159, 159, 160, 161, 162, 163, 163, 164, 165, 166, 167, 167, 168, 169, 170, 170, 171,
    172, 173, 173, 174, 175, 175, 176, 177, 178, 178, 179, 180, 180, 181, 182, 182, 183, 184, 185,
    185, 186, 187, 187, 188, 189, 189, 190, 190, 191, 192, 192, 193, 194, 194, 195, 196, 196, 197,
    197, 198, 199, 199, 200, 200, 201, 202, 202, 203, 203, 204, 205, 205, 206, 206, 207, 208, 208,
    209, 209, 210, 210, 211, 212, 212, 213, 213, 214, 214, 215, 215, 216, 216, 217, 218, 218, 219,
    219, 220, 220, 221, 221, 222, 222, 223, 223, 224, 224, 225, 226, 226, 227, 227, 228, 228, 229,
    229, 230, 230, 231, 231, 232, 232, 233, 233, 234, 234, 235, 235, 236, 236, 237, 237, 238, 238,
    238, 239, 239, 240, 240, 241, 241, 242, 242, 243, 243, 244, 244, 245, 245, 246, 246, 246, 247,
    247, 248, 248, 249, 249, 250, 250, 251, 251, 251, 252, 252, 253, 253, 254, 254, 255, 255,
];

/// `kBlackWhitePointCount`
const BLACK_WHITE_POINT_COUNT: usize = 3;

/// `GetBlackPoint`: /BlackPoint, or the default of three zeros when it is
/// not an array of three numbers that are not negative.
fn get_black_point(dict: &Dictionary) -> [f32; BLACK_WHITE_POINT_COUNT] {
    // `GetDefaultBlackPoint`
    const DEFAULT: [f32; BLACK_WHITE_POINT_COUNT] = [0.0; BLACK_WHITE_POINT_COUNT];

    let Some(param) = dict.get_array_for("BlackPoint") else {
        return DEFAULT;
    };
    if param.size() != BLACK_WHITE_POINT_COUNT {
        return DEFAULT;
    }

    // Check to make sure all values are non-negative.
    let mut points = [0.0; BLACK_WHITE_POINT_COUNT];
    for (i, point) in points.iter_mut().enumerate() {
        *point = param.get_float_at(i);
        if *point < 0.0 {
            return DEFAULT;
        }
    }
    points
}

/// `GetWhitePoint`: /WhitePoint, which has to be an array of three numbers,
/// the first and the last positive and the second 1.
fn get_white_point(dict: &Dictionary) -> Option<[f32; BLACK_WHITE_POINT_COUNT]> {
    let param = dict.get_array_for("WhitePoint")?;
    if param.size() != BLACK_WHITE_POINT_COUNT {
        return None;
    }

    let mut points = [0.0; BLACK_WHITE_POINT_COUNT];
    for (i, point) in points.iter_mut().enumerate() {
        *point = param.get_float_at(i);
    }
    (points[0] > 0.0 && points[1] == 1.0 && points[2] > 0.0).then_some(points)
}

/// `Vector_3by1`
#[derive(Clone, Copy)]
struct Vector3by1 {
    a: f32,
    b: f32,
    c: f32,
}

/// `Matrix_3by3`
#[derive(Clone, Copy)]
struct Matrix3by3 {
    a: f32,
    b: f32,
    c: f32,
    d: f32,
    e: f32,
    f: f32,
    g: f32,
    h: f32,
    i: f32,
}

impl Matrix3by3 {
    /// `Matrix_3by3()`: all zeros.
    const ZERO: Matrix3by3 = Matrix3by3::new(0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);

    #[allow(clippy::too_many_arguments)]
    const fn new(a: f32, b: f32, c: f32, d: f32, e: f32, f: f32, g: f32, h: f32, i: f32) -> Self {
        Matrix3by3 {
            a,
            b,
            c,
            d,
            e,
            f,
            g,
            h,
            i,
        }
    }

    /// `Matrix_3by3::Inverse`: all zeros for a matrix that has none.
    fn inverse(&self) -> Matrix3by3 {
        let Matrix3by3 {
            a,
            b,
            c,
            d,
            e,
            f,
            g,
            h,
            i,
        } = *self;
        let det = a * (e * i - f * h) - b * (i * d - f * g) + c * (d * h - e * g);
        if det.abs() < f32::EPSILON {
            return Matrix3by3::ZERO;
        }

        Matrix3by3::new(
            (e * i - f * h) / det,
            -(b * i - c * h) / det,
            (b * f - c * e) / det,
            -(d * i - f * g) / det,
            (a * i - c * g) / det,
            -(a * f - c * d) / det,
            (d * h - e * g) / det,
            -(a * h - b * g) / det,
            (a * e - b * d) / det,
        )
    }

    /// `Matrix_3by3::Multiply`
    fn multiply(&self, m: &Matrix3by3) -> Matrix3by3 {
        let Matrix3by3 {
            a,
            b,
            c,
            d,
            e,
            f,
            g,
            h,
            i,
        } = *self;
        Matrix3by3::new(
            a * m.a + b * m.d + c * m.g,
            a * m.b + b * m.e + c * m.h,
            a * m.c + b * m.f + c * m.i,
            d * m.a + e * m.d + f * m.g,
            d * m.b + e * m.e + f * m.h,
            d * m.c + e * m.f + f * m.i,
            g * m.a + h * m.d + i * m.g,
            g * m.b + h * m.e + i * m.h,
            g * m.c + h * m.f + i * m.i,
        )
    }

    /// `Matrix_3by3::TransformVector`
    fn transform_vector(&self, v: &Vector3by1) -> Vector3by1 {
        Vector3by1 {
            a: self.a * v.a + self.b * v.b + self.c * v.c,
            b: self.d * v.a + self.e * v.b + self.f * v.c,
            c: self.g * v.a + self.h * v.b + self.i * v.c,
        }
    }
}

/// `RGB_Conversion`: a linear component as an sRGB one, by the tables.
fn rgb_conversion(color_component: f32) -> f32 {
    if color_component.is_nan() {
        return 0.0;
    }
    let color_component = clamp(color_component, 0.0, 1.0);
    let scale = (color_component * 1023.0) as i32;
    if scale < 192 {
        return f32::from(SRGB_SAMPLES1[scale as usize]) / 255.0;
    }
    f32::from(SRGB_SAMPLES2[(scale / 4 - 48) as usize]) / 255.0
}

/// `XYZ_to_sRGB`
fn xyz_to_srgb(x: f32, y: f32, z: f32) -> RgbStruct<f32> {
    let r1 = 3.2410 * x - 1.5374 * y - 0.4986 * z;
    let g1 = -0.9692 * x + 1.8760 * y + 0.0416 * z;
    let b1 = 0.0556 * x - 0.2040 * y + 1.0570 * z;
    RgbStruct {
        red: rgb_conversion(r1),
        green: rgb_conversion(g1),
        blue: rgb_conversion(b1),
    }
}

/// `XYZ_to_sRGB_WhitePoint`
fn xyz_to_srgb_white_point(x: f32, y: f32, z: f32, xw: f32, yw: f32, zw: f32) -> RgbStruct<f32> {
    // The following RGB_xyz is based on
    // sRGB value {Rx,Ry}={0.64, 0.33}, {Gx,Gy}={0.30, 0.60}, {Bx,By}={0.15, 0.06}

    const RX: f32 = 0.64;
    const RY: f32 = 0.33;
    const GX: f32 = 0.30;
    const GY: f32 = 0.60;
    const BX: f32 = 0.15;
    const BY: f32 = 0.06;
    let rgb_xyz = Matrix3by3::new(
        RX,
        GX,
        BX,
        RY,
        GY,
        BY,
        1.0 - RX - RY,
        1.0 - GX - GY,
        1.0 - BX - BY,
    );
    let white_point = Vector3by1 {
        a: xw,
        b: yw,
        c: zw,
    };
    let xyz = Vector3by1 { a: x, b: y, c: z };

    let rgb_sum_xyz = rgb_xyz.inverse().transform_vector(&white_point);
    let rgb_sum_xyz_diag = Matrix3by3::new(
        rgb_sum_xyz.a,
        0.0,
        0.0,
        0.0,
        rgb_sum_xyz.b,
        0.0,
        0.0,
        0.0,
        rgb_sum_xyz.c,
    );
    let m = rgb_xyz.multiply(&rgb_sum_xyz_diag);
    let rgb = m.inverse().transform_vector(&xyz);

    RgbStruct {
        red: rgb_conversion(rgb.a),
        green: rgb_conversion(rgb.b),
        blue: rgb_conversion(rgb.c),
    }
}

/// `StockColorSpaces`
struct StockColorSpaces {
    gray: Rc<ColorSpace>,
    rgb: Rc<ColorSpace>,
    cmyk: Rc<ColorSpace>,
    pattern: Rc<ColorSpace>,
}

impl StockColorSpaces {
    fn new() -> Self {
        let mut pattern = ColorSpace::new(Family::Pattern, Kind::Pattern(PatternCs::new()));
        // `CPDF_PatternCS::InitializeStockPattern`
        pattern.set_components_for_stock_cs(1);
        StockColorSpaces {
            gray: Rc::new(devicecs::new_device_cs(Family::DeviceGray)),
            rgb: Rc::new(devicecs::new_device_cs(Family::DeviceRGB)),
            cmyk: Rc::new(devicecs::new_device_cs(Family::DeviceCMYK)),
            pattern: Rc::new(pattern),
        }
    }
}

thread_local! {
    /// `g_stock_colorspaces`. Colour spaces are not shared between threads,
    /// so each thread has its own.
    static STOCK_COLORSPACES: StockColorSpaces = StockColorSpaces::new();
}

/// `kMaxPatternColorComps`
pub const MAX_PATTERN_COLOR_COMPS: usize = 16;

/// `PatternValue`: the value of a colour in a Pattern colour space: the
/// pattern, and for an uncoloured tiling pattern the components of the
/// colour in the base colour space.
#[derive(Debug, Clone, Default)]
pub struct PatternValue {
    retained_pattern: Option<Pattern>,
    comps: [f32; MAX_PATTERN_COLOR_COMPS],
}

impl PatternValue {
    /// `PatternValue()`
    pub fn new() -> Self {
        Self::default()
    }

    /// `PatternValue::SetComps`. PDFium `CHECK`s that there are no more
    /// than [`MAX_PATTERN_COLOR_COMPS`]; here those that fit are kept.
    pub fn set_comps(&mut self, comps: &[f32]) {
        let count = comps.len().min(MAX_PATTERN_COLOR_COMPS);
        self.comps[..count].copy_from_slice(&comps[..count]);
    }

    /// `PatternValue::GetComps`
    pub fn get_comps(&self) -> &[f32] {
        &self.comps
    }

    /// `PatternValue::GetPattern`
    pub fn get_pattern(&self) -> Option<Pattern> {
        self.retained_pattern.clone()
    }

    /// `PatternValue::SetPattern`
    pub fn set_pattern(&mut self, pattern: Option<Pattern>) {
        self.retained_pattern = pattern;
    }
}

/// `CPDF_ColorSpace::Family`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Unknown = 0,
    DeviceGray = 1,
    DeviceRGB = 2,
    DeviceCMYK = 3,
    CalGray = 4,
    CalRGB = 5,
    Lab = 6,
    ICCBased = 7,
    Separation = 8,
    DeviceN = 9,
    Indexed = 10,
    Pattern = 11,
}

/// The set of objects that colour spaces are being loaded from:
/// `std::set<const CPDF_Object*>` in `CPDF_ColorSpace::Load`. PDFium's guard
/// against a colour space that is defined by itself.
pub type VisitedSet = AddrSet;

/// The subclass of a `CPDF_ColorSpace`.
#[derive(Debug)]
pub(crate) enum Kind {
    /// `CPDF_DeviceCS`: DeviceGray, DeviceRGB or DeviceCMYK, as the family
    /// says.
    Device,
    CalGray(CalGray),
    CalRgb(CalRgb),
    Lab(LabCs),
    IccBased(IccBasedCs),
    Separation(SeparationCs),
    DeviceN(DeviceNCs),
    Indexed(IndexedCs),
    Pattern(PatternCs),
}

/// `CPDF_ColorSpace`
#[derive(Debug)]
pub struct ColorSpace {
    family: Family,
    components: u32,
    array: Option<Rc<Array>>,
    kind: Kind,
}

impl ColorSpace {
    /// `CPDF_ColorSpace(Family family)`: a colour space that is not loaded
    /// yet.
    pub(crate) fn new(family: Family, kind: Kind) -> Self {
        ColorSpace {
            family,
            components: 0,
            array: None,
            kind,
        }
    }

    /// `CPDF_ColorSpace::GetStockCS`. `family` must be one of `DeviceGray`,
    /// `DeviceRGB`, `DeviceCMYK` and `Pattern`. (PDFium does not expect
    /// another, `NOTREACHED`; here another gives DeviceGray.)
    pub fn get_stock_cs(family: Family) -> Rc<ColorSpace> {
        STOCK_COLORSPACES.with(|stock| match family {
            Family::DeviceRGB => Rc::clone(&stock.rgb),
            Family::DeviceCMYK => Rc::clone(&stock.cmyk),
            Family::Pattern => Rc::clone(&stock.pattern),
            _ => {
                debug_assert!(family == Family::DeviceGray);
                Rc::clone(&stock.gray)
            }
        })
    }

    /// `CPDF_ColorSpace::GetStockCSForName`: the stock colour space of a
    /// name, also of the short names of inline images.
    pub fn get_stock_cs_for_name(name: &[u8]) -> Option<Rc<ColorSpace>> {
        if name == b"DeviceRGB" || name == b"RGB" {
            return Some(Self::get_stock_cs(Family::DeviceRGB));
        }
        if name == b"DeviceGray" || name == b"G" {
            return Some(Self::get_stock_cs(Family::DeviceGray));
        }
        if name == b"DeviceCMYK" || name == b"CMYK" {
            return Some(Self::get_stock_cs(Family::DeviceCMYK));
        }
        if name == b"Pattern" {
            return Some(Self::get_stock_cs(Family::Pattern));
        }
        None
    }

    /// `CPDF_ColorSpace::Load`: the colour space of a name, of an array, or
    /// of a stream that has the name of a stock colour space among the
    /// values of its dictionary. Resources are not looked at and nothing is
    /// cached: for that there is
    /// [`DocPageData::get_color_space`](crate::docpagedata::DocPageData::get_color_space).
    ///
    /// `doc` is needed for the kinds that go through the caches of the
    /// document's page data: ICCBased, Indexed and Pattern. Without it they
    /// are refused (PDFium would crash). `visited` has the objects that are
    /// being loaded; one that is in it is refused.
    pub fn load(
        doc: Option<&Document>,
        obj: Option<&Object>,
        visited: &mut VisitedSet,
    ) -> Option<Rc<ColorSpace>> {
        let obj = obj?;

        let addr = object_addr(obj);
        if visited.contains(&addr) {
            return None;
        }

        // `ScopedSetInsertion`
        visited.insert(addr);
        let cs = Self::load_visited(doc, obj, visited);
        visited.remove(&addr);
        cs
    }

    fn load_visited(
        doc: Option<&Document>,
        obj: &Object,
        visited: &mut VisitedSet,
    ) -> Option<Rc<ColorSpace>> {
        if obj.is_name() {
            return Self::get_stock_cs_for_name(obj.get_string().as_bytes());
        }

        if let Some(stream) = obj.as_stream() {
            let dict = stream.get_dict();
            for (_, value) in dict.entries() {
                if let Some(value) = value.as_name() {
                    let ret = Self::get_stock_cs_for_name(value.get_string().as_bytes());
                    if ret.is_some() {
                        return ret;
                    }
                }
            }
            return None;
        }

        let array = obj.as_array()?;
        if array.is_empty() {
            return None;
        }

        let family_obj = array.get_direct_object_at(0)?;

        let familyname = family_obj.get_string();
        if array.size() == 1 {
            return Self::get_stock_cs_for_name(familyname.as_bytes());
        }

        let mut cs = Self::allocate_color_space(familyname.as_bytes())?;

        cs.array = Some(Rc::clone(array));
        cs.components = cs.v_load(doc, array, visited);
        if cs.components == 0 {
            return None;
        }

        Some(Rc::new(cs))
    }

    /// `CPDF_ColorSpace::AllocateColorSpace`: a colour space of the kind
    /// that the first four bytes of `family_name` name, not loaded yet.
    pub(crate) fn allocate_color_space(family_name: &[u8]) -> Option<ColorSpace> {
        // `FXBSTR_ID` of `ByteStringView::GetID`: the first four bytes,
        // zeros for those that are not there.
        let mut id = [0_u8; 4];
        for (byte, name_byte) in id.iter_mut().zip(family_name) {
            *byte = *name_byte;
        }
        Some(match &id {
            b"CalG" => ColorSpace::new(Family::CalGray, Kind::CalGray(CalGray::new())),
            b"CalR" => ColorSpace::new(Family::CalRGB, Kind::CalRgb(CalRgb::new())),
            b"Lab\0" => ColorSpace::new(Family::Lab, Kind::Lab(LabCs::new())),
            b"ICCB" => ColorSpace::new(Family::ICCBased, Kind::IccBased(IccBasedCs::new())),
            b"Inde" | b"I\0\0\0" => {
                ColorSpace::new(Family::Indexed, Kind::Indexed(IndexedCs::new()))
            }
            b"Sepa" => ColorSpace::new(Family::Separation, Kind::Separation(SeparationCs::new())),
            b"Devi" => ColorSpace::new(Family::DeviceN, Kind::DeviceN(DeviceNCs::new())),
            b"Patt" => ColorSpace::new(Family::Pattern, Kind::Pattern(PatternCs::new())),
            _ => return None,
        })
    }

    /// `CPDF_ColorSpace::ComponentsForFamily`, for the three device
    /// families. (PDFium does not expect another, `NOTREACHED`; here
    /// another gives 0.)
    pub fn components_for_family(family: Family) -> u32 {
        match family {
            Family::DeviceGray => 1,
            Family::DeviceRGB => 3,
            Family::DeviceCMYK => 4,
            _ => {
                debug_assert!(false, "not a device family");
                0
            }
        }
    }

    /// `CPDF_ColorSpace::CreateBufAndSetDefaultColor`: the initial colour.
    /// Should only be called if this colorspace is not a pattern.
    pub fn create_buf_and_set_default_color(&self) -> Vec<f32> {
        debug_assert!(self.family != Family::Pattern);

        (0..self.components)
            .map(|i| self.get_default_value(i as i32).0)
            .collect()
    }

    /// `CPDF_ColorSpace::ComponentCount`
    pub fn component_count(&self) -> u32 {
        self.components
    }

    /// `CPDF_ColorSpace::GetFamily`
    pub fn get_family(&self) -> Family {
        self.family
    }

    /// `CPDF_ColorSpace::IsSpecial`
    pub fn is_special(&self) -> bool {
        matches!(
            self.family,
            Family::Separation | Family::DeviceN | Family::Indexed | Family::Pattern
        )
    }

    /// `CPDF_ColorSpace::GetRGBOrZerosOnError`: wrapper around
    /// [`get_rgb`](Self::get_rgb) that returns black (0, 0, 0) when an
    /// actual value can not be determined.
    pub fn get_rgb_or_zeros_on_error(&self, buf: &[f32]) -> RgbStruct<f32> {
        self.get_rgb(buf).unwrap_or_default()
    }

    /// `CPDF_ColorSpace::GetRGB`: the colour of the components in `buf` as
    /// RGB. `None` when it cannot be determined: a Separation that is
    /// /None, a tint transform that fails, an index that is out of range.
    ///
    /// Use [`PatternCs::get_pattern_rgb`] instead for patterns: for a
    /// Pattern space this is `None` (PDFium does not expect the call,
    /// `NOTREACHED`). A `buf` that has fewer values than the colour space
    /// needs is `None` as well (PDFium `CHECK`s).
    pub fn get_rgb(&self, buf: &[f32]) -> Option<RgbStruct<f32>> {
        match &self.kind {
            Kind::Device => devicecs::get_rgb(self.family, buf),
            Kind::CalGray(cs) => cs.get_rgb(buf),
            Kind::CalRgb(cs) => cs.get_rgb(buf),
            Kind::Lab(cs) => cs.get_rgb(buf),
            Kind::IccBased(cs) => cs.get_rgb(self.components, buf),
            Kind::Separation(cs) => cs.get_rgb(buf),
            Kind::DeviceN(cs) => cs.get_rgb(self.components, buf),
            Kind::Indexed(cs) => cs.get_rgb(buf),
            Kind::Pattern(_) => None,
        }
    }

    /// `CPDF_ColorSpace::GetIccProfile`: `None` because only an ICCBased
    /// space supports ICC profiles; that one returns its profile.
    pub fn get_icc_profile(&self) -> Option<Rc<IccProfile>> {
        match &self.kind {
            Kind::IccBased(cs) => cs.profile.clone(),
            _ => None,
        }
    }

    /// `CPDF_ColorSpace::GetDefaultValue`: the initial value of a component
    /// and the least and the greatest value it can have, in this order.
    pub fn get_default_value(&self, component: i32) -> (f32, f32, f32) {
        match &self.kind {
            Kind::Device => devicecs::get_default_value(self.family, component),
            Kind::Lab(cs) => cs.get_default_value(component),
            Kind::Separation(_) | Kind::DeviceN(_) => (1.0, 0.0, 1.0),
            _ => Self::default_default_value(),
        }
    }

    /// `CPDF_ColorSpace::GetDefaultValue` of the base class.
    pub(crate) fn default_default_value() -> (f32, f32, f32) {
        (0.0, 0.0, 1.0)
    }

    /// `CPDF_ColorSpace::TranslateImageLine`: converts `pixels` pixels of
    /// one byte for each component in `src` to pixels of three bytes, blue
    /// first, in `dest`. `is_transparency_mask` is only for DeviceCMYK:
    /// the line is then of an image that is a soft mask.
    ///
    /// Where PDFium `CHECK`s that the buffers are long enough, the pixels
    /// that fit are converted.
    pub fn translate_image_line(
        &self,
        dest: &mut [u8],
        src: &[u8],
        pixels: usize,
        is_transparency_mask: bool,
    ) {
        match &self.kind {
            Kind::Device => {
                devicecs::translate_image_line(self.family, dest, src, pixels, is_transparency_mask)
            }
            Kind::CalGray(cs) => cs.translate_image_line(dest, src, pixels, is_transparency_mask),
            Kind::CalRgb(cs) => cs.translate_image_line(dest, src, pixels, is_transparency_mask),
            Kind::Lab(cs) => cs.translate_image_line(dest, src, pixels, is_transparency_mask),
            Kind::IccBased(cs) => cs.translate_image_line(dest, src, pixels, is_transparency_mask),
            _ => self.translate_image_line_base(dest, src, pixels, is_transparency_mask),
        }
    }

    /// `CPDF_ColorSpace::TranslateImageLine` of the base class: each pixel
    /// through [`get_rgb`](Self::get_rgb).
    fn translate_image_line_base(
        &self,
        dest: &mut [u8],
        src: &[u8],
        pixels: usize,
        is_transparency_mask: bool,
    ) {
        // Transparency masks are only used with CMYK colorspaces, not base CS.
        debug_assert!(!is_transparency_mask);

        let components = self.components as usize;
        let mut values = vec![0.0_f32; components];
        let divisor: f32 = if self.family != Family::Indexed {
            255.0
        } else {
            1.0
        };
        for (i, dest_pix) in dest
            .as_chunks_mut::<3>()
            .0
            .iter_mut()
            .take(pixels)
            .enumerate()
        {
            let Some(src_pix) = src.get(i * components..(i + 1) * components) else {
                break;
            };
            for (value, byte) in values.iter_mut().zip(src_pix) {
                *value = f32::from(*byte) / divisor;
            }
            let rgb = self.get_rgb_or_zeros_on_error(&values);
            // `static_cast<int32_t>` of a float, then the low byte.
            dest_pix[0] = (rgb.blue * 255.0) as i32 as u8;
            dest_pix[1] = (rgb.green * 255.0) as i32 as u8;
            dest_pix[2] = (rgb.red * 255.0) as i32 as u8;
        }
    }

    /// `CPDF_ColorSpace::IsNormal`
    pub fn is_normal(&self) -> bool {
        match &self.kind {
            Kind::IccBased(cs) => cs.is_normal(),
            _ => matches!(
                self.family,
                Family::DeviceGray
                    | Family::DeviceRGB
                    | Family::DeviceCMYK
                    | Family::CalGray
                    | Family::CalRGB
            ),
        }
    }

    /// `CPDF_ColorSpace::AsPatternCS`: the Pattern space if this is one.
    pub fn as_pattern_cs(&self) -> Option<&PatternCs> {
        match &self.kind {
            Kind::Pattern(cs) => Some(cs),
            _ => None,
        }
    }

    /// `CPDF_ColorSpace::AsIndexedCS`: the Indexed space if this is one.
    pub fn as_indexed_cs(&self) -> Option<&IndexedCs> {
        match &self.kind {
            Kind::Indexed(cs) => Some(cs),
            _ => None,
        }
    }

    /// `v_Load`: returns the number of components, or 0 on failure.
    fn v_load(
        &mut self,
        doc: Option<&Document>,
        array: &Rc<Array>,
        visited: &mut VisitedSet,
    ) -> u32 {
        match &mut self.kind {
            // Unlike the other kinds, a device colour space is never loaded.
            Kind::Device => 0,
            Kind::CalGray(cs) => cs.v_load(array),
            Kind::CalRgb(cs) => cs.v_load(array),
            Kind::Lab(cs) => cs.v_load(array),
            Kind::IccBased(cs) => cs.v_load(doc, array, visited),
            Kind::Separation(cs) => cs.v_load(doc, array, visited),
            Kind::DeviceN(cs) => cs.v_load(doc, array, visited),
            Kind::Indexed(cs) => cs.v_load(doc, array, visited),
            Kind::Pattern(cs) => cs.v_load(doc, array, visited),
        }
    }

    /// `CPDF_ColorSpace::SetComponentsForStockCS`: stock colorspaces are
    /// not loaded normally. This initializes their components count.
    pub(crate) fn set_components_for_stock_cs(&mut self, components: u32) {
        self.components = components;
    }
}

/// `CPDF_ColorSpace::HasSameArray`: whether `obj` is the array the colour
/// space is being loaded from.
pub(crate) fn has_same_array(array: &Rc<Array>, obj: Option<&Object>) -> bool {
    obj.is_some_and(|obj| object_addr(obj) == rc_addr(array))
}

/// `CPDF_CalGray`
#[derive(Debug)]
pub struct CalGray {
    gamma: f32,
    white_point: [f32; BLACK_WHITE_POINT_COUNT],
    black_point: [f32; BLACK_WHITE_POINT_COUNT],
}

impl CalGray {
    /// `CPDF_CalGray::kDefaultGamma`
    const DEFAULT_GAMMA: f32 = 1.0;

    fn new() -> Self {
        CalGray {
            gamma: Self::DEFAULT_GAMMA,
            white_point: [1.0, 1.0, 1.0],
            black_point: [0.0, 0.0, 0.0],
        }
    }

    /// `CPDF_CalGray::v_Load`
    fn v_load(&mut self, array: &Array) -> u32 {
        let Some(dict) = array.get_dict_at(1) else {
            return 0;
        };

        let Some(white_point) = get_white_point(&dict) else {
            return 0;
        };
        self.white_point = white_point;

        self.black_point = get_black_point(&dict);

        self.gamma = dict.get_float_for("Gamma");
        if self.gamma == 0.0 {
            self.gamma = Self::DEFAULT_GAMMA;
        }
        1
    }

    /// `CPDF_CalGray::GetRGB`: the gray as it is; the gamma and the white
    /// point are not applied.
    fn get_rgb(&self, buf: &[f32]) -> Option<RgbStruct<f32>> {
        let gray = *buf.first()?;
        Some(RgbStruct {
            red: gray,
            green: gray,
            blue: gray,
        })
    }

    /// `CPDF_CalGray::TranslateImageLine`
    fn translate_image_line(
        &self,
        dest: &mut [u8],
        src: &[u8],
        pixels: usize,
        is_transparency_mask: bool,
    ) {
        // Transparency masks are only used with CMYK colorspaces, not CalGray.
        debug_assert!(!is_transparency_mask);

        for (rgb, gray) in dest.as_chunks_mut::<3>().0.iter_mut().zip(src).take(pixels) {
            *rgb = [*gray; 3];
        }
    }
}

/// `CPDF_CalRGB`
#[derive(Debug)]
pub struct CalRgb {
    white_point: [f32; BLACK_WHITE_POINT_COUNT],
    black_point: [f32; BLACK_WHITE_POINT_COUNT],
    gamma: Option<[f32; Self::GAMMA_COUNT]>,
    matrix: Option<[f32; Self::MATRIX_COUNT]>,
}

impl CalRgb {
    /// `CPDF_CalRGB::kGammaCount`
    const GAMMA_COUNT: usize = 3;
    /// `CPDF_CalRGB::kMatrixCount`
    const MATRIX_COUNT: usize = 9;

    fn new() -> Self {
        CalRgb {
            white_point: [1.0, 1.0, 1.0],
            black_point: [0.0, 0.0, 0.0],
            gamma: None,
            matrix: None,
        }
    }

    /// `CPDF_CalRGB::v_Load`
    fn v_load(&mut self, array: &Array) -> u32 {
        let Some(dict) = array.get_dict_at(1) else {
            return 0;
        };

        let Some(white_point) = get_white_point(&dict) else {
            return 0;
        };
        self.white_point = white_point;

        self.black_point = get_black_point(&dict);

        if let Some(gamma_array) = dict.get_array_for("Gamma") {
            let mut gamma = [0.0; Self::GAMMA_COUNT];
            for (i, value) in gamma.iter_mut().enumerate() {
                *value = gamma_array.get_float_at(i);
            }
            self.gamma = Some(gamma);
        }

        if let Some(matrix_array) = dict.get_array_for("Matrix") {
            let mut matrix = [0.0; Self::MATRIX_COUNT];
            for (i, value) in matrix.iter_mut().enumerate() {
                *value = matrix_array.get_float_at(i);
            }
            self.matrix = Some(matrix);
        }
        3
    }

    /// `CPDF_CalRGB::GetRGB`
    fn get_rgb(&self, buf: &[f32]) -> Option<RgbStruct<f32>> {
        let &[mut a, mut b, mut c] = buf.first_chunk::<3>()?;
        if let Some(gamma) = &self.gamma {
            a = a.powf(gamma[0]);
            b = b.powf(gamma[1]);
            c = c.powf(gamma[2]);
        }

        let (x, y, z) = match &self.matrix {
            Some(matrix) => (
                matrix[0] * a + matrix[3] * b + matrix[6] * c,
                matrix[1] * a + matrix[4] * b + matrix[7] * c,
                matrix[2] * a + matrix[5] * b + matrix[8] * c,
            ),
            None => (a, b, c),
        };
        Some(xyz_to_srgb_white_point(
            x,
            y,
            z,
            self.white_point[0],
            self.white_point[1],
            self.white_point[2],
        ))
    }

    /// `CPDF_CalRGB::TranslateImageLine`: the bytes as they are, in the
    /// other order.
    fn translate_image_line(
        &self,
        dest: &mut [u8],
        src: &[u8],
        pixels: usize,
        is_transparency_mask: bool,
    ) {
        // Transparency masks are only used with CMYK colorspaces, not CalRGB.
        debug_assert!(!is_transparency_mask);
        reverse_rgb(dest, src, pixels);
    }
}

/// `CPDF_LabCS`
#[derive(Debug)]
pub struct LabCs {
    white_point: [f32; BLACK_WHITE_POINT_COUNT],
    black_point: [f32; BLACK_WHITE_POINT_COUNT],
    ranges: [f32; Self::RANGES_COUNT],
}

impl LabCs {
    /// `CPDF_LabCS::kRangesCount`
    const RANGES_COUNT: usize = 4;

    fn new() -> Self {
        LabCs {
            white_point: [1.0, 1.0, 1.0],
            black_point: [0.0, 0.0, 0.0],
            ranges: [0.0; Self::RANGES_COUNT],
        }
    }

    /// `CPDF_LabCS::GetDefaultValue`
    fn get_default_value(&self, component: i32) -> (f32, f32, f32) {
        debug_assert!(component < 3);

        if component > 0
            && let Some(&[range_min, range_max]) = self
                .ranges
                .get(component as usize * 2 - 2..)
                .and_then(|ranges| ranges.first_chunk::<2>())
            && range_min <= range_max
        {
            return (clamp(0.0, range_min, range_max), range_min, range_max);
        }

        (0.0, 0.0, 100.0)
    }

    /// `CPDF_LabCS::v_Load`
    fn v_load(&mut self, array: &Array) -> u32 {
        let Some(dict) = array.get_dict_at(1) else {
            return 0;
        };

        let Some(white_point) = get_white_point(&dict) else {
            return 0;
        };
        self.white_point = white_point;

        self.black_point = get_black_point(&dict);

        let param = dict.get_array_for("Range");
        const DEFAULT_RANGES: [f32; LabCs::RANGES_COUNT] = [-100.0, 100.0, -100.0, 100.0];
        for (i, range) in self.ranges.iter_mut().enumerate() {
            *range = match &param {
                Some(param) => param.get_float_at(i),
                None => DEFAULT_RANGES[i],
            };
        }
        3
    }

    /// `CPDF_LabCS::GetRGB`. The white point is not used: the conversion is
    /// for D50.
    fn get_rgb(&self, buf: &[f32]) -> Option<RgbStruct<f32>> {
        let &[lstar, astar, bstar] = buf.first_chunk::<3>()?;
        let m = (lstar + 16.0) / 116.0;
        let l = m + astar / 500.0;
        let n = m - bstar / 200.0;
        let x = if l < 0.2069 {
            0.957 * 0.12842 * (l - 0.1379)
        } else {
            0.957 * l * l * l
        };

        let y = if m < 0.2069 {
            0.12842 * (m - 0.1379)
        } else {
            m * m * m
        };

        let z = if n < 0.2069 {
            1.0889 * 0.12842 * (n - 0.1379)
        } else {
            1.0889 * n * n * n
        };

        Some(xyz_to_srgb(x, y, z))
    }

    /// `CPDF_LabCS::TranslateImageLine`
    fn translate_image_line(
        &self,
        dest: &mut [u8],
        src: &[u8],
        pixels: usize,
        is_transparency_mask: bool,
    ) {
        // Transparency masks are only used with CMYK colorspaces, not Lab.
        debug_assert!(!is_transparency_mask);

        for (bgr, lab) in dest
            .as_chunks_mut::<3>()
            .0
            .iter_mut()
            .zip(src.as_chunks::<3>().0)
            .take(pixels)
        {
            let decoded = decode_lab(LabStruct {
                lightness_star: lab[0],
                a_star: lab[1],
                b_star: lab[2],
            });
            let rgb = self
                .get_rgb(&[decoded.lightness_star, decoded.a_star, decoded.b_star])
                .unwrap_or_default();
            bgr[0] = (rgb.blue * 255.0) as i32 as u8;
            bgr[1] = (rgb.green * 255.0) as i32 as u8;
            bgr[2] = (rgb.red * 255.0) as i32 as u8;
        }
    }
}

/// `CPDF_ICCBasedCS`
#[derive(Debug)]
pub struct IccBasedCs {
    /// May be fallback CS in some cases.
    base_cs: Option<Rc<ColorSpace>>,
    profile: Option<Rc<IccProfile>>,
    ranges: Vec<f32>,
}

impl IccBasedCs {
    fn new() -> Self {
        IccBasedCs {
            base_cs: None,
            profile: None,
            ranges: Vec::new(),
        }
    }

    /// `CPDF_ICCBasedCS::v_Load`
    fn v_load(&mut self, doc: Option<&Document>, array: &Array, visited: &mut VisitedSet) -> u32 {
        let Some(stream) = array.get_stream_at(1) else {
            return 0;
        };

        // The ISO 32000-1:2008 spec says the number of components must be
        // valid. While some PDF viewers tolerate invalid values, Acrobat does
        // not, so be consistent with Acrobat and reject bad values.
        let dict = stream.get_dict();
        let dict_components = dict.get_integer_for("N");
        if !IccTransform::is_valid_icc_components(dict_components) {
            return 0;
        }

        // Safe to cast, as the value just got validated.
        let components = dict_components as u32;
        let Some(page_data) = doc.and_then(DocPageData::from_document) else {
            return 0;
        };
        let Some(profile) = page_data.get_icc_profile(stream) else {
            return 0;
        };
        let supported = profile.is_supported();
        self.profile = Some(profile);

        // If PDFium does not understand the ICC profile format at all, or if
        // it's SRGB, a profile PDFium recognizes but does not support well,
        // then try the alternate profile.
        if !supported && !self.find_alternate_profile(doc, &dict, visited, components) {
            // If there is no alternate profile, use a stock profile as
            // mentioned in the ISO 32000-1:2008 spec in table 66 in the
            // "Alternate" key description.
            debug_assert!(self.base_cs.is_none());
            self.base_cs = Some(Self::get_stock_alternate_profile(components));
        }

        // TODO(crbug.com/42271155): Use this data to clamp color components.
        self.ranges = Self::get_ranges(&dict, components);
        components
    }

    /// `CPDF_ICCBasedCS::GetRGB`
    fn get_rgb(&self, components: u32, buf: &[f32]) -> Option<RgbStruct<f32>> {
        let profile = self.profile.as_ref()?;
        if profile.is_srgb() {
            let &[red, green, blue] = buf.first_chunk::<3>()?;
            return Some(RgbStruct { red, green, blue });
        }
        if profile.is_supported() {
            let mut rgb = [0.0; 3];
            profile.translate(buf.get(..components as usize)?, &mut rgb);
            return Some(RgbStruct {
                red: rgb[0],
                green: rgb[1],
                blue: rgb[2],
            });
        }
        if let Some(base_cs) = &self.base_cs {
            return base_cs.get_rgb(buf);
        }
        Some(RgbStruct::default())
    }

    /// `CPDF_ICCBasedCS::TranslateImageLine`
    fn translate_image_line(
        &self,
        dest: &mut [u8],
        src: &[u8],
        pixels: usize,
        is_transparency_mask: bool,
    ) {
        // Transparency masks are only used with CMYK colorspaces, not ICCBased.
        debug_assert!(!is_transparency_mask);

        let Some(profile) = &self.profile else {
            return;
        };
        if profile.is_srgb() {
            reverse_rgb(dest, src, pixels);
            return;
        }
        if !profile.is_supported() {
            if let Some(base_cs) = &self.base_cs {
                base_cs.translate_image_line(dest, src, pixels, false);
            }
            return;
        }

        // `pdfium::checked_cast<int>(pixels)`
        let Ok(pixels) = i32::try_from(pixels) else {
            return;
        };
        profile.translate_scanline(dest, src, pixels);
    }

    /// `CPDF_ICCBasedCS::IsNormal`
    fn is_normal(&self) -> bool {
        let Some(profile) = &self.profile else {
            return false;
        };
        if profile.is_srgb() {
            return true;
        }
        if profile.is_supported() {
            return profile.is_normal();
        }
        if let Some(base_cs) = &self.base_cs {
            return base_cs.is_normal();
        }
        false
    }

    /// `CPDF_ICCBasedCS::FindAlternateProfile`: if no valid ICC profile or
    /// using sRGB, try looking for an alternate.
    fn find_alternate_profile(
        &mut self,
        doc: Option<&Document>,
        dict: &Dictionary,
        visited: &mut VisitedSet,
        expected_components: u32,
    ) -> bool {
        let Some(alter_cs_obj) = dict.get_direct_object_for("Alternate") else {
            return false;
        };

        let Some(alter_cs) = ColorSpace::load(doc, Some(&alter_cs_obj), visited) else {
            return false;
        };

        if alter_cs.get_family() == Family::Pattern {
            return false;
        }

        if alter_cs.component_count() != expected_components {
            return false;
        }

        self.base_cs = Some(alter_cs);
        true
    }

    /// `CPDF_ICCBasedCS::GetStockAlternateProfile`
    fn get_stock_alternate_profile(components: u32) -> Rc<ColorSpace> {
        match components {
            1 => ColorSpace::get_stock_cs(Family::DeviceGray),
            3 => ColorSpace::get_stock_cs(Family::DeviceRGB),
            // The number of components was validated: 4.
            _ => ColorSpace::get_stock_cs(Family::DeviceCMYK),
        }
    }

    /// `CPDF_ICCBasedCS::GetRanges`
    fn get_ranges(dict: &Dictionary, components: u32) -> Vec<f32> {
        debug_assert!(IccTransform::is_valid_icc_components(components as i32));
        let count = components as usize * 2;
        if let Some(ranges) = dict.get_array_for("Range")
            && ranges.size() >= count
        {
            return read_array_elements_to_vector(&ranges, count);
        }

        let mut ranges = Vec::with_capacity(count);
        for _ in 0..components {
            ranges.push(0.0);
            ranges.push(1.0);
        }
        ranges
    }

    /// The /Range of the profile's stream, or 0 to 1 for each component.
    /// PDFium reads it and does not use it yet.
    pub fn ranges(&self) -> &[f32] {
        &self.ranges
    }
}

/// `CPDF_SeparationCS`
#[derive(Debug)]
pub struct SeparationCs {
    /// The alternate colour space.
    base_cs: Option<Rc<ColorSpace>>,
    is_none_type: bool,
    func: Option<Function>,
}

impl SeparationCs {
    fn new() -> Self {
        SeparationCs {
            base_cs: None,
            is_none_type: false,
            func: None,
        }
    }

    /// `CPDF_SeparationCS::v_Load`
    fn v_load(
        &mut self,
        doc: Option<&Document>,
        array: &Rc<Array>,
        visited: &mut VisitedSet,
    ) -> u32 {
        self.is_none_type = array.get_byte_string_at(1) == "None";
        if self.is_none_type {
            return 1;
        }

        let alt_array = array.get_direct_object_at(2);
        if has_same_array(array, alt_array.as_ref()) {
            return 0;
        }

        self.base_cs = ColorSpace::load(doc, alt_array.as_ref(), visited);
        let Some(base_cs) = &self.base_cs else {
            return 0;
        };

        if base_cs.is_special() {
            return 0;
        }

        let func_obj = array.get_direct_object_at(3);
        if let Some(func_obj) = func_obj
            && !func_obj.is_name()
            && let Some(func) = Function::load(Some(func_obj))
            && func.output_count() >= base_cs.component_count()
        {
            self.func = Some(func);
        }
        1
    }

    /// `CPDF_SeparationCS::GetRGB`: the tint through the tint transform, in
    /// the alternate space. Without a tint transform the tint is each
    /// component of the alternate space.
    fn get_rgb(&self, buf: &[f32]) -> Option<RgbStruct<f32>> {
        if self.is_none_type {
            return None;
        }

        let tint = *buf.first()?;
        let Some(func) = &self.func else {
            let base_cs = self.base_cs.as_ref()?;
            let results = vec![tint; base_cs.component_count() as usize];
            return base_cs.get_rgb(&results);
        };

        // Using at least 16 elements due to the call alt_cs_->GetRGB() below.
        let mut results = zeroed_results(func.output_count().max(16))?;
        let nresults = func.call(&[tint], &mut results).unwrap_or(0);
        if nresults == 0 {
            return None;
        }

        self.base_cs.as_ref()?.get_rgb(&results)
    }
}

/// `CPDF_DeviceNCS`
#[derive(Debug)]
pub struct DeviceNCs {
    /// The alternate colour space.
    base_cs: Option<Rc<ColorSpace>>,
    func: Option<Function>,
}

impl DeviceNCs {
    fn new() -> Self {
        DeviceNCs {
            base_cs: None,
            func: None,
        }
    }

    /// `CPDF_DeviceNCS::v_Load`
    fn v_load(
        &mut self,
        doc: Option<&Document>,
        array: &Rc<Array>,
        visited: &mut VisitedSet,
    ) -> u32 {
        let Some(names) = array
            .get_direct_object_at(1)
            .as_ref()
            .and_then(Object::as_array)
            .cloned()
        else {
            return 0;
        };

        let alt_cs = array.get_direct_object_at(2);
        if alt_cs.is_none() || has_same_array(array, alt_cs.as_ref()) {
            return 0;
        }

        self.base_cs = ColorSpace::load(doc, alt_cs.as_ref(), visited);
        self.func = Function::load(array.get_direct_object_at(3));
        let (Some(base_cs), Some(func)) = (&self.base_cs, &self.func) else {
            return 0;
        };

        if base_cs.is_special() {
            return 0;
        }

        if func.output_count() < base_cs.component_count() {
            return 0;
        }

        // `fxcrt::CollectionSize<uint32_t>`
        u32::try_from(names.size()).unwrap_or(0)
    }

    /// `CPDF_DeviceNCS::GetRGB`: the components through the tint transform,
    /// in the alternate space.
    fn get_rgb(&self, components: u32, buf: &[f32]) -> Option<RgbStruct<f32>> {
        let func = self.func.as_ref()?;
        // Using at least 16 elements due to the call alt_cs_->GetRGB() below.
        let mut results = zeroed_results(func.output_count().max(16))?;
        let nresults = func
            .call(buf.get(..components as usize)?, &mut results)
            .unwrap_or(0);

        if nresults == 0 {
            return None;
        }
        self.base_cs.as_ref()?.get_rgb(&results)
    }
}

/// `std::vector<float> results(count)`: a buffer for the results of a tint
/// transform. `None` where it cannot be allocated (PDFium would die).
fn zeroed_results(count: u32) -> Option<Vec<f32>> {
    let mut results = Vec::new();
    results.try_reserve_exact(count as usize).ok()?;
    results.resize(count as usize, 0.0);
    Some(results)
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fpdfapi/page/cpdf_colorspace_unittest.cpp
    // (Copyright 2021 The PDFium Authors), and tests of the loading. The
    // values of every kind of colour space are compared with PDFium's in
    // tests/reference.rs.

    use fxcrt::ByteString;
    use parser::PdfString;

    use super::*;
    use crate::iccprofile::tests::fake_srgb_profile;
    use crate::test_support::{
        assert_float_eq, dict, int, name, name_array, nums, stream, stream_ref, test_document,
    };

    #[test]
    fn cal_gray_translate_image_line() {
        let cal = ColorSpace::allocate_color_space(b"CalG").unwrap();

        const SRC: [u8; 12] = [255, 0, 0, 0, 255, 0, 0, 0, 255, 128, 128, 128];
        let mut dst = [0xbd_u8; 12];
        // Transparency masks are only used with CMYK colorspaces, not CalGray.
        cal.translate_image_line(&mut dst, &SRC, 4, false);
        assert_eq!(dst, [255, 255, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn cal_rgb_translate_image_line() {
        let cal = ColorSpace::allocate_color_space(b"CalR").unwrap();

        const SRC: [u8; 12] = [255, 0, 0, 0, 255, 0, 0, 0, 255, 128, 128, 128];
        let mut dst = [0xbd_u8; 12];
        // Transparency masks are only used with CMYK colorspaces, not CalRGB.
        cal.translate_image_line(&mut dst, &SRC, 4, false);
        assert_eq!(dst, [0, 0, 255, 0, 255, 0, 255, 0, 0, 128, 128, 128]);
    }

    #[test]
    fn cal_rgb_get_rgb_nan() {
        let cs_array = name_array(&["CalRGB"]);
        // Large values overflow Matrix_3by3::Inverse() to NaN.
        cs_array.append(dict(vec![("WhitePoint", nums(&[1e20, 1.0, 1e20]))]));

        let mut visited = VisitedSet::new();
        let cs = ColorSpace::load(None, Some(&cs_array.into()), &mut visited).unwrap();

        let rgb = cs.get_rgb(&[0.5, 0.5, 0.5]).unwrap();
        assert_float_eq(0.0, rgb.red);
        assert_float_eq(0.0, rgb.green);
        assert_float_eq(0.0, rgb.blue);
    }

    // The tests below are not PDFium's.

    fn load(obj: impl Into<Object>) -> Option<Rc<ColorSpace>> {
        ColorSpace::load(None, Some(&obj.into()), &mut VisitedSet::new())
    }

    fn load_with(doc: &Document, obj: impl Into<Object>) -> Option<Rc<ColorSpace>> {
        ColorSpace::load(Some(doc), Some(&obj.into()), &mut VisitedSet::new())
    }

    /// A tint transform of one input and `outputs` outputs.
    fn tint(outputs: usize) -> Object {
        dict(vec![
            ("FunctionType", int(2)),
            ("Domain", nums(&[0.0, 1.0])),
            ("C0", nums(&vec![1.0; outputs])),
            ("C1", nums(&vec![0.0; outputs])),
            ("N", int(1)),
        ])
        .into()
    }

    fn lookup(bytes: &[u8]) -> Object {
        PdfString::new(ByteString::from(bytes)).into()
    }

    #[test]
    fn stock_color_spaces() {
        for (names, family, components) in [
            (["DeviceGray", "G"], Family::DeviceGray, 1),
            (["DeviceRGB", "RGB"], Family::DeviceRGB, 3),
            (["DeviceCMYK", "CMYK"], Family::DeviceCMYK, 4),
            (["Pattern", "Pattern"], Family::Pattern, 1),
        ] {
            let stock = ColorSpace::get_stock_cs(family);
            assert_eq!(stock.get_family(), family);
            assert_eq!(stock.component_count(), components);
            for cs_name in names {
                let cs = ColorSpace::get_stock_cs_for_name(cs_name.as_bytes()).unwrap();
                assert!(Rc::ptr_eq(&cs, &stock));
                assert!(Rc::ptr_eq(&load(name(cs_name)).unwrap(), &stock));
                // An array of the name alone is the name.
                assert!(Rc::ptr_eq(&load(name_array(&[cs_name])).unwrap(), &stock));
            }
        }
        assert!(ColorSpace::get_stock_cs_for_name(b"CalRGB").is_none());
        assert!(ColorSpace::get_stock_cs_for_name(b"").is_none());
        assert!(ColorSpace::get_stock_cs(Family::Pattern).is_special());
        assert!(
            ColorSpace::get_stock_cs(Family::Pattern)
                .as_pattern_cs()
                .is_some()
        );
    }

    #[test]
    fn load_refuses_what_is_no_color_space() {
        assert!(ColorSpace::load(None, None, &mut VisitedSet::new()).is_none());
        assert!(load(int(3)).is_none());
        assert!(load(name("Bogus")).is_none());
        assert!(load(Array::new()).is_none());
        assert!(load(name_array(&["Bogus"])).is_none());
        assert!(load(name_array(&["Bogus", "DeviceRGB"])).is_none());
        // The family is not a name or a string: it has no text.
        let numbers = Array::new();
        numbers.append(int(1));
        numbers.append(int(2));
        assert!(load(numbers).is_none());
        assert!(load(dict(vec![])).is_none());
    }

    #[test]
    fn stream_with_the_name_of_a_stock_color_space() {
        // PDFium takes the first value of the dictionary of a stream that
        // names a stock colour space.
        let cs = load(stream(b"", vec![("A", int(1)), ("B", name("DeviceCMYK"))])).unwrap();
        assert!(Rc::ptr_eq(
            &cs,
            &ColorSpace::get_stock_cs(Family::DeviceCMYK)
        ));
        assert!(load(stream(b"", vec![("A", name("CalRGB"))])).is_none());
        assert!(load(stream(b"", vec![])).is_none());
    }

    #[test]
    fn family_is_the_first_four_bytes() {
        // "DeviceRGB" in an array of more than one element is a DeviceN.
        let array = name_array(&["DeviceRGB"]);
        array.append(name_array(&["Spot"]));
        array.append(name("DeviceRGB"));
        array.append(tint(3));
        let cs = load(array).unwrap();
        assert_eq!(cs.get_family(), Family::DeviceN);
        assert_eq!(cs.component_count(), 1);

        let array = name_array(&["Separator", "Spot", "DeviceGray"]);
        array.append(tint(1));
        assert_eq!(load(array).unwrap().get_family(), Family::Separation);

        // "Lab" is the whole name.
        let white_point = || dict(vec![("WhitePoint", nums(&[0.9505, 1.0, 1.089]))]);
        let array = name_array(&["Lab"]);
        array.append(white_point());
        assert_eq!(load(array).unwrap().get_family(), Family::Lab);
        let array = name_array(&["Labs"]);
        array.append(white_point());
        assert!(load(array).is_none());
        let array = name_array(&["La"]);
        array.append(white_point());
        assert!(load(array).is_none());

        for (family_name, family) in [
            (&b"CalGray"[..], Family::CalGray),
            (b"CalRGB", Family::CalRGB),
            (b"Lab", Family::Lab),
            (b"ICCBased", Family::ICCBased),
            (b"Indexed", Family::Indexed),
            (b"I", Family::Indexed),
            (b"Separation", Family::Separation),
            (b"DeviceN", Family::DeviceN),
            (b"Pattern", Family::Pattern),
        ] {
            let cs = ColorSpace::allocate_color_space(family_name).unwrap();
            assert_eq!(cs.get_family(), family);
            assert_eq!(cs.component_count(), 0);
        }
        assert!(ColorSpace::allocate_color_space(b"In").is_none());
        assert!(ColorSpace::allocate_color_space(b"").is_none());
    }

    #[test]
    fn kinds_that_need_the_document() {
        let indexed = || {
            let array = name_array(&["Indexed", "DeviceRGB"]);
            array.append(int(1));
            array.append(lookup(&[255, 0, 0, 0, 255, 0]));
            array
        };
        let pattern = || name_array(&["Pattern", "DeviceRGB"]);
        let doc = test_document();
        let icc_based = || {
            let array = name_array(&["ICCBased"]);
            array.append(stream_ref(&doc, &[0], vec![("N", int(3))]));
            array
        };
        assert!(load(indexed()).is_none());
        assert!(load(pattern()).is_none());
        assert!(load(icc_based()).is_none());
        // A document without page data is no better.
        let bare = Document::new(None, None);
        assert!(load_with(&bare, indexed()).is_none());
        assert!(load_with(&bare, pattern()).is_none());
        assert!(load_with(&bare, icc_based()).is_none());

        let cs = load_with(&doc, indexed()).unwrap();
        assert_eq!(cs.get_family(), Family::Indexed);
        assert_eq!(cs.component_count(), 1);
        assert_eq!(cs.as_indexed_cs().unwrap().get_max_index(), 1);
        assert!(cs.as_pattern_cs().is_none());
        assert!(cs.is_special());
        assert!(!cs.is_normal());
        let green = cs.get_rgb(&[1.0]).unwrap();
        assert_eq!((green.red, green.green, green.blue), (0.0, 1.0, 0.0));

        let cs = load_with(&doc, pattern()).unwrap();
        assert_eq!(cs.component_count(), 4);
        assert!(cs.as_pattern_cs().is_some());
        // Not through here: see `PatternCs::get_pattern_rgb`.
        assert!(cs.get_rgb(&[0.0; 4]).is_none());
        let mut value = PatternValue::new();
        value.set_comps(&[1.0, 0.5, 0.25]);
        let rgb = cs.as_pattern_cs().unwrap().get_pattern_rgb(&value).unwrap();
        assert_eq!((rgb.red, rgb.green, rgb.blue), (1.0, 0.5, 0.25));

        let cs = load_with(&doc, icc_based()).unwrap();
        assert_eq!(cs.get_family(), Family::ICCBased);
        assert_eq!(cs.component_count(), 3);
        assert!(!cs.is_special());
    }

    #[test]
    fn icc_based_profiles() {
        let doc = test_document();
        let icc_based = |data: &[u8], entries: Vec<(&str, Object)>| {
            let array = name_array(&["ICCBased"]);
            array.append(stream_ref(&doc, data, entries));
            load_with(&doc, array)
        };

        // The sRGB profile needs no transform: the colour is the components.
        let srgb = icc_based(&fake_srgb_profile(), vec![("N", int(3))]).unwrap();
        let profile = srgb.get_icc_profile().unwrap();
        assert!(profile.is_srgb());
        assert!(srgb.is_normal());
        let rgb = srgb.get_rgb(&[0.25, 1.5, -1.0]).unwrap();
        assert_eq!((rgb.red, rgb.green, rgb.blue), (0.25, 1.5, -1.0));
        let mut line = [0xbd; 6];
        srgb.translate_image_line(&mut line, &[1, 2, 3, 4, 5, 6], 2, false);
        assert_eq!(line, [3, 2, 1, 6, 5, 4]);

        // The same data again: the same profile.
        let again = icc_based(&fake_srgb_profile(), vec![("N", int(3))]).unwrap();
        assert!(Rc::ptr_eq(&profile, &again.get_icc_profile().unwrap()));

        // Another profile cannot be used: the device space of its
        // components.
        let other = icc_based(&[1, 2, 3], vec![("N", int(1))]).unwrap();
        assert!(!other.get_icc_profile().unwrap().is_valid());
        assert!(other.is_normal());
        let rgb = other.get_rgb(&[0.25]).unwrap();
        assert_eq!((rgb.red, rgb.green, rgb.blue), (0.25, 0.25, 0.25));

        // Or its alternate, when that has as many components.
        let lab = name_array(&["Lab"]);
        lab.append(dict(vec![("WhitePoint", nums(&[0.9505, 1.0, 1.089]))]));
        let with_lab = icc_based(&[1], vec![("N", int(3)), ("Alternate", lab.into())]).unwrap();
        assert!(!with_lab.is_normal());
        let white = with_lab.get_rgb(&[100.0, 0.0, 0.0]).unwrap();
        assert!(white.red > 0.99 && white.green > 0.99 && white.blue > 0.99);
        let with_gray =
            icc_based(&[1], vec![("N", int(3)), ("Alternate", name("DeviceGray"))]).unwrap();
        let rgb = with_gray.get_rgb(&[0.1, 0.2, 0.3]).unwrap();
        assert_eq!((rgb.red, rgb.green, rgb.blue), (0.1, 0.2, 0.3));

        // A number of components that no profile has.
        assert!(icc_based(&[1], vec![("N", int(2))]).is_none());
        assert!(icc_based(&[1], vec![]).is_none());
        // Device colour spaces have no profile.
        assert!(
            ColorSpace::get_stock_cs(Family::DeviceRGB)
                .get_icc_profile()
                .is_none()
        );
    }

    #[test]
    fn color_space_that_contains_itself() {
        let doc = test_document();
        let page_data = DocPageData::from_document(&doc).unwrap();

        // Its own alternate.
        let separation = name_array(&["Separation", "Spot"]);
        separation.append(Rc::clone(&separation));
        separation.append(tint(3));
        assert!(load_with(&doc, Rc::clone(&separation)).is_none());
        assert!(
            page_data
                .get_color_space(Some(&separation.into()), None)
                .is_none()
        );

        let device_n = name_array(&["DeviceN"]);
        device_n.append(name_array(&["Spot"]));
        device_n.append(Rc::clone(&device_n));
        device_n.append(tint(3));
        assert!(load_with(&doc, device_n).is_none());

        // Its own base.
        let indexed = name_array(&["Indexed"]);
        indexed.append(Rc::clone(&indexed));
        indexed.append(int(1));
        indexed.append(lookup(&[0, 1]));
        assert!(load_with(&doc, indexed).is_none());

        let pattern = name_array(&["Pattern"]);
        pattern.append(Rc::clone(&pattern));
        assert!(load_with(&doc, pattern).is_none());

        // Two that are each other's alternate.
        let first = name_array(&["Separation", "First"]);
        let second = name_array(&["Separation", "Second"]);
        first.append(Rc::clone(&second));
        first.append(tint(1));
        second.append(Rc::clone(&first));
        second.append(tint(1));
        assert!(load_with(&doc, Rc::clone(&first)).is_none());
        assert!(
            page_data
                .get_color_space(Some(&first.into()), None)
                .is_none()
        );

        // The alternate of its own profile: that alternate is refused, and
        // the device space of three components is used.
        let icc_based = name_array(&["ICCBased"]);
        let profile = stream(&[0], vec![("N", int(3))]);
        profile
            .get_dict()
            .set_for("Alternate", Rc::clone(&icc_based));
        let objnum = doc.add_indirect_object(profile);
        icc_based.append(parser::Reference::new(Some(doc.holder()), objnum));
        let cs = load_with(&doc, icc_based).unwrap();
        let rgb = cs.get_rgb(&[0.1, 0.2, 0.3]).unwrap();
        assert_eq!((rgb.red, rgb.green, rgb.blue), (0.1, 0.2, 0.3));

        // An Indexed space whose base is a Pattern space of that Indexed
        // space, through the cache of the document.
        let indexed = name_array(&["Indexed"]);
        let pattern = name_array(&["Pattern"]);
        pattern.append(Rc::clone(&indexed));
        indexed.append(Rc::clone(&pattern));
        indexed.append(int(1));
        indexed.append(lookup(&[0, 1]));
        assert!(
            page_data
                .get_color_space(Some(&indexed.into()), None)
                .is_none()
        );
        // The Pattern space itself loads, with no base.
        let cs = page_data
            .get_color_space(Some(&pattern.into()), None)
            .unwrap();
        assert_eq!(cs.component_count(), 1);
    }

    #[test]
    fn default_colors() {
        let lab = name_array(&["Lab"]);
        lab.append(dict(vec![
            ("WhitePoint", nums(&[0.9505, 1.0, 1.089])),
            ("Range", nums(&[10.0, 50.0, -50.0, -10.0])),
        ]));
        let lab = load(lab).unwrap();
        assert_eq!(lab.get_default_value(0), (0.0, 0.0, 100.0));
        // 0 is not in the ranges: the nearest end.
        assert_eq!(lab.get_default_value(1), (10.0, 10.0, 50.0));
        assert_eq!(lab.get_default_value(2), (-10.0, -50.0, -10.0));
        assert_eq!(lab.create_buf_and_set_default_color(), [0.0, 10.0, -10.0]);

        let separation = name_array(&["Separation", "Spot", "DeviceRGB"]);
        separation.append(tint(3));
        let separation = load(separation).unwrap();
        assert_eq!(separation.get_default_value(0), (1.0, 0.0, 1.0));
        assert_eq!(separation.create_buf_and_set_default_color(), [1.0]);
        assert!(separation.is_special());

        let cal_gray = name_array(&["CalGray"]);
        cal_gray.append(dict(vec![("WhitePoint", nums(&[0.9505, 1.0, 1.089]))]));
        let cal_gray = load(cal_gray).unwrap();
        assert_eq!(cal_gray.create_buf_and_set_default_color(), [0.0]);
        assert!(cal_gray.is_normal());
        assert!(!cal_gray.is_special());
    }

    #[test]
    fn pattern_value() {
        let mut value = PatternValue::new();
        assert_eq!(value.get_comps(), [0.0; MAX_PATTERN_COLOR_COMPS]);
        assert!(value.get_pattern().is_none());
        value.set_comps(&[0.5, 0.25]);
        assert_eq!(value.get_comps()[..3], [0.5, 0.25, 0.0]);
        // More than fit: those that fit.
        value.set_comps(&[1.0; 20]);
        assert_eq!(value.get_comps(), [1.0; MAX_PATTERN_COLOR_COMPS]);
    }

    /// Every kind of colour space, loaded.
    fn one_of_each(doc: &Document) -> Vec<Rc<ColorSpace>> {
        let white_point = || dict(vec![("WhitePoint", nums(&[0.9505, 1.0, 1.089]))]);
        let with_dict = |family: &str| {
            let array = name_array(&[family]);
            array.append(white_point());
            array
        };
        let indexed = name_array(&["Indexed", "DeviceRGB"]);
        indexed.append(int(1));
        indexed.append(lookup(&[255, 0, 0, 0, 255, 0]));
        let icc_based = name_array(&["ICCBased"]);
        icc_based.append(stream_ref(doc, &[0], vec![("N", int(4))]));
        let srgb = name_array(&["ICCBased"]);
        srgb.append(stream_ref(doc, &fake_srgb_profile(), vec![("N", int(3))]));
        let separation = name_array(&["Separation", "Spot", "DeviceRGB"]);
        separation.append(tint(3));
        let none = name_array(&["Separation", "None", "DeviceRGB"]);
        none.append(tint(3));
        let device_n = name_array(&["DeviceN"]);
        device_n.append(name_array(&["Spot"]));
        device_n.append(name("DeviceCMYK"));
        device_n.append(tint(4));
        let mut all: Vec<Rc<ColorSpace>> = [
            with_dict("CalGray"),
            with_dict("CalRGB"),
            with_dict("Lab"),
            indexed,
            icc_based,
            srgb,
            separation,
            none,
            device_n,
            name_array(&["Pattern", "DeviceGray"]),
        ]
        .into_iter()
        .map(|array| load_with(doc, array).unwrap())
        .collect();
        for family in [
            Family::DeviceGray,
            Family::DeviceRGB,
            Family::DeviceCMYK,
            Family::Pattern,
        ] {
            all.push(ColorSpace::get_stock_cs(family));
        }
        all
    }

    #[test]
    fn too_few_components_or_bytes() {
        let doc = test_document();
        for cs in one_of_each(&doc) {
            // Fewer components than the colour space has: no colour, no
            // panic.
            assert!(cs.get_rgb(&[]).is_none(), "{:?}", cs.get_family());
            assert_eq!(
                cs.get_rgb_or_zeros_on_error(&[]),
                RgbStruct::default(),
                "{:?}",
                cs.get_family()
            );
            if cs.get_family() == Family::Pattern {
                continue;
            }
            // More pixels than there are bytes for, on either side: what
            // fits is converted.
            let components = cs.component_count() as usize;
            let src = vec![0x40_u8; components * 2 + 1];
            let mut dest = [0xbd_u8; 4];
            cs.translate_image_line(&mut dest, &src, 1000, false);
            assert_eq!(dest[3], 0xbd, "{:?}", cs.get_family());
            let mut dest = [0xbd_u8; 30];
            cs.translate_image_line(&mut dest, &src, 1000, false);
            assert_eq!(dest[9..], [0xbd; 21], "{:?}", cs.get_family());
            cs.translate_image_line(&mut [], &[], 5, false);
        }
    }

    #[test]
    fn more_components_than_needed() {
        let doc = test_document();
        for cs in one_of_each(&doc) {
            if cs.get_family() == Family::Pattern {
                continue;
            }
            // What the mesh streams and the pattern values pass: a buffer
            // that is longer than the components.
            let components = cs.component_count() as usize;
            let exact = cs.get_rgb(&vec![0.0; components]);
            assert_eq!(cs.get_rgb(&[0.0; 16]), exact, "{:?}", cs.get_family());
        }
    }
}
