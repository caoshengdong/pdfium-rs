// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Not a port: a small interface over the crates that are.

//! A Rust port of PDFium: opens PDF files, reads their structure and text, and renders pages.
//!
//! ```no_run
//! use pdfium_rs::{Document, RenderOptions};
//!
//! let document = Document::open("book.pdf")?;
//! println!("{:?}, {} pages", document.title(), document.page_count());
//!
//! let page = document.page(0).ok_or("no such page")?;
//! let image = page.render(&RenderOptions::with_width(&page, 1200)).ok_or("not drawn")?;
//! assert_eq!(image.pixels.len(), image.width * image.height * 4);
//!
//! let text = page.text();
//! println!("{}", text.all());
//! for found in text.search("PDF", Default::default()) {
//!     println!("{:?}", found.rects);
//! }
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! Lengths are in points (1/72 inch). Rectangles and points are in the
//! coordinates of the page, where y goes up; [`Page::to_image`] and
//! [`Page::to_page`] convert to and from the pixels of an image.
//!
//! A document and what comes from it stay on one thread: they are neither
//! `Send` nor `Sync`. Another thread can open the file again.
//!
//! What this interface leaves out is in the crates it is made of, which are
//! in [`crates`]; [`Document::inner`] and [`Page::inner`] lead there.

use std::fmt;
use std::io;
use std::path::Path;
use std::rc::Rc;

use fxcrt::stream::{FileAccessStream, ReadOnlySpanStream, SeekableReadStream};
use fxcrt::{ByteString, PointF, SizeF};
use fxge::FontMgr;
use page::docpagedata::DocPageData;
use parser::ParseError;
use render::DocRenderData;

mod outline;
mod page_view;
mod text;

pub use fpdftext::FindOptions;
pub use fxcrt::FloatRect as Rect;
pub use outline::{Link, OutlineItem, Target};
pub use page_view::{Image, Page, RenderOptions, Rotation};
pub use text::{Match, Text, WebLink};

/// The crates this one is made of.
pub mod crates {
    pub use {fpdfdoc, fpdftext, fxcrt, fxge, page, parser, render};
}

/// A point on a page.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl From<PointF> for Point {
    fn from(point: PointF) -> Self {
        Point {
            x: point.x,
            y: point.y,
        }
    }
}

impl From<Point> for PointF {
    fn from(point: Point) -> Self {
        PointF::new(point.x, point.y)
    }
}

/// Why a document could not be opened.
#[derive(Debug)]
pub enum Error {
    /// The file could not be read.
    Io(io::Error),
    /// It is not a PDF file, is too damaged, or has no pages.
    Format,
    /// It is encrypted, and the password is missing or wrong.
    Password,
    /// It is encrypted in a way that is not supported.
    Encryption,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(error) => error.fmt(f),
            Error::Format => f.write_str("not a PDF file, or too damaged"),
            Error::Password => f.write_str("the password is missing or wrong"),
            Error::Encryption => f.write_str("the encryption is not supported"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Error::Io(error)
    }
}

thread_local! {
    /// PDFium has one for the process: finding the installed fonts takes time.
    static FONTS: Rc<FontMgr> = Rc::new(FontMgr::with_system_fonts(None));
}

/// An open PDF file.
pub struct Document {
    inner: Rc<parser::Document>,
}

impl Document {
    /// Opens a file.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, Error> {
        Self::open_with_password(path, "")
    }

    /// Opens a file that may be encrypted, with the password of the user or
    /// that of the owner.
    pub fn open_with_password(path: impl AsRef<Path>, password: &str) -> Result<Self, Error> {
        let stream = FileAccessStream::create_from_filename(path)?;
        Self::load(Rc::new(stream), password)
    }

    /// Opens a file that is in memory.
    pub fn from_bytes(data: impl AsRef<[u8]> + 'static, password: &str) -> Result<Self, Error> {
        Self::load(Rc::new(ReadOnlySpanStream::new(data)), password)
    }

    fn load(stream: Rc<dyn SeekableReadStream>, password: &str) -> Result<Self, Error> {
        let page_data = DocPageData::with_font_mgr(FONTS.with(Rc::clone));
        let inner = parser::Document::new(Some(DocRenderData::new()), Some(page_data));
        match inner.load_doc(stream, &ByteString::from(password)) {
            Ok(()) => Ok(Document { inner }),
            Err(ParseError::File) => Err(Error::Io(io::ErrorKind::Other.into())),
            Err(ParseError::Format) => Err(Error::Format),
            Err(ParseError::Password) => Err(Error::Password),
            Err(ParseError::Handler) => Err(Error::Encryption),
        }
    }

    /// The document of the parser.
    pub fn inner(&self) -> &Rc<parser::Document> {
        &self.inner
    }

    pub fn page_count(&self) -> usize {
        usize::try_from(self.inner.get_page_count()).unwrap_or(0)
    }

    /// Loads a page; the first has the index 0. `None` if there is no such
    /// page or it is damaged.
    pub fn page(&self, index: usize) -> Option<Page> {
        let index = i32::try_from(index).ok()?;
        // The parser's list would grow to an index past its end.
        if index >= self.inner.get_page_count() {
            return None;
        }
        let mut inner = page::page::Page::load(&self.inner, index)?;
        inner.parse_content();
        Some(Page { inner })
    }

    /// The width and height of a page as it is shown, without reading what is
    /// on it.
    pub fn page_size(&self, index: usize) -> Option<(f32, f32)> {
        let index = i32::try_from(index).ok()?;
        if index >= self.inner.get_page_count() {
            return None;
        }
        let page = page::page::Page::load(&self.inner, index)?;
        let SizeF { width, height } = page.get_page_size();
        Some((width, height))
    }

    /// The name the document gives a page, such as "iv" or "A-3", if it
    /// names its pages.
    pub fn page_label(&self, index: usize) -> Option<String> {
        fpdfdoc::PageLabel::new(&self.inner).get_label(i32::try_from(index).ok()?)
    }

    /// The title in the document information; empty if there is none.
    pub fn title(&self) -> String {
        self.information("Title")
    }

    /// An entry of the document information, such as "Author", "Subject" or
    /// "Producer"; empty if there is none.
    pub fn information(&self, key: &str) -> String {
        self.inner
            .get_info()
            .map(|info| info.get_unicode_text_for(key))
            .unwrap_or_default()
    }

    /// The outline ("bookmarks"), each item followed by those below it.
    pub fn outline(&self) -> Vec<OutlineItem> {
        outline::outline(&self.inner)
    }
}
