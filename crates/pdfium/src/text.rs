// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Not a port: a small interface over the crates that are.

use fpdftext::{FindOptions, TextPage};
use fxcrt::SizeF;

use crate::{Point, Rect};

/// The text of a page. Its characters are counted as PDFium counts them, so
/// an index is not one into the [`String`] of [`Text::all`].
pub struct Text {
    pub(crate) inner: TextPage,
}

/// A place where the text of a search is.
#[derive(Debug, Clone, PartialEq)]
pub struct Match {
    /// The index of its first character.
    pub start: usize,
    /// The number of its characters.
    pub count: usize,
    /// Where it is on the page: one for each line, as a rule.
    pub rects: Vec<Rect>,
}

/// A web or mail address in the text.
#[derive(Debug, Clone, PartialEq)]
pub struct WebLink {
    pub url: String,
    pub rects: Vec<Rect>,
}

impl Text {
    /// The text page of the text crate.
    pub fn inner(&self) -> &TextPage {
        &self.inner
    }

    /// All of the text, in reading order.
    pub fn all(&self) -> String {
        self.inner.get_all_page_text()
    }

    /// The number of characters.
    pub fn char_count(&self) -> usize {
        self.inner.count_chars()
    }

    /// The text of some characters.
    pub fn range(&self, start: usize, count: usize) -> String {
        String::from_utf16_lossy(&self.inner.get_text(start, count))
    }

    /// Where some characters are: a rectangle for each run on a line.
    pub fn rects(&self, start: usize, count: usize) -> Vec<Rect> {
        self.inner.get_rect_array(start, count)
    }

    /// The character at a point, or no further from it than `tolerance`.
    pub fn char_at(&self, point: Point, tolerance: f32) -> Option<usize> {
        self.inner
            .get_index_at_pos(point.into(), SizeF::new(tolerance, tolerance))
    }

    /// All places where `query` is.
    pub fn search(&self, query: &str, options: FindOptions) -> Vec<Match> {
        let mut found = Vec::new();
        if query.is_empty() {
            return found;
        }
        let mut find = self.inner.find_start(query, options, Some(0));
        while find.find_next() {
            let (Ok(start), Ok(count)) = (
                usize::try_from(find.get_cur_order()),
                usize::try_from(find.get_matched_count()),
            ) else {
                break;
            };
            found.push(Match {
                start,
                count,
                rects: self.rects(start, count),
            });
        }
        found
    }

    /// The web and mail addresses that are written in the text, whether they
    /// are links in the file or not.
    pub fn web_links(&self) -> Vec<WebLink> {
        let links = self.inner.load_web_links();
        (0..links.count_links())
            .filter_map(|i| {
                Some(WebLink {
                    url: links.get_url(i)?.to_owned(),
                    rects: links.get_rects(i).to_vec(),
                })
            })
            .collect()
    }
}
