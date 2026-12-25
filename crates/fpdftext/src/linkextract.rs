// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdftext/cpdf_linkextract.cpp, cpdf_linkextract.h

//! `CPDF_LinkExtract`: the web and mail addresses in the text of a page.
//!
//! This is about text that looks like an address. The links that are in the
//! file as annotations are another matter.

use fxcrt::FloatRect;
use fxcrt::extension::fxsys_is_decimal_digit;

use crate::textpage::{CharType, TextPage};
use crate::wide;

/// A character as the `wchar_t` that it is in a comparison with a greater one.
fn c(c: char) -> u32 {
    u32::from(c)
}

/// `FindWebLinkEnding`: finds the end of a web link starting from offset
/// `start` and ending at offset `end`. The purpose of this function is to
/// separate url from the surrounding context characters, we do not intend to
/// fully validate the url. `str` contains lower case characters only.
fn find_web_link_ending(str: &[u32], start: usize, mut end: usize) -> usize {
    let at = |pos: usize| str.get(pos).copied().unwrap_or(0);
    if wide::find(str, &[c('/')], start).is_some() {
        // When there is a path and query after '/', most ASCII chars are
        // allowed. We don't sanitize in this case.
        return end;
    }

    // When there is no path, it only has IP address or host name.
    // Port is optional at the end.
    if at(start) == c('[') {
        // IPv6 reference.
        // Find the end of the reference.
        if let Some(result) = wide::find(str, &[c(']')], start + 1) {
            end = result;
            // Has content inside brackets.
            if end > start + 1 && at(end + 1) == c(':') {
                let digits = str
                    .iter()
                    .skip(end + 2)
                    .take_while(|&&wc| fxsys_is_decimal_digit(wc))
                    .count();
                // At least one digit in port number.
                if digits > 0 {
                    end += 1 + digits;
                }
            }
        }
        return end;
    }

    // According to RFC1123, host name only has alphanumeric chars, hyphens,
    // and periods. Hyphen should not at the end though.
    // Non-ASCII chars are ignored during checking. (A `wchar_t` is signed.)
    while end > start && (at(end) as i32) < 0x80 {
        let wc = at(end);
        if fxsys_is_decimal_digit(wc) || (c('a')..=c('z')).contains(&wc) || wc == c('.') {
            break;
        }
        end -= 1;
    }
    end
}

/// `TrimBackwardsToChar`: removes characters from the end of `str`, delimited
/// by `start` and `end`, up to and including `char_to_find`. No-op if
/// `char_to_find` is not present. Updates `end` if characters were removed,
/// and returns whether they were.
fn trim_backwards_to_char(str: &[u32], char_to_find: char, start: usize, end: &mut usize) -> bool {
    let found = str
        .get(start..=*end)
        .and_then(|str| str.iter().rposition(|&wc| wc == c(char_to_find)));
    if let Some(pos) = found {
        // `start` is not 0, as there is a character before it.
        *end = (start + pos).saturating_sub(1);
    }
    found.is_some()
}

/// `TrimExternalBracketsFromWebLink`: finds opening brackets `()[]{}<>` and
/// quotes `"'` before the URL delimited by `start` and `end` in `str`. Matches
/// a closing bracket or quote for each opening character and, if present,
/// removes everything afterwards. Returns the new end position for the string.
fn trim_external_brackets_from_web_link(str: &[u32], start: usize, mut end: usize) -> usize {
    // What is not there now is not there later, as the end only comes nearer.
    // This saves looking for it again for each of very many brackets.
    let mut absent = Vec::new();
    for &wc in str.iter().take(start) {
        let closing = match char::from_u32(wc) {
            Some('(') => ')',
            Some('[') => ']',
            Some('{') => '}',
            Some('<') => '>',
            Some('"') => '"',
            Some('\'') => '\'',
            _ => continue,
        };
        if end < start {
            break;
        }
        if !absent.contains(&closing) && !trim_backwards_to_char(str, closing, start, &mut end) {
            absent.push(closing);
        }
    }
    end
}

/// `CPDF_LinkExtract::Range`: characters of the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextRange {
    pub start: usize,
    pub count: usize,
}

