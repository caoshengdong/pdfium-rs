// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_contentparser.cpp, cpdf_contentparser.h

//! `CPDF_ContentParser`: parses the content of a page or a form.
//!
//! PDFium has it as an object that goes through stages and can pause
//! between them. Here the stages follow each other without a pause:
//! `GetContent` and `PrepareContent` for a page, then `Parse` and
//! `CheckClip`. What `CPDF_PageObjectHolder::StartParse` and `ContinueParse`
//! do before and after that is also here.

use std::rc::Rc;

use font::Type3Char;
use fxcrt::{FloatRect, Matrix};
use fxge::dib::BlendMode;
use fxge::fill_render_options::FillType;
use parser::{Array, Stream, StreamAcc};

use crate::allstates::AllStates;
use crate::form::RecursionState;
use crate::pageobject::PageObject;
use crate::pageobjectholder::{PageObjectHolder, ParseState};
use crate::path::Path;
use crate::streamcontentparser::StreamContentParser;

/// `kParseStepLimit`: after how many objects `Parse` begins anew.
const PARSE_STEP_LIMIT: usize = 100;

/// `CPDF_ContentParser(CPDF_Page* pPage)`, then `Continue` until it is done.
pub(crate) fn parse_page(holder: &mut PageObjectHolder) {
    holder.parse_state = ParseState::Parsing;
    parse_page_content(holder);
    finish_parse(holder);
}

/// `CPDF_ContentParser(RetainPtr<const CPDF_Stream> pStream,
/// CPDF_PageObjectHolder* pPageObjectHolder, const CPDF_AllStates*
/// pGraphicStates, const CFX_Matrix* pParentMatrix, CPDF_Type3Char*
/// pType3Char, CPDF_Form::RecursionState* recursion_state)`, then `Continue`
/// until it is done.
pub(crate) fn parse_form(
    stream: &Rc<Stream>,
    holder: &mut PageObjectHolder,
    graphic_states: Option<&AllStates>,
    parent_matrix: Option<&Matrix>,
    type3_char: Option<&Type3Char>,
    recursion_state: &mut RecursionState,
) {
    holder.parse_state = ParseState::Parsing;
    parse_form_content(
        stream,
        holder,
        graphic_states,
        parent_matrix,
        type3_char,
        recursion_state,
    );
    finish_parse(holder);
}

/// The end of `CPDF_PageObjectHolder::ContinueParse`
fn finish_parse(holder: &mut PageObjectHolder) {
    holder.parse_state = ParseState::Parsed;
    if let Some(doc) = holder.get_document() {
        doc.increment_parsed_page_count();
    }
}

fn parse_page_content(holder: &mut PageObjectHolder) {
    let Some(document) = holder.get_document() else {
        return;
    };

    let Some(content) = holder.get_dict().get_direct_object_for("Contents") else {
        return;
    };
    let mut single_stream = None;
    let mut merged_streams = Vec::new();
    let mut stream_segment_offsets = vec![0];
    if let Some(stream) = content.as_stream() {
        // `HandlePageContentStream`
        single_stream = Some(load_stream(Some(Rc::clone(stream))));
    } else if let Some(array) = content.as_array()
        && !array.is_empty()
    {
        let Some((data, offsets)) = prepare_content(array) else {
            return;
        };
        merged_streams = data;
        stream_segment_offsets = offsets;
    } else {
        // `HandlePageContentFailure`
        return;
    }
    let data = single_stream
        .as_ref()
        .map_or(merged_streams.as_slice(), |stream| stream.get_span());

    let mut recursion_state = RecursionState::default();
    let mut parser = StreamContentParser::new(
        document,
        holder.page_resources.clone(),
        None,
        None,
        holder,
        holder.resources.clone(),
        &holder.bbox.clone(),
        None,
        &mut recursion_state,
    );
    parser.get_cur_states().mutable_color_state().set_default();
    parse(&mut parser, data, stream_segment_offsets);
    let all_ctms = parser.take_all_ctms();
    check_clip(holder);
    holder.all_ctms = all_ctms;
}

fn load_stream(stream: Option<Rc<Stream>>) -> StreamAcc {
    let mut stream_acc = StreamAcc::new(stream);
    stream_acc.load_all_data_filtered();
    stream_acc
}

