// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_docpagedata.cpp,
// cpdf_docpagedata.h

//! `CPDF_DocPageData`: what the page layer keeps for a document, so that a
//! font, a colour space, an ICC profile or a pattern that many pages use is
//! made once.
//!
//! `CreateForm`, which the glyphs of Type 3 fonts need, is in
//! [`FormFactory`]. `AddFont` and the functions
//! under it, which put a font into a file that is being edited, are left
//! out.
//!
//! In PDFium the stock fonts of all documents are in the global
//! `CPDF_FontGlobals`, and the fonts of the system in the global
//! `CFX_GEModule`. Here each document has its own stock fonts, and a handle
//! of a [`FontMgr`], which documents can share.
//!
//! The destructor of the original tells the images that are still used that
//! they are about to go (`WillBeDestroyed`), so that they do not call back.
//! That is not needed here: what refers to the document does so weakly. The
//! fonts are told, as the glyphs of a Type 3 font can hold the font.
//!
//! A document gets its page data when it is made:
//!
//! ```
//! use fpdf_page::docpagedata::DocPageData;
//! use parser::Document;
//!
//! let doc = Document::new(None, Some(DocPageData::new()));
//! let page_data = DocPageData::from_document(&doc).unwrap();
//! ```
//!
//! The maps are keyed by the address of a PDF object, as in PDFium, where
//! the keys are `RetainPtr`s that are compared as pointers. Each value
//! holds the object it was made from, so an address stays that of its
//! object for as long as it is a key.

use std::any::Any;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::{Rc, Weak};

use font::{Font, PdfFontEncoding, StockFontArray};
use fxcodec::icc::IccTransform;
use fxcrt::{ByteString, Matrix};
use fxge::FontMgr;
use fxge::font_standard::StandardFont;
use parser::{Dictionary, Document, Name, Object, PageDataIface, Stream, StreamAcc};

use crate::colorspace::{ColorSpace, Family, VisitedSet};
use crate::form::FormFactory;
use crate::iccprofile::IccProfile;
use crate::image::Image;
use crate::pattern::{Pattern, PatternType};
use crate::shadingpattern::ShadingPattern;
use crate::tilingpattern::TilingPattern;
use crate::util::{AddrSet, object_addr, rc_addr};

/// `CPDF_DocPageData::HashIccProfileKey`: the number of components, then
/// the SHA-1 of the profile, which is how PDFium orders the keys.
type HashIccProfileKey = (u32, [u8; 20]);

/// `CPDF_DocPageData`
pub struct DocPageData {
    /// `CPDF_Document::PageDataIface::GetDocument`
    document: RefCell<Weak<Document>>,

    /// The fonts for what is not embedded.
    font_mgr: Rc<FontMgr>,
    /// The fonts of `CPDF_FontGlobals` for this document.
    stock_fonts: StockFontArray,

    /// The stream of the first profile of a digest and a number of
    /// components.
    hash_icc_profile_map: RefCell<BTreeMap<HashIccProfileKey, Rc<Stream>>>,
    /// By the array of the colour space.
    color_space_map: RefCell<HashMap<usize, Rc<ColorSpace>>>,
    /// By the stream of the font file.
    font_file_map: RefCell<HashMap<usize, Rc<StreamAcc>>>,
    /// By the stream of the profile.
    icc_profile_map: RefCell<HashMap<usize, Rc<IccProfile>>>,
    /// By the dictionary or stream of the pattern or shading.
    pattern_map: RefCell<HashMap<usize, Pattern>>,
    /// By the object number of the image stream.
    image_map: RefCell<BTreeMap<u32, Rc<Image>>>,
    /// By the dictionary of the font.
    font_map: RefCell<BTreeMap<usize, Rc<Font>>>,
}

impl Drop for DocPageData {
    /// `~CPDF_DocPageData`
    fn drop(&mut self) {
        for font in self.font_map.get_mut().values() {
            font.will_be_destroyed();
        }
    }
}

impl std::fmt::Debug for DocPageData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DocPageData")
            .field("color_spaces", &self.color_space_map.borrow().len())
            .field("icc_profiles", &self.icc_profile_map.borrow().len())
            .field("patterns", &self.pattern_map.borrow().len())
            .field("images", &self.image_map.borrow().len())
            .field("font_files", &self.font_file_map.borrow().len())
            .field("fonts", &self.font_map.borrow().len())
            .finish()
    }
}

