// Copyright 2023 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fpdfapi/page/cpdf_pageimagecache_unittest.cpp

//! The tests of `cpdf_pageimagecache_unittest.cpp`, and some of this crate's
//! own. The original parses the page and takes its first object; here the
//! image is looked up in the resources of the page.

use std::rc::Rc;

use fxcrt::Size;
use fxcrt::stream::FileAccessStream;
use fxge::dib::DIBBase;
use parser::{Dictionary, Document, Object};

use super::PageImageCache;
use crate::colorspace::Family;
use crate::dib::DibError;
use crate::docpagedata::DocPageData;
use crate::image::{Image, LoadedImage};
use crate::test_support::{int, name, stream, test_document};

struct Page {
    _doc: Rc<Document>,
    resources: Rc<Dictionary>,
    image: Rc<Image>,
    cache: PageImageCache,
}

impl Page {
    /// The first page of a file of `tests/resources`.
    fn load(file_name: &str) -> Page {
        let path = format!("{}/tests/resources/{file_name}", env!("CARGO_MANIFEST_DIR"));
        let file = FileAccessStream::create_from_filename(path).unwrap();
        let doc = Document::new(None, Some(DocPageData::new()));
        doc.load_doc(Rc::new(file), &"".into()).unwrap();
        let page = doc.get_page_dictionary(0).unwrap();
        let resources = page.get_dict_for("Resources").unwrap();
        let xobjects = resources.get_dict_for("XObject").unwrap();
        let key = xobjects.get_keys()[0].clone();
        let stream = xobjects.get_stream_for(key).unwrap();
        let page_data = DocPageData::from_document(&doc).unwrap();
        Page {
            image: page_data.get_image(stream.get_obj_num()).unwrap(),
            cache: PageImageCache::new(&doc),
            resources,
            _doc: doc,
        }
    }

    fn get(
        &self,
        family: Family,
        load_mask: bool,
        max_size: (i32, i32),
    ) -> Result<LoadedImage, DibError> {
        self.cache.get_cached_bitmap(
            &self.image,
            None,
            Some(&self.resources),
            family,
            load_mask,
            Size::new(max_size.0, max_size.1),
        )
    }
}

fn size(dib: &dyn DIBBase) -> (i32, i32) {
    (dib.width(), dib.height())
}

/// If you render a page with a JPEG2000 image as a thumbnail (small picture)
/// first, the image that gets cached has a low resolution. If you afterwards
/// render it full-size, you should get a larger image - the image cache will
/// be regenerate.
#[test]
fn render_bug_1924() {
    let page = Page::load("jpx_lzw.pdf");
    let small = page.get(Family::ICCBased, false, (50, 50)).unwrap();
    let large = page.get(Family::ICCBased, false, (100, 100)).unwrap();
    assert!(large.bitmap.width() > small.bitmap.width());
    assert!(large.bitmap.height() > small.bitmap.height());
}

/// A DCTDecode (JPEG) image drawn small is decoded at reduced resolution. If
/// it is then drawn larger, the cache must re-decode at a higher resolution
/// rather than upscaling the cached low-resolution bitmap. The image is
/// 400x400 and a multiple of the MCU size, so reduced decoding is allowed.
#[test]
fn render_reduced_dct_then_full_size() {
    let page = Page::load("jpeg_reduced_size.pdf");
    // 400/50 -> 1/8, so a 50x50 bitmap.
    let small = page.get(Family::Unknown, false, (50, 50)).unwrap();
    assert_eq!(size(&*small.bitmap), (50, 50));
    // 400/100 -> 1/4, so a 100x100 bitmap. The cached 50x50 bitmap is too
    // small, so this forces a higher-resolution re-decode.
    let large = page.get(Family::Unknown, false, (100, 100)).unwrap();
    assert_eq!(size(&*large.bitmap), (100, 100));

    // Not in the original: small again takes the large one, any size decodes
    // it whole, and that stays.
    let again = page.get(Family::Unknown, false, (50, 50)).unwrap();
    assert!(Rc::ptr_eq(&again.bitmap, &large.bitmap));
    let whole = page.get(Family::Unknown, false, (0, 0)).unwrap();
    assert_eq!(size(&*whole.bitmap), (400, 400));
    let again = page.get(Family::Unknown, false, (1000, 1000)).unwrap();
    assert!(Rc::ptr_eq(&again.bitmap, &whole.bitmap));
    assert_eq!(page.cache.get_time_count(), 5);
}