/// `CPDF_LinkExtract::Link`
#[derive(Debug, Clone)]
struct Link {
    range: TextRange,
    url: String,
    rects: Vec<FloatRect>,
}

/// `CPDF_LinkExtract`: the web and mail addresses of a page. It does not keep
/// the [`TextPage`].
#[derive(Debug, Clone)]
pub struct LinkExtract {
    link_array: Vec<Link>,
}

impl LinkExtract {
    /// `CPDF_LinkExtract(const CPDF_TextPage* pTextPage)` with
    /// `CPDF_LinkExtract::ExtractLinks`
    pub fn new(text_page: &TextPage) -> Self {
        let mut link_array = Vec::new();
        let mut add = |range: TextRange, url: &[u32]| {
            link_array.push(Link {
                range,
                url: wide::to_string(url),
                rects: text_page.get_rect_array(range.start, range.count),
            });
        };
        let page_text = text_page.page_text(0, text_page.size());
        let last_char = text_page.size().saturating_sub(1);
        let mut start = 0;
        let mut after_hyphen = false;
        let mut line_break = false;
        for (pos, char_info) in text_page.char_infos().iter().enumerate() {
            let char_type = char_info.char_type();
            let unicode = char_info.unicode();
            if char_type != CharType::Generated && unicode != c(' ') && pos != last_char {
                after_hyphen = char_type == CharType::Hyphen
                    || (char_type == CharType::Normal && unicode == c('-'));
                continue;
            }

            let mut count = pos - start;
            if pos == last_char {
                count += 1;
            } else if after_hyphen && (unicode == c('\n') || unicode == c('\r')) {
                // Handle text breaks with a hyphen to the next line.
                line_break = true;
                continue;
            }

            // Here PDFium takes indices of characters for ones of the text. It
            // finds something else if there are control characters before.
            let mut to_check = wide::substr(page_text, start, count).to_vec();
            if std::mem::take(&mut line_break) {
                to_check.retain(|&wc| wc != c('\n') && wc != c('\r'));
            }
            // Replace the generated code with the hyphen char.
            for wc in &mut to_check {
                if *wc == 0xfffe {
                    *wc = c('-');
                }
            }

            if to_check.len() > 5 {
                while let Some(&last) = to_check.last()
                    && [')', ',', '>', '.'].map(c).contains(&last)
                {
                    to_check.pop();
                    count -= 1;
                }

                // Check for potential web URLs and email addresses.
                // Ftp address, file system links, data, blob etc. are not
                // checked.
                if count > 5 {
                    if let Some((range, url)) = check_web_link(&to_check) {
                        let range = TextRange {
                            start: range.start + start,
                            count: range.count,
                        };
                        add(range, &url);
                    } else if let Some(url) = check_mail_link(&to_check) {
                        add(TextRange { start, count }, &url);
                    }
                }
            }
            start = pos + 1;
        }
        LinkExtract { link_array }
    }

    /// `CPDF_LinkExtract::CountLinks`
    pub fn count_links(&self) -> usize {
        self.link_array.len()
    }

    /// `CPDF_LinkExtract::GetURL`: the address, with the `http://` or
    /// `mailto:` that may be missing in the text.
    pub fn get_url(&self, index: usize) -> Option<&str> {
        self.link_array.get(index).map(|link| link.url.as_str())
    }

    /// `CPDF_LinkExtract::GetRects`: where the address is on the page.
    pub fn get_rects(&self, index: usize) -> &[FloatRect] {
        self.link_array
            .get(index)
            .map_or(&[], |link| link.rects.as_slice())
    }

    /// `CPDF_LinkExtract::GetTextRange`: the characters of the address.
    pub fn get_text_range(&self, index: usize) -> Option<TextRange> {
        self.link_array.get(index).map(|link| link.range)
    }
}