impl DocPageData {
    /// `CPDF_DocPageData()`: empty page data, for
    /// [`Document::new`](parser::Document::new). Fonts that are not in the
    /// file are replaced by the ones that are built in.
    pub fn new() -> Rc<DocPageData> {
        Self::with_font_mgr(Rc::new(FontMgr::new()))
    }

    /// Empty page data that has fonts that are not in the file replaced by
    /// those of `font_mgr`, for example the ones that are installed.
    pub fn with_font_mgr(font_mgr: Rc<FontMgr>) -> Rc<DocPageData> {
        Rc::new(DocPageData {
            document: RefCell::default(),
            font_mgr,
            stock_fonts: StockFontArray::new(),
            hash_icc_profile_map: RefCell::default(),
            color_space_map: RefCell::default(),
            font_file_map: RefCell::default(),
            icc_profile_map: RefCell::default(),
            pattern_map: RefCell::default(),
            image_map: RefCell::default(),
            font_map: RefCell::default(),
        })
    }

    /// `CPDF_DocPageData::FromDocument`: the page data of a document.
    /// `None` for a document that was made without, or with page data of
    /// another type.
    pub fn from_document(doc: &Document) -> Option<Rc<DocPageData>> {
        let page_data: Rc<dyn Any> = doc.get_page_data()?;
        page_data.downcast::<DocPageData>().ok()
    }

    /// `CPDF_Document::PageDataIface::GetDocument`: the document, while it
    /// is there.
    pub fn get_document(&self) -> Option<Rc<Document>> {
        self.document.borrow().upgrade()
    }

    /// Where the fonts for what is not embedded come from.
    pub fn font_mgr(&self) -> &Rc<FontMgr> {
        &self.font_mgr
    }

    /// `CPDF_DocPageData::GetFont`: the font of a dictionary, which is made
    /// once.
    pub fn get_font(&self, font_dict: &Rc<Dictionary>) -> Option<Rc<Font>> {
        let key = rc_addr(font_dict);
        if let Some(font) = self.font_map.borrow().get(&key) {
            return Some(Rc::clone(font));
        }

        let font = Font::create(
            Some(&self.get_document()?),
            Rc::clone(font_dict),
            &self.font_mgr,
            Some(Rc::new(FormFactory)),
        )?;
        self.font_map.borrow_mut().insert(key, Rc::clone(&font));
        Some(font)
    }

    /// `CPDF_DocPageData::GetStandardFont`: a Type 1 font with this name
    /// that is not embedded: one that the document has already, or a new
    /// one.
    fn get_standard_font(
        &self,
        font_name: &ByteString,
        encoding: Option<&PdfFontEncoding>,
    ) -> Option<Rc<Font>> {
        if font_name.is_empty() {
            return None;
        }

        for font in self.font_map.borrow().values() {
            if font.get_base_font_name() != font_name
                || font.is_embedded()
                || font.get_font_dict().key_exist("Widths")
            {
                continue;
            }
            let Some(type1_font) = font.as_type1_font() else {
                continue;
            };
            if encoding.is_none_or(|encoding| type1_font.get_encoding().is_identical(encoding)) {
                return Some(Rc::clone(font));
            }
        }

        let document = self.get_document()?;
        let dict = Dictionary::new();
        document.add_indirect_object(Rc::clone(&dict));
        dict.set_for("Type", Name::new("Font"));
        dict.set_for("Subtype", Name::new("Type1"));
        dict.set_for("BaseFont", Name::new(font_name.clone()));
        if let Some(encoding) = encoding {
            dict.set_for_option("Encoding", encoding.realize());
        }

        // Note: no FormFactoryIface OK since known Type1 font from above.
        let font = Font::create(Some(&document), Rc::clone(&dict), &self.font_mgr, None)?;
        self.font_map
            .borrow_mut()
            .insert(rc_addr(&dict), Rc::clone(&font));
        Some(font)
    }