/// `CPDF_ContentParser::GetContent` for all streams of the /Contents array,
/// and `PrepareContent`: the data of all streams, with a space after each,
/// and where each begins. `None` if that is too much.
fn prepare_content(array: &Array) -> Option<(Vec<u8>, Vec<u32>)> {
    let mut data = Vec::new();
    let mut stream_segment_offsets = Vec::with_capacity(array.size());
    for i in 0..array.size() {
        // An element that is no stream counts as one without data.
        let stream = array
            .get_direct_object_at(i)
            .and_then(|object| object.as_stream().cloned());
        stream_segment_offsets.push(u32::try_from(data.len()).ok()?);
        data.extend_from_slice(load_stream(stream).get_span());
        data.push(b' ');
    }
    // `FX_SAFE_UINT32`
    u32::try_from(data.len()).ok()?;
    Some((data, stream_segment_offsets))
}

fn parse_form_content(
    stream: &Rc<Stream>,
    holder: &mut PageObjectHolder,
    graphic_states: Option<&AllStates>,
    parent_matrix: Option<&Matrix>,
    type3_char: Option<&Type3Char>,
    recursion_state: &mut RecursionState,
) {
    let Some(document) = holder.get_document() else {
        return;
    };

    let mut form_matrix = holder.get_dict().get_matrix_for("Matrix");
    if let Some(states) = graphic_states {
        form_matrix.concat(states.current_transformation_matrix());
    }

    let mut form_bbox = FloatRect::default();
    let mut clip_path = Path::new();
    if let Some(bbox) = holder.get_dict().get_array_for("BBox") {
        form_bbox = bbox.get_rect();
        clip_path.emplace();
        clip_path.append_float_rect(&form_bbox);
        clip_path.transform(&form_matrix);
        if let Some(parent_matrix) = parent_matrix {
            clip_path.transform(parent_matrix);
        }

        form_bbox = form_matrix.transform_rect(&form_bbox);
        if let Some(parent_matrix) = parent_matrix {
            form_bbox = parent_matrix.transform_rect(&form_bbox);
        }
    }

    let single_stream = load_stream(Some(Rc::clone(stream)));
    // A limit that PDFium does not have.
    if !recursion_state.add_form(single_stream.get_span().len()) {
        return;
    }
    let is_group = holder.transparency.is_group();
    let mut parser = StreamContentParser::new(
        document,
        holder.page_resources.clone(),
        holder.resources.clone(),
        parent_matrix,
        holder,
        holder.get_dict().get_dict_for("Resources"),
        &form_bbox,
        graphic_states,
        recursion_state,
    );
    let states = parser.get_cur_states();
    states.set_current_transformation_matrix(&form_matrix);
    states.set_parent_matrix(&form_matrix);
    if clip_path.has_ref() {
        states
            .mutable_clip_path()
            .append_path_with_auto_merge(clip_path, FillType::Winding);
    }
    if is_group {
        let state = states.mutable_general_state();
        state.set_blend_type(BlendMode::Normal);
        state.set_stroke_alpha(1.0);
        state.set_fill_alpha(1.0);
        state.set_soft_mask(None);
    }
    parse(&mut parser, single_stream.get_span(), vec![0]);

    if let Some(type3_char) = type3_char {
        type3_char.initialize_from_stream_data(parser.is_colored(), parser.get_type3_data());
    }
    let all_ctms = parser.take_all_ctms();
    check_clip(holder);
    holder.all_ctms = all_ctms;
}

/// `CPDF_ContentParser::Parse`
fn parse<'a>(
    parser: &mut StreamContentParser<'a>,
    data: &'a [u8],
    stream_segment_offsets: Vec<u32>,
) {
    let stream_segment_offsets = Rc::from(stream_segment_offsets);
    let mut current_offset = 0;
    while current_offset < data.len() {
        let parsed = parser.parse(
            data,
            current_offset,
            PARSE_STEP_LIMIT,
            &stream_segment_offsets,
        );
        current_offset += parsed;
    }
}

/// `CPDF_ContentParser::CheckClip`: takes the clip away from the objects
/// that are inside of it, if it is one rectangle. A shading keeps its clip,
/// as that is what it fills.
fn check_clip(holder: &mut PageObjectHolder) {
    for object in holder.page_objects_mut() {
        if !object.is_active() || matches!(**object, PageObject::Shading(_)) {
            continue;
        }
        let clip_path = object.clip_path();
        if clip_path.get_path_count() != 1 || clip_path.get_text_count() > 0 {
            continue;
        }

        let Some(path) = clip_path.get_path(0) else {
            continue;
        };
        let Some(corner) = path.get_rect_opposite_corner() else {
            continue;
        };

        let point0 = path.get_point(0);
        let old_rect = FloatRect::new(point0.x, point0.y, corner.x, corner.y);
        if old_rect.contains(object.get_rect())
            && let Some(object) = Rc::get_mut(object)
        {
            object.mutable_clip_path().set_null();
        }
    }
}
