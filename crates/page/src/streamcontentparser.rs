// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_streamcontentparser.cpp,
// cpdf_streamcontentparser.h

//! `CPDF_StreamContentParser`: runs the operators of a content stream and
//! puts the objects that they draw into a [`PageObjectHolder`].
//!
//! `CPDF_AllStates::ProcessExtGS`, which works on the state of the parser,
//! is in [`allstates`](crate::allstates).

use std::rc::Rc;

use font::Font;
use fxcrt::{ByteString, FloatRect, Matrix, Number as FxNumber, PointF};
use fxge::fill_render_options::FillType;
use fxge::graphstate::LineCap;
use fxge::path::{PathPoint, PathPointType};
use parser::utility::pdf_name_decode;
use parser::{Array, Dictionary, Document, Name, Number, Object, Reference, Stream};

use crate::allstates::{AllStates, line_cap_from_int, line_join_from_int};
use crate::colorspace::{ColorSpace, Family};
use crate::contentmarks::ContentMarks;
use crate::docpagedata::DocPageData;
use crate::form::{Form, RecursionState};
use crate::formobject::FormObject;
use crate::image::Image;
use crate::imageobject::ImageObject;
use crate::meshstream::MeshStream;
use crate::pageobject::{PageObject, PageObjectBase};
use crate::pageobjectholder::{CtmMap, PageObjectHolder};
use crate::path::Path;
use crate::pathobject::PathObject;
use crate::pattern::Pattern;
use crate::shadingobject::ShadingObject;
use crate::shadingpattern::{ShadingPattern, ShadingType};
use crate::streamparser::{ElementType, StreamParser};
use crate::textobject::TextObject;
use crate::textstate::TextRenderingMode;

/// `kMaxFormLevel`
const MAX_FORM_LEVEL: usize = 40;

/// `kMaxRetainedPathPoints`: `add_path_object` keeps the path point buffer
/// for the next path, unless the buffer has room for more points than this.
const MAX_RETAINED_PATH_POINTS: usize = 256;

/// `kSingleCoordinatePair`
const SINGLE_COORDINATE_PAIR: i32 = 1;
/// `kTensorCoordinatePairs`
const TENSOR_COORDINATE_PAIRS: i32 = 16;
/// `kCoonsCoordinatePairs`
const COONS_COORDINATE_PAIRS: i32 = 12;
/// `kSingleColorPerPatch`
const SINGLE_COLOR_PER_PATCH: i32 = 1;
/// `kQuadColorsPerPatch`
const QUAD_COLORS_PER_PATCH: i32 = 4;

/// `CPDF_StreamContentParser::kParamBufSize`: how many operands are kept.
const PARAM_BUF_SIZE: usize = 16;

/// `GetShadingBBox`: the box of the points of a mesh.
fn get_shading_bbox(shading: &ShadingPattern, matrix: &Matrix) -> FloatRect {
    let shading_type = shading.get_shading_type();
    let Some(stream) = shading
        .get_shading_object()
        .and_then(|object| object.as_stream().cloned())
    else {
        return FloatRect::default();
    };
    let Some(cs) = shading.get_cs() else {
        return FloatRect::default();
    };

    let funcs = shading.get_funcs();
    let mut stream = MeshStream::new(shading_type, &funcs, stream, cs);
    if !stream.load() {
        return FloatRect::default();
    }

    let mut rect = FloatRect::default();
    let mut update_rect = false;
    let gouraud = matches!(
        shading_type,
        ShadingType::FreeFormGouraudTriangleMesh | ShadingType::LatticeFormGouraudTriangleMesh
    );

    let (mut point_count, mut color_count) = match shading_type {
        ShadingType::TensorProductPatchMesh => (TENSOR_COORDINATE_PAIRS, QUAD_COLORS_PER_PATCH),
        ShadingType::CoonsPatchMesh => (COONS_COORDINATE_PAIRS, QUAD_COLORS_PER_PATCH),
        _ => (SINGLE_COORDINATE_PAIR, SINGLE_COLOR_PER_PATCH),
    };

    while !stream.is_eof() {
        let mut flag = 0;
        if shading_type != ShadingType::LatticeFormGouraudTriangleMesh {
            if !stream.can_read_flag() {
                break;
            }
            flag = stream.read_flag();
        }

        // As in PDFium the counts are not set back for the next patch, so
        // that only the first patches of some meshes count.
        if !gouraud && flag != 0 {
            point_count -= 4;
            color_count -= 2;
        }

        for _ in 0..point_count {
            if !stream.can_read_coords() {
                break;
            }

            let origin = stream.read_coords();
            if update_rect {
                rect.update_rect(origin);
            } else {
                rect = FloatRect::from_point(origin);
                update_rect = true;
            }
        }
        // `FX_SAFE_UINT32`: a negative count is not valid.
        let Some(bits) = stream
            .components()
            .checked_mul(stream.component_bits())
            .and_then(|bits| bits.checked_mul(u32::try_from(color_count).ok()?))
        else {
            break;
        };

        stream.skip_bits(bits);
        if gouraud {
            stream.byte_align();
        }
    }
    matrix.transform_rect(&rect)
}

/// `GetInitialColorOfReplacedDeviceCS`: the initial color to use when the
/// default color space `colorspace` replaces the device color space `name`:
/// that of the device color space, per ISO 32000-1:2008 8.6.5.6. `None`
/// otherwise.
fn get_initial_color_of_replaced_device_cs(
    name: &ByteString,
    colorspace: &Rc<ColorSpace>,
) -> Option<Vec<f32>> {
    let family = match name.as_bytes() {
        b"DeviceGray" => Family::DeviceGray,
        b"DeviceRGB" => Family::DeviceRGB,
        b"DeviceCMYK" => Family::DeviceCMYK,
        _ => return None,
    };

    let device_cs = ColorSpace::get_stock_cs(family);
    if Rc::ptr_eq(colorspace, &device_cs) {
        return None;
    }

    // Ignore invalid default color spaces.
    if colorspace.get_family() == Family::Pattern
        || colorspace.component_count() != device_cs.component_count()
    {
        return None;
    }
    Some(device_cs.create_buf_and_set_default_color()).filter(|color| !color.is_empty())
}

/// `kInlineKeyAbbr`
const INLINE_KEY_ABBR: [(&str, &str); 9] = [
    ("BPC", "BitsPerComponent"),
    ("CS", "ColorSpace"),
    ("D", "Decode"),
    ("DP", "DecodeParms"),
    ("F", "Filter"),
    ("H", "Height"),
    ("IM", "ImageMask"),
    ("I", "Interpolate"),
    ("W", "Width"),
];

/// `kInlineValueAbbr`
const INLINE_VALUE_ABBR: [(&str, &str); 11] = [
    ("G", "DeviceGray"),
    ("RGB", "DeviceRGB"),
    ("CMYK", "DeviceCMYK"),
    ("I", "Indexed"),
    ("AHx", "ASCIIHexDecode"),
    ("A85", "ASCII85Decode"),
    ("LZW", "LZWDecode"),
    ("Fl", "FlateDecode"),
    ("RL", "RunLengthDecode"),
    ("CCF", "CCITTFaxDecode"),
    ("DCT", "DCTDecode"),
];