    /// `CPDF_DocPageData::AddStandardFont`: one of the standard fonts, as a
    /// font of the document. `None` if the name is not that of one.
    pub fn add_standard_font(
        &self,
        font_name: &str,
        encoding: Option<&PdfFontEncoding>,
    ) -> Option<Rc<Font>> {
        let font_id = StandardFont::get_standard_font_index(font_name.as_bytes())?;
        self.get_standard_font(&font_id.get_canonical_font_name(), encoding)
    }

    /// `CPDF_Font::GetStockFont`: one of the standard fonts, for text whose
    /// font is missing. It does not belong to the document.
    pub fn get_stock_font(&self, font_name: &str) -> Option<Rc<Font>> {
        self.stock_fonts
            .get_stock_font(&self.font_mgr, font_name.as_bytes())
    }

    /// `CPDF_DocPageData::GetColorSpace`: loads a colorspace: the stock
    /// colour space of a name or, with `resources`, the colour space it
    /// names in their /ColorSpace dictionary; for a device colour space the
    /// /DefaultGray, /DefaultRGB or /DefaultCMYK of the resources if there
    /// is one; the colour space of an array, which is made once.
    pub fn get_color_space(
        &self,
        cs_obj: Option<&Object>,
        resources: Option<&Dictionary>,
    ) -> Option<Rc<ColorSpace>> {
        let mut visited = VisitedSet::new();
        self.get_color_space_guarded(cs_obj, resources, &mut visited)
    }

    /// `CPDF_DocPageData::GetColorSpaceGuarded`: loads a colorspace in a
    /// context that might be while loading another colorspace. `visited`
    /// is passed recursively to avoid circular calls involving
    /// [`ColorSpace::load`].
    pub fn get_color_space_guarded(
        &self,
        cs_obj: Option<&Object>,
        resources: Option<&Dictionary>,
        visited: &mut VisitedSet,
    ) -> Option<Rc<ColorSpace>> {
        let mut visited_local = AddrSet::new();
        self.get_color_space_internal(cs_obj, resources, visited, &mut visited_local)
    }

    /// `CPDF_DocPageData::GetColorSpaceInternal`: loads a colorspace in a
    /// context that might be while loading another colorspace, or even in a
    /// recursive call from this method itself. `visited` is passed
    /// recursively to avoid circular calls involving [`ColorSpace::load`]
    /// and `visited_internal` is also passed recursively to avoid circular
    /// calls with this method calling itself.
    fn get_color_space_internal(
        &self,
        cs_obj: Option<&Object>,
        resources: Option<&Dictionary>,
        visited: &mut VisitedSet,
        visited_internal: &mut AddrSet,
    ) -> Option<Rc<ColorSpace>> {
        let cs_obj = cs_obj?;

        let addr = object_addr(cs_obj);
        if visited_internal.contains(&addr) {
            return None;
        }

        // `ScopedSetInsertion`
        visited_internal.insert(addr);
        let cs = self.get_color_space_visited(cs_obj, resources, visited, visited_internal);
        visited_internal.remove(&addr);
        cs
    }

    fn get_color_space_visited(
        &self,
        cs_obj: &Object,
        resources: Option<&Dictionary>,
        visited: &mut VisitedSet,
        visited_internal: &mut AddrSet,
    ) -> Option<Rc<ColorSpace>> {
        if cs_obj.is_name() {
            let name = cs_obj.get_string();
            let cs = ColorSpace::get_stock_cs_for_name(name.as_bytes());
            if cs.is_none()
                && let Some(resources) = resources
                && let Some(list) = resources.get_dict_for("ColorSpace")
            {
                return self.get_color_space_internal(
                    list.get_direct_object_for(&name).as_ref(),
                    None,
                    visited,
                    visited_internal,
                );
            }
            let (Some(cs), Some(resources)) = (&cs, resources) else {
                return cs;
            };

            let Some(color_spaces) = resources.get_dict_for("ColorSpace") else {
                return Some(Rc::clone(cs));
            };

            let default_cs = match cs.get_family() {
                Family::DeviceRGB => color_spaces.get_direct_object_for("DefaultRGB"),
                Family::DeviceGray => color_spaces.get_direct_object_for("DefaultGray"),
                Family::DeviceCMYK => color_spaces.get_direct_object_for("DefaultCMYK"),
                _ => None,
            };
            let Some(default_cs) = default_cs else {
                return Some(Rc::clone(cs));
            };

            return self.get_color_space_internal(
                Some(&default_cs),
                None,
                visited,
                visited_internal,
            );
        }

        let array = cs_obj.as_array()?;
        if array.is_empty() {
            return None;
        }

        if array.size() == 1 {
            return self.get_color_space_internal(
                array.get_direct_object_at(0).as_ref(),
                resources,
                visited,
                visited_internal,
            );
        }

        let key = rc_addr(array);
        if let Some(cs) = self.color_space_map.borrow().get(&key) {
            return Some(Rc::clone(cs));
        }

        let cs = ColorSpace::load(self.get_document().as_deref(), Some(cs_obj), visited)?;

        self.color_space_map
            .borrow_mut()
            .insert(key, Rc::clone(&cs));
        Some(cs)
    }

