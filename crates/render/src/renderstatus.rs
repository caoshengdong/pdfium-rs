// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/render/cpdf_renderstatus.cpp, cpdf_renderstatus.h

//! `CPDF_RenderStatus`: draws page objects on a device.
//!
//! Left out are the branches for printers on Windows and for Skia. An object
//! that has to be drawn together with its background, on a device that
//! cannot be read, goes through a
//! [`ScaledRenderBuffer`](crate::scaledrenderbuffer::ScaledRenderBuffer) as
//! on Windows; elsewhere PDFium has no such device.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use font::{Font, Type3Char};
use fxcrt::system::fxsys_roundf;
use fxcrt::{FloatRect, Matrix, Point, Rect};
use fxge::device::{RenderDevice, StateRestorer};
use fxge::dib::{
    Argb, BlendMode, DIBitmap, DibFormat, alpha_and_color_ref_to_argb, argb_encode, fxargb_a,
    fxrgb2gray,
};
use fxge::fill_render_options::{FillRenderOptions, FillType};
use fxge::font_util::get_glyphs_bbox;
use fxge::path::Path;
use fxge::text_glyph_pos::TextGlyphPos;
use page::clippath::ClipPath;
use page::color::Color;
use page::colorspace::Family;
use page::colorstate::ColorState;
use page::docpagedata::DocPageData;
use page::form::Form;
use page::formobject::FormObject;
use page::function::Function;
use page::graphicstates::GraphicStates;
use page::imageobject::ImageObject;
use page::pageobject::{NO_CONTENT_STREAM, PageObject, PageObjectBase, PageObjectType};
use page::pageobjectholder::{PageObjectHolder, Transparency};
use page::pathobject::PathObject;
use page::pattern::Pattern;
use page::shadingobject::ShadingObject;
use page::shadingpattern::ShadingPattern;
use page::textobject::TextObject;
use page::textstate::TextRenderingMode;
use page::tilingpattern::TilingPattern;
use page::transferfunc::TransferFunc;
use parser::utility::read_array_elements_to_vector;
use parser::{Dictionary, Object};

use crate::docrenderdata::DocRenderData;
use crate::imagerenderer::ImageRenderer;
use crate::rendercontext::{ObjectId, RenderContext, RenderControl, area};
use crate::renderoptions::{ColorMode, Options, RenderOptions};
use crate::rendershading;
use crate::rendertiling;
use crate::scaledrenderbuffer::ScaledRenderBuffer;
use crate::textrenderer;
use crate::type3cache::Type3Cache;
use crate::util::{new_bitmap, round_to_byte};

/// `kRenderMaxRecursionDepth`
const RENDER_MAX_RECURSION_DEPTH: i32 = 64;

thread_local! {
    /// `g_CurrentRecursionDepth`, for each thread.
    static CURRENT_RECURSION_DEPTH: Cell<i32> = const { Cell::new(0) };
}

/// `AutoRestorer<int> restorer(&g_CurrentRecursionDepth)`
struct RecursionDepth;

impl RecursionDepth {
    /// `None` if it would be too deep.
    fn enter() -> Option<Self> {
        let depth = CURRENT_RECURSION_DEPTH.get() + 1;
        CURRENT_RECURSION_DEPTH.set(depth);
        let entered = RecursionDepth;
        (depth <= RENDER_MAX_RECURSION_DEPTH).then_some(entered)
    }
}

impl Drop for RecursionDepth {
    fn drop(&mut self) {
        CURRENT_RECURSION_DEPTH.set(CURRENT_RECURSION_DEPTH.get() - 1);
    }
}

/// The number of pixels from which on the bitmap of a glyph is only made for
/// what the device shows of it.
const LARGE_GLYPH_PIXELS: u64 = 1 << 24;

/// The work of a mask, whose content is parsed each time.
const COST_OF_FORM: u64 = 20_000;

/// Glyphs that are images of more pixels than this are not drawn.
const MAX_GLYPH_PIXELS: u64 = 1 << 28;

/// `GetFillOptionsForDrawPathWithBlend`
fn get_fill_options_for_draw_path_with_blend(
    options: &Options,
    path_obj: &PathObject,
    fill_type: FillType,
    is_stroke: bool,
    is_type3_char: bool,
) -> FillRenderOptions {
    let mut fill_options = FillRenderOptions::new(fill_type);
    if fill_type != FillType::NoFill && options.rect_aa {
        fill_options.rect_aa = true;
    }
    if options.no_path_smooth {
        fill_options.aliased_path = true;
    }
    if path_obj.general_state().get_stroke_adjust() {
        fill_options.adjust_stroke = true;
    }
    if is_stroke {
        fill_options.stroke = true;
    }
    if is_type3_char {
        fill_options.text_mode = true;
    }
    fill_options
}

/// `GetFillOptionsForDrawTextPath`
fn get_fill_options_for_draw_text_path(
    options: &Options,
    text_obj: &TextObject,
    is_stroke: bool,
    is_fill: bool,
) -> FillRenderOptions {
    let mut fill_options = FillRenderOptions::default();
    if is_stroke && is_fill {
        fill_options.stroke = true;
        fill_options.stroke_text_mode = true;
    }
    if text_obj.general_state().get_stroke_adjust() {
        fill_options.adjust_stroke = true;
    }
    if options.no_text_smooth {
        fill_options.aliased_path = true;
    }
    fill_options
}

/// `GetFormatForLuminosity`. PDFium has kBgrx on Apple platforms and with
/// Skia, else kBgr; the values are the same.
fn get_format_for_luminosity(is_luminosity: bool) -> DibFormat {
    if is_luminosity {
        DibFormat::Bgrx
    } else {
        DibFormat::Mask8bpp
    }
}

/// `IsAvailableMatrix`
fn is_available_matrix(matrix: &Matrix) -> bool {
    if matrix.a == 0.0 || matrix.d == 0.0 {
        return matrix.b != 0.0 && matrix.c != 0.0;
    }

    if matrix.b == 0.0 || matrix.c == 0.0 {
        return matrix.a != 0.0 && matrix.d != 0.0;
    }

    true
}

/// `MissingFillColor`
fn missing_fill_color(color_state: &ColorState) -> bool {
    !color_state.has_ref() || color_state.get_fill_color().is_none_or(Color::is_null)
}

/// `MissingStrokeColor`
fn missing_stroke_color(color_state: &ColorState) -> bool {
    !color_state.has_ref() || color_state.get_stroke_color().is_none_or(Color::is_null)
}

/// `Type3CharMissingFillColor`
fn type3_char_missing_fill_color(type3_char: Option<&Type3Char>, color_state: &ColorState) -> bool {
    type3_char.is_some_and(|char| !char.colored() || missing_fill_color(color_state))
}

/// `Type3CharMissingStrokeColor`
fn type3_char_missing_stroke_color(
    type3_char: Option<&Type3Char>,
    color_state: &ColorState,
) -> bool {
    type3_char.is_some_and(|char| !char.colored() || missing_stroke_color(color_state))
}

/// The page objects that are painted with patterns: PDFium passes a
/// `CPDF_PageObject*`. (Text is made a path first.)
#[derive(Clone, Copy)]
pub(crate) enum PaintedObject<'a> {
    Path(&'a PathObject),
    Image(&'a ImageObject),
}

impl<'a> PaintedObject<'a> {
    pub(crate) fn base(self) -> &'a PageObjectBase {
        match self {
            PaintedObject::Path(object) => object,
            PaintedObject::Image(object) => object,
        }
    }

    pub(crate) fn get_type(self) -> PageObjectType {
        match self {
            PaintedObject::Path(_) => PageObjectType::Path,
            PaintedObject::Image(_) => PageObjectType::Image,
        }
    }
}

