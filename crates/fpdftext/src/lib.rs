// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! PDFium's text extraction and search (core/fpdftext).
//!
//! * [`TextPage`]: the characters of a page in reading order, each with its
//!   box, and the text they make; its module is [`textpage`]. The functions
//!   of PDFium's public header `fpdf_text.h` are its methods too, in
//!   [`fpdf_text`].
//! * [`TextPageFind`]: search in the text of a page ([`textpagefind`]).
//! * [`LinkExtract`]: web and mail addresses in the text of a page
//!   ([`linkextract`]).
//!
//! ```no_run
//! # fn f(page: &page::page::Page) {
//! use fpdftext::{FindOptions, TextPage};
//!
//! let text = TextPage::load(page);
//! println!("{}", text.get_all_page_text());
//! let mut find = text.find_start("word", FindOptions::default(), Some(0));
//! while find.find_next() {
//!     let start = find.get_cur_order() as usize;
//!     let rects = text.get_rect_array(start, find.get_matched_count() as usize);
//! }
//! # }
//! ```
//!
//! # Characters and code units
//!
//! PDFium counts characters in `wchar_t`s. This port does what PDFium does
//! where that type has 32 bits, that is everywhere but on Windows, and keeps
//! each as a `u32`:
//!
//! * A character above U+FFFF that comes from the /ToUnicode of a font is two
//!   entries, a high and a low surrogate, as PDFium does not join them. Both
//!   have the same box. In text that runs from right to left the two are the
//!   wrong way around.
//! * One that comes from a font's encoding or from an /ActualText is a single
//!   entry.
//!
//! So an index is not an index of a `char` in a Rust string. The functions
//! that return a `String` join pairs and have U+FFFD for what is no
//! character; those whose name ends in `_wide` return the entries as they are,
//! one `u32` for each.

pub mod fpdf_text;
pub mod linkextract;
pub mod textpage;
pub mod textpagefind;
#[rustfmt::skip]
mod unicodenormalizationdata;
mod wide;

pub use linkextract::LinkExtract;
pub use textpage::{CharInfo, CharType, TextPage};
pub use textpagefind::{FindOptions, TextPageFind};
