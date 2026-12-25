// Copyright 2019 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Not a port: the character map that FreeType makes up from the glyph names
// of a font that has no Unicode character map of its own (every Type 1 and
// bare CFF font). PDFium looks characters up in it through
// `CFX_Face::GetCharIndex` after selecting the Unicode encoding.

//! Unicode character maps made from glyph names.

/// What a glyph name stands for: the Adobe Glyph List, `uniXXXX` and
/// `uXXXXXX` names. A name with a suffix, like `a.swash`, gives the value of
/// the part before the dot with [`VARIANT_BIT`] set; an unknown name gives
/// zero. PDFium's function is `FXFT_unicode_from_adobe_name`, which the
/// `fontdata` crate ports.
pub type UnicodeFromName = fn(&[u8]) -> u32;

/// The bit that marks the Unicode value of a glyph variant.
pub const VARIANT_BIT: u32 = 0x8000_0000;

fn base_glyph(code: u32) -> u32 {
    code & !VARIANT_BIT
}

/// Glyphs that stand for a second character as well, when no glyph of the
/// font has that character itself.
const EXTRA_GLYPHS: [(&[u8], u32); 10] = [
    (b"Delta", 0x0394),
    (b"Omega", 0x03A9),
    (b"fraction", 0x2215),
    (b"hyphen", 0x00AD),
    (b"macron", 0x02C9),
    (b"mu", 0x03BC),
    (b"periodcentered", 0x2219),
    (b"space", 0x00A0),
    (b"Tcommaaccent", 0x021A),
    (b"tcommaaccent", 0x021B),
];

/// A character map from Unicode to glyphs, sorted by character.
#[derive(Clone, Debug, Default)]
pub(crate) struct UnicodeMap {
    /// Unicode value (with the variant bit, if any) and glyph.
    maps: Vec<(u32, u32)>,
}

impl UnicodeMap {
    /// Builds the map from the names of `num_glyphs` glyphs. `None` when no
    /// glyph has a name that stands for a character: such a font gets no
    /// Unicode character map.
    pub(crate) fn new(
        num_glyphs: u32,
        mut glyph_name: impl FnMut(u32) -> Option<Vec<u8>>,
        unicode_from_name: UnicodeFromName,
    ) -> Option<UnicodeMap> {
        let mut maps: Vec<(u32, u32)> = Vec::new();
        // 0: the glyph is not in the font; 1: it is, and its second
        // character is free; 2: a glyph has that character.
        let mut states = [0u8; EXTRA_GLYPHS.len()];
        let mut extra_glyphs = [0u32; EXTRA_GLYPHS.len()];

        for n in 0..num_glyphs {
            let Some(name) = glyph_name(n) else {
                continue;
            };
            // Names are C strings to FreeType.
            let name = name.split(|&b| b == 0).next().unwrap_or(&[]);
            if name.is_empty() {
                continue;
            }
            if let Some(i) = EXTRA_GLYPHS.iter().position(|(extra, _)| *extra == name)
                && states[i] == 0
            {
                states[i] = 1;
                extra_glyphs[i] = n;
            }
            let uni_char = unicode_from_name(name);
            if base_glyph(uni_char) != 0 {
                if let Some(i) = EXTRA_GLYPHS.iter().position(|&(_, extra)| extra == uni_char) {
                    states[i] = 2;
                }
                maps.push((uni_char, n));
            }
        }
        for (i, &(_, unicode)) in EXTRA_GLYPHS.iter().enumerate() {
            if states[i] == 1 {
                maps.push((unicode, extra_glyphs[i]));
            }
        }
        if maps.is_empty() {
            return None;
        }
        // Base glyphs before their variants. Two glyphs with one value keep
        // the order of the font here; FreeType leaves their order to
        // `qsort`.
        maps.sort_by(|a, b| base_glyph(a.0).cmp(&base_glyph(b.0)).then(a.0.cmp(&b.0)));
        Some(UnicodeMap { maps })
    }

    /// The glyph of a character, 0 if it has none. A variant glyph is given
    /// only when there is no base glyph.
    pub(crate) fn char_index(&self, unicode: u32) -> u32 {
        self.search(unicode).0.unwrap_or(0)
    }

