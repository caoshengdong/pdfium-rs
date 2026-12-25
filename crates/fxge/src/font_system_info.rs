// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxge/systemfontinfo_iface.h

//! Where the font mapper gets fonts that are not built in.

use fxcrt::ByteString;
use fxcrt::codepage::Charset;

use crate::font_mapper::FontMapper;
use crate::font_util::make_tag;

/// `void* hFont`: a font of a [`SystemFontInfo`], which gives the number its
/// meaning.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FontHandle(pub usize);

/// `SystemFontInfoIface::kTableNAME`
pub const TABLE_NAME: u32 = make_tag(b"name");
/// `SystemFontInfoIface::kTableTTCF`
pub const TABLE_TTCF: u32 = make_tag(b"ttcf");
/// `SystemFontInfoIface::kTableNone`
pub const TABLE_NONE: u32 = 0;

/// `SystemFontInfoIface`: the fonts of the computer, or of the embedder.
///
/// The methods take `&self`, since the font mapper calls some of them while
/// it is itself called by [`SystemFontInfo::enum_font_list`].
pub trait SystemFontInfo {
    /// `EnumFontList`: calls [`FontMapper::add_installed_font`] for every
    /// font.
    fn enum_font_list(&self, mapper: &mut FontMapper);

    /// `MapFont`: the font to use for a font named `face` that is not
    /// necessarily installed.
    fn map_font(
        &self,
        mapper: &FontMapper,
        weight: i32,
        is_italic: bool,
        charset: Charset,
        pitch_family: u32,
        face: &ByteString,
    ) -> Option<FontHandle>;

    /// `GetFont`: the installed font named `face`.
    fn get_font(&self, face: &ByteString) -> Option<FontHandle>;

    /// `GetFontData`: copies a table of the font file, or with
    /// [`TABLE_NONE`] or [`TABLE_TTCF`] all of a file with one or several
    /// faces, to `buffer` if it is large enough. Returns the size of the
    /// table, and 0 if there is none or if it cannot be read.
    fn get_font_data(&self, font: FontHandle, table: u32, buffer: &mut [u8]) -> usize;

    /// `GetFaceName`
    fn get_face_name(&self, font: FontHandle) -> Option<ByteString>;

    /// `GetFontCharset`
    fn get_font_charset(&self, font: FontHandle) -> Option<Charset>;

    /// `DeleteFont`: the mapper is done with a font it got from
    /// [`SystemFontInfo::map_font`] or [`SystemFontInfo::get_font`].
    fn delete_font(&self, font: FontHandle);
}
