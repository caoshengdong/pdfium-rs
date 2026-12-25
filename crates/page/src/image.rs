// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_image.cpp, cpdf_image.h

//! `CPDF_Image`: an image XObject or an inline image: what its dictionary
//! says, and the way to its pixels.
//!
//! # What differs from the original
//!
//! * `StartLoadDIBBase`, `Continue`, `DetachBitmap`, `DetachMask` and
//!   `GetMatteColor` are one call, [`Image::load_with_mask`], which returns
//!   what the original keeps in the image until it is detached.
//! * Left out is what makes and changes images: `SetImage`, `SetJpegImage`,
//!   `SetJpegImageInline`, `ConvertStreamToIndirectObject`, and `ResetCache`,
//!   which is only called after a change
//!   ([`PageImageCache::reset_bitmap_for_image`] is what it does).
//! * `WillBeDestroyed` is left out, see
//!   [`docpagedata`](crate::docpagedata).
//!
//! [`PageImageCache::reset_bitmap_for_image`]:
//!     crate::pageimagecache::PageImageCache::reset_bitmap_for_image

use std::rc::{Rc, Weak};

use fxcrt::Size;
use fxge::dib::DibSource;
use parser::{Dictionary, Document, Stream};

use crate::colorspace::Family;
use crate::dib::{Dib, DibError};

/// `CPDF_Image::IsValidJpegComponent`
pub fn is_valid_jpeg_component(comps: i32) -> bool {
    comps == 1 || comps == 3 || comps == 4
}

/// `CPDF_Image::IsValidJpegBitsPerComponent`
pub fn is_valid_jpeg_bits_per_component(bpc: i32) -> bool {
    matches!(bpc, 1 | 2 | 4 | 8 | 16)
}

/// An image that was loaded with its mask: what `DetachBitmap`,
/// `DetachMask` and `GetMatteColor` of `CPDF_Image` and
/// `DetachCurBitmap`, `DetachCurMask` and `GetCurMatteColor` of
/// `CPDF_PageImageCache` give.
#[derive(Clone)]
pub struct LoadedImage {
    /// The image.
    pub bitmap: DibSource,
    /// The /SMask or the stream that is the /Mask: a bitmap of its own
    /// size. It can be of any format, as the /Mask is not always an image
    /// mask.
    pub mask: Option<DibSource>,
    /// The /Matte of the /SMask as ARGB with an alpha of 0, or `0xFFFFFFFF`.
    pub matte_color: u32,
}

impl std::fmt::Debug for LoadedImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let size = |dib: &DibSource| (dib.width(), dib.height(), dib.format());
        f.debug_struct("LoadedImage")
            .field("bitmap", &size(&self.bitmap))
            .field("mask", &self.mask.as_ref().map(size))
            .field("matte_color", &self.matte_color)
            .finish()
    }
}

/// `CPDF_Image`
#[derive(Debug)]
pub struct Image {
    height: i32,
    width: i32,
    is_inline: bool,
    is_mask: bool,
    interpolate: bool,
    document: Weak<Document>,
    stream: Rc<Stream>,
    oc: Option<Rc<Dictionary>>,
}

impl Image {
    /// `CPDF_Image(CPDF_Document* doc, RetainPtr<CPDF_Stream> pStream)`: the
    /// image of a stream that is not an object of the document: an inline
    /// image.
    pub fn from_stream(doc: &Rc<Document>, stream: Rc<Stream>) -> Rc<Image> {
        Rc::new(Self::new(doc, stream, true))
    }

    /// `CPDF_Image(CPDF_Document* doc, uint32_t dwStreamObjNum)`: the image
    /// that is an object of the document; `None` if the object is no stream.
    /// [`DocPageData::get_image`](crate::docpagedata::DocPageData::get_image)
    /// makes it once.
    pub fn from_obj_num(doc: &Rc<Document>, stream_obj_num: u32) -> Option<Rc<Image>> {
        let stream = doc
            .get_or_parse_indirect_object(stream_obj_num)?
            .as_stream()
            .cloned()?;
        Some(Rc::new(Self::new(doc, stream, false)))
    }

    /// `CPDF_Image::FinishInitialization`
    fn new(doc: &Rc<Document>, stream: Rc<Stream>, is_inline: bool) -> Image {
        let dict = stream.get_dict();
        Image {
            height: dict.get_integer_for("Height"),
            width: dict.get_integer_for("Width"),
            is_inline,
            is_mask: !dict.key_exist("ColorSpace") || dict.get_boolean_for("ImageMask", false),
            interpolate: dict.get_integer_for("Interpolate") != 0,
            document: Rc::downgrade(doc),
            stream,
            oc: dict.get_dict_for("OC"),
        }
    }

    /// `CPDF_Image::GetDict`
    pub fn get_dict(&self) -> Rc<Dictionary> {
        self.stream.get_dict()
    }

    /// `CPDF_Image::GetStream`
    pub fn get_stream(&self) -> Rc<Stream> {
        Rc::clone(&self.stream)
    }

    /// `CPDF_Image::GetOC`: the optional content group or membership
    /// dictionary that says whether the image is shown.
    pub fn get_oc(&self) -> Option<Rc<Dictionary>> {
        self.oc.clone()
    }

    /// `CPDF_Image::GetDocument`: the document, while it is there.
    pub fn get_document(&self) -> Option<Rc<Document>> {
        self.document.upgrade()
    }

