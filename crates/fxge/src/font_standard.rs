// Copyright 2026 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fxge/cfx_standardfont.cpp, cfx_standardfont.h

//! The 14 standard fonts: their names, the other names they go by, and the
//! font files that are built in for them.

use fxcrt::ByteString;
use fxcrt::system::fxsys_stricmp;

/// `CFX_StandardFont`, with `CFX_StandardFont::Index`: one of the 14
/// standard fonts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum StandardFont {
    Courier = 0,
    CourierBold,
    CourierBoldOblique,
    CourierOblique,
    Helvetica,
    HelveticaBold,
    HelveticaBoldOblique,
    HelveticaOblique,
    Times,
    TimesBold,
    TimesBoldOblique,
    TimesOblique,
    Symbol,
    Dingbats,
}

const BASE14_FONT_NAMES: [&str; StandardFont::NUM_STANDARD_FONTS] = [
    "Courier",
    "Courier-Bold",
    "Courier-BoldOblique",
    "Courier-Oblique",
    "Helvetica",
    "Helvetica-Bold",
    "Helvetica-BoldOblique",
    "Helvetica-Oblique",
    "Times-Roman",
    "Times-Bold",
    "Times-BoldItalic",
    "Times-Italic",
    "Symbol",
    "ZapfDingbats",
];