/// `CPDF_RenderStatus`
///
/// To use one, make it with [`new`](Self::new), call the `set_` functions
/// that are needed, then [`initialize`](Self::initialize), and draw.
pub struct RenderStatus<'a> {
    options: RenderOptions,
    form_resource: Option<Rc<Dictionary>>,
    page_resource: Option<Rc<Dictionary>>,
    /// The Type 3 fonts whose glyphs are being drawn.
    type3_font_cache: Vec<*const Font>,
    context: &'a RenderContext<'a>,
    device: &'a mut RenderDevice,
    device_matrix: Matrix,
    last_clip_path: ClipPath,
    cur_obj: Option<ObjectId>,
    stop_obj: Option<ObjectId>,
    initial_states: GraphicStates,
    type3_char: Option<Rc<Type3Char>>,
    transparency: Transparency,
    stopped: bool,
    drop_objects: bool,
    load_mask: bool,
    in_group: bool,
    group_family: Family,
    t3_fill_color: Argb,
}

impl<'a> RenderStatus<'a> {
    /// `CPDF_RenderStatus(CPDF_RenderContext* context, CFX_RenderDevice*
    /// pDevice)`
    pub fn new(context: &'a RenderContext<'a>, device: &'a mut RenderDevice) -> Self {
        RenderStatus {
            options: RenderOptions::new(),
            form_resource: None,
            page_resource: None,
            type3_font_cache: Vec::new(),
            context,
            device,
            device_matrix: Matrix::IDENTITY,
            last_clip_path: ClipPath::new(),
            cur_obj: None,
            stop_obj: None,
            initial_states: GraphicStates::new(),
            type3_char: None,
            transparency: Transparency::default(),
            stopped: false,
            drop_objects: false,
            load_mask: false,
            in_group: false,
            group_family: Family::Unknown,
            t3_fill_color: 0,
        }
    }

    // Called prior to `initialize`.

    /// `CPDF_RenderStatus::SetOptions`
    pub fn set_options(&mut self, options: RenderOptions) {
        self.options = options;
    }

    /// `CPDF_RenderStatus::SetDeviceMatrix`
    pub fn set_device_matrix(&mut self, matrix: &Matrix) {
        self.device_matrix = *matrix;
    }

    /// `CPDF_RenderStatus::SetStopObject`
    pub(crate) fn set_stop_object(&mut self, stop_object: Option<ObjectId>) {
        self.stop_obj = stop_object;
    }

    /// `CPDF_RenderStatus::SetFormResource`
    pub fn set_form_resource(&mut self, resource: Option<Rc<Dictionary>>) {
        self.form_resource = resource;
    }

    /// `CPDF_RenderStatus::SetType3Char`
    pub fn set_type3_char(&mut self, type3_char: Option<Rc<Type3Char>>) {
        self.type3_char = type3_char;
    }

    /// `CPDF_RenderStatus::SetFillColor`
    pub fn set_fill_color(&mut self, color: Argb) {
        self.t3_fill_color = color;
    }

    /// `CPDF_RenderStatus::SetDropObjects`
    pub fn set_drop_objects(&mut self, drop_objects: bool) {
        self.drop_objects = drop_objects;
    }

    /// `CPDF_RenderStatus::SetLoadMask`
    pub fn set_load_mask(&mut self, load_mask: bool) {
        self.load_mask = load_mask;
    }

    /// `CPDF_RenderStatus::SetGroupFamily`
    pub fn set_group_family(&mut self, family: Family) {
        self.group_family = family;
    }

    /// `CPDF_RenderStatus::SetTransparency`
    pub fn set_transparency(&mut self, transparency: Transparency) {
        self.transparency = transparency;
    }

    /// `CPDF_RenderStatus::SetInGroup`
    pub fn set_in_group(&mut self, in_group: bool) {
        self.in_group = in_group;
    }

    /// `CPDF_RenderStatus::Initialize`. Of the parent status only its
    /// initial states are looked at.
    pub fn initialize(
        &mut self,
        parent_initial_states: Option<&GraphicStates>,
        initial_states: Option<&GraphicStates>,
    ) {
        self.page_resource = self.context.get_page_resources().cloned();
        if let Some(initial_states) = initial_states
            && self.type3_char.is_none()
        {
            self.initial_states = initial_states.clone();
            if let Some(parent) = parent_initial_states {
                let color_state = self.initial_states.mutable_color_state();
                if !color_state.has_fill_color() {
                    color_state.copy_fill_color_from(parent.color_state());
                }
                if !color_state.has_stroke_color() {
                    color_state.copy_stroke_color_from(parent.color_state());
                }
            }
        } else {
            self.initial_states.set_default_states();
        }
    }

    /// `initial_states_`
    pub(crate) fn initial_states(&self) -> &GraphicStates {
        &self.initial_states
    }

    /// `CPDF_RenderStatus::GetGroupFamily`
    pub fn get_group_family(&self) -> Family {
        self.group_family
    }

    /// `CPDF_RenderStatus::GetLoadMask`
    pub fn get_load_mask(&self) -> bool {
        self.load_mask
    }

    /// `CPDF_RenderStatus::GetDropObjects`
    pub fn get_drop_objects(&self) -> bool {
        self.drop_objects
    }

    /// `CPDF_RenderStatus::IsStopped`: whether the object that is not to be
    /// drawn any more was met, or the
    /// [`RenderControl`](crate::rendercontext::RenderControl) stopped the
    /// drawing.
    pub fn is_stopped(&self) -> bool {
        self.stopped
    }

    /// `CPDF_RenderStatus::GetContext`
    pub fn get_context(&self) -> &'a RenderContext<'a> {
        self.context
    }

    /// `CPDF_RenderStatus::GetFormResource`
    pub fn get_form_resource(&self) -> Option<&Rc<Dictionary>> {
        self.form_resource.as_ref()
    }

    /// `CPDF_RenderStatus::GetPageResource`
    pub fn get_page_resource(&self) -> Option<&Rc<Dictionary>> {
        self.page_resource.as_ref()
    }

    /// `CPDF_RenderStatus::GetRenderDevice`
    pub fn get_render_device(&self) -> &RenderDevice {
        self.device
    }

    /// `CPDF_RenderStatus::GetRenderDevice`, to draw on it.
    pub fn get_render_device_mut(&mut self) -> &mut RenderDevice {
        self.device
    }

    /// `CPDF_RenderStatus::GetRenderOptions`
    pub fn get_render_options(&self) -> &RenderOptions {
        &self.options
    }

    fn control(&self) -> &'a RenderControl<'a> {
        self.context.control()
    }

    /// `CPDF_RenderStatus::RenderObjectList`
    pub fn render_object_list(&mut self, holder: &PageObjectHolder, object2device: &Matrix) {
        let clip_rect = object2device
            .get_inverse()
            .transform_rect(&FloatRect::from_rect(self.device.get_clip_box()));
        for object in holder.page_objects() {
            if self.stop_obj == Some(ObjectId::of(object)) {
                self.stopped = true;
                return;
            }
            if !object.is_active() {
                continue;
            }

            let rect = object.get_rect();
            if rect.left > clip_rect.right
                || rect.right < clip_rect.left
                || rect.bottom > clip_rect.top
                || rect.top < clip_rect.bottom
            {
                if !self.control().spend(16) {
                    self.stopped = true;
                    return;
                }
                continue;
            }
            self.render_single_object(object, object2device);
            if self.stopped {
                return;
            }
        }
    }

    /// `CPDF_RenderStatus::RenderSingleObject`
    pub fn render_single_object(&mut self, object: &PageObject, object2device: &Matrix) {
        if let Some(_depth) = RecursionDepth::enter() {
            self.render_object(object, object2device);
        }
    }

    /// `CPDF_RenderStatus::ContinueSingleObject`, to the end: as
    /// [`render_single_object`](Self::render_single_object), but it does not
    /// count for the depth of the recursion. False if the drawing was
    /// stopped.
    pub(crate) fn continue_single_object(
        &mut self,
        object: &PageObject,
        object2device: &Matrix,
    ) -> bool {
        self.render_object(object, object2device);
        !self.stopped
    }

