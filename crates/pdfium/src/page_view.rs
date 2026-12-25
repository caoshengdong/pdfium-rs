// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Not a port: a small interface over the crates that are.

use std::cell::RefCell;
use std::rc::Rc;

use fpdftext::TextPage;
use fxge::dib::{DIBitmap, DibFormat};
use render::{PageRenderOptions, RenderProgress, render_flags, render_page_bitmap};

use crate::{Link, Point, Text, outline};

/// Quarters of a turn, clockwise, in addition to the page's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Rotation {
    #[default]
    None,
    Quarter,
    Half,
    ThreeQuarters,
}

/// How to draw a page.
#[derive(Clone, Copy)]
pub struct RenderOptions<'a> {
    /// The size of the image in pixels. The page fills it.
    pub width: u32,
    pub height: u32,
    pub rotation: Rotation,
    /// Draw annotations, such as highlights and stamps, too.
    pub annotations: bool,
    /// What is behind the page: red, green, blue.
    pub background: [u8; 3],
    /// Asked while the page is drawn; true stops it.
    pub cancel: Option<&'a dyn Fn() -> bool>,
}

impl RenderOptions<'_> {
    /// An image of a size, with annotations, on white.
    pub fn new(width: u32, height: u32) -> Self {
        RenderOptions {
            width,
            height,
            rotation: Rotation::None,
            annotations: true,
            background: [255; 3],
            cancel: None,
        }
    }

    /// An image of a width, as high as the page then is.
    pub fn with_width(page: &Page, width: u32) -> Self {
        let (page_width, page_height) = page.size();
        let height = (f64::from(width) * f64::from(page_height) / f64::from(page_width)).round();
        // A page without a size gives infinity or NaN: `as` makes a number of it.
        Self::new(width, (height as u32).max(1))
    }
}

/// A page as pixels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub width: usize,
    pub height: usize,
    /// Red, green, blue and 255 for each pixel, from the top left, without
    /// gaps between the rows.
    pub pixels: Vec<u8>,
}

/// A page of a document.
pub struct Page {
    pub(crate) inner: page::page::Page,
}

impl Page {
    /// The page of the page crate.
    pub fn inner(&self) -> &page::page::Page {
        &self.inner
    }

    /// The width and height of the page as it is shown.
    pub fn size(&self) -> (f32, f32) {
        (self.inner.get_page_width(), self.inner.get_page_height())
    }

    /// Draws the page. `None` if it was cancelled, or if the image has no
    /// pixels or is too large.
    pub fn render(&self, options: &RenderOptions<'_>) -> Option<Image> {
        let width = i32::try_from(options.width).ok()?;
        let height = i32::try_from(options.height).ok()?;
        let mut bitmap = DIBitmap::with_size(width, height, DibFormat::Bgrx)?;
        let [red, green, blue] = options.background;
        // The bitmap is written as RGBx, so red and blue change places.
        bitmap.clear(u32::from_be_bytes([255, blue, green, red]));
        let bitmap = Rc::new(RefCell::new(bitmap));

        let mut flags = render_flags::NO_NATIVETEXT | render_flags::REVERSE_BYTE_ORDER;
        if options.annotations {
            flags |= render_flags::ANNOT;
        }
        let page_options = PageRenderOptions {
            flags,
            color_scheme: None,
            cancel: options.cancel,
        };
        let rotation = options.rotation as i32;
        match render_page_bitmap(
            &self.inner,
            &bitmap,
            0,
            0,
            width,
            height,
            rotation,
            &page_options,
        ) {
            RenderProgress::Done => {}
            // Without a wish to stop, the limit on the work of a page was
            // reached: what is there is shown.
            RenderProgress::Stopped if !options.cancel.is_some_and(|cancel| cancel()) => {}
            _ => return None,
        }

        // The pixels themselves, not a copy: a page of a large screen has 100 MB.
        let mut pixels = bitmap.borrow_mut().take_buffer()?;
        // The buffer ends with a few bytes more than the rows have.
        pixels.truncate(width as usize * height as usize * 4);
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel[3] = 255;
        }
        Some(Image {
            width: options.width as usize,
            height: options.height as usize,
            pixels,
        })
    }

    fn image_rect(options: &RenderOptions<'_>) -> fxcrt::Rect {
        let side = |length: u32| i32::try_from(length).unwrap_or(i32::MAX);
        fxcrt::Rect::new(0, 0, side(options.width), side(options.height))
    }

    /// Where a point of the page is in an image drawn with `options`, in
    /// pixels from the top left.
    pub fn to_image(&self, options: &RenderOptions<'_>, point: Point) -> Point {
        let rect = Self::image_rect(options);
        self.inner
            .page_to_device(&rect, options.rotation as i32, point.into())
            .into()
    }

    /// The opposite of [`Page::to_image`].
    pub fn to_page(&self, options: &RenderOptions<'_>, point: Point) -> Point {
        let rect = Self::image_rect(options);
        self.inner
            .device_to_page(&rect, options.rotation as i32, point.into())
            .into()
    }

    /// The text of the page. It takes time to collect: keep it.
    pub fn text(&self) -> Text {
        Text {
            inner: TextPage::load(&self.inner),
        }
    }

    /// The links of the page, in the order of the file: of two that overlap,
    /// the later one is on top.
    pub fn links(&self) -> Vec<Link> {
        outline::links(&self.inner)
    }
}