/// `CPDF_LinkExtract::CheckWebLink`: the web address in a piece of text and
/// where it is there.
fn check_web_link(to_check: &[u32]) -> Option<(TextRange, Vec<u32>)> {
    const HTTP_SCHEME: &str = "http";
    const WWW_ADDR_START: &str = "www.";
    let mut str = to_check.to_vec();
    wide::make_lower(&mut str);
    let str = str.as_slice();
    let last = str.len().checked_sub(1)?;
    let link = |start: usize, end: usize| {
        let count = end - start + 1;
        (
            TextRange { start, count },
            wide::substr(to_check, start, count),
        )
    };

    // First, try to find the scheme.
    if let Some(start) = wide::find(str, &wide::from_str(HTTP_SCHEME), 0) {
        // Move after "http".
        let mut off = start + HTTP_SCHEME.len();
        // At least "://<char>" follows.
        if str.len() > off + 4 {
            // "https" scheme is accepted.
            if str[off] == c('s') {
                off += 1;
            }
            if str[off..].starts_with(&wide::from_str("://")) {
                off += 3;
                let end = trim_external_brackets_from_web_link(str, start, last);
                let end = find_web_link_ending(str, off, end);
                // Non-empty host name.
                if end > off {
                    let (range, url) = link(start, end);
                    return Some((range, url.to_vec()));
                }
            }
        }
    }

    // When there is no scheme, try to find url starting with "www.".
    if let Some(start) = wide::find(str, &wide::from_str(WWW_ADDR_START), 0) {
        let off = start + WWW_ADDR_START.len();
        if str.len() > off {
            let end = trim_external_brackets_from_web_link(str, start, last);
            let end = find_web_link_ending(str, start, end);
            if end > off {
                let (range, url) = link(start, end);
                return Some((range, [&wide::from_str("http://"), url].concat()));
            }
        }
    }

    None
}