/// `kAltFontNames`, in the order of `FXSYS_stricmp`.
const ALT_FONT_NAMES: &[(&str, StandardFont)] = &[
    ("Arial", StandardFont::Helvetica),
    ("Arial,Bold", StandardFont::HelveticaBold),
    ("Arial,BoldItalic", StandardFont::HelveticaBoldOblique),
    ("Arial,Italic", StandardFont::HelveticaOblique),
    ("Arial-Bold", StandardFont::HelveticaBold),
    ("Arial-BoldItalic", StandardFont::HelveticaBoldOblique),
    ("Arial-BoldItalicMT", StandardFont::HelveticaBoldOblique),
    ("Arial-BoldMT", StandardFont::HelveticaBold),
    ("Arial-Italic", StandardFont::HelveticaOblique),
    ("Arial-ItalicMT", StandardFont::HelveticaOblique),
    ("ArialBold", StandardFont::HelveticaBold),
    ("ArialBoldItalic", StandardFont::HelveticaBoldOblique),
    ("ArialItalic", StandardFont::HelveticaOblique),
    ("ArialMT", StandardFont::Helvetica),
    ("ArialMT,Bold", StandardFont::HelveticaBold),
    ("ArialMT,BoldItalic", StandardFont::HelveticaBoldOblique),
    ("ArialMT,Italic", StandardFont::HelveticaOblique),
    ("ArialRoundedMTBold", StandardFont::HelveticaBold),
    ("Courier", StandardFont::Courier),
    ("Courier,Bold", StandardFont::CourierBold),
    ("Courier,BoldItalic", StandardFont::CourierBoldOblique),
    ("Courier,Italic", StandardFont::CourierOblique),
    ("Courier-Bold", StandardFont::CourierBold),
    ("Courier-BoldOblique", StandardFont::CourierBoldOblique),
    ("Courier-Oblique", StandardFont::CourierOblique),
    ("CourierBold", StandardFont::CourierBold),
    ("CourierBoldItalic", StandardFont::CourierBoldOblique),
    ("CourierItalic", StandardFont::CourierOblique),
    ("CourierNew", StandardFont::Courier),
    ("CourierNew,Bold", StandardFont::CourierBold),
    ("CourierNew,BoldItalic", StandardFont::CourierBoldOblique),
    ("CourierNew,Italic", StandardFont::CourierOblique),
    ("CourierNew-Bold", StandardFont::CourierBold),
    ("CourierNew-BoldItalic", StandardFont::CourierBoldOblique),
    ("CourierNew-Italic", StandardFont::CourierOblique),
    ("CourierNewBold", StandardFont::CourierBold),
    ("CourierNewBoldItalic", StandardFont::CourierBoldOblique),
    ("CourierNewItalic", StandardFont::CourierOblique),
    (
        "CourierNewPS-BoldItalicMT",
        StandardFont::CourierBoldOblique,
    ),
    ("CourierNewPS-BoldMT", StandardFont::CourierBold),
    ("CourierNewPS-ItalicMT", StandardFont::CourierOblique),
    ("CourierNewPSMT", StandardFont::Courier),
    ("CourierStd", StandardFont::Courier),
    ("CourierStd-Bold", StandardFont::CourierBold),
    ("CourierStd-BoldOblique", StandardFont::CourierBoldOblique),
    ("CourierStd-Oblique", StandardFont::CourierOblique),
    ("Helvetica", StandardFont::Helvetica),
    ("Helvetica,Bold", StandardFont::HelveticaBold),
    ("Helvetica,BoldItalic", StandardFont::HelveticaBoldOblique),
    ("Helvetica,Italic", StandardFont::HelveticaOblique),
    ("Helvetica-Bold", StandardFont::HelveticaBold),
    ("Helvetica-BoldItalic", StandardFont::HelveticaBoldOblique),
    ("Helvetica-BoldOblique", StandardFont::HelveticaBoldOblique),
    ("Helvetica-Italic", StandardFont::HelveticaOblique),
    ("Helvetica-Oblique", StandardFont::HelveticaOblique),
    ("HelveticaBold", StandardFont::HelveticaBold),
    ("HelveticaBoldItalic", StandardFont::HelveticaBoldOblique),
    ("HelveticaItalic", StandardFont::HelveticaOblique),
    ("Symbol", StandardFont::Symbol),
    ("SymbolMT", StandardFont::Symbol),
    ("Times-Bold", StandardFont::TimesBold),
    ("Times-BoldItalic", StandardFont::TimesBoldOblique),
    ("Times-Italic", StandardFont::TimesOblique),
    ("Times-Roman", StandardFont::Times),
    ("TimesBold", StandardFont::TimesBold),
    ("TimesBoldItalic", StandardFont::TimesBoldOblique),
    ("TimesItalic", StandardFont::TimesOblique),
    ("TimesNewRoman", StandardFont::Times),
    ("TimesNewRoman,Bold", StandardFont::TimesBold),
    ("TimesNewRoman,BoldItalic", StandardFont::TimesBoldOblique),
    ("TimesNewRoman,Italic", StandardFont::TimesOblique),
    ("TimesNewRoman-Bold", StandardFont::TimesBold),
    ("TimesNewRoman-BoldItalic", StandardFont::TimesBoldOblique),
    ("TimesNewRoman-Italic", StandardFont::TimesOblique),
    ("TimesNewRomanBold", StandardFont::TimesBold),
    ("TimesNewRomanBoldItalic", StandardFont::TimesBoldOblique),
    ("TimesNewRomanItalic", StandardFont::TimesOblique),
    ("TimesNewRomanPS", StandardFont::Times),
    ("TimesNewRomanPS-Bold", StandardFont::TimesBold),
    ("TimesNewRomanPS-BoldItalic", StandardFont::TimesBoldOblique),
    (
        "TimesNewRomanPS-BoldItalicMT",
        StandardFont::TimesBoldOblique,
    ),
    ("TimesNewRomanPS-BoldMT", StandardFont::TimesBold),
    ("TimesNewRomanPS-Italic", StandardFont::TimesOblique),
    ("TimesNewRomanPS-ItalicMT", StandardFont::TimesOblique),
    ("TimesNewRomanPSMT", StandardFont::Times),
    ("TimesNewRomanPSMT,Bold", StandardFont::TimesBold),
    (
        "TimesNewRomanPSMT,BoldItalic",
        StandardFont::TimesBoldOblique,
    ),
    ("TimesNewRomanPSMT,Italic", StandardFont::TimesOblique),
    ("ZapfDingbats", StandardFont::Dingbats),
];

impl StandardFont {
    /// `kNumStandardFonts`
    pub const NUM_STANDARD_FONTS: usize = 14;

    /// Every standard font, in the order of the numbers.
    pub const ALL: [StandardFont; Self::NUM_STANDARD_FONTS] = [
        Self::Courier,
        Self::CourierBold,
        Self::CourierBoldOblique,
        Self::CourierOblique,
        Self::Helvetica,
        Self::HelveticaBold,
        Self::HelveticaBoldOblique,
        Self::HelveticaOblique,
        Self::Times,
        Self::TimesBold,
        Self::TimesBoldOblique,
        Self::TimesOblique,
        Self::Symbol,
        Self::Dingbats,
    ];

    /// `GetStandardFontIndex`: the standard font that goes by `name`, case
    /// ignored.
    pub fn get_standard_font_index(name: &[u8]) -> Option<StandardFont> {
        let found = ALT_FONT_NAMES
            .partition_point(|(alt_name, _)| fxsys_stricmp(alt_name.as_bytes(), name) < 0);
        let (alt_name, index) = ALT_FONT_NAMES.get(found)?;
        (fxsys_stricmp(alt_name.as_bytes(), name) == 0).then_some(*index)
    }

