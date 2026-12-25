// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_pageimagecache.cpp,
// cpdf_pageimagecache.h

//! `CPDF_PageImageCache`: the decoded images of a page, so that drawing the
//! page again does not decode them again.
//!
//! # What differs from the original
//!
//! * `StartGetCachedBitmap`, `Continue`, `DetachCurBitmap`, `DetachCurMask`
//!   and `GetCurMatteColor` are one call,
//!   [`PageImageCache::get_cached_bitmap`].
//! * The cache is made for the document rather than for the page: it is all
//!   it asks the page for. The page keeps the cache.
//! * What the cache changes is in cells, so that a page that is shared can
//!   be drawn.
//! * `CachedImage`, which is for Skia, is left out.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};

use fxcrt::Size;
use fxge::dib::{DIBBase, DibSource};
use parser::{Dictionary, Document};

use crate::colorspace::Family;
use crate::dib::{Dib, DibError, HUGE_IMAGE_SIZE};
use crate::image::{Image, LoadedImage};
use crate::util::rc_addr;

/// `CPDF_PageImageCache::Entry`
struct Entry {
    time_count: u32,
    matte_color: u32,
    cache_size: u32,
    /// Its stream is the key of the entry, so the address of the stream
    /// stays that of the stream.
    image: Rc<Image>,
    cached_bitmap: Option<DibSource>,
    cached_mask: Option<DibSource>,
    cached_set_max_size_required: bool,
}

impl Entry {
    fn new(image: Rc<Image>) -> Entry {
        Entry {
            time_count: 0,
            matte_color: 0,
            cache_size: 0,
            image,
            cached_bitmap: None,
            cached_mask: None,
            cached_set_max_size_required: false,
        }
    }

    /// `Entry::Reset`: the bitmap is forgotten, the mask is not.
    fn reset(&mut self) {
        self.cached_bitmap = None;
        self.calc_size();
    }

    /// What is cached, if it is large enough: the first part of
    /// `Entry::StartGetCachedBitmap`.
    fn valid_cached_bitmap(&self, max_size_required: Size) -> Option<LoadedImage> {
        let bitmap = self.cached_bitmap.as_ref()?;
        self.is_cache_valid(bitmap, max_size_required)
            .then(|| LoadedImage {
                bitmap: Rc::clone(bitmap),
                mask: self.cached_mask.clone(),
                matte_color: self.matte_color,
            })
    }

    /// `Entry::ContinueGetCachedBitmap`: caches an image that was loaded.
    fn cache(&mut self, mut dib: Dib, time_count: u32) -> Option<LoadedImage> {
        self.matte_color = dib.get_matte_color();
        let mask = dib.detach_mask();
        self.time_count = time_count;
        // A `uint32_t` product.
        let size = dib.pitch().wrapping_mul(dib.height() as u32) as usize;
        self.cached_bitmap = if size < HUGE_IMAGE_SIZE {
            realize(&dib)
        } else {
            Some(Rc::new(dib))
        };
        if let Some(mask) = mask {
            self.cached_mask = realize(&mask);
        }
        self.calc_size();
        Some(LoadedImage {
            bitmap: self.cached_bitmap.clone()?,
            mask: self.cached_mask.clone(),
            matte_color: self.matte_color,
        })
    }

    /// `Entry::CalcSize`
    fn calc_size(&mut self) {
        let burden = |dib: &Option<DibSource>| {
            dib.as_ref()
                .map_or(0, |dib| dib.estimated_image_memory_burden() as u32)
        };
        self.cache_size = burden(&self.cached_bitmap).wrapping_add(burden(&self.cached_mask));
    }

    /// `Entry::IsCacheValid`: whether what is cached is not smaller than
    /// what is needed.
    fn is_cache_valid(&self, cached_bitmap: &DibSource, max_size_required: Size) -> bool {
        if !self.cached_set_max_size_required {
            return true;
        }
        if max_size_required.width == 0 && max_size_required.height == 0 {
            return false;
        }

        cached_bitmap.width() >= max_size_required.width
            && cached_bitmap.height() >= max_size_required.height
    }
}

/// `MakeCachedImage` with `realize_hint`: the image with all its lines
/// decoded.
fn realize(dib: &Dib) -> Option<DibSource> {
    let dib: &dyn DIBBase = dib;
    dib.realize().map(|bitmap| Rc::new(bitmap) as DibSource)
}

#[derive(Default)]
struct State {
    /// By the stream of the image.
    image_cache: BTreeMap<usize, Entry>,
    time_count: u32,
    cache_size: u32,
}

/// `CPDF_PageImageCache`
pub struct PageImageCache {
    document: Weak<Document>,
    state: RefCell<State>,
}

impl std::fmt::Debug for PageImageCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let state = self.state.borrow();
        f.debug_struct("PageImageCache")
            .field("images", &state.image_cache.len())
            .field("time_count", &state.time_count)
            .field("cache_size", &state.cache_size)
            .finish()
    }
}