    fn render_object(&mut self, object: &PageObject, object2device: &Matrix) {
        // What covers much of the page is not always much work: a line from
        // corner to corner.
        let area = area(&self.get_object_clipped_rect(object, object2device));
        let area_cost = if object.is_image() { area } else { area / 16 };
        if !self
            .control()
            .go_on(RenderControl::COST_OF_OBJECT + area_cost)
        {
            self.stopped = true;
            return;
        }

        self.cur_obj = Some(ObjectId::of(object));
        if !self.options.check_page_object_visible(object) {
            return;
        }
        self.process_clip_path(object.clip_path(), object2device);
        if self.process_transparency(object, object2device) {
            return;
        }
        self.process_object_no_clip(object, object2device);
    }

    /// `CPDF_RenderStatus::GetObjectClippedRect`
    fn get_object_clipped_rect(&self, object: &PageObjectBase, object2device: &Matrix) -> Rect {
        let mut rect = object.get_transformed_bbox(object2device);
        rect.intersect(self.device.get_clip_box());
        rect
    }

    /// `CPDF_RenderStatus::ProcessObjectNoClip`
    fn process_object_no_clip(&mut self, object: &PageObject, object2device: &Matrix) {
        let drawn = match object {
            PageObject::Text(text) => self.process_text(text, object2device, None),
            PageObject::Path(path) => self.process_path(path, object2device),
            PageObject::Image(image) => self.process_image(image, object2device),
            PageObject::Shading(shading) => {
                self.process_shading(shading, object2device);
                return;
            }
            PageObject::Form(form) => self.process_form(form, object2device),
        };
        if !drawn {
            self.draw_obj_with_background(object, object2device);
        }
    }

    // Left out: `DrawObjWithBlend`, which nothing calls.

    /// `CPDF_RenderStatus::DrawObjWithBackground`
    fn draw_obj_with_background(&mut self, object: &PageObject, object2device: &Matrix) {
        let rect = self.get_object_clipped_rect(object, object2device);
        if rect.is_empty() {
            return;
        }

        // `DrawObjWithBackgroundToDevice` draws the object again with a new
        // status. On a device that can be read it fails in the same way, and
        // again, until the recursion is too deep.
        let needs_buffer = !self.device.render_cap_get_bits();
        if !needs_buffer {
            let mut status = Self::status_with_background(
                self.context,
                self.device,
                &self.options,
                self.transparency,
                self.drop_objects,
                self.in_group,
                object,
            );
            status.set_device_matrix(&Matrix::IDENTITY);
            status.initialize(None, None);
            status.render_single_object(object, object2device);
            return;
        }

        let Some(mut buffer) = ScaledRenderBuffer::new(
            self.device,
            &rect,
            self.context,
            ObjectId::of(object),
            &self.options,
        ) else {
            return;
        };
        let device_matrix = *buffer.get_matrix();
        let mut status = Self::status_with_background(
            self.context,
            buffer.get_device(),
            &self.options,
            self.transparency,
            self.drop_objects,
            self.in_group,
            object,
        );
        status.set_device_matrix(&device_matrix);
        status.initialize(None, None);
        status.render_single_object(object, &(*object2device * device_matrix));
        buffer.output_to_device(self.device);
    }

