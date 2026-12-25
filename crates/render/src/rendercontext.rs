// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/render/cpdf_rendercontext.cpp, cpdf_rendercontext.h

//! `CPDF_RenderContext`: the layers that are drawn on a device, one after
//! the other: a page, then the appearances of its annotations.

use std::cell::Cell;
use std::ops::Deref;
use std::rc::Rc;

use fxcrt::{Matrix, Rect};
use fxge::device::{RenderDevice, StateRestorer};
use page::form::Form;
use page::page::Page;
use page::pageimagecache::PageImageCache;
use page::pageobject::PageObject;
use page::pageobjectholder::PageObjectHolder;
use parser::{Dictionary, Document};

use crate::renderoptions::RenderOptions;
use crate::renderstatus::RenderStatus;

/// What can end the drawing before it is done. PDFium pauses instead
/// (`PauseIndicatorIface`); here drawing goes on to the end unless
///
/// * the callback says that the result is not wanted any more, which is asked
///   before each page object (also those in forms), each tile of a pattern
///   and every few rows of a shading, or
/// * the work grew over a limit that no sensible page comes near. PDFium has
///   none, and some small files make it draw for days: patterns whose tiles
///   are painted with patterns, steps of a thousandth of a pixel, meshes of
///   millions of triangles that each cover the page.
///
/// Once stopped, everything drawn with this control stops.
pub struct RenderControl<'a> {
    cancel: Option<&'a dyn Fn() -> bool>,
    stopped: Cell<bool>,
    work_left: Cell<u64>,
}

impl std::fmt::Debug for RenderControl<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RenderControl")
            .field("stopped", &self.stopped)
            .field("work_left", &self.work_left)
            .finish_non_exhaustive()
    }
}

impl Default for RenderControl<'_> {
    fn default() -> Self {
        Self::new(None)
    }
}

impl<'a> RenderControl<'a> {
    /// The largest limit of the work, in units that each take about half a
    /// nanosecond.
    pub const MAX_WORK: u64 = 1 << 36;

    /// The smallest limit that [`for_area`](Self::for_area) sets.
    const MIN_WORK: u64 = 1 << 32;

    /// The work for each pixel that [`for_area`](Self::for_area) allows.
    /// Pages of ordinary documents were seen to need up to 60, and random
    /// ones with everything nested in everything 2300.
    const WORK_OF_PIXEL: u64 = 1 << 12;

    /// The work of a page object, besides that of its pixels.
    pub(crate) const COST_OF_OBJECT: u64 = 1000;

    /// `cancel` returns true to stop.
    pub fn new(cancel: Option<&'a dyn Fn() -> bool>) -> Self {
        Self::with_max_work(cancel, Self::MAX_WORK)
    }

    /// A control for a page that covers this part of a device: the limit is
    /// some seconds for a small one and grows with the number of pixels.
    pub fn for_area(cancel: Option<&'a dyn Fn() -> bool>, rect: &Rect) -> Self {
        let work = area(rect).saturating_mul(Self::WORK_OF_PIXEL);
        Self::with_max_work(cancel, work.clamp(Self::MIN_WORK, Self::MAX_WORK))
    }

    /// A control with another limit of the work.
    pub fn with_max_work(cancel: Option<&'a dyn Fn() -> bool>, max_work: u64) -> Self {
        RenderControl {
            cancel,
            stopped: Cell::new(false),
            work_left: Cell::new(max_work),
        }
    }

    /// Whether the drawing was stopped, so that the result is incomplete.
    pub fn is_stopped(&self) -> bool {
        self.stopped.get()
    }

    /// Counts work that is about to be done and asks the callback. True if
    /// it is to be done.
    pub(crate) fn go_on(&self, work: u64) -> bool {
        if self.spend(work) && self.cancel.is_some_and(|cancel| cancel()) {
            self.stopped.set(true);
        }
        !self.stopped.get()
    }

    /// As [`go_on`](Self::go_on), without the callback: for what is done
    /// very often.
    pub(crate) fn spend(&self, work: u64) -> bool {
        match self.work_left.get().checked_sub(work) {
            Some(left) => self.work_left.set(left),
            None => self.stopped.set(true),
        }
        !self.stopped.get()
    }
}

/// The number of pixels in a rectangle, as [work](RenderControl).
pub(crate) fn area(rect: &Rect) -> u64 {
    let side = |v: i32| u64::try_from(v).unwrap_or(0);
    side(rect.width()) * side(rect.height())
}

/// The content of a layer. PDFium has a pointer to it; the forms of
/// annotations, which nobody else keeps here, are held.
enum LayerHolder<'a> {
    Borrowed(&'a PageObjectHolder),
    Form(Rc<Form>),
}

/// `CPDF_RenderContext::Layer`
pub struct Layer<'a> {
    holder: LayerHolder<'a>,
    matrix: Matrix,
}

impl Layer<'_> {
    /// `CPDF_RenderContext::Layer::GetObjectHolder`
    pub fn get_object_holder(&self) -> &PageObjectHolder {
        match &self.holder {
            LayerHolder::Borrowed(holder) => holder,
            LayerHolder::Form(form) => form.deref().deref(),
        }
    }

    /// `CPDF_RenderContext::Layer::GetMatrix`
    pub fn get_matrix(&self) -> &Matrix {
        &self.matrix
    }
}

/// `CPDF_RenderContext`
pub struct RenderContext<'a> {
    document: Rc<Document>,
    page_resources: Option<Rc<Dictionary>>,
    page: Option<&'a Page>,
    control: &'a RenderControl<'a>,
    layers: Vec<Layer<'a>>,
}