    /// `CPDF_DocPageData::GetPattern`: the pattern of a dictionary or a
    /// stream, which is made once. `matrix` is the matrix of what the
    /// pattern is used in; it is that of the first use that counts. `None`
    /// for a /PatternType that is neither 1 nor 2, and for an object that
    /// is neither a dictionary nor a stream (which PDFium `CHECK`s).
    pub fn get_pattern(&self, pattern_obj: Object, matrix: &Matrix) -> Option<Pattern> {
        if !(pattern_obj.is_dictionary() || pattern_obj.is_stream()) {
            return None;
        }

        let key = object_addr(&pattern_obj);
        if let Some(pattern) = self.pattern_map.borrow().get(&key) {
            return Some(pattern.clone());
        }

        let pattern_type = pattern_obj.get_dict()?.get_integer_for("PatternType");
        let pattern = if pattern_type == PatternType::Tiling as i32 {
            Pattern::Tiling(Rc::new(TilingPattern::new(
                self.document.borrow().clone(),
                pattern_obj,
                matrix,
            )))
        } else if pattern_type == PatternType::Shading as i32 {
            Pattern::Shading(Rc::new(ShadingPattern::new(
                self.document.borrow().clone(),
                pattern_obj,
                false,
                matrix,
            )))
        } else {
            return None;
        };
        self.pattern_map.borrow_mut().insert(key, pattern.clone());
        Some(pattern)
    }

    /// `CPDF_DocPageData::GetShading`: the shading of a dictionary or a
    /// stream that is a shading itself (as the `sh` operator has it), which
    /// is made once. `None` for an object that was loaded as a tiling
    /// pattern before, and for an object that is neither a dictionary nor a
    /// stream (which PDFium `CHECK`s).
    pub fn get_shading(&self, pattern_obj: Object, matrix: &Matrix) -> Option<Rc<ShadingPattern>> {
        if !(pattern_obj.is_dictionary() || pattern_obj.is_stream()) {
            return None;
        }

        let key = object_addr(&pattern_obj);
        if let Some(pattern) = self.pattern_map.borrow().get(&key) {
            return pattern.as_shading_pattern().cloned();
        }

        let pattern = Rc::new(ShadingPattern::new(
            self.document.borrow().clone(),
            pattern_obj,
            true,
            matrix,
        ));
        self.pattern_map
            .borrow_mut()
            .insert(key, Pattern::Shading(Rc::clone(&pattern)));
        Some(pattern)
    }

    /// `CPDF_DocPageData::GetImage`: the image XObject that is the stream
    /// with this object number, which is made once. `None` for an object
    /// that is no stream (PDFium would crash).
    pub fn get_image(&self, stream_obj_num: u32) -> Option<Rc<Image>> {
        debug_assert!(stream_obj_num != 0);
        if let Some(image) = self.image_map.borrow().get(&stream_obj_num) {
            return Some(Rc::clone(image));
        }

        let image = Image::from_obj_num(&self.get_document()?, stream_obj_num)?;
        self.image_map
            .borrow_mut()
            .insert(stream_obj_num, Rc::clone(&image));
        Some(image)
    }

