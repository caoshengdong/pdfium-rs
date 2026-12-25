// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! PDFium's renderer (core/fpdfapi/render), with the drawing of annotations
//! (core/fpdfdoc) and what `FPDF_RenderPageBitmap` does (fpdfsdk).
//!
//! # Rendering a page
//!
//! [`render_page_bitmap`] draws a parsed [`Page`](page::page::Page) into
//! a bitmap. The document has to have [`DocPageData`] and [`DocRenderData`]:
//!
//! ```
//! use std::cell::RefCell;
//! use std::rc::Rc;
//!
//! use page::docpagedata::DocPageData;
//! use page::page::Page;
//! use fpdf_render::{DocRenderData, PageRenderOptions, render_page_bitmap};
//! use fxge::dib::{DIBitmap, DibFormat};
//! use parser::Document;
//!
//! let doc = Document::new(Some(DocRenderData::new()), Some(DocPageData::new()));
//! // doc.load_doc(file, password)?;
//! if let Some(mut page) = Page::load(&doc, 0) {
//!     page.parse_content();
//!     let mut bitmap = DIBitmap::with_size(612, 792, DibFormat::Bgrx).unwrap();
//!     bitmap.clear(0xffff_ffff);
//!     let bitmap = Rc::new(RefCell::new(bitmap));
//!     render_page_bitmap(&page, &bitmap, 0, 0, 612, 792, 0, &PageRenderOptions::default());
//! }
//! ```
//!
//! # The parts
//!
//! * [`renderpage`]: the entry points; [`PageRenderOptions`] has the flags of
//!   PDFium's public API, the colour scheme, and a callback that cancels;
//! * [`rendercontext`]: [`RenderContext`], the layers that are drawn (the page
//!   and the appearances of its annotations), and [`RenderControl`], which
//!   stops the work; [`progressiverenderer`] draws the layers of a context;
//! * [`renderstatus`]: [`RenderStatus`] draws page objects on a device:
//!   clips, transparency groups, soft masks, paths, text, forms;
//! * [`imagerenderer`], [`rendershading`], [`rendertiling`],
//!   [`textrenderer`]: the kinds of things to draw; [`type3cache`] and
//!   [`type3glyphmap`] have the bitmaps of the glyphs of Type 3 fonts;
//! * [`devicebuffer`], [`scaledrenderbuffer`]: bitmaps between the renderer
//!   and the device;
//! * [`docrenderdata`]: what is kept for a document;
//! * [`annot`], [`occontext`]: the parts of fpdfdoc that need page objects
//!   and the renderer.
//!
//! # Limits
//!
//! PDFium draws for as long as a file asks it to. Here the work is counted,
//! and a page that needs absurdly much of it stays incomplete: see
//! [`RenderControl`].
//!
//! [`DocPageData`]: page::docpagedata::DocPageData

pub mod annot;
pub mod devicebuffer;
pub mod docrenderdata;
pub mod imagerenderer;
pub mod occontext;
pub mod progressiverenderer;
pub mod rendercontext;
pub mod renderoptions;
pub mod renderpage;
pub mod rendershading;
pub mod renderstatus;
pub mod rendertiling;
pub mod scaledrenderbuffer;
pub mod textrenderer;
pub mod type3cache;
pub mod type3glyphmap;
mod util;

pub use docrenderdata::DocRenderData;
pub use progressiverenderer::{ProgressiveRenderer, RenderProgress};
pub use rendercontext::{RenderContext, RenderControl};
pub use renderoptions::{ColorMode, ColorScheme, RenderOptions};
pub use renderpage::{
    PageRenderOptions, render_flags, render_page, render_page_bitmap,
    render_page_bitmap_with_matrix,
};
pub use renderstatus::RenderStatus;