    /// `CPDF_Image::GetPixelHeight`: the /Height of the dictionary, which
    /// need not be that of the bitmap.
    pub fn get_pixel_height(&self) -> i32 {
        self.height
    }

    /// `CPDF_Image::GetPixelWidth`: the /Width of the dictionary.
    pub fn get_pixel_width(&self) -> i32 {
        self.width
    }

    /// `CPDF_Image::IsInline`
    pub fn is_inline(&self) -> bool {
        self.is_inline
    }

    /// `CPDF_Image::IsMask`: whether the image is a stencil. PDFium takes
    /// any image without a /ColorSpace for one, also a JPEG 2000 image.
    pub fn is_mask(&self) -> bool {
        self.is_mask
    }

    /// `CPDF_Image::IsInterpol`
    pub fn is_interpol(&self) -> bool {
        self.interpolate
    }

    /// `CPDF_Image::CreateNewDIB`: the bitmap of the image, not loaded yet.
    pub fn create_new_dib(&self) -> Dib {
        Dib::new(self.document.clone(), self.get_stream())
    }

    /// `CPDF_Image::LoadDIBBase`: the image alone at its full size, without
    /// its mask. A colour space that has to be looked up in the resources of
    /// a page is not found.
    pub fn load_dib_base(&self) -> Result<Rc<Dib>, DibError> {
        let mut source = self.create_new_dib();
        source.load()?;
        Ok(Rc::new(source))
    }

    /// `CPDF_Image::StartLoadDIBBase` with `Continue` to the end: the image
    /// and its mask. The lines are decoded when they are asked for. For the
    /// parameters see [`Dib::load_dib_base`].
    pub fn load_with_mask(
        &self,
        form_resources: Option<&Dictionary>,
        page_resources: Option<&Dictionary>,
        group_family: Family,
        load_mask: bool,
        max_size_required: Size,
    ) -> Result<LoadedImage, DibError> {
        let mut source = self.create_new_dib();
        source.load_dib_base(
            true,
            form_resources,
            page_resources,
            group_family,
            load_mask,
            max_size_required,
        )?;
        let mask = source.detach_mask();
        Ok(LoadedImage {
            matte_color: source.get_matte_color(),
            mask: mask.map(|mask| Rc::new(mask) as DibSource),
            bitmap: Rc::new(source),
        })
    }
}

#[cfg(test)]
mod tests {
    // PDFium has no unit test for this file.

    use fxge::dib::{DIBBase, DibFormat};
    use parser::{Boolean, Object};

    use super::*;
    use crate::test_support::{dict, int, name, nums, stream, stream_ref, test_document};

    #[test]
    fn dictionary() {
        let doc = test_document();
        let image = Image::from_stream(
            &doc,
            stream(
                b"abc",
                vec![
                    ("Width", int(3)),
                    ("Height", int(1)),
                    ("BitsPerComponent", int(8)),
                    ("ColorSpace", name("DeviceGray")),
                    ("Interpolate", Boolean::new(true).into()),
                    ("OC", dict(vec![("Type", name("OCG"))]).into()),
                ],
            ),
        );
        assert_eq!((image.get_pixel_width(), image.get_pixel_height()), (3, 1));
        assert!(image.is_inline() && !image.is_mask() && image.is_interpol());
        assert_eq!(image.get_oc().unwrap().get_name_for("Type"), "OCG");
        assert!(Rc::ptr_eq(&image.get_document().unwrap(), &doc));

        let dib = image.load_dib_base().unwrap();
        assert_eq!(dib.format(), DibFormat::Rgb8bpp);
        assert_eq!(&dib.get_scanline(0)[..], b"abc");
    }

    #[test]
    fn masks() {
        let doc = test_document();
        let image =
            |entries: Vec<(&str, Object)>| Image::from_stream(&doc, stream(b"\x0f", entries));
        assert!(image(vec![]).is_mask());
        assert!(!image(vec![("ColorSpace", name("DeviceGray"))]).is_mask());
        assert!(
            image(vec![
                ("ColorSpace", name("DeviceGray")),
                ("ImageMask", Boolean::new(true).into())
            ])
            .is_mask()
        );
    }

    #[test]
    fn with_mask_and_matte() {
        let doc = test_document();
        let smask = stream_ref(
            &doc,
            &[1, 2, 3, 4],
            vec![
                ("Width", int(2)),
                ("Height", int(2)),
                ("BitsPerComponent", int(8)),
                ("ColorSpace", name("DeviceGray")),
                ("Matte", nums(&[1.0, 0.5, 0.0])),
            ],
        );
        let image = Image::from_stream(
            &doc,
            stream(
                &[10, 20, 30],
                vec![
                    ("Width", int(1)),
                    ("Height", int(1)),
                    ("BitsPerComponent", int(8)),
                    ("ColorSpace", name("DeviceRGB")),
                    ("SMask", smask),
                ],
            ),
        );
        let loaded = image
            .load_with_mask(None, None, Family::Unknown, false, Size::new(0, 0))
            .unwrap();
        assert_eq!(&loaded.bitmap.get_scanline(0)[..], [30, 20, 10]);
        assert_eq!(loaded.matte_color, 0x00ff8000);
        let mask = loaded.mask.unwrap();
        assert_eq!((mask.width(), mask.height()), (2, 2));
        assert_eq!(&mask.get_scanline(1)[..], [3, 4]);
    }
}