    /// `CPDF_DocPageData::GetIccProfile`: the profile of a stream, which is
    /// made once; a stream that has the data and the /N of one that was
    /// seen before gets the profile of that one.
    ///
    /// `None` for an /N that no profile can have. The caller should have
    /// checked it (PDFium `CHECK`s).
    pub fn get_icc_profile(&self, profile_stream: Rc<Stream>) -> Option<Rc<IccProfile>> {
        let key = rc_addr(&profile_stream);
        if let Some(profile) = self.icc_profile_map.borrow().get(&key) {
            return Some(Rc::clone(profile));
        }

        let mut accessor = StreamAcc::new(Rc::clone(&profile_stream));
        accessor.load_all_data_filtered();

        // This should not fail, as the caller should have checked this already.
        let expected_components = profile_stream.get_dict().get_integer_for("N");
        if !IccTransform::is_valid_icc_components(expected_components) {
            return None;
        }
        let expected_components = expected_components as u32;

        // Since CPDF_IccProfile can behave differently depending on
        // `expected_components`, `hash_profile_key` needs to take that into
        // consideration, in addition to the digest value.
        let hash_profile_key: HashIccProfileKey = (expected_components, accessor.compute_digest());
        if let Some(copied_stream) = self.hash_icc_profile_map.borrow().get(&hash_profile_key)
            && let Some(profile) = self.icc_profile_map.borrow().get(&rc_addr(copied_stream))
        {
            return Some(Rc::clone(profile));
        }
        let profile = Rc::new(IccProfile::new(Rc::new(accessor), expected_components));
        self.icc_profile_map
            .borrow_mut()
            .insert(key, Rc::clone(&profile));
        self.hash_icc_profile_map
            .borrow_mut()
            .insert(hash_profile_key, profile_stream);
        Some(profile)
    }
}

impl PageDataIface for DocPageData {
    /// `CPDF_DocPageData::ClearStockFont`
    fn clear_stock_font(&self) {
        self.stock_fonts.clear();
    }

    /// `CPDF_DocPageData::GetFontFileStreamAcc`: the decoded data of a
    /// font file, which is loaded once.
    fn get_font_file_stream_acc(&self, font_stream: Rc<Stream>) -> Option<Rc<StreamAcc>> {
        let key = rc_addr(&font_stream);
        if let Some(font_acc) = self.font_file_map.borrow().get(&key) {
            return Some(Rc::clone(font_acc));
        }

        let font_dict = font_stream.get_dict();
        let len1 = font_dict.get_integer_for("Length1");
        let len2 = font_dict.get_integer_for("Length2");
        let len3 = font_dict.get_integer_for("Length3");
        let mut org_size = 0_u32;
        if len1 >= 0 && len2 >= 0 && len3 >= 0 {
            // `FX_SAFE_UINT32`
            org_size = (len1 as u32)
                .checked_add(len2 as u32)
                .and_then(|size| size.checked_add(len3 as u32))
                .unwrap_or(0);
        }

        let mut font_acc = StreamAcc::new(font_stream);
        font_acc.load_all_data_filtered_with_estimated_size(org_size);
        let font_acc = Rc::new(font_acc);
        self.font_file_map
            .borrow_mut()
            .insert(key, Rc::clone(&font_acc));
        Some(font_acc)
    }

    /// `CPDF_DocPageData::MaybePurgeFontFileStreamAcc`: forgets the data of
    /// a font file when the caller's handle, which it gives up here, was
    /// the last one but that of the cache.
    fn maybe_purge_font_file_stream_acc(&self, stream_acc: Rc<StreamAcc>) {
        let Some(font_stream) = stream_acc.get_stream() else {
            return;
        };

        drop(stream_acc); // Drop moved caller's reference.
        let key = rc_addr(&font_stream);
        let mut font_file_map = self.font_file_map.borrow_mut();
        if font_file_map
            .get(&key)
            .is_some_and(|font_acc| Rc::strong_count(font_acc) == 1)
        {
            font_file_map.remove(&key);
        }
    }

    /// `CPDF_DocPageData::MaybePurgeImage`: forgets an image that nothing
    /// but the cache holds.
    fn maybe_purge_image(&self, objnum: u32) {
        debug_assert!(objnum != 0);
        let mut image_map = self.image_map.borrow_mut();
        if image_map
            .get(&objnum)
            .is_some_and(|image| Rc::strong_count(image) == 1)
        {
            image_map.remove(&objnum);
        }
    }

    /// `CPDF_Document::PageDataIface::SetDocument`
    fn set_document(&self, doc: Weak<Document>) {
        *self.document.borrow_mut() = doc;
    }
}

#[cfg(test)]
mod tests {
    use parser::Array;