/// `CPDF_LinkExtract::CheckMailLink`: the mail address in a piece of text,
/// with `mailto:` before it.
fn check_mail_link(str: &[u32]) -> Option<Vec<u32>> {
    // Invalid when no '@' or when starts/ends with '@'.
    let at_pos = wide::find(str, &[c('@')], 0)?;
    if at_pos == 0 || at_pos == str.len() - 1 {
        return None;
    }

    // Check the local part.
    let mut str = str;
    // Used to track the position of '@' or '.'.
    let mut dot_pos = at_pos;
    for i in (1..=at_pos).rev() {
        let ch = str[i - 1];
        if ch == c('_') || ch == c('-') || wide::iswalnum(ch) {
            continue;
        }

        if ch != c('.') || i == dot_pos || i == 1 {
            if i == at_pos {
                // There is '.' or invalid char before '@'.
                return None;
            }
            // End extracting for other invalid chars, '.' at the beginning, or
            // consecutive '.'.
            let removed_len = if i == dot_pos { i + 1 } else { i };
            str = &str[removed_len..];
            break;
        }
        // Found a valid '.'.
        dot_pos = i - 1;
    }

    // Check the domain name part.
    let at_pos = wide::find(str, &[c('@')], 0)?;
    if at_pos == 0 {
        return None;
    }

    while let [rest @ .., last] = str
        && *last == c('.')
    {
        str = rest;
    }
    // At least one '.' in domain name, but not at the beginning.
    // TODO(weili): RFC5322 allows domain names to be a local name without '.'.
    // Check whether we should remove this check.
    if wide::find(str, &[c('.')], at_pos + 1)? == at_pos + 1 {
        return None;
    }

    // Validate all other chars in domain name.
    // Used to track the position of '.'.
    let mut dot_pos = 0;
    for (i, &wch) in str.iter().enumerate().skip(at_pos + 1) {
        if wch == c('-') || wide::iswalnum(wch) {
            continue;
        }

        if wch != c('.') || i == dot_pos + 1 {
            // Domain name should end before invalid char.
            let host_end = if i == dot_pos + 1 { i - 2 } else { i - 1 };
            if dot_pos > 0 && host_end - at_pos >= 3 {
                // Trim the ending invalid chars if there is at least one '.'
                // and name.
                str = &str[..=host_end];
                break;
            }
            return None;
        }
        dot_pos = i;
    }

    let scheme = wide::from_str("mailto:");
    if wide::find(str, &scheme, 0).is_some() {
        return Some(str.to_vec());
    }
    Some([&scheme, str].concat())
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fpdftext/cpdf_linkextract_unittest.cpp
    use super::*;

    #[test]
    fn check_mail_link() {
        let check = |str: &str| {
            super::check_mail_link(&wide::from_str(str)).map(|url| wide::to_string(&url))
        };
        // Check cases that fail to extract valid mail link.
        for input in [
            "",
            "peter.pan",      // '@' is required.
            "abc@server",     // Domain name needs at least one '.'.
            "abc.@gmail.com", // '.' can not immediately precede '@'.
            "abc@xyz&q.org",  // Domain name should not contain '&'.
            "abc@.xyz.org",   // Domain name should not start with '.'.
            "fan@g..com",     // Domain name should not have consecutive '.'
        ] {
            assert_eq!(check(input), None, "{input}");
        }

        // Check cases that can extract valid mail link.
        for (input, expected_output) in [
            ("peter@abc.d", "peter@abc.d"),
            ("red.teddy.b@abc.com", "red.teddy.b@abc.com"),
            ("abc_@gmail.com", "abc_@gmail.com"), // '_' is ok before '@'.
            ("dummy-hi@gmail.com", "dummy-hi@gmail.com"), // '-' is ok in user name.
            ("a..df@gmail.com", "df@gmail.com"),  // Stop at consecutive '.'.
            (".john@yahoo.com", "john@yahoo.com"), // Remove heading '.'.
            ("abc@xyz.org?/", "abc@xyz.org"),     // Trim ending invalid chars.
            ("fan{abc@xyz.org", "abc@xyz.org"),   // Trim beginning invalid chars.
            ("fan@g.com..", "fan@g.com"),         // Trim the ending periods.
            ("CAP.cap@Gmail.Com", "CAP.cap@Gmail.Com"), // Keep the original case.
        ] {
            assert_eq!(check(input), Some(format!("mailto:{expected_output}")));
        }
    }

    #[test]
    fn check_web_link() {
        let check = |str: &str| {
            super::check_web_link(&wide::from_str(str))
                .map(|(range, url)| (wide::to_string(&url), range.start, range.count))
        };
        // Check cases that fail to extract valid web link.
        // The last few are legit web addresses that we don't handle now.
        for input in [
            "",                         // Blank.
            "http",                     // No colon.
            "www.",                     // Missing domain.
            "https-and-www",            // Dash not colon.
            "http:/abc.com",            // Missing slash.
            "http://((()),",            // Only invalid chars in host name.
            "ftp://example.com",        // Ftp scheme is not supported.
            "http:example.com",         // Missing slashes.
            "http//[example.com",       // Invalid IPv6 address.
            "http//[00:00:00:00:00:00", // Invalid IPv6 address.
            "http//[]",                 // Empty IPv6 address.
            "abc.example.com",          // URL without scheme.
        ] {
            assert_eq!(check(input), None, "{input}");
        }

        // Check cases that can extract valid web link.
        #[rustfmt::skip]
        let valid_cases = [
            // standard URL.
            ("http://www.example.com", "http://www.example.com", 0, 22),
            // URL with port number.
            ("http://www.example.com:88", "http://www.example.com:88", 0, 25),
            // URL with username.
            ("http://test@www.example.com", "http://test@www.example.com", 0, 27),
            // URL with username and password.
            ("http://test:test@example.com", "http://test:test@example.com", 0, 28),
            // URL with short domain name.
            ("http://example", "http://example", 0, 14),
            // URL starts with "www.".
            ("http////www.server", "http://www.server", 8, 10),
            ("http:/www.abc.com", "http://www.abc.com", 6, 11),
            ("www.a.b.c", "http://www.a.b.c", 0, 9),
            // Secure http URL.
            ("https://a.us", "https://a.us", 0, 12),
            ("https://www.t.us", "https://www.t.us", 0, 16),
            // '-' in host is ok.
            ("www.example-test.com", "http://www.example-test.com", 0, 20),
            // Trim ending invalid chars.
            ("www.example.com,", "http://www.example.com", 0, 15),
            ("www.example.com;(", "http://www.example.com", 0, 15),
            // Trim chars before URL.
            ("test:www.abc.com", "http://www.abc.com", 5, 11),
            // Trim external brackets.
            ("(http://www.abc.com)", "http://www.abc.com", 1, 18),
            // Trim chars outside brackets as well.
            ("0(http://www.abc.com)0", "http://www.abc.com", 2, 18),
            // Links without http should also have brackets trimmed.
            ("0(www.abc.com)0", "http://www.abc.com", 2, 11),
            // Do not trim brackets that were not opened.
            ("http://www.abc.com)0", "http://www.abc.com)0", 0, 20),
            // Trim chars with multiple levels of brackets.
            ("{(<http://www.abc.com>)}", "http://www.abc.com", 3, 18),
            // Brackets opened inside the URL should not be trimmed.
            ("[http://www.abc.com/z(1)]", "http://www.abc.com/z(1)", 1, 23),
            ("(http://www.abc.com/z(1))", "http://www.abc.com/z(1)", 1, 23),
            // External quotes can also be escaped
            ("\"http://www.abc.com\"", "http://www.abc.com", 1, 18),
            // Leave ending periods.
            ("www.g.com..", "http://www.g.com..", 0, 11),

            // Web links can contain IP addresses too.
            // IPv4 address.
            ("http://192.168.0.1", "http://192.168.0.1", 0, 18),
            // IPv4 address with port.
            ("http://192.168.0.1:80", "http://192.168.0.1:80", 0, 21),
            // IPv6 reference.
            ("http://[aa::00:bb::00:cc:00]", "http://[aa::00:bb::00:cc:00]", 0, 28),
            // IPv6 reference with port.
            ("http://[aa::00:bb::00:cc:00]:12", "http://[aa::00:bb::00:cc:00]:12", 0, 31),
            // Not validate IP address.
            ("http://[aa]:12", "http://[aa]:12", 0, 14),
            // Trim for IPv6 address.
            ("http://[aa]:12abc", "http://[aa]:12", 0, 14),
            ("http://[aa]:", "http://[aa]", 0, 11),

            // Path and query parts can be anything.
            ("www.abc.com/#%%^&&*(", "http://www.abc.com/#%%^&&*(", 0, 20),
            ("www.a.com/#a=@?q=rr&r=y", "http://www.a.com/#a=@?q=rr&r=y", 0, 23),
            ("http://a.com/1/2/3/4\x05\x06", "http://a.com/1/2/3/4\x05\x06", 0, 22),
            ("http://www.example.com/foo;bar", "http://www.example.com/foo;bar", 0, 30),

            // Invalid chars inside host name are ok as we don't validate them.
            ("http://ex[am]ple", "http://ex[am]ple", 0, 16),
            ("http://:example.com", "http://:example.com", 0, 19),
            ("http://((())/path?", "http://((())/path?", 0, 18),
            ("http:////abc.server", "http:////abc.server", 0, 19),

            // Non-ASCII chars are not validated either.
            ("www.测试.net", "http://www.测试.net", 0, 10),
            ("www.测试。net。", "http://www.测试。net。", 0, 11),
            ("www.测试.net；", "http://www.测试.net；", 0, 11),
        ];
        for (input, url, start, count) in valid_cases {
            assert_eq!(check(input), Some((url.to_string(), start, count)));
        }
    }

    /// Nothing panics for any short string of the characters that matter.
    #[test]
    fn all_short_strings() {
        let parts = [
            "http", "s", "://", "www.", ".", "@", "a", "(", ")", "[", "]", ":", "1", "-",
        ];
        let mut strings = vec![String::new()];
        for _ in 0..4 {
            strings = strings
                .iter()
                .flat_map(|str| parts.iter().map(move |part| format!("{str}{part}")))
                .collect();
            for str in &strings {
                for str in [str.clone(), format!("({str}"), format!("a@{str}")] {
                    let str = wide::from_str(&str);
                    let _ = super::check_web_link(&str);
                    let _ = super::check_mail_link(&str);
                }
            }
        }
    }
}