/// The base image (DCTDecode) reduces when drawn small, but its soft mask is
/// always loaded at full resolution. The base and mask therefore have
/// different dimensions; this exercises that path and confirms both are
/// produced without a dimension-mismatch failure.
#[test]
fn render_reduced_dct_with_smask() {
    let page = Page::load("jpeg_reduced_size_with_smask.pdf");
    let loaded = page.get(Family::Unknown, true, (50, 50)).unwrap();
    assert_eq!(size(&*loaded.bitmap), (50, 50));
    assert_eq!(size(&*loaded.mask.unwrap()), (400, 400));
}

/// Reduced-size decoding is only safe when the image dimensions are a
/// multiple of the MCU size. This 408x408 image is 4:2:0, so its MCU is 16x16
/// and 408 is not a multiple of it, even though 408 % 8 == 0.
#[test]
fn non_mcu_aligned_dct_is_not_reduced() {
    let page = Page::load("jpeg_unaligned_no_reduce.pdf");
    let loaded = page.get(Family::Unknown, false, (50, 50)).unwrap();
    assert_eq!(size(&*loaded.bitmap), (408, 408));
}

/// A gray image of 100 x 10, or one that cannot be loaded.
fn gray_image(doc: &Rc<Document>, bits: i32) -> Rc<Image> {
    let entries: Vec<(&str, Object)> = vec![
        ("Subtype", name("Image")),
        ("Width", int(100)),
        ("Height", int(10)),
        ("BitsPerComponent", int(bits)),
        ("ColorSpace", name("DeviceGray")),
    ];
    Image::from_stream(doc, stream(&[7; 1000], entries))
}

fn get(cache: &PageImageCache, image: &Rc<Image>) -> Result<LoadedImage, DibError> {
    cache.get_cached_bitmap(image, None, None, Family::Unknown, false, Size::new(0, 0))
}

/// What the cached images take, and which are forgotten.
#[test]
fn size_accounting() {
    let doc = test_document();
    let cache = PageImageCache::new(&doc);
    let images: Vec<_> = (0..20).map(|_| gray_image(&doc, 8)).collect();
    let one = get(&cache, &images[0])
        .unwrap()
        .bitmap
        .estimated_image_memory_burden() as u32;
    assert!(one >= 1000);
    assert_eq!(cache.cache_size(), one);
    // From the cache: not counted again.
    get(&cache, &images[0]).unwrap();
    assert_eq!(cache.cache_size(), one);
    for image in &images[1..] {
        get(&cache, image).unwrap();
    }
    assert_eq!((cache.image_count(), cache.cache_size()), (20, 20 * one));

    // Not over the limit: nothing happens.
    cache.cache_optimization((20 * one) as i32);
    assert_eq!(cache.image_count(), 20);
    // All but 15 go, however little is too much.
    cache.cache_optimization((20 * one - 1) as i32);
    assert_eq!((cache.image_count(), cache.cache_size()), (15, 15 * one));
    // Of the 15, as many as it needs, the oldest first.
    cache.cache_optimization((3 * one) as i32);
    assert_eq!((cache.image_count(), cache.cache_size()), (3, 3 * one));
    get(&cache, &images[19]).unwrap();
    assert_eq!(cache.cache_size(), 3 * one);
    get(&cache, &images[0]).unwrap();
    assert_eq!(cache.cache_size(), 4 * one);

    cache.reset_bitmap_for_image(&images[0]);
    assert_eq!((cache.image_count(), cache.cache_size()), (4, 3 * one));
    // Of an image that is not there: nothing.
    cache.reset_bitmap_for_image(&images[1]);
    assert_eq!((cache.image_count(), cache.cache_size()), (4, 3 * one));
    // The one that was reset takes nothing, so it can stay.
    cache.cache_optimization(0);
    assert_eq!((cache.image_count(), cache.cache_size()), (1, 0));
}

#[test]
fn image_that_fails_or_is_of_another_document() {
    let doc = test_document();
    let cache = PageImageCache::new(&doc);
    let bad = gray_image(&doc, 3);
    assert_eq!(get(&cache, &bad).err(), Some(DibError::BitsPerComponent));
    assert_eq!((cache.image_count(), cache.cache_size()), (1, 0));
    assert_eq!(cache.get_time_count(), 1);

    let other = test_document();
    let foreign = gray_image(&other, 8);
    assert!(get(&cache, &foreign).is_err());
    assert_eq!((cache.image_count(), cache.get_time_count()), (1, 1));
}