    use super::*;
    use crate::iccprofile::tests::fake_srgb_profile;
    use crate::test_support::{dict, int, name, name_array, nums, stream, test_document};

    fn cal_rgb() -> Rc<Array> {
        let array = name_array(&["CalRGB"]);
        array.append(dict(vec![("WhitePoint", nums(&[0.9505, 1.0, 1.089]))]));
        array
    }

    #[test]
    fn from_document() {
        let doc = test_document();
        let page_data = DocPageData::from_document(&doc).unwrap();
        assert!(Rc::ptr_eq(&page_data.get_document().unwrap(), &doc));
        // The same page data each time.
        assert!(Rc::ptr_eq(
            &page_data,
            &DocPageData::from_document(&doc).unwrap()
        ));

        let without = Document::new(None, None);
        assert!(DocPageData::from_document(&without).is_none());
    }

    #[test]
    fn fonts() {
        let doc = test_document();
        let page_data = DocPageData::from_document(&doc).unwrap();
        let font_dict = dict(vec![
            ("Type", name("Font")),
            ("Subtype", name("Type1")),
            ("BaseFont", name("Helvetica-Bold")),
        ]);
        let font = page_data.get_font(&font_dict).unwrap();
        assert!(Rc::ptr_eq(&font, &page_data.get_font(&font_dict).unwrap()));
        assert!(Rc::ptr_eq(font.get_font_dict(), &font_dict));

        // That font is also the standard font.
        let standard = |name, encoding| page_data.add_standard_font(name, encoding).unwrap();
        assert!(Rc::ptr_eq(&font, &standard("Arial,Bold", None)));
        let encoding = PdfFontEncoding::new(font::FontEncoding::WinAnsi);
        let encoded = standard("Arial,Bold", Some(&encoding));
        assert!(!Rc::ptr_eq(&font, &encoded));
        assert_ne!(encoded.get_font_dict().get_obj_num(), 0);
        assert!(Rc::ptr_eq(
            &encoded,
            &standard("Helvetica-Bold", Some(&encoding))
        ));
        assert!(page_data.add_standard_font("None", None).is_none());

        let stock = page_data.get_stock_font("Helvetica").unwrap();
        assert!(Rc::ptr_eq(
            &stock,
            &page_data.get_stock_font("Helvetica").unwrap()
        ));
        let weak = Rc::downgrade(&stock);
        drop(stock);
        assert!(weak.upgrade().is_some());
        page_data.clear_stock_font();
        assert!(weak.upgrade().is_none());
    }

    #[test]
    fn names() {
        let doc = test_document();
        let page_data = DocPageData::from_document(&doc).unwrap();
        let stock = |family| ColorSpace::get_stock_cs(family);
        let get = |cs_name: &str, resources: Option<&Dictionary>| {
            page_data.get_color_space(Some(&name(cs_name)), resources)
        };
        assert!(Rc::ptr_eq(
            &get("DeviceRGB", None).unwrap(),
            &stock(Family::DeviceRGB)
        ));
        assert!(Rc::ptr_eq(
            &get("G", None).unwrap(),
            &stock(Family::DeviceGray)
        ));
        assert!(Rc::ptr_eq(
            &get("CMYK", None).unwrap(),
            &stock(Family::DeviceCMYK)
        ));
        assert!(Rc::ptr_eq(
            &get("Pattern", None).unwrap(),
            &stock(Family::Pattern)
        ));
        assert!(get("CS0", None).is_none());
        assert!(page_data.get_color_space(None, None).is_none());
        assert!(page_data.get_color_space(Some(&int(3)), None).is_none());

        // A name of the resources.
        let cal = cal_rgb();
        let resources = dict(vec![(
            "ColorSpace",
            dict(vec![
                ("CS0", cal.clone().into()),
                ("CS1", name("DeviceCMYK")),
            ])
            .into(),
        )]);
        let cs0 = get("CS0", Some(&resources)).unwrap();
        assert_eq!(cs0.get_family(), Family::CalRGB);
        // The colour space of an array is made once.
        assert!(Rc::ptr_eq(&cs0, &get("CS0", Some(&resources)).unwrap()));
        assert!(Rc::ptr_eq(
            &cs0,
            &page_data.get_color_space(Some(&cal.into()), None).unwrap()
        ));
        assert!(Rc::ptr_eq(
            &get("CS1", Some(&resources)).unwrap(),
            &stock(Family::DeviceCMYK)
        ));
        assert!(get("CS2", Some(&resources)).is_none());
        // Without a /ColorSpace dictionary there is nothing to look in.
        assert!(get("CS0", Some(&dict(vec![]))).is_none());
        assert!(Rc::ptr_eq(
            &get("DeviceRGB", Some(&dict(vec![]))).unwrap(),
            &stock(Family::DeviceRGB)
        ));
    }

