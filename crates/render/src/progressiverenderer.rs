// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/render/cpdf_progressiverenderer.cpp, cpdf_progressiverenderer.h

//! `CPDF_ProgressiveRenderer`: draws the layers of a context.
//!
//! PDFium's can pause after an object and go on later. Here
//! [`start`](ProgressiveRenderer::start) draws to the end, unless the
//! [`RenderControl`](crate::rendercontext::RenderControl) of the context
//! stops it; what was stopped cannot be continued. Left out with the pauses
//! is `bBreakForMasks`, which is for printing on Windows.

use fxcrt::FloatRect;
use fxge::device::{RenderDevice, StateRestorer};
use page::pageobject::PageObject;
use page::pageobjectholder::ParseState;

use crate::rendercontext::{Layer, RenderContext};
use crate::renderoptions::RenderOptions;
use crate::renderstatus::RenderStatus;

/// `CPDF_ProgressiveRenderer::Status`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderProgress {
    /// Nothing was drawn yet.
    Ready,
    /// The drawing was stopped by the
    /// [`RenderControl`](crate::rendercontext::RenderControl): the result is
    /// incomplete. (In the place of `kToBeContinued`.)
    Stopped,
    Done,
    /// The drawing was started twice, or the content of the page was not
    /// parsed.
    Failed,
}

/// `CPDF_ProgressiveRenderer`
pub struct ProgressiveRenderer<'a> {
    status: RenderProgress,
    context: &'a RenderContext<'a>,
    device: &'a mut RenderDevice,
    options: &'a RenderOptions,
}

impl<'a> ProgressiveRenderer<'a> {
    /// `CPDF_ProgressiveRenderer(CPDF_RenderContext* context,
    /// CFX_RenderDevice* pDevice, const CPDF_RenderOptions* pOptions)`
    pub fn new(
        context: &'a RenderContext<'a>,
        device: &'a mut RenderDevice,
        options: &'a RenderOptions,
    ) -> Self {
        ProgressiveRenderer {
            status: RenderProgress::Ready,
            context,
            device,
            options,
        }
    }

    /// `CPDF_ProgressiveRenderer::GetStatus`
    pub fn get_status(&self) -> RenderProgress {
        self.status
    }

    /// `CPDF_ProgressiveRenderer::Start`, with `Continue` to the end.
    pub fn start(&mut self) -> RenderProgress {
        if self.status != RenderProgress::Ready {
            self.status = RenderProgress::Failed;
            return self.status;
        }
        self.status = RenderProgress::Done;
        for index in 0..self.context.count_layers() {
            let Some(layer) = self.context.get_layer(index) else {
                break;
            };
            // PDFium parses here what is not parsed yet.
            if layer.get_object_holder().get_parse_state() != ParseState::Parsed {
                self.status = RenderProgress::Failed;
                continue;
            }
            self.render_layer(layer);
            if self.context.control().is_stopped() {
                self.status = RenderProgress::Stopped;
                break;
            }
        }
        self.status
    }

    fn render_layer(&mut self, layer: &Layer<'_>) {
        let holder = layer.get_object_holder();
        let matrix = layer.get_matrix();
        let mut restorer = StateRestorer::new(self.device);
        let clip_rect = matrix
            .get_inverse()
            .transform_rect(&FloatRect::from_rect(restorer.get_clip_box()));
        let mut status = RenderStatus::new(self.context, &mut restorer);
        status.set_options(self.options.clone());
        status.set_transparency(*holder.get_transparency());
        status.initialize(None, None);

        for object in holder.page_objects() {
            let rect = object.get_rect();
            let is_seen = object.is_active()
                && rect.left <= clip_rect.right
                && rect.right >= clip_rect.left
                && rect.bottom <= clip_rect.top
                && rect.top >= clip_rect.bottom;
            if !is_seen {
                continue;
            }
            if !status.continue_single_object(object, matrix) {
                return;
            }
            if matches!(**object, PageObject::Image(_))
                && self.options.get_options().limited_image_cache
                && let Some(page_cache) = self.context.get_page_cache()
            {
                page_cache.cache_optimization(self.options.get_cache_size_limit() as i32);
            }
        }
    }
}