/// `FindFullName`
fn find_full_name(table: &[(&str, &'static str)], abbr: &[u8]) -> Option<&'static str> {
    table
        .iter()
        .find(|(short, _)| short.as_bytes() == abbr)
        .map(|(_, full_name)| *full_name)
}

/// `ReplaceAbbrInDictionary`
fn replace_abbr_in_dictionary(dict: &Dictionary) {
    /// `AbbrReplacementOp`
    enum Replacement {
        Key(ByteString, &'static str),
        Value(ByteString, &'static str),
    }

    let mut replacements = Vec::new();
    for (mut key, value) in dict.entries() {
        if let Some(full_name) = find_full_name(&INLINE_KEY_ABBR, &key) {
            replacements.push(Replacement::Key(key, full_name));
            key = full_name.into();
        }
        if value.is_name() {
            if let Some(full_name) = find_full_name(&INLINE_VALUE_ABBR, &value.get_string()) {
                replacements.push(Replacement::Value(key, full_name));
            }
        } else {
            replace_abbr(&value);
        }
    }
    for replacement in replacements {
        match replacement {
            Replacement::Key(key, full_name) => dict.replace_key(&key, full_name),
            Replacement::Value(key, full_name) => dict.set_for(&key, Name::new(full_name)),
        }
    }
}

/// `ReplaceAbbrInArray`
fn replace_abbr_in_array(array: &Array) {
    for (i, element) in array.objects().into_iter().enumerate() {
        if element.is_name() {
            if let Some(full_name) = find_full_name(&INLINE_VALUE_ABBR, &element.get_string()) {
                array.set_at(i, Name::new(full_name));
            }
        } else {
            replace_abbr(&element);
        }
    }
}

/// `ReplaceAbbr`: writes the abbreviations of an inline image out.
fn replace_abbr(object: &Object) {
    if let Some(dict) = object.as_dictionary() {
        replace_abbr_in_dictionary(dict);
    } else if let Some(array) = object.as_array() {
        replace_abbr_in_array(array);
    }
}

/// `CPDF_StreamContentParser::RenderType`
#[derive(Clone, Copy, PartialEq, Eq)]
enum RenderType {
    Fill,
    Stroke,
}

/// `CPDF_StreamContentParser::ContentParam`: an operand. A name and a number
/// are only made an object of when they are asked for as one.
#[derive(Debug, Clone)]
enum ContentParam {
    Object(Option<Object>),
    Number(FxNumber),
    Name(ByteString),
}

/// `CPDF_StreamContentParser`
pub struct StreamContentParser<'a> {
    document: Rc<Document>,
    page_resources: Option<Rc<Dictionary>>,
    resources: Option<Rc<Dictionary>>,
    pub(crate) object_holder: &'a mut PageObjectHolder,
    recursion_state: &'a mut RecursionState,
    mt_content_to_user: Matrix,
    bbox: FloatRect,
    param_start_pos: usize,
    param_count: usize,
    syntax: StreamParser<'a>,
    pub(crate) cur_states: AllStates,
    /// The first one is a sentinel, which is never taken off.
    content_marks_stack: Vec<ContentMarks>,
    clip_text_list: Vec<Rc<TextObject>>,
    path_points: Vec<PathPoint>,
    path_start: PointF,
    path_current: PointF,
    path_clip_type: FillType,
    last_image_name: ByteString,
    last_image: Option<Rc<Image>>,
    colored: bool,
    state_stack: Vec<AllStates>,
    type3_data: [f32; 6],
    param_buf: [ContentParam; PARAM_BUF_SIZE],
    all_ctms: CtmMap,

    /// The merged stream offsets at which a content stream ends and another
    /// begins.
    stream_start_offsets: Rc<[u32]>,

    /// The merged stream offset at which the last `syntax` started parsing.
    start_parse_offset: usize,
}

impl<'a> StreamContentParser<'a> {
    /// `CPDF_StreamContentParser(...)`. `states` is the graphics state to
    /// begin with, `None` for an initial one.
    #[expect(clippy::too_many_arguments, reason = "as in PDFium")]
    pub(crate) fn new(
        document: Rc<Document>,
        page_resources: Option<Rc<Dictionary>>,
        parent_resources: Option<Rc<Dictionary>>,
        mt_content_to_user: Option<&Matrix>,
        object_holder: &'a mut PageObjectHolder,
        resources: Option<Rc<Dictionary>>,
        bbox: &FloatRect,
        states: Option<&AllStates>,
        recursion_state: &'a mut RecursionState,
    ) -> Self {
        let cur_states = match states {
            Some(states) => states.clone(),
            None => {
                let mut states = AllStates::new();
                states.mutable_general_state().emplace();
                states.mutable_graph_state().emplace();
                states.mutable_text_state().emplace();
                states.mutable_color_state().emplace();
                states
            }
        };

        // Initialize `all_ctms`, as there is a CTM, even if the stream
        // contains no cm operators.
        let all_ctms = CtmMap::from([(0, *cur_states.current_transformation_matrix())]);
        StreamContentParser {
            document,
            resources: Form::choose_resources_dict(
                resources,
                parent_resources,
                page_resources.clone(),
            ),
            page_resources,
            object_holder,
            recursion_state,
            mt_content_to_user: mt_content_to_user.copied().unwrap_or(Matrix::IDENTITY),
            bbox: *bbox,
            param_start_pos: 0,
            param_count: 0,
            syntax: StreamParser::new(&[]),
            cur_states,
            content_marks_stack: vec![ContentMarks::new()],
            clip_text_list: Vec::new(),
            path_points: Vec::new(),
            path_start: PointF::default(),
            path_current: PointF::default(),
            path_clip_type: FillType::NoFill,
            last_image_name: ByteString::new(),
            last_image: None,
            colored: false,
            state_stack: Vec::new(),
            type3_data: [0.0; 6],
            param_buf: std::array::from_fn(|_| ContentParam::Object(None)),
            all_ctms,
            stream_start_offsets: Rc::from([]),
            start_parse_offset: 0,
        }
    }

    /// `CPDF_StreamContentParser::GetCurStates`
    pub(crate) fn get_cur_states(&mut self) -> &mut AllStates {
        &mut self.cur_states
    }

    /// `CPDF_StreamContentParser::IsColored`: whether the glyph of a Type 3
    /// font has its own colours.
    pub(crate) fn is_colored(&self) -> bool {
        self.colored
    }

    /// `CPDF_StreamContentParser::GetType3Data`: the operands of the `d0` or
    /// `d1` operator.
    pub(crate) fn get_type3_data(&self) -> &[f32; 6] {
        &self.type3_data
    }

    /// `CPDF_StreamContentParser::TakeAllCTMs`
    pub(crate) fn take_all_ctms(&mut self) -> CtmMap {
        std::mem::take(&mut self.all_ctms)
    }

    /// `CPDF_StreamContentParser::GetNextParamPos`
    fn get_next_param_pos(&mut self) -> usize {
        if self.param_count == PARAM_BUF_SIZE {
            // As in PDFium the new operand replaces the second oldest one,
            // not the oldest, so that the last operand is not the new one
            // when there are more than 16.
            self.param_start_pos += 1;
            if self.param_start_pos == PARAM_BUF_SIZE {
                self.param_start_pos = 0;
            }
            return self.param_start_pos;
        }
        let index = (self.param_start_pos + self.param_count) % PARAM_BUF_SIZE;
        self.param_count += 1;
        index
    }

    fn add_param(&mut self, param: ContentParam) {
        let index = self.get_next_param_pos();
        self.param_buf[index] = param;
    }

    /// `CPDF_StreamContentParser::ClearAllParams`
    fn clear_all_params(&mut self) {
        for i in 0..self.param_count {
            let index = (self.param_start_pos + i) % PARAM_BUF_SIZE;
            self.param_buf[index] = ContentParam::Object(None);
        }
        self.param_start_pos = 0;
        self.param_count = 0;
    }

    /// Where the operand at an index is; 0 is the last one.
    fn real_param_index(&self, index: usize) -> Option<usize> {
        let from_start = self.param_count.checked_sub(index)?.checked_sub(1)?;
        Some((self.param_start_pos + from_start) % PARAM_BUF_SIZE)
    }

    /// `CPDF_StreamContentParser::GetObject`
    fn get_object(&mut self, index: usize) -> Option<Object> {
        let real_index = self.real_param_index(index)?;
        let param = &mut self.param_buf[real_index];
        let object: Object = match param {
            ContentParam::Object(object) => return object.clone(),
            ContentParam::Number(number) => if number.is_integer() {
                Number::new_int(number.get_signed())
            } else {
                Number::new_float(number.get_float())
            }
            .into(),
            ContentParam::Name(name) => Name::new(name.clone()).into(),
        };
        *param = ContentParam::Object(Some(object.clone()));
        Some(object)
    }

    /// `CPDF_StreamContentParser::GetString`. Empty for a number.
    fn get_string(&self, index: usize) -> ByteString {
        match self.real_param_index(index).map(|i| &self.param_buf[i]) {
            Some(ContentParam::Name(name)) => name.clone(),
            Some(ContentParam::Object(Some(object))) => object.get_string(),
            _ => ByteString::new(),
        }
    }

    /// `CPDF_StreamContentParser::GetNumber`
    fn get_number(&self, index: usize) -> f32 {
        match self.real_param_index(index).map(|i| &self.param_buf[i]) {
            Some(ContentParam::Number(number)) => number.get_float(),
            Some(ContentParam::Object(Some(object))) => object.get_number(),
            _ => 0.0,
        }
    }

    /// `CPDF_StreamContentParser::GetNumbers`: calls
    /// [`get_number`](Self::get_number) `count` times and returns the values
    /// in reverse order. e.g. for `count` = 3, returns [get_number(2),
    /// get_number(1), get_number(0)].
    fn get_numbers(&self, count: usize) -> Vec<f32> {
        (0..count).rev().map(|i| self.get_number(i)).collect()
    }

    /// `CPDF_StreamContentParser::GetInteger` with `value_or(0)`: 0 for what
    /// is not in the range of an `int`.
    fn get_integer(&self, index: usize) -> i32 {
        let number = self.get_number(index);
        // `pdfium::try_cast<int>`. 2^31 as a float is above the range.
        if number >= i32::MIN as f32 && number < i32::MAX as f32 {
            number as i32
        } else {
            0
        }
    }

    /// `CPDF_StreamContentParser::GetPoint`: makes a point from
    /// {get_number(index + 1), get_number(index)}.
    fn get_point(&self, index: usize) -> PointF {
        PointF::new(self.get_number(index + 1), self.get_number(index))
    }

    /// `CPDF_StreamContentParser::GetMatrix`: makes a matrix from
    /// {get_number(5), ..., get_number(0)}.
    fn get_matrix(&self) -> Matrix {
        Matrix::new(
            self.get_number(5),
            self.get_number(4),
            self.get_number(3),
            self.get_number(2),
            self.get_number(1),
            self.get_number(0),
        )
    }

    /// `current_transformation_matrix() * mt_content_to_user_`: from the
    /// space of the operands to that of the objects.
    fn object_matrix(&self) -> Matrix {
        *self.cur_states.current_transformation_matrix() * self.mt_content_to_user
    }

    /// `CPDF_StreamContentParser::SetGraphicStates`
    fn set_graphic_states(
        &self,
        object: &mut PageObjectBase,
        color: bool,
        text: bool,
        graph: bool,
    ) {
        *object.mutable_general_state() = self.cur_states.general_state().clone();
        *object.mutable_clip_path() = self.cur_states.clip_path().clone();
        if let Some(marks) = self.content_marks_stack.last() {
            object.set_content_marks(marks);
        }
        if color {
            *object.mutable_color_state() = self.cur_states.color_state().clone();
        }
        if graph {
            *object.mutable_graph_state() = self.cur_states.graph_state().clone();
        }
        if text {
            *object.mutable_text_state() = self.cur_states.text_state().clone();
        }
    }

    /// `CPDF_StreamContentParser::OnOperator`. An operator that is not known
    /// is skipped.
    fn on_operator(&mut self, op: &[u8]) {
        match op {
            b"\"" => self.handle_next_line_show_text_space(),
            b"'" => self.handle_next_line_show_text(),
            b"B" => self.handle_fill_stroke_path(),
            b"B*" => self.handle_eo_fill_stroke_path(),
            b"BDC" => self.handle_begin_marked_content_dictionary(),
            b"BI" => self.handle_begin_image(),
            b"BMC" => self.handle_begin_marked_content(),
            b"BT" => self.handle_begin_text(),
            b"CS" => self.handle_set_color_space_stroke(),
            b"DP" => {} // Handle_MarkPlace_Dictionary
            b"Do" => self.handle_execute_xobject(),
            b"EI" => {} // Handle_EndImage
            b"EMC" => self.handle_end_marked_content(),
            b"ET" => self.handle_end_text(),
            b"F" => self.handle_fill_path(), // Handle_FillPathOld
            b"G" => self.handle_set_gray_stroke(),
            b"ID" => {} // Handle_BeginImageData
            b"J" => self.handle_set_line_cap(),
            b"K" => self.handle_set_cmyk_color_stroke(),
            b"M" => self.handle_set_miter_limit(),
            b"MP" => {} // Handle_MarkPlace
            b"Q" => self.handle_restore_graph_state(),
            b"RG" => self.handle_set_rgb_color_stroke(),
            b"S" => self.handle_stroke_path(),
            b"SC" => self.handle_set_color_stroke(),
            b"SCN" => self.handle_set_color_ps_stroke(),
            b"T*" => self.handle_move_to_next_line(),
            b"TD" => self.handle_move_text_point_set_leading(),
            b"TJ" => self.handle_show_text_positioning(),
            b"TL" => self.handle_set_text_leading(),
            b"Tc" => self.handle_set_char_space(),
            b"Td" => self.handle_move_text_point(),
            b"Tf" => self.handle_set_font(),
            b"Tj" => self.handle_show_text(),
            b"Tm" => self.handle_set_text_matrix(),
            b"Tr" => self.handle_set_text_render_mode(),
            b"Ts" => self.handle_set_text_rise(),
            b"Tw" => self.handle_set_word_space(),
            b"Tz" => self.handle_set_horz_scale(),
            b"W" => self.handle_clip(),
            b"W*" => self.handle_eo_clip(),
            b"b" => self.handle_close_fill_stroke_path(),
            b"b*" => self.handle_close_eo_fill_stroke_path(),
            b"c" => self.handle_curve_to_123(),
            b"cm" => self.handle_concat_matrix(),
            b"cs" => self.handle_set_color_space_fill(),
            b"d" => self.handle_set_dash(),
            b"d0" => self.handle_set_char_width(),
            b"d1" => self.handle_set_cached_device(),
            b"f" => self.handle_fill_path(),
            b"f*" => self.handle_eo_fill_path(),
            b"g" => self.handle_set_gray_fill(),
            b"gs" => self.handle_set_extend_graph_state(),
            b"h" => self.handle_close_path(),
            b"i" => self.handle_set_flat(),
            b"j" => self.handle_set_line_join(),
            b"k" => self.handle_set_cmyk_color_fill(),
            b"l" => self.handle_line_to(),
            b"m" => self.handle_move_to(),
            b"n" => self.handle_end_path(),
            b"q" => self.handle_save_graph_state(),
            b"re" => self.handle_rectangle(),
            b"rg" => self.handle_set_rgb_color_fill(),
            b"ri" => {} // Handle_SetRenderIntent
            b"s" => self.handle_close_stroke_path(),
            b"sc" => self.handle_set_color_fill(),
            b"scn" => self.handle_set_color_ps_fill(),
            b"sh" => self.handle_shade_fill(),
            b"v" => self.handle_curve_to_23(),
            b"w" => self.handle_set_line_width(),
            b"y" => self.handle_curve_to_13(),
            _ => {}
        }
    }

    /// `Handle_CloseFillStrokePath`
    fn handle_close_fill_stroke_path(&mut self) {
        self.handle_close_path();
        self.add_path_object(FillType::Winding, RenderType::Stroke);
    }

    /// `Handle_FillStrokePath`
    fn handle_fill_stroke_path(&mut self) {
        self.add_path_object(FillType::Winding, RenderType::Stroke);
    }

    /// `Handle_CloseEOFillStrokePath`
    fn handle_close_eo_fill_stroke_path(&mut self) {
        self.add_path_point_and_close(self.path_start, PathPointType::Line);
        self.add_path_object(FillType::EvenOdd, RenderType::Stroke);
    }

    /// `Handle_EOFillStrokePath`
    fn handle_eo_fill_stroke_path(&mut self) {
        self.add_path_object(FillType::EvenOdd, RenderType::Stroke);
    }

    /// The marks of the objects that come next.
    fn current_marks(&self) -> ContentMarks {
        self.content_marks_stack.last().cloned().unwrap_or_default()
    }

    /// `Handle_BeginMarkedContent_Dictionary`. When the property list cannot
    /// be found, nothing is put on the stack, though an `EMC` will follow.
    fn handle_begin_marked_content_dictionary(&mut self) {
        let Some(property) = self.get_object(0) else {
            return;
        };

        let tag = self.get_string(1);
        let mut new_marks = self.current_marks();

        if property.is_name() {
            let property_name = property.get_string();
            let Some(holder) = self.find_resource_holder("Properties") else {
                return;
            };
            if holder.get_dict_for(&property_name).is_none() {
                return;
            }
            new_marks.add_mark_with_properties_holder(tag, holder, property_name);
        } else if let Some(dict) = property.as_dictionary() {
            new_marks.add_mark_with_direct_dict(tag, dict);
        } else {
            return;
        }
        self.content_marks_stack.push(new_marks);
    }

    /// `Handle_BeginImage`: an inline image, up to its `EI`.
    fn handle_begin_image(&mut self) {
        let save_pos = self.syntax.get_pos();
        let dict = Dictionary::new();
        loop {
            let element = self.syntax.parse_next_element();
            if element == ElementType::Keyword && self.syntax.get_word() != b"ID" {
                self.syntax.set_pos(save_pos);
                return;
            }
            if element != ElementType::Name {
                break;
            }
            let key = ByteString::from(self.syntax.get_word().get(1..).unwrap_or_default());
            match self.syntax.read_next_object(false, false, 0) {
                Some(object) if !object.is_inline() => dict.set_for(
                    &key,
                    Reference::new(Some(self.document.holder()), object.get_obj_num()),
                ),
                object => dict.set_for_option(&key, object),
            }
        }
        replace_abbr_in_dictionary(&dict);
        let mut cs_obj = dict.get_direct_object_for("ColorSpace");
        if let Some(object) = &cs_obj
            && object.is_name()
        {
            let name = object.get_string();
            if name != "DeviceRGB" && name != "DeviceGray" && name != "DeviceCMYK" {
                cs_obj = self.find_resource_obj("ColorSpace", &name);
                if let Some(object) = &cs_obj
                    && object.is_inline()
                {
                    dict.set_for("ColorSpace", object.deep_clone());
                }
            }
        }
        dict.set_for("Subtype", Name::new("Image"));
        let stream = self
            .syntax
            .read_inline_stream(&self.document, dict, cs_obj.as_ref());
        loop {
            match self.syntax.parse_next_element() {
                ElementType::EndOfData => return,
                ElementType::Keyword if self.syntax.get_word() == b"EI" => break,
                _ => {}
            }
        }
        self.add_image_from_stream(stream, &ByteString::new());
    }

    /// `Handle_BeginMarkedContent`
    fn handle_begin_marked_content(&mut self) {
        let mut new_marks = self.current_marks();
        new_marks.add_mark(self.get_string(0));
        self.content_marks_stack.push(new_marks);
    }

    /// `Handle_BeginText`
    fn handle_begin_text(&mut self) {
        self.cur_states.set_text_matrix(&Matrix::IDENTITY);
        self.on_change_text_matrix();
        self.cur_states.reset_text_position();
    }

    /// `Handle_CurveTo_123`
    fn handle_curve_to_123(&mut self) {
        self.add_path_point(self.get_point(4), PathPointType::Bezier);
        self.add_path_point(self.get_point(2), PathPointType::Bezier);
        self.add_path_point(self.get_point(0), PathPointType::Bezier);
    }

    /// Notes the current transformation matrix for the current stream.
    fn record_ctm(&mut self) {
        let index = self.get_current_stream_index();
        let ctm = *self.cur_states.current_transformation_matrix();
        self.all_ctms.insert(index, ctm);
    }

    /// `Handle_ConcatMatrix`
    fn handle_concat_matrix(&mut self) {
        let matrix = self.get_matrix();
        self.cur_states
            .prepend_to_current_transformation_matrix(&matrix);
        self.record_ctm();
        self.on_change_text_matrix();
    }

    /// `Handle_SetColorSpace_Fill`
    fn handle_set_color_space_fill(&mut self) {
        let name = self.get_string(0);
        let Some(cs) = self.find_color_space(&name) else {
            return;
        };

        let initial_color = get_initial_color_of_replaced_device_cs(&name, &cs);
        let color_state = self.cur_states.mutable_color_state();
        match initial_color {
            Some(color) => color_state.set_fill_color(Some(cs), color),
            None => color_state.set_fill_color_space(cs),
        }
    }

    /// `Handle_SetColorSpace_Stroke`
    fn handle_set_color_space_stroke(&mut self) {
        let name = self.get_string(0);
        let Some(cs) = self.find_color_space(&name) else {
            return;
        };

        let initial_color = get_initial_color_of_replaced_device_cs(&name, &cs);
        let color_state = self.cur_states.mutable_color_state();
        match initial_color {
            Some(color) => color_state.set_stroke_color(Some(cs), color),
            None => color_state.set_stroke_color_space(cs),
        }
    }

    /// `Handle_SetDash`
    fn handle_set_dash(&mut self) {
        let object = self.get_object(1);
        let Some(array) = object.as_ref().and_then(|object| object.as_array()) else {
            return;
        };
        let phase = self.get_number(0);
        self.cur_states.set_line_dash(array, phase);
    }

    /// `Handle_SetCharWidth`
    fn handle_set_char_width(&mut self) {
        self.type3_data[0] = self.get_number(1);
        self.type3_data[1] = self.get_number(0);
        self.colored = true;
    }

    /// `Handle_SetCachedDevice`
    fn handle_set_cached_device(&mut self) {
        self.type3_data = std::array::from_fn(|i| self.get_number(5 - i));
        self.colored = false;
    }

    /// `Handle_ExecuteXObject`
    fn handle_execute_xobject(&mut self) {
        let name = self.get_string(0);
        if name == self.last_image_name
            && let Some(last_image) = &self.last_image
            && last_image.get_stream().get_obj_num() != 0
        {
            // `AddLastImage`
            let objnum = last_image.get_stream().get_obj_num();
            self.add_image_from_stream_obj_num(objnum, &name);
            return;
        }

        let xobject = self.find_resource_obj("XObject", &name);
        let Some(stream) = xobject.as_ref().and_then(|object| object.as_stream()) else {
            return;
        };

        let subtype = stream.get_dict().get_byte_string_for("Subtype");
        if subtype == "Form" {
            self.add_form(Rc::clone(stream), &name);
            return;
        }

        if subtype == "Image" {
            let image = if stream.is_inline() {
                let copy = Object::from(Rc::clone(stream)).deep_clone();
                self.add_image_from_stream(copy.as_stream().cloned(), &name)
            } else {
                self.add_image_from_stream_obj_num(stream.get_obj_num(), &name)
            };

            self.last_image_name = name;
            if image.is_some() {
                self.last_image = image;
            }
        }
    }

    /// `CPDF_StreamContentParser::AddForm`
    fn add_form(&mut self, stream: Rc<Stream>, name: &ByteString) {
        let mut status = AllStates::new();
        *status.mutable_general_state() = self.cur_states.general_state().clone();
        *status.mutable_graph_state() = self.cur_states.graph_state().clone();
        *status.mutable_color_state() = self.cur_states.color_state().clone();
        *status.mutable_text_state() = self.cur_states.text_state().clone();
        let mut form = Form::with_parent_resources(
            &self.document,
            self.page_resources.clone(),
            stream,
            self.resources.clone(),
        );
        form.parse_content_with(Some(&status), None, Some(self.recursion_state));

        let matrix = self.object_matrix();
        let background_alpha_needed = form.background_alpha_needed();
        let mut form_object =
            FormObject::new(self.get_current_stream_index(), Rc::new(form), &matrix);
        form_object.set_resource_name(name);
        if background_alpha_needed {
            self.object_holder.set_background_alpha_needed(true);
        }
        form_object.calc_bounding_box();
        self.set_graphic_states(&mut form_object, true, true, true);
        self.object_holder
            .append_page_object(PageObject::Form(form_object));
    }

    /// `CPDF_StreamContentParser::AddImageFromStream`
    fn add_image_from_stream(
        &mut self,
        stream: Option<Rc<Stream>>,
        name: &ByteString,
    ) -> Option<Rc<Image>> {
        let image = Image::from_stream(&self.document, stream?);
        Some(self.add_image_object(image, name))
    }

    /// `CPDF_StreamContentParser::AddImageFromStreamObjNum`, and
    /// `AddLastImage`
    fn add_image_from_stream_obj_num(
        &mut self,
        stream_obj_num: u32,
        name: &ByteString,
    ) -> Option<Rc<Image>> {
        let image = DocPageData::from_document(&self.document)?.get_image(stream_obj_num)?;
        Some(self.add_image_object(image, name))
    }

    /// `CPDF_StreamContentParser::AddImageObject`, with what its callers do
    /// with its result: they record the bounding box of an image mask, so
    /// rendering code can draw it properly.
    fn add_image_object(&mut self, image: Rc<Image>, name: &ByteString) -> Rc<Image> {
        let mut image_object = ImageObject::new(self.get_current_stream_index());
        image_object.set_resource_name(name);
        image_object.set_image(Some(Rc::clone(&image)));
        self.set_graphic_states(&mut image_object, image.is_mask(), false, false);
        image_object.set_initial_image_matrix(&self.object_matrix());

        if image.is_mask() {
            self.object_holder
                .add_image_mask_bounding_box(image_object.get_rect());
        }
        self.object_holder
            .append_page_object(PageObject::Image(image_object));
        image
    }

    /// `CPDF_StreamContentParser::GetColors`
    fn get_colors(&self) -> Vec<f32> {
        self.get_numbers(self.param_count)
    }

    /// `CPDF_StreamContentParser::GetNamedColors`: the operands before the
    /// name of a pattern.
    fn get_named_colors(&self) -> Vec<f32> {
        (1..self.param_count)
            .rev()
            .map(|i| self.get_number(i))
            .collect()
    }

    /// `Handle_EndMarkedContent`
    fn handle_end_marked_content(&mut self) {
        // First element is a sentinel, so do not pop it, ever. This may come
        // up if the EMCs are mismatched with the BMC/BDCs.
        if self.content_marks_stack.len() > 1 {
            self.content_marks_stack.pop();
        }
    }

    /// `Handle_EndText`: the texts become a clip if the rendering mode is
    /// still one that clips.
    fn handle_end_text(&mut self) {
        if self.clip_text_list.is_empty() {
            return;
        }

        if self.cur_states.text_state().get_text_mode().is_clip_mode() {
            self.cur_states
                .mutable_clip_path()
                .append_texts(&mut self.clip_text_list);
        }

        self.clip_text_list.clear();
    }

    /// `Handle_FillPath`
    fn handle_fill_path(&mut self) {
        self.add_path_object(FillType::Winding, RenderType::Fill);
    }

    /// `Handle_EOFillPath`
    fn handle_eo_fill_path(&mut self) {
        self.add_path_object(FillType::EvenOdd, RenderType::Fill);
    }

    /// Sets the colour for filling to one of a device colour space.
    fn set_device_fill_color(&mut self, family: Family, count: usize) {
        let values = self.get_numbers(count);
        self.cur_states
            .mutable_color_state()
            .set_fill_color(Some(ColorSpace::get_stock_cs(family)), values);
    }

    /// Sets the colour for strokes to one of a device colour space.
    fn set_device_stroke_color(&mut self, family: Family, count: usize) {
        let values = self.get_numbers(count);
        self.cur_states
            .mutable_color_state()
            .set_stroke_color(Some(ColorSpace::get_stock_cs(family)), values);
    }

    /// `Handle_SetGray_Fill`
    fn handle_set_gray_fill(&mut self) {
        self.set_device_fill_color(Family::DeviceGray, 1);
    }

    /// `Handle_SetGray_Stroke`
    fn handle_set_gray_stroke(&mut self) {
        self.set_device_stroke_color(Family::DeviceGray, 1);
    }

    /// `Handle_SetExtendGraphState`
    fn handle_set_extend_graph_state(&mut self) {
        let name = self.get_string(0);
        let object = self.find_resource_obj("ExtGState", &name);
        let Some(gs) = object.as_ref().and_then(|object| object.as_dictionary()) else {
            return;
        };

        self.cur_states
            .mutable_general_state()
            .append_graphics_resource_name(name);
        self.process_ext_gs(gs);
    }

    /// `Handle_ClosePath`
    fn handle_close_path(&mut self) {
        let (path_start, path_current) = (self.path_start, self.path_current);
        let Some(last_point) = self.path_points.last_mut() else {
            return;
        };

        if path_start.x != path_current.x || path_start.y != path_current.y {
            self.add_path_point_and_close(path_start, PathPointType::Line);
        } else {
            last_point.close_figure = true;
        }
    }

    /// `Handle_SetFlat`
    fn handle_set_flat(&mut self) {
        let flatness = self.get_number(0);
        self.cur_states
            .mutable_general_state()
            .set_flatness(flatness);
    }

    /// `Handle_SetLineJoin`
    fn handle_set_line_join(&mut self) {
        let line_join = line_join_from_int(self.get_integer(0));
        self.cur_states
            .mutable_graph_state()
            .set_line_join(line_join);
    }

    /// `Handle_SetLineCap`
    fn handle_set_line_cap(&mut self) {
        let line_cap = line_cap_from_int(self.get_integer(0));
        self.cur_states.mutable_graph_state().set_line_cap(line_cap);
    }

    /// `Handle_SetCMYKColor_Fill`
    fn handle_set_cmyk_color_fill(&mut self) {
        if self.param_count == 4 {
            self.set_device_fill_color(Family::DeviceCMYK, 4);
        }
    }

    /// `Handle_SetCMYKColor_Stroke`
    fn handle_set_cmyk_color_stroke(&mut self) {
        if self.param_count == 4 {
            self.set_device_stroke_color(Family::DeviceCMYK, 4);
        }
    }

    /// `Handle_LineTo`
    fn handle_line_to(&mut self) {
        if self.param_count == 2 {
            self.add_path_point(self.get_point(0), PathPointType::Line);
        }
    }

    /// `Handle_MoveTo`
    fn handle_move_to(&mut self) {
        if self.param_count != 2 {
            return;
        }

        self.add_path_point(self.get_point(0), PathPointType::Move);
        self.parse_path_object();
    }

    /// `Handle_SetMiterLimit`
    fn handle_set_miter_limit(&mut self) {
        let limit = self.get_number(0);
        self.cur_states.mutable_graph_state().set_miter_limit(limit);
    }

    /// `Handle_EndPath`
    fn handle_end_path(&mut self) {
        self.add_path_object(FillType::NoFill, RenderType::Fill);
    }

    /// `Handle_SaveGraphState`
    fn handle_save_graph_state(&mut self) {
        self.state_stack.push(self.cur_states.clone());
    }

    /// `Handle_RestoreGraphState`
    fn handle_restore_graph_state(&mut self) {
        let Some(states) = self.state_stack.pop() else {
            return;
        };

        self.cur_states = states;
        self.record_ctm();
    }

    /// `Handle_Rectangle`
    fn handle_rectangle(&mut self) {
        self.add_path_rect(
            self.get_number(3),
            self.get_number(2),
            self.get_number(1),
            self.get_number(0),
        );
    }

    /// `CPDF_StreamContentParser::AddPathRect`
    fn add_path_rect(&mut self, x: f32, y: f32, w: f32, h: f32) {
        self.add_path_point(PointF::new(x, y), PathPointType::Move);
        self.add_path_point(PointF::new(x + w, y), PathPointType::Line);
        self.add_path_point(PointF::new(x + w, y + h), PathPointType::Line);
        self.add_path_point(PointF::new(x, y + h), PathPointType::Line);
        self.add_path_point_and_close(PointF::new(x, y), PathPointType::Line);
    }

    /// `Handle_SetRGBColor_Fill`
    fn handle_set_rgb_color_fill(&mut self) {
        if self.param_count == 3 {
            self.set_device_fill_color(Family::DeviceRGB, 3);
        }
    }

    /// `Handle_SetRGBColor_Stroke`
    fn handle_set_rgb_color_stroke(&mut self) {
        if self.param_count == 3 {
            self.set_device_stroke_color(Family::DeviceRGB, 3);
        }
    }

    /// `Handle_CloseStrokePath`
    fn handle_close_stroke_path(&mut self) {
        self.handle_close_path();
        self.add_path_object(FillType::NoFill, RenderType::Stroke);
    }

    /// `Handle_StrokePath`
    fn handle_stroke_path(&mut self) {
        self.add_path_object(FillType::NoFill, RenderType::Stroke);
    }

    /// `Handle_SetColor_Fill`
    fn handle_set_color_fill(&mut self) {
        let values = self.get_numbers(self.param_count.min(4));
        self.cur_states
            .mutable_color_state()
            .set_fill_color(None, values);
    }

    /// `Handle_SetColor_Stroke`
    fn handle_set_color_stroke(&mut self) {
        let values = self.get_numbers(self.param_count.min(4));
        self.cur_states
            .mutable_color_state()
            .set_stroke_color(None, values);
    }

    /// `Handle_SetColorPS_Fill`
    fn handle_set_color_ps_fill(&mut self) {
        let Some(last_param) = self.get_object(0) else {
            return;
        };

        if !last_param.is_name() {
            let values = self.get_colors();
            self.cur_states
                .mutable_color_state()
                .set_fill_color(None, values);
            return;
        }

        let Some(pattern) = self.find_pattern(&last_param.get_string()) else {
            return;
        };

        let values = self.get_named_colors();
        self.cur_states
            .mutable_color_state()
            .set_fill_pattern(pattern, &values);
    }

    /// `Handle_SetColorPS_Stroke`
    fn handle_set_color_ps_stroke(&mut self) {
        let Some(last_param) = self.get_object(0) else {
            return;
        };

        if !last_param.is_name() {
            let values = self.get_colors();
            self.cur_states
                .mutable_color_state()
                .set_stroke_color(None, values);
            return;
        }

        let Some(pattern) = self.find_pattern(&last_param.get_string()) else {
            return;
        };

        let values = self.get_named_colors();
        self.cur_states
            .mutable_color_state()
            .set_stroke_pattern(pattern, &values);
    }

    /// `Handle_ShadeFill`
    fn handle_shade_fill(&mut self) {
        let Some(shading) = self.find_shading(&self.get_string(0)) else {
            return;
        };

        if !shading.is_shading_object() || !shading.load() {
            return;
        }

        let matrix = self.object_matrix();
        let mut object = ShadingObject::new(
            self.get_current_stream_index(),
            Rc::clone(&shading),
            &matrix,
        );
        self.set_graphic_states(&mut object, false, false, false);
        let mut bbox = if object.clip_path().has_ref() {
            object.clip_path().get_clip_box()
        } else {
            self.bbox
        };
        if shading.is_mesh_shading() {
            bbox.intersect(&get_shading_bbox(&shading, object.matrix()));
        }
        object.set_rect(&bbox);
        self.object_holder
            .append_page_object(PageObject::Shading(object));
    }

    /// `Handle_SetCharSpace`
    fn handle_set_char_space(&mut self) {
        let space = self.get_number(0);
        self.cur_states.mutable_text_state().set_char_space(space);
    }

    /// `Handle_MoveTextPoint`
    fn handle_move_text_point(&mut self) {
        let point = self.get_point(0);
        self.cur_states.move_text_point(point);
    }

    /// `Handle_MoveTextPoint_SetLeading`
    fn handle_move_text_point_set_leading(&mut self) {
        self.handle_move_text_point();
        let leading = -self.get_number(0);
        self.cur_states.set_text_leading(leading);
    }

    /// `Handle_SetFont`
    fn handle_set_font(&mut self) {
        let size = self.get_number(0);
        self.cur_states.mutable_text_state().set_font_size(size);
        let font = self.find_font(&self.get_string(1));
        if font.is_some() {
            self.cur_states.mutable_text_state().set_font(font);
        }
    }

    /// `CPDF_StreamContentParser::FindResourceHolder`: a dictionary of the
    /// resources, or else of the resources of the page.
    fn find_resource_holder(&self, resource_type: &str) -> Option<Rc<Dictionary>> {
        let resources = self.resources.as_ref()?;
        if let Some(dict) = resources.get_dict_for(resource_type) {
            return Some(dict);
        }

        let page_resources = self.page_resources.as_ref()?;
        if Rc::ptr_eq(resources, page_resources) {
            return None;
        }

        page_resources.get_dict_for(resource_type)
    }

    /// `CPDF_StreamContentParser::FindResourceObj`
    fn find_resource_obj(&self, resource_type: &str, name: &ByteString) -> Option<Object> {
        self.find_resource_holder(resource_type)?
            .get_direct_object_for(name)
    }

    /// `CPDF_StreamContentParser::FindFont`: a font of the resources;
    /// Helvetica if there is none with this name.
    pub(crate) fn find_font(&self, name: &ByteString) -> Option<Rc<Font>> {
        let page_data = DocPageData::from_document(&self.document)?;
        let object = self.find_resource_obj("Font", name);
        let Some(font_dict) = object.as_ref().and_then(|object| object.as_dictionary()) else {
            return page_data.get_stock_font(fxge::Font::DEFAULT_ANSI_FONT_NAME);
        };
        let font = page_data.get_font(font_dict)?;
        // Save `name` for later retrieval by the CPDF_TextObject that uses
        // the font.
        font.set_resource_name(name.clone());
        if let Some(type3_font) = font.as_type3_font() {
            type3_font.set_page_resources(self.resources.clone());
            type3_font.check_type3_font_metrics();
        }
        Some(font)
    }

    /// `CPDF_StreamContentParser::FindColorSpace`
    fn find_color_space(&self, name: &ByteString) -> Option<Rc<ColorSpace>> {
        let device_family = match name.as_bytes() {
            b"Pattern" => return Some(ColorSpace::get_stock_cs(Family::Pattern)),
            b"DeviceGray" => Some((Family::DeviceGray, "DefaultGray")),
            b"DeviceRGB" => Some((Family::DeviceRGB, "DefaultRGB")),
            b"DeviceCMYK" => Some((Family::DeviceCMYK, "DefaultCMYK")),
            _ => None,
        };

        let cs_obj = match device_family {
            Some((family, default_name)) => {
                let default_obj = self.find_resource_obj("ColorSpace", &default_name.into());
                let Some(default_obj) = default_obj else {
                    return Some(ColorSpace::get_stock_cs(family));
                };
                default_obj
            }
            None => self.find_resource_obj("ColorSpace", name)?,
        };
        DocPageData::from_document(&self.document)?.get_color_space(Some(&cs_obj), None)
    }

    /// `CPDF_StreamContentParser::FindPattern`
    fn find_pattern(&self, name: &ByteString) -> Option<Pattern> {
        let pattern = self.find_resource_obj("Pattern", name)?;
        DocPageData::from_document(&self.document)?
            .get_pattern(pattern, self.cur_states.parent_matrix())
    }

    /// `CPDF_StreamContentParser::FindShading`
    fn find_shading(&self, name: &ByteString) -> Option<Rc<ShadingPattern>> {
        let shading = self.find_resource_obj("Shading", name)?;
        DocPageData::from_document(&self.document)?
            .get_shading(shading, self.cur_states.parent_matrix())
    }

    /// Moves the text position by a kerning, which goes against the
    /// direction of the writing.
    fn apply_kerning(&mut self, font: &Font, kerning: f32) {
        if font.is_vert_writing() {
            let size = self.get_vertical_text_size(kerning);
            self.cur_states.increment_text_position_y(-size);
        } else {
            let size = self.get_horizontal_text_size(kerning);
            self.cur_states.increment_text_position_x(-size);
        }
    }

    /// `CPDF_StreamContentParser::AddTextObject`
    fn add_text_object(&mut self, strings: &[ByteString], kernings: &[f32], initial_kerning: f32) {
        let Some(font) = self.cur_states.text_state().get_font().cloned() else {
            return;
        };
        if initial_kerning != 0.0 {
            self.apply_kerning(&font, initial_kerning);
        }
        if strings.is_empty() {
            return;
        }
        let text_mode = if font.is_type3_font() {
            TextRenderingMode::Fill
        } else {
            self.cur_states.text_state().get_text_mode()
        };

        let mut text = TextObject::with_content_stream(self.get_current_stream_index());
        text.set_resource_name(&font.get_resource_name());
        self.set_graphic_states(&mut text, true, true, true);
        if text_mode.is_stroke_mode() {
            let ctm = self.cur_states.current_transformation_matrix();
            text.mutable_text_state()
                .set_ctm([ctm.a, ctm.c, ctm.b, ctm.d]);
        }
        text.set_segments(strings, kernings);
        text.set_position(
            self.mt_content_to_user
                .transform(self.cur_states.get_transformed_text_position()),
        );

        let position = text.calc_position_data(self.cur_states.text_horz_scale());
        self.cur_states.increment_text_position_x(position.x);
        self.cur_states.increment_text_position_y(position.y);
        if text_mode.is_clip_mode() {
            self.clip_text_list.push(Rc::new(text.clone()));
        }
        self.object_holder
            .append_page_object(PageObject::Text(text));

        if let Some(&last_kerning) = kernings.last()
            && last_kerning != 0.0
        {
            self.apply_kerning(&font, last_kerning);
        }
    }

    /// `CPDF_StreamContentParser::GetHorizontalTextSize`
    fn get_horizontal_text_size(&self, kerning: f32) -> f32 {
        self.get_vertical_text_size(kerning) * self.cur_states.text_horz_scale()
    }

    /// `CPDF_StreamContentParser::GetVerticalTextSize`
    fn get_vertical_text_size(&self, kerning: f32) -> f32 {
        kerning * self.cur_states.text_state().get_font_size() / 1000.0
    }

    /// `CPDF_StreamContentParser::GetCurrentStreamIndex`: which of the
    /// content streams of the page is being read.
    fn get_current_stream_index(&self) -> i32 {
        let offset = self.syntax.get_pos() + self.start_parse_offset;
        // `std::ranges::upper_bound`
        let count = self
            .stream_start_offsets
            .partition_point(|&start| start as usize <= offset);
        count as i32 - 1
    }

    /// `Handle_ShowText`
    fn handle_show_text(&mut self) {
        let str = self.get_string(0);
        if !str.is_empty() {
            self.add_text_object(&[str], &[], 0.0);
        }
    }

    /// `Handle_ShowText_Positioning`
    fn handle_show_text_positioning(&mut self) {
        let object = self.get_object(0);
        let Some(array) = object.as_ref().and_then(|object| object.as_array()) else {
            return;
        };

        let objects: Vec<_> = array
            .objects()
            .iter()
            .map(|object| object.get_direct())
            .collect();
        let nsegs = objects
            .iter()
            .flatten()
            .filter(|object| object.is_string())
            .count();
        if nsegs == 0 {
            for i in 0..array.size() {
                let kerning = array.get_float_at(i);
                if kerning != 0.0 {
                    let size = self.get_horizontal_text_size(kerning);
                    self.cur_states.increment_text_position_x(-size);
                }
            }
            return;
        }
        let mut strs: Vec<ByteString> = Vec::with_capacity(nsegs);
        // This one has an element for each string, also for the empty ones,
        // which `strs` does not get. So the last kerning is not applied if
        // there is an empty string, as in PDFium.
        let mut kernings = vec![0.0; nsegs];
        let mut initial_kerning = 0.0;
        for object in objects.iter().flatten() {
            if object.is_string() {
                let str = object.get_string();
                if str.is_empty() {
                    continue;
                }
                strs.push(str);
            } else {
                let num = object.get_number();
                match strs.len().checked_sub(1) {
                    None => initial_kerning += num,
                    Some(last) => kernings[last] += num,
                }
            }
        }
        self.add_text_object(&strs, &kernings, initial_kerning);
    }

    /// `Handle_SetTextLeading`
    fn handle_set_text_leading(&mut self) {
        let leading = self.get_number(0);
        self.cur_states.set_text_leading(leading);
    }

    /// `Handle_SetTextMatrix`
    fn handle_set_text_matrix(&mut self) {
        let matrix = self.get_matrix();
        self.cur_states.set_text_matrix(&matrix);
        self.on_change_text_matrix();
        self.cur_states.reset_text_position();
    }

    /// `CPDF_StreamContentParser::OnChangeTextMatrix`
    fn on_change_text_matrix(&mut self) {
        let mut text_matrix =
            Matrix::new(self.cur_states.text_horz_scale(), 0.0, 0.0, 1.0, 0.0, 0.0);
        text_matrix.concat(self.cur_states.text_matrix());
        text_matrix.concat(self.cur_states.current_transformation_matrix());
        text_matrix.concat(&self.mt_content_to_user);
        self.cur_states.mutable_text_state().set_matrix([
            text_matrix.a,
            text_matrix.c,
            text_matrix.b,
            text_matrix.d,
        ]);
    }

    /// `Handle_SetTextRenderMode`
    fn handle_set_text_render_mode(&mut self) {
        if let Some(mode) = TextRenderingMode::from_int(self.get_integer(0)) {
            self.cur_states.mutable_text_state().set_text_mode(mode);
        }
    }

    /// `Handle_SetTextRise`
    fn handle_set_text_rise(&mut self) {
        let rise = self.get_number(0);
        self.cur_states.set_text_rise(rise);
    }

    /// `Handle_SetWordSpace`
    fn handle_set_word_space(&mut self) {
        let space = self.get_number(0);
        self.cur_states.mutable_text_state().set_word_space(space);
    }

    /// `Handle_SetHorzScale`
    fn handle_set_horz_scale(&mut self) {
        if self.param_count != 1 {
            return;
        }
        let scale = self.get_number(0) / 100.0;
        self.cur_states.set_text_horz_scale(scale);
        self.on_change_text_matrix();
    }

    /// `Handle_MoveToNextLine`
    fn handle_move_to_next_line(&mut self) {
        self.cur_states.move_text_to_next_line();
    }

    /// `Handle_CurveTo_23`
    fn handle_curve_to_23(&mut self) {
        self.add_path_point(self.path_current, PathPointType::Bezier);
        self.add_path_point(self.get_point(2), PathPointType::Bezier);
        self.add_path_point(self.get_point(0), PathPointType::Bezier);
    }

    /// `Handle_SetLineWidth`
    fn handle_set_line_width(&mut self) {
        let width = self.get_number(0);
        self.cur_states.mutable_graph_state().set_line_width(width);
    }

    /// `Handle_Clip`
    fn handle_clip(&mut self) {
        self.path_clip_type = FillType::Winding;
    }

    /// `Handle_EOClip`
    fn handle_eo_clip(&mut self) {
        self.path_clip_type = FillType::EvenOdd;
    }

    /// `Handle_CurveTo_13`
    fn handle_curve_to_13(&mut self) {
        self.add_path_point(self.get_point(2), PathPointType::Bezier);
        self.add_path_point(self.get_point(0), PathPointType::Bezier);
        self.add_path_point(self.get_point(0), PathPointType::Bezier);
    }

    /// `Handle_NextLineShowText`
    fn handle_next_line_show_text(&mut self) {
        self.handle_move_to_next_line();
        self.handle_show_text();
    }

    /// `Handle_NextLineShowText_Space`
    fn handle_next_line_show_text_space(&mut self) {
        let word_space = self.get_number(2);
        let char_space = self.get_number(1);
        let text_state = self.cur_states.mutable_text_state();
        text_state.set_word_space(word_space);
        text_state.set_char_space(char_space);
        self.handle_next_line_show_text();
    }

    /// `CPDF_StreamContentParser::AddPathPoint`
    fn add_path_point(&mut self, point: PointF, type_: PathPointType) {
        // If the path point is the same move as the previous one and neither
        // of them closes the path, then just skip it.
        if type_ == PathPointType::Move
            && self.path_current == point
            && self
                .path_points
                .last()
                .is_some_and(|last| last.is_type_and_open(type_))
        {
            return;
        }

        self.path_current = point;
        if type_ == PathPointType::Move {
            self.path_start = point;
            if let Some(last) = self.path_points.last_mut()
                && last.is_type_and_open(PathPointType::Move)
            {
                last.point = point;
                return;
            }
        } else if self.path_points.is_empty() {
            return;
        }
        self.path_points.push(PathPoint {
            point,
            type_,
            close_figure: false,
        });
    }

    /// `CPDF_StreamContentParser::AddPathPointAndClose`
    fn add_path_point_and_close(&mut self, point: PointF, type_: PathPointType) {
        self.path_current = point;
        if self.path_points.is_empty() {
            return;
        }

        self.path_points.push(PathPoint {
            point,
            type_,
            close_figure: true,
        });
    }

    /// `CPDF_StreamContentParser::AddPathObject`: ends the path: paints it,
    /// clips with it, or neither.
    fn add_path_object(&mut self, fill_type: FillType, render_type: RenderType) {
        let mut path_points = std::mem::take(&mut self.path_points);
        self.add_path_object_with_points(&mut path_points, fill_type, render_type);
        // Free oversized buffers so a large path does not pin memory for the
        // rest of parsing.
        if path_points.capacity() <= MAX_RETAINED_PATH_POINTS {
            // Retain capacity so the next path can reuse the buffer.
            path_points.clear();
            self.path_points = path_points;
        }
    }

    fn add_path_object_with_points(
        &mut self,
        path_points: &mut Vec<PathPoint>,
        fill_type: FillType,
        render_type: RenderType,
    ) {
        let path_clip_type = std::mem::replace(&mut self.path_clip_type, FillType::NoFill);

        let stroke = render_type == RenderType::Stroke;
        let should_paint = stroke || fill_type != FillType::NoFill;
        let should_clip = path_clip_type != FillType::NoFill;
        if !should_paint && !should_clip {
            return;
        }

        match path_points.as_mut_slice() {
            [] => return,
            [_] if should_clip => {
                let mut path = Path::new();
                path.append_rect(0.0, 0.0, 0.0, 0.0);
                self.cur_states
                    .mutable_clip_path()
                    .append_path_with_auto_merge(path, FillType::Winding);
                return;
            }
            [point] => {
                if point.type_ != PathPointType::Move
                    || !point.close_figure
                    || self.cur_states.graph_state().line_cap() != LineCap::Round
                {
                    return;
                }

                // For round line cap only: When a path moves to a point and
                // immediately gets closed, we can treat it as drawing a path
                // from this point to itself and closing the path. This should
                // not apply to butt line cap or projecting square line cap
                // since they should not be rendered.
                point.close_figure = false;
                let point = point.point;
                path_points.push(PathPoint {
                    point,
                    type_: PathPointType::Line,
                    close_figure: true,
                });
            }
            _ => {}
        }

        if path_points
            .last()
            .is_some_and(|last| last.is_type_and_open(PathPointType::Move))
        {
            path_points.pop();
        }

        let mut path = Path::new();
        path.append_points(path_points);

        let matrix = self.object_matrix();
        if should_paint {
            let mut path_object = PathObject::new(self.get_current_stream_index());
            path_object.set_stroke(stroke);
            path_object.set_filltype(fill_type);
            *path_object.mutable_path() = path.clone();
            self.set_graphic_states(&mut path_object, true, false, true);
            path_object.set_path_matrix(&matrix);
            self.object_holder
                .append_page_object(PageObject::Path(path_object));
        }
        if should_clip {
            if !matrix.is_identity() {
                path.transform(&matrix);
            }
            self.cur_states
                .mutable_clip_path()
                .append_path_with_auto_merge(path, path_clip_type);
        }
    }

    /// `CPDF_StreamContentParser::Parse`: runs the operators from
    /// `start_offset` on, until there are `max_cost` more objects (0 for no
    /// limit). Returns how far it got after `start_offset`.
    ///
    /// Data that is being parsed already, by a form that shows itself, and
    /// forms that are too deep in each other are skipped.
    pub(crate) fn parse(
        &mut self,
        data: &'a [u8],
        start_offset: usize,
        max_cost: usize,
        stream_start_offsets: &Rc<[u32]>,
    ) -> usize {
        // Parsing will be done from within `data_start`.
        let data_start = data.get(start_offset..).unwrap_or_default();
        self.start_parse_offset = start_offset;
        let address = data_start.as_ptr() as usize;
        if self.recursion_state.parsed_set.len() > MAX_FORM_LEVEL
            || self.recursion_state.parsed_set.contains(&address)
        {
            return data_start.len();
        }

        self.stream_start_offsets = Rc::clone(stream_start_offsets);

        // `ScopedSetInsertion`
        self.recursion_state.parsed_set.insert(address);

        let init_obj_count = self.object_holder.get_page_object_count();
        self.syntax = StreamParser::new(data_start);

        loop {
            let cost = self.object_holder.get_page_object_count() - init_obj_count;
            if max_cost != 0 && cost >= max_cost {
                break;
            }
            match self.syntax.parse_next_element() {
                ElementType::EndOfData => break,
                ElementType::Keyword => {
                    // No operator has more than three characters. What is
                    // longer is not known.
                    let mut op = [0; 4];
                    if let Some(op) = op.get_mut(..self.syntax.get_word().len()) {
                        op.copy_from_slice(self.syntax.get_word());
                        self.on_operator(op);
                    }
                    self.clear_all_params();
                }
                ElementType::Number => {
                    let number = FxNumber::from_string(self.syntax.get_word());
                    self.add_param(ContentParam::Number(number));
                }
                ElementType::Name => {
                    let word = self.syntax.get_word();
                    let name = pdf_name_decode(word.get(1..).unwrap_or_default());
                    self.add_param(ContentParam::Name(name));
                }
                ElementType::Other => {
                    let object = self.syntax.get_object().cloned();
                    self.add_param(ContentParam::Object(object));
                }
            }
        }
        self.recursion_state.parsed_set.remove(&address);
        self.syntax.get_pos()
    }

    /// `CPDF_StreamContentParser::ParsePathObject`: the operators of a path
    /// after its `m`, up to one that is of another kind. (This is the same
    /// as the usual way, but fast; and here an operand that is missing is
    /// that of the operator before, or 0.)
    fn parse_path_object(&mut self) {
        let mut params = [0.0_f32; 6];
        let mut nparams = 0;
        let mut last_pos = self.syntax.get_pos();
        loop {
            match self.syntax.parse_next_element() {
                ElementType::EndOfData => return,
                ElementType::Keyword => {
                    let point = |i: usize| PointF::new(params[i], params[i + 1]);
                    match self.syntax.get_word() {
                        b"m" => self.add_path_point(point(0), PathPointType::Move),
                        b"l" => self.add_path_point(point(0), PathPointType::Line),
                        b"c" => {
                            self.add_path_point(point(0), PathPointType::Bezier);
                            self.add_path_point(point(2), PathPointType::Bezier);
                            self.add_path_point(point(4), PathPointType::Bezier);
                        }
                        b"v" => {
                            self.add_path_point(self.path_current, PathPointType::Bezier);
                            self.add_path_point(point(0), PathPointType::Bezier);
                            self.add_path_point(point(2), PathPointType::Bezier);
                        }
                        b"y" => {
                            self.add_path_point(point(0), PathPointType::Bezier);
                            self.add_path_point(point(2), PathPointType::Bezier);
                            self.add_path_point(point(2), PathPointType::Bezier);
                        }
                        b"h" => self.handle_close_path(),
                        b"re" => self.add_path_rect(params[0], params[1], params[2], params[3]),
                        _ => break,
                    }
                    nparams = 0;
                    last_pos = self.syntax.get_pos();
                }
                ElementType::Number => {
                    if let Some(param) = params.get_mut(nparams) {
                        *param = FxNumber::from_string(self.syntax.get_word()).get_float();
                        nparams += 1;
                    }
                }
                ElementType::Name | ElementType::Other => break,
            }
        }
        self.syntax.set_pos(last_pos);
    }
}

#[cfg(test)]
#[path = "streamcontentparser_tests.rs"]
mod tests;