    #[test]
    fn default_color_spaces() {
        let doc = test_document();
        let page_data = DocPageData::from_document(&doc).unwrap();
        let resources = dict(vec![(
            "ColorSpace",
            dict(vec![
                ("DefaultRGB", cal_rgb().into()),
                ("DefaultGray", name("DeviceCMYK")),
            ])
            .into(),
        )]);
        let get = |cs_name: &str| {
            page_data
                .get_color_space(Some(&name(cs_name)), Some(&resources))
                .unwrap()
        };
        assert_eq!(get("DeviceRGB").get_family(), Family::CalRGB);
        assert_eq!(get("RGB").get_family(), Family::CalRGB);
        // The default is taken as it is, without its own default.
        assert_eq!(get("DeviceGray").get_family(), Family::DeviceCMYK);
        assert_eq!(get("DeviceCMYK").get_family(), Family::DeviceCMYK);
        assert_eq!(get("Pattern").get_family(), Family::Pattern);
        // An array of one name is the name.
        let array: Object = name_array(&["DeviceRGB"]).into();
        assert_eq!(
            page_data
                .get_color_space(Some(&array), Some(&resources))
                .unwrap()
                .get_family(),
            Family::CalRGB
        );
        assert_eq!(
            page_data
                .get_color_space(Some(&array), None)
                .unwrap()
                .get_family(),
            Family::DeviceRGB
        );
    }

    #[test]
    fn recursive_names() {
        let doc = test_document();
        let page_data = DocPageData::from_document(&doc).unwrap();
        // /DefaultRGB that is an array of itself, and of a name.
        let color_spaces = dict(vec![]);
        let own = Array::new();
        own.append(own.clone());
        color_spaces.set_for("Own", own);
        let resources = dict(vec![("ColorSpace", color_spaces.into())]);
        assert!(
            page_data
                .get_color_space(Some(&name("Own")), Some(&resources))
                .is_none()
        );
        assert!(
            page_data
                .get_color_space(Some(&Array::new().into()), None)
                .is_none()
        );
    }

    #[test]
    fn images() {
        let doc = test_document();
        let page_data = DocPageData::from_document(&doc).unwrap();
        let objnum =
            doc.add_indirect_object(stream(b"\x00", vec![("Width", int(8)), ("Height", int(1))]));
        let image = page_data.get_image(objnum).unwrap();
        assert!(!image.is_inline());
        assert!(Rc::ptr_eq(&image, &page_data.get_image(objnum).unwrap()));

        // It is not purged while it is used.
        doc.maybe_purge_image(objnum);
        assert!(Rc::ptr_eq(&image, &page_data.get_image(objnum).unwrap()));
        let weak = Rc::downgrade(&image);
        drop(image);
        assert!(weak.upgrade().is_some());
        doc.maybe_purge_image(objnum);
        assert!(weak.upgrade().is_none());

        // Not a stream, or not there.
        let number = doc.add_indirect_object(Object::from(parser::Number::new_int(3)));
        assert!(page_data.get_image(number).is_none());
        assert!(page_data.get_image(number + 1).is_none());
    }