    /// The status that `DrawObjWithBackgroundToDevice` makes.
    fn status_with_background<'b>(
        context: &'b RenderContext<'b>,
        device: &'b mut RenderDevice,
        options: &RenderOptions,
        transparency: Transparency,
        drop_objects: bool,
        in_group: bool,
        object: &PageObject,
    ) -> RenderStatus<'b> {
        let form_resource = object
            .as_form()
            .and_then(|form| form.form().get_dict().get_dict_for("Resources"));
        let mut status = RenderStatus::new(context, device);
        status.set_options(options.clone());
        status.set_transparency(transparency);
        status.set_drop_objects(drop_objects);
        status.set_form_resource(form_resource);
        status.set_in_group(in_group);
        status
    }

    /// `CPDF_RenderStatus::ProcessForm`
    fn process_form(&mut self, form_obj: &FormObject, object2device: &Matrix) -> bool {
        let form = form_obj.form();
        if let Some(oc) = form.get_dict().get_dict_for("OC")
            && !self.options.check_ocg_dict_visible(&oc)
        {
            return true;
        }

        let matrix = *form_obj.form_matrix() * *object2device;
        let mut restorer = StateRestorer::new(self.device);
        let mut status = RenderStatus::new(self.context, &mut restorer);
        status.set_options(self.options.clone());
        status.set_stop_object(self.stop_obj);
        status.set_transparency(self.transparency);
        status.set_drop_objects(self.drop_objects);
        status.set_form_resource(form.get_dict().get_dict_for("Resources"));
        status.set_in_group(self.in_group);
        status.initialize(Some(&self.initial_states), Some(form_obj.graphic_states()));
        status.render_object_list(form, &matrix);
        self.stopped = status.stopped;
        true
    }

    /// `CPDF_RenderStatus::ProcessPath`
    fn process_path(&mut self, path_obj: &PathObject, object2device: &Matrix) -> bool {
        let mut fill_type = path_obj.filltype();
        let mut stroke = path_obj.stroke();
        self.process_path_pattern(path_obj, object2device, &mut fill_type, &mut stroke);
        if fill_type == FillType::NoFill && !stroke {
            return true;
        }

        // If the option to convert fill paths to stroke is enabled for forced
        // color, set `fill_type` to `NoFill` and `stroke` to true.
        if self.options.color_mode_is(ColorMode::ForcedColor)
            && self.options.get_options().convert_fill_to_stroke
            && fill_type != FillType::NoFill
        {
            stroke = true;
            fill_type = FillType::NoFill;
        }

        let fill_argb = if fill_type == FillType::NoFill {
            0
        } else {
            self.get_fill_argb(path_obj, PageObjectType::Path)
        };
        let stroke_argb = if stroke {
            self.get_stroke_argb(path_obj, PageObjectType::Path)
        } else {
            0
        };
        let path_matrix = *path_obj.matrix() * *object2device;
        if !is_available_matrix(&path_matrix) {
            return true;
        }

        let Some(path) = path_obj.path().get_object() else {
            return true;
        };
        self.device.draw_path(
            path,
            Some(&path_matrix),
            path_obj.graph_state().object(),
            fill_argb,
            stroke_argb,
            &get_fill_options_for_draw_path_with_blend(
                self.options.get_options(),
                path_obj,
                fill_type,
                stroke,
                self.type3_char.is_some(),
            ),
        )
    }

    /// `CPDF_RenderStatus::GetTransferFunc`
    pub fn get_transfer_func(&self, object: &Object) -> Option<Rc<TransferFunc>> {
        DocRenderData::from_document(self.context.get_document())?.get_transfer_func(object)
    }

    /// The transfer function of an object that has a /TR, which is kept in
    /// its general state.
    pub(crate) fn transfer_func_of(&self, object: &PageObjectBase) -> Option<Rc<TransferFunc>> {
        let state = object.general_state();
        let tr = state.get_tr()?;
        if state.get_transfer_func().is_none() {
            state.set_transfer_func(self.get_transfer_func(tr));
        }
        state.get_transfer_func()
    }

    /// `CPDF_RenderStatus::GetFillArgb`. The type of the object is one that
    /// the object itself does not know here.
    pub fn get_fill_argb(&self, object: &PageObjectBase, object_type: PageObjectType) -> Argb {
        if type3_char_missing_fill_color(self.type3_char.as_deref(), object.color_state()) {
            return self.t3_fill_color;
        }
        self.get_fill_argb_for_type3(object, object_type)
    }

    /// `CPDF_RenderStatus::GetFillArgbForType3`
    pub fn get_fill_argb_for_type3(
        &self,
        object: &PageObjectBase,
        object_type: PageObjectType,
    ) -> Argb {
        let mut color_state = object.color_state();
        if missing_fill_color(color_state) {
            color_state = self.initial_states.color_state();
        }

        let mut colorref = color_state.get_fill_color_ref();
        if colorref == 0xFFFF_FFFF {
            return 0;
        }

        let alpha = (object.general_state().get_fill_alpha() * 255.0) as i32;
        if let Some(transfer_func) = self.transfer_func_of(object) {
            colorref = transfer_func.translate_color(colorref);
        }
        self.options
            .translate_object_fill_color(alpha_and_color_ref_to_argb(alpha, colorref), object_type)
    }

    /// `CPDF_RenderStatus::GetStrokeArgb`
    fn get_stroke_argb(&self, object: &PageObjectBase, object_type: PageObjectType) -> Argb {
        let mut color_state = object.color_state();
        if type3_char_missing_stroke_color(self.type3_char.as_deref(), color_state) {
            return self.t3_fill_color;
        }

        if missing_stroke_color(color_state) {
            color_state = self.initial_states.color_state();
        }

        let mut colorref = color_state.get_stroke_color_ref();
        if colorref == 0xFFFF_FFFF {
            return 0;
        }

        // Not rounded.
        let alpha = (object.general_state().get_stroke_alpha() * 255.0) as i32;
        if let Some(transfer_func) = self.transfer_func_of(object) {
            colorref = transfer_func.translate_color(colorref);
        }
        self.options.translate_object_stroke_color(
            alpha_and_color_ref_to_argb(alpha, colorref),
            object_type,
        )
    }

    /// `CPDF_RenderStatus::ProcessClipPath`
    pub fn process_clip_path(&mut self, clip_path: &ClipPath, object2device: &Matrix) {
        if !clip_path.has_ref() {
            if self.last_clip_path.has_ref() {
                self.device.restore_state(true);
                self.last_clip_path.set_null();
            }
            return;
        }
        if self.last_clip_path == *clip_path {
            return;
        }

        self.last_clip_path = clip_path.clone();
        self.device.restore_state(true);
        for (path, clip_type) in clip_path.paths() {
            let clip_area = area(self.device.get_clip_box());
            if !self.control().spend(500 + clip_area / 16) {
                self.stopped = true;
                return;
            }
            let Some(path) = path.get_object() else {
                continue;
            };

            if path.points().is_empty() {
                let mut empty_path = Path::new();
                empty_path.append_rect(-1.0, -1.0, 0.0, 0.0);
                self.device.set_clip_path_fill(
                    &empty_path,
                    None,
                    &FillRenderOptions::winding_options(),
                );
            } else {
                self.device.set_clip_path_fill(
                    path,
                    Some(object2device),
                    &FillRenderOptions::new(*clip_type),
                );
            }
        }

        if clip_path.get_text_count() == 0 {
            return;
        }

        if !self.device.render_cap_soft_clip() {
            return;
        }

        let mut text_clipping_path: Option<Path> = None;
        for text in clip_path.texts() {
            if let Some(text) = text {
                self.process_text(
                    text,
                    object2device,
                    Some(text_clipping_path.get_or_insert_default()),
                );
                continue;
            }

            let Some(path) = text_clipping_path.take() else {
                continue;
            };

            let mut fill_options = FillRenderOptions::winding_options();
            if self.options.get_options().no_text_smooth {
                fill_options.aliased_path = true;
            }
            self.device.set_clip_path_fill(&path, None, &fill_options);
        }
    }

    /// `CPDF_RenderStatus::ClipPattern`
    fn clip_pattern(
        &mut self,
        object: PaintedObject<'_>,
        object2device: &Matrix,
        stroke: bool,
    ) -> bool {
        match object {
            PaintedObject::Path(path) => self.select_clip_path(path, object2device, stroke),
            PaintedObject::Image(image) => {
                let rect = image.get_transformed_bbox(object2device);
                self.device.set_clip_rect(&rect);
                true
            }
        }
    }

    /// `CPDF_RenderStatus::SelectClipPath`
    fn select_clip_path(
        &mut self,
        path_obj: &PathObject,
        object2device: &Matrix,
        stroke: bool,
    ) -> bool {
        let Some(path) = path_obj.path().get_object() else {
            return false;
        };
        let path_matrix = *path_obj.matrix() * *object2device;
        if stroke {
            return self.device.set_clip_path_stroke(
                path,
                Some(&path_matrix),
                path_obj.graph_state().object(),
            );
        }
        let mut fill_options = FillRenderOptions::new(path_obj.filltype());
        if self.options.get_options().no_path_smooth {
            fill_options.aliased_path = true;
        }
        self.device
            .set_clip_path_fill(path, Some(&path_matrix), &fill_options)
    }

    /// `CPDF_RenderStatus::ProcessTransparency`: draws an object that needs
    /// a bitmap of its own: a transparency group, or one that has a soft
    /// mask or a blend mode. False if it does not, and is still to be drawn.
    fn process_transparency(&mut self, object: &PageObject, object2device: &Matrix) -> bool {
        let blend_type = object.general_state().get_blend_type();
        let mut smask_dict = object.general_state().get_soft_mask();
        if smask_dict.is_some()
            && let Some(image) = object.as_image().and_then(ImageObject::get_image)
            && image.get_dict().key_exist("SMask")
        {
            smask_dict = None;
        }
        let mut form_resource = None;
        let mut group_alpha = 1.0_f32;
        let mut initial_alpha = 1.0_f32;
        let mut transparency = self.transparency;
        let mut group_transparent = false;
        if let Some(form_obj) = object.as_form() {
            group_alpha = form_obj.general_state().get_fill_alpha();
            transparency = *form_obj.form().get_transparency();
            group_transparent = transparency.is_isolated();
            form_resource = form_obj.form().get_dict().get_dict_for("Resources");
            initial_alpha = self.initial_states.general_state().get_fill_alpha();
        }
        let text_clip = object.clip_path().has_ref()
            && object.clip_path().get_text_count() > 0
            && !self.device.render_cap_soft_clip();
        if smask_dict.is_none()
            && group_alpha == 1.0
            && blend_type == BlendMode::Normal
            && !text_clip
            && !group_transparent
            && initial_alpha == 1.0
        {
            return false;
        }
        let rect = self.get_object_clipped_rect(object, object2device);
        if rect.is_empty() {
            return true;
        }

        if !self.control().spend(area(&rect) * 8) {
            self.stopped = true;
            return true;
        }

        let width = rect.width();
        let height = rect.height();
        let mut backdrop = None;
        if !transparency.is_isolated() && self.device.render_cap_get_bits() {
            let mut bitmap = DIBitmap::new();
            if !self
                .device
                .create_compatible_bitmap(&mut bitmap, width, height)
            {
                return true;
            }
            self.device.get_dibits(&mut bitmap, rect.left, rect.top);
            backdrop = Some(Rc::new(RefCell::new(bitmap)));
        }
        let Some(bitmap) = new_bitmap(width, height, Self::get_compatible_argb_format()) else {
            return true;
        };
        let Some(mut bitmap_device) =
            RenderDevice::create_for_bitmap(Rc::clone(&bitmap), backdrop, false)
        else {
            return true;
        };

        let mut new_matrix = *object2device;
        new_matrix.translate(-rect.left as f32, -rect.top as f32);

        let mut text_mask_bitmap = None;
        if text_clip {
            let Some(mask) = new_bitmap(width, height, DibFormat::Mask8bpp) else {
                return true;
            };
            let Some(mut text_device) =
                RenderDevice::create_for_bitmap(Rc::clone(&mask), None, false)
            else {
                return true;
            };
            for text in object.clip_path().texts() {
                let Some(text) = text else {
                    break;
                };
                let Some(font) = text.text_state().get_font() else {
                    continue;
                };
                textrenderer::draw_text_path(
                    &mut text_device,
                    text.get_char_codes(),
                    text.get_char_positions(),
                    font,
                    text.text_state().get_font_size(),
                    &text.get_text_matrix(),
                    Some(&new_matrix),
                    text.graph_state().object(),
                    0xffff_ffff,
                    0,
                    None,
                    &FillRenderOptions::default(),
                );
            }
            text_mask_bitmap = Some(mask);
        }
        {
            let mut bitmap_render = RenderStatus::new(self.context, &mut bitmap_device);
            bitmap_render.set_options(self.options.clone());
            bitmap_render.set_stop_object(self.stop_obj);
            bitmap_render.set_drop_objects(self.drop_objects);
            bitmap_render.set_form_resource(form_resource);
            bitmap_render.set_in_group(transparency.is_group());
            bitmap_render.initialize(None, None);
            bitmap_render.process_object_no_clip(object, &new_matrix);
            self.stopped = bitmap_render.stopped;
        }
        if let Some(smask_dict) = smask_dict {
            let smask_matrix = object
                .general_state()
                .get_smask_matrix()
                .copied()
                .unwrap_or_default()
                * *object2device;
            if let Some(smask_bitmap) = self.load_smask(&smask_dict, &rect, &smask_matrix) {
                bitmap_device.multiply_alpha_mask(&smask_bitmap);
            }
        }
        if let Some(text_mask_bitmap) = text_mask_bitmap {
            bitmap_device.multiply_alpha_mask(&text_mask_bitmap.borrow());
        }
        if transparency.is_group() {
            bitmap_device.multiply_alpha(group_alpha);
        }
        if initial_alpha != 1.0 && !self.in_group {
            bitmap_device.multiply_alpha(initial_alpha);
        }
        transparency = self.transparency;
        if object.is_form() {
            transparency.set_group();
        }
        drop(bitmap_device);
        self.composite_dibitmap(
            &mut bitmap.borrow_mut(),
            rect.left,
            rect.top,
            /*alpha=*/ 1.0,
            blend_type,
            &transparency,
        );
        true
    }

    /// `CPDF_RenderStatus::GetClippedBBox`
    fn get_clipped_bbox(&self, rect: &Rect) -> Rect {
        let mut bbox = *rect;
        bbox.intersect(self.device.get_clip_box());
        bbox
    }

    /// `CPDF_RenderStatus::GetBackdrop`: what is behind an object.
    fn get_backdrop(
        &self,
        object: Option<ObjectId>,
        bbox: &Rect,
        back_alpha_required: bool,
    ) -> Option<DIBitmap> {
        let width = bbox.width();
        let height = bbox.height();
        let mut backdrop = DIBitmap::new();
        if back_alpha_required && !self.drop_objects {
            if !backdrop.create(width, height, DibFormat::Bgra) {
                return None;
            }
        } else if !self
            .device
            .create_compatible_bitmap(&mut backdrop, width, height)
        {
            return None;
        }

        let should_fetch_bits = if backdrop.is_alpha_format() {
            self.device.render_cap_alpha_output()
        } else {
            self.device.render_cap_get_bits()
        };

        if should_fetch_bits {
            self.device.get_dibits(&mut backdrop, bbox.left, bbox.top);
            return Some(backdrop);
        }
        let mut final_matrix = self.device_matrix;
        final_matrix.translate(-bbox.left as f32, -bbox.top as f32);
        if !backdrop.is_alpha_format() {
            backdrop.clear(0xffff_ffff);
        }

        let backdrop = Rc::new(RefCell::new(backdrop));
        let mut device = RenderDevice::create_for_bitmap(Rc::clone(&backdrop), None, false)?;
        self.context.render_until(
            &mut device,
            object,
            Some(&self.options),
            Some(&final_matrix),
        );
        drop(device);
        Some(backdrop.take())
    }

    /// `CPDF_RenderStatus::CloneObjStates`: the states of an object with
    /// one of its colours for both.
    pub fn clone_obj_states(src_states: &GraphicStates, stroke: bool) -> GraphicStates {
        let mut states = src_states.clone();
        let src_color = src_states.color_state();
        let object_color = if stroke {
            src_color.get_stroke_color()
        } else {
            src_color.get_fill_color()
        };
        if object_color.is_some_and(|color| !color.is_null()) {
            let color_ref = if stroke {
                src_color.get_stroke_color_ref()
            } else {
                src_color.get_fill_color_ref()
            };
            let color_state = states.mutable_color_state();
            color_state.set_fill_color_ref(color_ref);
            color_state.set_stroke_color_ref(color_ref);
        }
        states
    }

    /// `CPDF_RenderStatus::ProcessText`: draws a text, or adds the outlines
    /// of its glyphs to `clipping_path`.
    fn process_text(
        &mut self,
        text_obj: &TextObject,
        object2device: &Matrix,
        clipping_path: Option<&mut Path>,
    ) -> bool {
        if text_obj.get_char_codes().is_empty() {
            return true;
        }

        let text_state = text_obj.text_state();
        let text_render_mode = text_state.get_text_mode();
        if text_render_mode == TextRenderingMode::Invisible {
            return true;
        }

        let Some(font) = text_state.get_font() else {
            return true;
        };
        if font.is_type3_font() {
            return self.process_type3_text(text_obj, font, object2device);
        }

        let mut is_fill = false;
        let mut is_stroke = false;
        let is_clip = clipping_path.is_some();
        if !is_clip {
            match text_render_mode {
                TextRenderingMode::Fill | TextRenderingMode::FillClip => is_fill = true,
                TextRenderingMode::Stroke | TextRenderingMode::StrokeClip => {
                    if font.has_face() {
                        is_stroke = true;
                    } else {
                        is_fill = true;
                    }
                }
                TextRenderingMode::FillStroke | TextRenderingMode::FillStrokeClip => {
                    is_fill = true;
                    if font.has_face() {
                        is_stroke = true;
                    }
                }
                TextRenderingMode::Invisible | TextRenderingMode::Clip => return true,
            }
        }
        let mut stroke_argb = 0;
        let mut fill_argb = 0;
        let mut is_pattern = false;
        let color_state = text_obj.color_state();
        if is_stroke {
            if color_state
                .get_stroke_color()
                .is_some_and(Color::is_pattern)
            {
                is_pattern = true;
            } else {
                stroke_argb = self.get_stroke_argb(text_obj, PageObjectType::Text);
            }
        }
        if is_fill {
            if color_state.get_fill_color().is_some_and(Color::is_pattern) {
                is_pattern = true;
            } else {
                fill_argb = self.get_fill_argb(text_obj, PageObjectType::Text);
            }
        }
        let mut text_matrix = text_obj.get_text_matrix();
        if !is_available_matrix(&text_matrix) {
            return true;
        }

        let font_size = text_state.get_font_size();
        if is_pattern {
            self.draw_text_path_with_pattern(
                text_obj,
                object2device,
                font,
                font_size,
                &text_matrix,
                is_fill,
                is_stroke,
            );
            return true;
        }
        if is_clip || is_stroke {
            let mut device_matrix = *object2device;
            if is_stroke {
                let ctm = text_state.get_ctm();
                if ctm[0] != 1.0 || ctm[3] != 1.0 {
                    let ctm = Matrix::new(ctm[0], ctm[1], ctm[2], ctm[3], 0.0, 0.0);
                    text_matrix *= ctm.get_inverse();
                    device_matrix = ctm * *object2device;
                }
            }
            return textrenderer::draw_text_path(
                self.device,
                text_obj.get_char_codes(),
                text_obj.get_char_positions(),
                font,
                font_size,
                &text_matrix,
                Some(&device_matrix),
                text_obj.graph_state().object(),
                fill_argb,
                stroke_argb,
                clipping_path,
                &get_fill_options_for_draw_text_path(
                    self.options.get_options(),
                    text_obj,
                    is_stroke,
                    is_fill,
                ),
            );
        }
        text_matrix.concat(object2device);
        textrenderer::draw_normal_text(
            self.device,
            text_obj.get_char_codes(),
            text_obj.get_char_positions(),
            font,
            font_size,
            &text_matrix,
            fill_argb,
            &self.options,
        )
    }

    /// `CPDF_RenderStatus::ProcessType3Text`
    fn process_type3_text(
        &mut self,
        text_obj: &TextObject,
        font: &Rc<Font>,
        object2device: &Matrix,
    ) -> bool {
        let Some(type3_font) = font.as_type3_font() else {
            return true;
        };
        if self.type3_font_cache.contains(&Rc::as_ptr(font)) {
            return true;
        }

        let fill_argb = self.get_fill_argb_for_type3(text_obj, PageObjectType::Text);
        let fill_alpha = fxargb_a(fill_argb);

        let text_matrix = text_obj.get_text_matrix();
        let mut char_matrix = type3_font.get_font_matrix();
        let font_size = text_obj.text_state().get_font_size();
        char_matrix.scale(font_size, font_size);

        // The glyphs are kept while the text is drawn, and gone after it, as
        // in PDFium: what is there decides how the heights of glyphs are
        // rounded.
        let mut type3_cache: Option<Rc<Type3Cache>> = None;
        let mut glyphs = vec![TextGlyphPos::default(); text_obj.get_char_codes().len()];

        let codes = text_obj.get_char_codes().iter();
        for (i, &charcode) in codes.enumerate() {
            if charcode == Font::INVALID_CHAR_CODE {
                continue;
            }

            let Some(type3_char) = type3_font.load_char(charcode) else {
                continue;
            };
            if !self.control().spend(RenderControl::COST_OF_OBJECT) {
                self.stopped = true;
                return true;
            }

            let mut matrix = char_matrix;
            matrix.e += text_obj.get_char_positions().get(i).copied().unwrap_or(0.0);
            matrix.concat(&text_matrix);
            matrix.concat(object2device);
            if !type3_char.load_bitmap_from_sole_image_of_form() {
                for glyph in glyphs.iter().take(i) {
                    let Some(glyph_bitmap) = &glyph.glyph else {
                        continue;
                    };
                    let Some(point) = glyph.get_origin(Point::new(0, 0)) else {
                        continue;
                    };
                    self.device.set_bit_mask(
                        glyph_bitmap.get_bitmap(),
                        point.x,
                        point.y,
                        fill_argb,
                    );
                }
                glyphs.clear();

                let form: Option<Rc<dyn std::any::Any>> =
                    type3_char.form().map(|form| form as Rc<dyn std::any::Any>);
                let Some(form) = form.and_then(|form| form.downcast::<Form>().ok()) else {
                    continue;
                };
                if !self.draw_type3_form(text_obj, font, &type3_char, &form, &matrix, fill_argb) {
                    return true;
                }
            } else if type3_char.get_bitmap().is_some() {
                // Not in PDFium: the whole glyph is made, however little of
                // it is seen, so that a large font takes minutes and
                // gigabytes.
                let glyph_area = area(
                    &(type3_char.matrix()
                        * Matrix::new(matrix.a, matrix.b, matrix.c, matrix.d, 0.0, 0.0))
                    .get_unit_rect()
                    .get_outer_rect(),
                );
                if glyph_area > MAX_GLYPH_PIXELS {
                    continue;
                }
                if !self.control().spend(glyph_area * 16) {
                    self.stopped = true;
                    return true;
                }
                let cache = type3_cache.get_or_insert_with(|| {
                    match DocRenderData::from_document(self.context.get_document()) {
                        Some(render_data) => render_data.get_cached_type3(font),
                        None => Rc::new(Type3Cache::new(Rc::clone(font))),
                    }
                });
                let Some(glyph_bitmap) = cache.load_glyph_bitmap(charcode, &matrix) else {
                    continue;
                };

                let origin = Point::new(fxsys_roundf(matrix.e), fxsys_roundf(matrix.f));
                if glyphs.is_empty() {
                    let glyph = TextGlyphPos {
                        glyph: Some(Rc::clone(&glyph_bitmap)),
                        origin,
                        ..TextGlyphPos::default()
                    };
                    let Some(point) = glyph.get_origin(Point::new(0, 0)) else {
                        continue;
                    };
                    let bitmap = glyph_bitmap.get_bitmap();
                    let work = area(&Rect::new(0, 0, bitmap.width(), bitmap.height()));
                    if !self.control().spend(work) {
                        self.stopped = true;
                        return true;
                    }
                    self.device
                        .set_bit_mask(bitmap, point.x, point.y, fill_argb);
                } else {
                    glyphs[i].glyph = Some(glyph_bitmap);
                    glyphs[i].origin = origin;
                }
            }
        }
        debug_assert!(fill_alpha == fxargb_a(fill_argb));

        if glyphs.is_empty() {
            return true;
        }

        let mut rect = get_glyphs_bbox(&glyphs, /*anti_alias_is_lcd=*/ false);
        if area(&rect) > LARGE_GLYPH_PIXELS {
            rect.intersect(self.device.get_clip_box());
        }
        let Some(mut bitmap) =
            DIBitmap::with_size(rect.width(), rect.height(), DibFormat::Mask8bpp)
        else {
            return true;
        };

        for glyph in &glyphs {
            let Some(glyph_bitmap) = &glyph.glyph else {
                continue;
            };
            let glyph_bitmap = glyph_bitmap.get_bitmap();
            if !glyph_bitmap.is_mask_format() {
                continue;
            }

            let Some(point) = glyph.get_origin(Point::new(rect.left, rect.top)) else {
                continue;
            };

            bitmap.composite_mask_simple(
                point.x,
                point.y,
                glyph_bitmap.width(),
                glyph_bitmap.height(),
                glyph_bitmap,
                fill_argb,
                /*src_left=*/ 0,
                /*src_top=*/ 0,
                BlendMode::Normal,
            );
        }
        self.device
            .set_bit_mask(&bitmap, rect.left, rect.top, fill_argb);
        true
    }

    /// The part of `ProcessType3Text` that draws a glyph that is not an
    /// image. False if the text is to end with it.
    fn draw_type3_form(
        &mut self,
        text_obj: &TextObject,
        font: &Rc<Font>,
        type3_char: &Rc<Type3Char>,
        form: &Form,
        matrix: &Matrix,
        fill_argb: Argb,
    ) -> bool {
        let states = Self::clone_obj_states(text_obj.graphic_states(), false);
        let mut options = self.options.clone();
        options.get_options_mut().force_halftone = true;
        options.get_options_mut().rect_aa = true;

        let mut type3_font_cache = self.type3_font_cache.clone();
        type3_font_cache.push(Rc::as_ptr(font));
        let context = self.context;
        let drop_objects = self.drop_objects;
        let initial_states = &self.initial_states;
        let draw = |device: &mut RenderDevice, matrix: &Matrix| {
            let mut status = RenderStatus::new(context, device);
            status.set_options(options);
            status.set_transparency(*form.get_transparency());
            status.set_type3_char(Some(Rc::clone(type3_char)));
            status.set_fill_color(fill_argb);
            status.set_drop_objects(drop_objects);
            status.set_form_resource(form.get_dict().get_dict_for("Resources"));
            status.initialize(Some(initial_states), Some(&states));
            status.type3_font_cache = type3_font_cache;
            status.render_object_list(form, matrix);
        };

        if fxargb_a(fill_argb) == 255 {
            draw(&mut StateRestorer::new(self.device), matrix);
        } else {
            let mut rect = matrix
                .transform_rect(&form.calc_bounding_box())
                .get_outer_rect();
            if !rect.valid() {
                return true;
            }
            // PDFium makes the bitmap as large as the glyph, whatever part
            // of it is seen.
            if area(&rect) > LARGE_GLYPH_PIXELS {
                rect.intersect(self.device.get_clip_box());
            }

            let Some(bitmap) = new_bitmap(rect.width(), rect.height(), DibFormat::Bgra) else {
                return false;
            };
            let Some(mut bitmap_device) =
                RenderDevice::create_for_bitmap(Rc::clone(&bitmap), None, false)
            else {
                return false;
            };
            let mut matrix = *matrix;
            matrix.translate(-rect.left as f32, -rect.top as f32);
            draw(&mut bitmap_device, &matrix);
            self.device.set_dibits(&*bitmap, rect.left, rect.top);
        }
        true
    }

    /// `CPDF_RenderStatus::DrawTextPathWithPattern`
    #[allow(clippy::too_many_arguments)]
    fn draw_text_path_with_pattern(
        &mut self,
        text_obj: &TextObject,
        object2device: &Matrix,
        font: &Font,
        font_size: f32,
        text_matrix: &Matrix,
        fill: bool,
        stroke: bool,
    ) {
        if !stroke {
            let mut copy = vec![Rc::new(text_obj.clone())];
            let mut path = PathObject::new(NO_CONTENT_STREAM);
            path.set_filltype(FillType::Winding);
            path.mutable_clip_path()
                .copy_clip_path(&self.last_clip_path);
            path.mutable_clip_path().append_texts(&mut copy);
            *path.mutable_color_state() = text_obj.color_state().clone();
            *path.mutable_general_state() = text_obj.general_state().clone();
            path.mutable_path().append_float_rect(text_obj.get_rect());
            path.set_rect(text_obj.get_rect());

            let cur_obj = self.cur_obj;
            self.render_single_object(&PageObject::Path(path), object2device);
            self.cur_obj = cur_obj;
            return;
        }

        let char_pos_list = font.get_char_pos_list(
            text_obj.get_char_codes(),
            text_obj.get_char_positions(),
            font_size,
        );
        for charpos in &char_pos_list {
            let font = if charpos.fallback_font_position == -1 {
                Some(font.get_font())
            } else {
                font.get_font_fallback(charpos.fallback_font_position)
            };
            let Some(glyph_path) = font.and_then(|font| {
                font.load_glyph_path(charpos.glyph_index, charpos.font_char_width)
            }) else {
                continue;
            };
            if !self.control().go_on(RenderControl::COST_OF_OBJECT) {
                self.stopped = true;
                return;
            }

            let mut path = PathObject::new(NO_CONTENT_STREAM);
            *path.mutable_graph_state() = text_obj.graph_state().clone();
            *path.mutable_color_state() = text_obj.color_state().clone();

            let mut matrix = charpos.get_effective_matrix(&Matrix::new(
                font_size,
                0.0,
                0.0,
                font_size,
                charpos.origin.x,
                charpos.origin.y,
            ));
            matrix.concat(text_matrix);
            path.set_stroke(stroke);
            path.set_filltype(if fill {
                FillType::Winding
            } else {
                FillType::NoFill
            });
            path.mutable_path().append(&glyph_path, &matrix);
            path.set_path_matrix(&Matrix::IDENTITY);
            self.process_path(&path, object2device);
        }
    }

    /// `CPDF_RenderStatus::DrawShadingPattern`
    pub(crate) fn draw_shading_pattern(
        &mut self,
        pattern: &ShadingPattern,
        object: PaintedObject<'_>,
        object2device: &Matrix,
        stroke: bool,
    ) {
        if !pattern.load() {
            return;
        }

        self.device.save_state();
        if self.clip_pattern(object, object2device, stroke) {
            let rect = self.get_object_clipped_rect(object.base(), object2device);
            if !rect.is_empty() {
                let matrix = *pattern.base().pattern_to_form() * *object2device;
                let state = object.base().general_state();
                let alpha = if stroke {
                    state.get_stroke_alpha()
                } else {
                    state.get_fill_alpha()
                };
                self.draw_shading(pattern, &matrix, &rect, fxsys_roundf(255.0 * alpha));
            }
        }
        self.device.restore_state(false);
    }

    /// `CPDF_RenderStatus::ProcessShading`
    fn process_shading(&mut self, shading_obj: &ShadingObject, object2device: &Matrix) {
        let rect = self.get_object_clipped_rect(shading_obj, object2device);
        if rect.is_empty() {
            return;
        }

        let matrix = *shading_obj.matrix() * *object2device;
        let alpha = fxsys_roundf(255.0 * shading_obj.general_state().get_fill_alpha());
        self.draw_shading(shading_obj.pattern(), &matrix, &rect, alpha);
    }

    fn draw_shading(
        &mut self,
        pattern: &ShadingPattern,
        matrix: &Matrix,
        clip_rect: &Rect,
        alpha: i32,
    ) {
        rendershading::draw(
            self.device,
            self.control(),
            pattern,
            matrix,
            clip_rect,
            alpha,
            &self.options,
        );
    }

    /// `CPDF_RenderStatus::DrawTilingPattern`
    pub(crate) fn draw_tiling_pattern(
        &mut self,
        pattern: &TilingPattern,
        object: PaintedObject<'_>,
        object2device: &Matrix,
        stroke: bool,
    ) {
        let Some(pattern_form) = pattern.load(object.base()) else {
            return;
        };

        self.device.save_state();
        if self.clip_pattern(object, object2device, stroke) {
            let clip_box = *self.device.get_clip_box();
            if !clip_box.is_empty()
                && let Some(mut screen) = rendertiling::draw(
                    self,
                    object,
                    pattern,
                    &pattern_form,
                    object2device,
                    &clip_box,
                    stroke,
                )
            {
                self.composite_dibitmap(
                    &mut screen,
                    clip_box.left,
                    clip_box.top,
                    /*alpha=*/ 1.0,
                    BlendMode::Normal,
                    &Transparency::default(),
                );
            }
        }
        self.device.restore_state(false);
    }

    /// `CPDF_RenderStatus::DrawPathWithPattern`
    fn draw_path_with_pattern(
        &mut self,
        path_obj: &PathObject,
        object2device: &Matrix,
        color: &Color,
        stroke: bool,
    ) {
        let object = PaintedObject::Path(path_obj);
        match color.get_pattern() {
            Some(Pattern::Tiling(pattern)) => {
                self.draw_tiling_pattern(&pattern, object, object2device, stroke);
            }
            Some(Pattern::Shading(pattern)) => {
                self.draw_shading_pattern(&pattern, object, object2device, stroke);
            }
            None => {}
        }
    }

    /// `CPDF_RenderStatus::ProcessPathPattern`
    fn process_path_pattern(
        &mut self,
        path_obj: &PathObject,
        object2device: &Matrix,
        fill_type: &mut FillType,
        stroke: &mut bool,
    ) {
        if *fill_type != FillType::NoFill
            && let Some(fill_color) = path_obj.color_state().get_fill_color()
            && fill_color.is_pattern()
        {
            self.draw_path_with_pattern(path_obj, object2device, fill_color, false);
            *fill_type = FillType::NoFill;
        }
        if *stroke
            && let Some(stroke_color) = path_obj.color_state().get_stroke_color()
            && stroke_color.is_pattern()
        {
            self.draw_path_with_pattern(path_obj, object2device, stroke_color, true);
            *stroke = false;
        }
    }

    /// `CPDF_RenderStatus::ProcessImage`
    fn process_image(&mut self, image_obj: &ImageObject, object2device: &Matrix) -> bool {
        ImageRenderer::new(self).start_image_object(image_obj, object2device)
    }

    /// `CPDF_RenderStatus::CompositeDIBitmap`. The bitmap is not a mask:
    /// PDFium has masks here only on Windows.
    pub(crate) fn composite_dibitmap(
        &mut self,
        bitmap: &mut DIBitmap,
        left: i32,
        top: i32,
        alpha: f32,
        blend_mode: BlendMode,
        transparency: &Transparency,
    ) {
        if bitmap.is_mask_format() {
            return;
        }
        if blend_mode == BlendMode::Normal {
            if alpha != 1.0 {
                bitmap.multiply_alpha(alpha);
            }
            if self.device.set_dibits(bitmap, left, top) {
                return;
            }
        }
        let is_isolated = transparency.is_isolated();
        let back_alpha_required =
            blend_mode != BlendMode::Normal && is_isolated && !self.drop_objects;
        let get_back_ground = self.device.render_cap_alpha_output()
            || (self.device.render_cap_get_bits() && !back_alpha_required);
        let bitmap_rect = Rect::new(
            left,
            top,
            left.wrapping_add(bitmap.width()),
            top.wrapping_add(bitmap.height()),
        );
        if get_back_ground {
            if is_isolated || !transparency.is_group() {
                self.device
                    .set_dibits_with_blend(bitmap, left, top, blend_mode);
                return;
            }

            let mut rect = bitmap_rect;
            rect.intersect(self.device.get_clip_box());
            let Some(back_drop) = self.device.get_back_drop() else {
                self.device
                    .set_dibits_with_blend(bitmap, rect.left, rect.top, blend_mode);
                return;
            };
            let Some(device_bitmap) = self.device.get_bitmap() else {
                self.device.set_dibits(bitmap, rect.left, rect.top);
                return;
            };

            let Some(mut clone) = back_drop.borrow().clip_to(&rect) else {
                return;
            };
            let (width, height) = (clone.width(), clone.height());
            clone.composite_bitmap_simple(
                0,
                0,
                width,
                height,
                &*device_bitmap,
                rect.left,
                rect.top,
                BlendMode::Normal,
            );
            clone.composite_bitmap_simple(
                0,
                0,
                width,
                height,
                bitmap,
                left.min(0),
                top.min(0),
                blend_mode,
            );
            self.device.set_dibits(&clone, rect.left, rect.top);
            return;
        }

        let bbox = self.get_clipped_bbox(&bitmap_rect);
        let Some(mut backdrop) = self.get_backdrop(
            self.cur_obj,
            &bbox,
            blend_mode != BlendMode::Normal && is_isolated,
        ) else {
            return;
        };

        backdrop.composite_bitmap_simple(
            left.wrapping_sub(bbox.left),
            top.wrapping_sub(bbox.top),
            bitmap.width(),
            bitmap.height(),
            bitmap,
            0,
            0,
            blend_mode,
        );

        let (width, height) = (backdrop.width(), backdrop.height());
        let Some(mut new_backdrop) = DIBitmap::with_size(width, height, DibFormat::Bgrx) else {
            return;
        };
        new_backdrop.clear(0xffff_ffff);
        new_backdrop.composite_bitmap_simple(
            0,
            0,
            width,
            height,
            &backdrop,
            0,
            0,
            BlendMode::Normal,
        );
        self.device.set_dibits(&new_backdrop, bbox.left, bbox.top);
    }

    /// `CPDF_RenderStatus::LoadSMask`: draws the group of a soft mask and
    /// makes a mask of its luminosity or its alpha, for the part `clip_rect`
    /// of the device.
    fn load_smask(
        &mut self,
        smask_dict: &Dictionary,
        clip_rect: &Rect,
        smask_matrix: &Matrix,
    ) -> Option<DIBitmap> {
        let group = smask_dict.get_stream_for("G")?;

        let func = smask_dict
            .get_direct_object_for("TR")
            .filter(|func| func.is_dictionary() || func.is_stream())
            .and_then(|func| Function::load(Some(func)));

        let mut matrix = *smask_matrix;
        matrix.translate(-clip_rect.left as f32, -clip_rect.top as f32);

        let document = self.context.get_document();
        let mut form = Form::new(
            document,
            self.context.get_page_resources().cloned(),
            Rc::clone(&group),
        );
        form.parse_content();
        let objects = form.get_page_object_count() as u64;
        if !self
            .control()
            .spend(COST_OF_FORM + objects * RenderControl::COST_OF_OBJECT)
        {
            self.stopped = true;
            return None;
        }

        let is_luminosity = smask_dict.get_byte_string_for("S") != "Alpha";
        let width = clip_rect.width();
        let height = clip_rect.height();
        let format = get_format_for_luminosity(is_luminosity);
        let bitmap = new_bitmap(width, height, format)?;
        let mut bitmap_device = RenderDevice::create_for_bitmap(Rc::clone(&bitmap), None, false)?;

        let mut cs_family = Family::Unknown;
        let background_color = if is_luminosity {
            self.get_background_color(smask_dict, &group.get_dict(), &mut cs_family)
        } else {
            0
        };
        bitmap_device.clear(background_color);

        let mut options = RenderOptions::new();
        options.set_color_mode(if is_luminosity {
            ColorMode::Normal
        } else {
            ColorMode::Alpha
        });
        {
            let mut status = RenderStatus::new(self.context, &mut bitmap_device);
            status.set_options(options);
            status.set_group_family(cs_family);
            status.set_load_mask(is_luminosity);
            status.set_form_resource(form.get_dict().get_dict_for("Resources"));
            status.set_drop_objects(self.drop_objects);
            status.initialize(None, None);
            status.render_object_list(&form, &matrix);
        }
        drop(bitmap_device);

        let mut result_mask = DIBitmap::with_size(width, height, DibFormat::Mask8bpp)?;
        let mut transfers: [u8; 256] = std::array::from_fn(|i| i as u8);
        if let Some(func) = &func {
            let mut results = vec![0.0_f32; func.output_count() as usize];
            for (i, transfer) in transfers.iter_mut().enumerate() {
                let input = i as f32 / 255.0;
                let _ = func.call(&[input], &mut results);
                *transfer = round_to_byte(results.first().copied().unwrap_or(0.0));
            }
        }

        let bitmap = bitmap.borrow();
        for row in 0..height {
            let src = bitmap.scanline(row);
            let dest = result_mask.writable_scanline(row);
            if is_luminosity {
                for (dest, src) in dest.iter_mut().zip(src.as_chunks::<4>().0) {
                    let gray = fxrgb2gray(src[2].into(), src[1].into(), src[0].into());
                    *dest = transfers[(gray & 0xff) as usize];
                }
            } else {
                for (dest, src) in dest.iter_mut().zip(src) {
                    *dest = transfers[usize::from(*src)];
                }
            }
        }
        Some(result_mask)
    }

    /// `CPDF_RenderStatus::GetBackgroundColor`: the /BC of a soft mask.
    /// Writes the family of the colour space of the group into `cs_family`
    /// if the colour was used.
    fn get_background_color(
        &self,
        smask_dict: &Dictionary,
        group_dict: &Dictionary,
        cs_family: &mut Family,
    ) -> Argb {
        const DEFAULT_COLOR: Argb = argb_encode(255, 0, 0, 0);
        let Some(bc) = smask_dict.get_array_for("BC") else {
            return DEFAULT_COLOR;
        };

        let cs_obj = group_dict
            .get_dict_for("Group")
            .and_then(|group| group.get_direct_object_for("CS"));
        let cs = DocPageData::from_document(self.context.get_document())
            .and_then(|page_data| page_data.get_color_space(cs_obj.as_ref(), None));
        let Some(cs) = cs else {
            return DEFAULT_COLOR;
        };

        let family = cs.get_family();
        if family == Family::Lab
            || cs.is_special()
            || (family == Family::ICCBased && !cs.is_normal())
        {
            return DEFAULT_COLOR;
        }

        // Store Color Space Family to use in `initialize`.
        *cs_family = family;

        let comps = cs.component_count().max(8) as usize;
        let count = bc.size().min(8);
        let mut floats = read_array_elements_to_vector(&bc, count);
        floats.resize(comps, 0.0);

        let rgb = cs.get_rgb_or_zeros_on_error(&floats);
        let byte = |v: f32| (v * 255.0) as i32 as u32;
        argb_encode(255, byte(rgb.red), byte(rgb.green), byte(rgb.blue))
    }

    /// `CPDF_RenderStatus::GetCompatibleArgbFormat`: another one only with
    /// Skia.
    fn get_compatible_argb_format() -> DibFormat {
        DibFormat::Bgra
    }
}
