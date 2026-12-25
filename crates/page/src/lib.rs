// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! PDFium's page model (core/fpdfapi/page): content streams, page objects, colors, images.
//!
//! * the page: [`page`] and [`form`] with what they have in common in
//!   [`pageobjectholder`]; [`contentparser`](crate::form::Form::parse_content)
//!   and [`streamcontentparser`] fill them, reading with [`streamparser`];
//! * page objects: [`pageobject`], with [`textobject`], [`pathobject`],
//!   [`imageobject`], [`shadingobject`] and [`formobject`];
//! * what objects are drawn with: [`graphicstates`] with [`clippath`],
//!   [`colorstate`], [`textstate`], [`generalstate`] and the graph state of
//!   `fxge`; [`allstates`] is that of the parser; [`contentmarks`], [`path`];
//! * colour spaces: [`colorspace`] (with CalGray, CalRGB, Lab, ICCBased,
//!   Separation and DeviceN), [`devicecs`], [`indexedcs`], [`patterncs`],
//!   [`iccprofile`];
//! * functions: [`function`], [`sampledfunc`], [`expintfunc`],
//!   [`stitchfunc`], [`psfunc`] and the PostScript calculator [`psengine`];
//! * colours: [`color`], [`colorstate`];
//! * patterns and shadings: [`pattern`], [`tilingpattern`],
//!   [`shadingpattern`], [`meshstream`];
//! * images: [`image`] (an image XObject or an inline image), [`dib`] (its
//!   data as a bitmap), [`jpx_decode_conversion`];
//! * transfer functions: [`transferfunc`], [`transferfuncdib`];
//! * the caches: [`docpagedata`] of a document, [`pageimagecache`] of the
//!   images of a page.
//!
//! # Who owns what
//!
//! * A [`Page`](page::Page) keeps its document (`Rc<Document>`). Everything
//!   below it, that is forms, images, patterns and fonts, has a `Weak` handle
//!   of the document: the document's own page data holds many of them, and
//!   they are not to keep it alive.
//! * A page or a form holds its objects in a list of
//!   `Rc<`[`PageObject`](pageobject::PageObject)`>`. Parsing needs
//!   `&mut Page`; what is parsed does not change any more, so that the
//!   renderer and text extraction work on a `&Page` or an `Rc<Page>`, and can
//!   keep handles of single objects. PDFium's `CPDF_PageObject` hierarchy is
//!   an enum of structs that each have a
//!   [`PageObjectBase`](pageobject::PageObjectBase), to which they
//!   dereference.
//! * The parts of the graphics state are handles of data that is shared and
//!   copied when it is changed (`Rc::make_mut`), as with PDFium's
//!   `SharedCopyOnWrite`. An object has clones of the handles that the parser
//!   had when it made the object; an empty handle is a state that was not set.
//! * A [`FormObject`](formobject::FormObject) holds its
//!   `Rc<`[`Form`](form::Form)`>`, which was parsed for it, as what a form
//!   draws depends on where it is used. Patterns, colour spaces, images and
//!   fonts are shared through [`DocPageData`](docpagedata::DocPageData), and
//!   objects hold them in an `Rc`.
//! * The text objects of a [`ClipPath`](clippath::ClipPath) are copies, as in
//!   PDFium.
//! * A Type 3 font holds the forms of its glyphs, and these may hold the font.
//!   The page data takes such cycles apart when the document goes.

pub mod allstates;
pub mod clippath;
pub mod color;
pub mod colorspace;
pub mod colorstate;
pub mod contentmarks;
mod contentparser;
pub mod devicecs;
pub mod dib;
pub mod docpagedata;
pub mod expintfunc;
pub mod form;
pub mod formobject;
pub mod function;
pub mod fxge_standin;
pub mod generalstate;
pub mod graphicstates;
pub mod iccprofile;
pub mod image;
pub mod imageobject;
pub mod indexedcs;
pub mod jpx_decode_conversion;
pub mod meshstream;
pub mod page;
pub mod pageimagecache;
pub mod pageobject;
pub mod pageobjectholder;
pub mod path;
pub mod pathobject;
pub mod pattern;
pub mod patterncs;
pub mod psengine;
pub mod psfunc;
pub mod sampledfunc;
pub mod shadingobject;
pub mod shadingpattern;
pub mod stitchfunc;
pub mod streamcontentparser;
pub mod streamparser;
pub mod textobject;
pub mod textstate;
pub mod tilingpattern;
pub mod transferfunc;
pub mod transferfuncdib;

#[cfg(test)]
mod test_support;
mod util;