    #[test]
    fn patterns() {
        let doc = test_document();
        let page_data = DocPageData::from_document(&doc).unwrap();
        let matrix = Matrix::new(2.0, 0.0, 0.0, 2.0, 10.0, 20.0);

        let tiling_obj: Object = stream(
            b"0 0 1 1 re f",
            vec![
                ("PatternType", int(1)),
                ("PaintType", int(1)),
                ("XStep", nums(&[]) /* not a number: 0 */),
                ("YStep", crate::test_support::num(-4.0)),
                ("BBox", nums(&[0.0, 0.0, 3.0, 5.0])),
                ("Matrix", nums(&[1.0, 0.0, 0.0, 1.0, 5.0, 5.0])),
            ],
        )
        .into();
        let pattern = page_data.get_pattern(tiling_obj.clone(), &matrix).unwrap();
        let tiling = pattern.as_tiling_pattern().unwrap();
        assert!(pattern.as_shading_pattern().is_none());
        assert!(tiling.colored());
        // The matrix of the pattern, then that of the parent.
        assert_eq!(
            *pattern.pattern_to_form(),
            Matrix::new(2.0, 0.0, 0.0, 2.0, 20.0, 30.0)
        );
        assert_eq!(*tiling.base().parent_matrix(), matrix);
        assert!(tiling.base().pattern_obj().ptr_eq(&tiling_obj));
        assert!(Rc::ptr_eq(&tiling.base().document().unwrap(), &doc));
        // Nothing is loaded yet.
        assert_eq!(tiling.y_step(), 0.0);
        assert!(tiling.load_parameters().is_some());
        assert_eq!(tiling.x_step(), 0.0);
        assert_eq!(tiling.y_step(), 4.0);
        assert_eq!(tiling.bbox().right, 3.0);
        assert_eq!(tiling.bbox().top, 5.0);

        // The same pattern again, whatever the matrix.
        let again = page_data
            .get_pattern(tiling_obj.clone(), &Matrix::IDENTITY)
            .unwrap();
        assert!(again.ptr_eq(&pattern));
        // It is not a shading.
        assert!(page_data.get_shading(tiling_obj, &matrix).is_none());

        // A tiling pattern that is a dictionary has no content.
        let no_stream = page_data
            .get_pattern(dict(vec![("PatternType", int(1))]).into(), &matrix)
            .unwrap();
        let no_stream = no_stream.as_tiling_pattern().unwrap();
        assert!(!no_stream.colored());
        assert!(no_stream.load_parameters().is_none());

        assert!(
            page_data
                .get_pattern(dict(vec![("PatternType", int(3))]).into(), &matrix)
                .is_none()
        );
        assert!(page_data.get_pattern(int(1), &matrix).is_none());
        assert!(page_data.get_shading(int(1), &matrix).is_none());
    }

    #[test]
    fn icc_profiles_are_shared() {
        let doc = test_document();
        let page_data = DocPageData::from_document(&doc).unwrap();
        let profile_stream = |n: i32| stream(&fake_srgb_profile(), vec![("N", int(n))]);

        let first = profile_stream(3);
        let profile = page_data.get_icc_profile(first.clone()).unwrap();
        assert!(profile.is_srgb());
        assert!(Rc::ptr_eq(
            &profile,
            &page_data.get_icc_profile(first).unwrap()
        ));
        // Another stream of the same data and /N: the same profile.
        let second = page_data.get_icc_profile(profile_stream(3)).unwrap();
        assert!(Rc::ptr_eq(&profile, &second));
        // The same data and another /N: another profile.
        let third = page_data.get_icc_profile(profile_stream(4)).unwrap();
        assert!(!Rc::ptr_eq(&profile, &third));
        assert!(!third.is_srgb());
        // An /N that no profile has.
        assert!(page_data.get_icc_profile(profile_stream(2)).is_none());
    }

    #[test]
    fn font_file_streams() {
        let doc = test_document();
        let font_stream = stream(b"font data", vec![("Length1", int(9))]);
        let acc = doc.get_font_file_stream_acc(font_stream.clone()).unwrap();
        assert_eq!(acc.get_span(), b"font data");
        let again = doc.get_font_file_stream_acc(font_stream.clone()).unwrap();
        assert!(Rc::ptr_eq(&acc, &again));

        // Still used by `again`: kept.
        doc.maybe_purge_font_file_stream_acc(acc);
        let third = doc.get_font_file_stream_acc(font_stream.clone()).unwrap();
        assert!(Rc::ptr_eq(&again, &third));
        drop(third);
        // The last handle but the cache's: purged, and loaded anew.
        let weak = Rc::downgrade(&again);
        doc.maybe_purge_font_file_stream_acc(again);
        assert!(weak.upgrade().is_none());
        assert!(doc.get_font_file_stream_acc(font_stream).is_some());
    }
}