impl<'a> RenderContext<'a> {
    /// `CPDF_RenderContext(CPDF_Document* doc, RetainPtr<CPDF_Dictionary>
    /// pPageResources, CPDF_PageImageCache* pPageCache)`. The cache is that
    /// of `page`, which PDFium asks the cache for.
    pub fn new(
        document: Rc<Document>,
        page_resources: Option<Rc<Dictionary>>,
        page: Option<&'a Page>,
        control: &'a RenderControl<'a>,
    ) -> Self {
        RenderContext {
            document,
            page_resources,
            page,
            control,
            layers: Vec::new(),
        }
    }

    /// The context that a page and its annotations are drawn with.
    pub fn for_page(page: &'a Page, control: &'a RenderControl<'a>) -> Self {
        Self::new(
            Rc::clone(page.get_document()),
            page.get_page_resources().cloned(),
            Some(page),
            control,
        )
    }

    /// `CPDF_RenderContext::AppendLayer`
    pub fn append_layer(&mut self, holder: &'a PageObjectHolder, object2device: &Matrix) {
        self.layers.push(Layer {
            holder: LayerHolder::Borrowed(holder),
            matrix: *object2device,
        });
    }

    /// `CPDF_RenderContext::AppendLayer`, of a form that the context is to
    /// hold.
    pub fn append_form_layer(&mut self, form: Rc<Form>, object2device: &Matrix) {
        self.layers.push(Layer {
            holder: LayerHolder::Form(form),
            matrix: *object2device,
        });
    }

    /// `CPDF_RenderContext::GetBackgroundToDevice`: draws what is behind
    /// `object` on white.
    pub(crate) fn get_background_to_device(
        &self,
        device: &mut RenderDevice,
        object: Option<ObjectId>,
        options: Option<&RenderOptions>,
        matrix: &Matrix,
    ) {
        let rect = Rect::new(0, 0, device.get_width(), device.get_height());
        device.fill_rect(&rect, 0xffff_ffff);
        self.render_until(device, object, options, Some(matrix));
    }

    /// `CPDF_RenderContext::Render`: draws all layers. `last_matrix` is
    /// applied after those of the layers.
    pub fn render(
        &self,
        device: &mut RenderDevice,
        options: Option<&RenderOptions>,
        last_matrix: Option<&Matrix>,
    ) {
        self.render_until(device, None, options, last_matrix);
    }

    /// `CPDF_RenderContext::Render` with a `pStopObj`: the first object that
    /// is not drawn any more.
    pub(crate) fn render_until(
        &self,
        device: &mut RenderDevice,
        stop_object: Option<ObjectId>,
        options: Option<&RenderOptions>,
        last_matrix: Option<&Matrix>,
    ) {
        for layer in &self.layers {
            let holder = layer.get_object_holder();
            let mut restorer = StateRestorer::new(device);
            let mut status = RenderStatus::new(self, &mut restorer);
            if let Some(options) = options {
                status.set_options(options.clone());
            }
            status.set_stop_object(stop_object);
            status.set_transparency(*holder.get_transparency());
            let mut final_matrix = *layer.get_matrix();
            if let Some(last_matrix) = last_matrix {
                final_matrix *= *last_matrix;
                status.set_device_matrix(last_matrix);
            }
            status.initialize(None, None);
            status.render_object_list(holder, &final_matrix);
            let options = status.get_render_options();
            if options.get_options().limited_image_cache
                && let Some(page_cache) = self.get_page_cache()
            {
                page_cache.cache_optimization(options.get_cache_size_limit() as i32);
            }
            if status.is_stopped() {
                break;
            }
        }
    }

    /// `CPDF_RenderContext::CountLayers`
    pub fn count_layers(&self) -> usize {
        self.layers.len()
    }

    /// `CPDF_RenderContext::GetLayer`
    pub fn get_layer(&self, index: usize) -> Option<&Layer<'a>> {
        self.layers.get(index)
    }

    /// `CPDF_RenderContext::GetDocument`
    pub fn get_document(&self) -> &Rc<Document> {
        &self.document
    }

    /// `CPDF_RenderContext::GetPageResources`
    pub fn get_page_resources(&self) -> Option<&Rc<Dictionary>> {
        self.page_resources.as_ref()
    }

    /// `CPDF_RenderContext::GetPageCache`
    pub fn get_page_cache(&self) -> Option<&'a PageImageCache> {
        self.page.map(Page::get_page_image_cache)
    }

    /// `CPDF_PageImageCache::GetPage` of the cache.
    pub fn get_page(&self) -> Option<&'a Page> {
        self.page
    }

    /// What stops the drawing.
    pub fn control(&self) -> &'a RenderControl<'a> {
        self.control
    }
}

/// The identity of a page object: a `CPDF_PageObject*` that is only
/// compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ObjectId(*const PageObject);

impl ObjectId {
    pub(crate) fn of(object: &PageObject) -> Self {
        ObjectId(object)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control() {
        let control = RenderControl::with_max_work(None, 10);
        assert!(control.go_on(6));
        assert!(control.spend(4));
        assert!(!control.is_stopped());
        assert!(!control.spend(1));
        assert!(control.is_stopped());
        assert!(!control.go_on(0));

        let calls = Cell::new(0);
        let cancel = || {
            calls.set(calls.get() + 1);
            calls.get() == 2
        };
        let control = RenderControl::new(Some(&cancel));
        assert!(control.go_on(1));
        assert!(!control.go_on(1));
        // It is not asked again.
        assert!(!control.go_on(1));
        assert_eq!(calls.get(), 2);
        assert_eq!(area(&Rect::new(1, 2, 4, 6)), 12);
        assert_eq!(area(&Rect::new(4, 2, 1, 6)), 0);
    }
}