impl PageImageCache {
    /// `CPDF_PageImageCache(CPDF_Page* pPage)`, for a page of `doc`.
    pub fn new(doc: &Rc<Document>) -> PageImageCache {
        PageImageCache {
            document: Rc::downgrade(doc),
            state: RefCell::new(State::default()),
        }
    }

    /// `CPDF_PageImageCache::GetTimeCount`
    pub fn get_time_count(&self) -> u32 {
        self.state.borrow().time_count
    }

    /// `cache_size_`: the bytes that the cached images take, as
    /// [`cache_optimization`](Self::cache_optimization) counts them.
    ///
    /// As in the original, an image that is decoded a second time, larger,
    /// is counted on top of the first time.
    pub fn cache_size(&self) -> u32 {
        self.state.borrow().cache_size
    }

    /// The number of images in the cache, with those that could not be
    /// loaded.
    pub fn image_count(&self) -> usize {
        self.state.borrow().image_cache.len()
    }

    /// `CPDF_PageImageCache::CacheOptimization`: forgets the oldest images
    /// if the cache takes more than `limit_cache_size` bytes: all but 15,
    /// and of those as many as it needs.
    pub fn cache_optimization(&self, limit_cache_size: i32) {
        let state = &mut *self.state.borrow_mut();
        let limit_cache_size = limit_cache_size as u32;
        if state.cache_size <= limit_cache_size {
            return;
        }

        let mut cache_info: Vec<(u32, usize)> = state
            .image_cache
            .iter()
            .map(|(key, entry)| (entry.time_count, *key))
            .collect();
        cache_info.sort_by_key(|(time, _)| *time);
        let count = cache_info.len();

        // Check if time value is about to roll over and reset all entries.
        if state.time_count == u32::MAX {
            for (i, (_, key)) in cache_info.iter().enumerate() {
                if let Some(entry) = state.image_cache.get_mut(key) {
                    entry.time_count = i as u32;
                }
            }
            state.time_count = count as u32;
        }

        for (i, (_, key)) in cache_info.iter().enumerate() {
            if i + 15 >= count && state.cache_size <= limit_cache_size {
                break;
            }
            // `ClearImageCacheEntry`
            if let Some(entry) = state.image_cache.remove(key) {
                state.cache_size = state.cache_size.wrapping_sub(entry.cache_size);
            }
        }
    }

    /// `CPDF_PageImageCache::StartGetCachedBitmap`, with `Continue` to the
    /// end: the image, from the cache if it is there and large enough for
    /// `max_size_required`, else loaded and put there. For the parameters
    /// see [`Dib::load_dib_base`].
    ///
    /// An image of another document is refused.
    pub fn get_cached_bitmap(
        &self,
        image: &Rc<Image>,
        form_resources: Option<&Dictionary>,
        page_resources: Option<&Dictionary>,
        group_family: Family,
        load_mask: bool,
        max_size_required: Size,
    ) -> Result<LoadedImage, DibError> {
        // A cross-document image may have come from the embedder.
        match (self.document.upgrade(), image.get_document()) {
            (Some(ours), Some(theirs)) if Rc::ptr_eq(&ours, &theirs) => {}
            _ => return Err(DibError::NoData),
        }

        let state = &mut *self.state.borrow_mut();
        let entry = state
            .image_cache
            .entry(rc_addr(&image.get_stream()))
            .or_insert_with(|| Entry::new(Rc::clone(image)));

        if let Some(loaded) = entry.valid_cached_bitmap(max_size_required) {
            state.time_count = state.time_count.wrapping_add(1);
            return Ok(loaded);
        }

        // `Entry::StartGetCachedBitmap` and `Entry::Continue`
        let mut dib = entry.image.create_new_dib();
        let result = dib.load_dib_base(
            true,
            form_resources,
            page_resources,
            group_family,
            load_mask,
            max_size_required,
        );
        entry.cached_set_max_size_required =
            max_size_required.width != 0 && max_size_required.height != 0;
        let result =
            result.and_then(|()| entry.cache(dib, state.time_count).ok_or(DibError::TooLarge));

        state.time_count = state.time_count.wrapping_add(1);
        // Also for an image that failed, whose entry may have a bitmap from
        // before.
        state.cache_size = state.cache_size.wrapping_add(entry.cache_size);
        result
    }

    /// `CPDF_PageImageCache::ResetBitmapForImage`: forgets the bitmap of an
    /// image that was changed.
    pub fn reset_bitmap_for_image(&self, image: &Image) {
        let state = &mut *self.state.borrow_mut();
        let Some(entry) = state.image_cache.get_mut(&rc_addr(&image.get_stream())) else {
            return;
        };
        state.cache_size = state.cache_size.wrapping_sub(entry.cache_size);
        entry.reset();
        state.cache_size = state.cache_size.wrapping_add(entry.cache_size);
    }
}

#[cfg(test)]
mod tests;