    /// The search of FreeType: a bisection that first guesses that the
    /// characters around the middle are consecutive. Gives the glyph, and
    /// where the bisection ended.
    fn search(&self, unicode: u32) -> (Option<u32>, usize) {
        let mut result = None;
        let mut min = 0usize;
        let mut max = self.maps.len();
        let mut mid = min + ((max - min) >> 1);
        while min < max {
            let (code, glyph) = self.maps[mid];
            if code == unicode {
                return (Some(glyph), min);
            }
            let base = base_glyph(code);
            if base == unicode {
                // Remember the match, but go on looking for the base glyph.
                result = Some(glyph);
            }
            if base < unicode {
                min = mid + 1;
            } else {
                max = mid;
            }
            // A reasonable prediction in a continuous block.
            let guess = (mid as i64) + i64::from(unicode) - i64::from(base);
            mid = if guess >= max as i64 || guess < min as i64 { min + ((max - min) >> 1) } else { guess as usize };
        }
        (result, min)
    }

    /// The next character after `unicode` that has a glyph, with its glyph;
    /// `(0, 0)` at the end.
    pub(crate) fn char_next(&self, unicode: u32) -> (u32, u32) {
        let char_code = unicode.wrapping_add(1);
        let (result, min) = self.search(char_code);
        if let Some(glyph) = result {
            return (char_code, glyph);
        }
        // Not found: is there a character just above it?
        match self.maps.get(min) {
            Some(&(code, glyph)) => (base_glyph(code), glyph),
            None => (0, 0),
        }
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.maps.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_agl(name: &[u8]) -> u32 {
        let (stem, variant) = match name.iter().position(|&b| b == b'.') {
            Some(dot) if dot > 0 => (&name[..dot], VARIANT_BIT),
            _ => (name, 0),
        };
        let value = match stem {
            b"space" => 0x20,
            b"A" => 0x41,
            b"B" => 0x42,
            b"C" => 0x43,
            b"E" => 0x45,
            b"hyphen" => 0x2D,
            b"mu" => 0xB5,
            b"uni03BC" => 0x3BC,
            _ => 0,
        };
        if value == 0 { 0 } else { value | variant }
    }

    fn map_of(names: &[&str]) -> Option<UnicodeMap> {
        UnicodeMap::new(names.len() as u32, |i| names.get(i as usize).map(|n| n.as_bytes().to_vec()), fake_agl)
    }

    #[test]
    fn lookup_and_enumeration() {
        let map = map_of(&[".notdef", "space", "A", "B", "C.alt", "E", "E.alt", "hyphen"]).unwrap();
        assert_eq!(map.char_index(0x41), 2);
        assert_eq!(map.char_index(0x43), 4, "a variant stands in when there is no base glyph");
        assert_eq!(map.char_index(0x45), 5, "the base glyph wins over its variant");
        assert_eq!(map.char_index(0x44), 0);
        // The extra characters of `space' and `hyphen'.
        assert_eq!(map.char_index(0xA0), 1);
        assert_eq!(map.char_index(0xAD), 7);

        let mut seen = Vec::new();
        let mut code = 0;
        loop {
            let (next, glyph) = map.char_next(code);
            if glyph == 0 {
                break;
            }
            seen.push((next, glyph));
            code = next;
        }
        assert_eq!(seen, vec![(0x20, 1), (0x2D, 7), (0x41, 2), (0x42, 3), (0x43, 4), (0x45, 5), (0xA0, 1), (0xAD, 7)]);
        // Wrapping at the end of the code space.
        assert_eq!(map.char_next(u32::MAX), (0x20, 1));
    }

    #[test]
    fn extra_characters_only_when_free() {
        // `uni03BC' takes the second character of `mu'.
        let map = map_of(&[".notdef", "mu", "uni03BC"]).unwrap();
        assert_eq!(map.len(), 2);
        assert_eq!(map.char_index(0xB5), 1);
        assert_eq!(map.char_index(0x3BC), 2);
        let map = map_of(&[".notdef", "mu"]).unwrap();
        assert_eq!(map.char_index(0x3BC), 1);
    }

    #[test]
    fn no_names_no_map() {
        assert!(map_of(&[".notdef", "g1", "g2"]).is_none());
        assert!(map_of(&[]).is_none());
    }
}