    /// `GetCanonicalFontName`
    pub fn get_canonical_font_name(self) -> ByteString {
        ByteString::from(BASE14_FONT_NAMES[self as usize])
    }

    /// `IsStandardFontName`: whether `name` is exactly one of the 14 names.
    pub fn is_standard_font_name(name: &[u8]) -> bool {
        BASE14_FONT_NAMES.iter().any(|n| n.as_bytes() == name)
    }

    /// `IsSymbolicFont`
    pub fn is_symbolic_font(self) -> bool {
        matches!(self, Self::Symbol | Self::Dingbats)
    }

    /// `IsFixedFont`
    pub fn is_fixed_font(self) -> bool {
        matches!(
            self,
            Self::Courier | Self::CourierBold | Self::CourierBoldOblique | Self::CourierOblique
        )
    }

    /// `GetFontData`: the font file built in for this font.
    pub fn get_font_data(self) -> &'static [u8] {
        fontdata::standard_font_data(self as usize).unwrap_or(&[])
    }

    /// `GetGenericSansFontData`: the built-in sans serif multiple master
    /// font.
    pub fn get_generic_sans_font_data() -> &'static [u8] {
        fontdata::generic_sans_font_data()
    }

    /// `GetGenericSerifFontData`: the built-in serif multiple master font.
    pub fn get_generic_serif_font_data() -> &'static [u8] {
        fontdata::generic_serif_font_data()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_standard_font_name() {
        for name in BASE14_FONT_NAMES {
            assert!(StandardFont::is_standard_font_name(name.as_bytes()));
        }
        assert!(!StandardFont::is_standard_font_name(b"Courie"));
        assert!(!StandardFont::is_standard_font_name(b"Courier-"));
        assert!(!StandardFont::is_standard_font_name(b"Helvetica+Bold"));
        assert!(!StandardFont::is_standard_font_name(b"YapfDingbats"));
    }

    #[test]
    fn get_standard_font_index() {
        let get = |name: &str| StandardFont::get_standard_font_index(name.as_bytes());
        // Canonical names
        assert_eq!(Some(StandardFont::Courier), get("Courier"));
        assert_eq!(Some(StandardFont::TimesBold), get("Times-Bold"));
        assert_eq!(Some(StandardFont::Dingbats), get("ZapfDingbats"));

        // Alternates (aliases)
        assert_eq!(Some(StandardFont::Helvetica), get("Arial"));
        assert_eq!(Some(StandardFont::Courier), get("CourierNew"));
        assert_eq!(Some(StandardFont::TimesBold), get("TimesNewRoman,Bold"));
        assert_eq!(Some(StandardFont::Helvetica), get("arial"));

        // Non-standard
        assert_eq!(None, get("ComicSans"));
    }

    /// The search is binary, so every name must be where it looks.
    #[test]
    fn every_alternate_name_is_found() {
        for (name, index) in ALT_FONT_NAMES {
            assert_eq!(
                Some(*index),
                StandardFont::get_standard_font_index(name.as_bytes()),
                "{name}"
            );
        }
    }

    #[test]
    fn get_canonical_font_name() {
        assert_eq!("Courier", StandardFont::Courier.get_canonical_font_name());
        assert_eq!(
            "Helvetica-Bold",
            StandardFont::HelveticaBold.get_canonical_font_name()
        );
        assert_eq!(
            "ZapfDingbats",
            StandardFont::Dingbats.get_canonical_font_name()
        );
    }

    #[test]
    fn is_symbolic_font() {
        assert!(StandardFont::Symbol.is_symbolic_font());
        assert!(StandardFont::Dingbats.is_symbolic_font());

        assert!(!StandardFont::Courier.is_symbolic_font());
        assert!(!StandardFont::Helvetica.is_symbolic_font());
        assert!(!StandardFont::Times.is_symbolic_font());
    }

    #[test]
    fn is_fixed_font() {
        assert!(StandardFont::Courier.is_fixed_font());
        assert!(StandardFont::CourierBold.is_fixed_font());
        assert!(StandardFont::CourierBoldOblique.is_fixed_font());
        assert!(StandardFont::CourierOblique.is_fixed_font());

        assert!(!StandardFont::Helvetica.is_fixed_font());
        assert!(!StandardFont::Times.is_fixed_font());
        assert!(!StandardFont::Symbol.is_fixed_font());
    }
}
