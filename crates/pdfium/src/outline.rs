// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Not a port: a small interface over the crates that are.

use std::collections::HashSet;
use std::rc::Rc;

use fpdfdoc::{Action, ActionType, Bookmark, BookmarkTree, Dest};
use parser::Document;

use crate::{Point, Rect};

/// A damaged outline can have no end.
const MAX_ITEMS: usize = 100_000;
const MAX_DEPTH: usize = 64;

/// Where an outline item or a link leads.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    /// A page of the document, and the place on it if one is given.
    Page {
        index: usize,
        position: Option<Point>,
    },
    /// An address, as the file has it. Ask before opening it.
    Uri(String),
}

/// An item of the outline.
#[derive(Debug, Clone, PartialEq)]
pub struct OutlineItem {
    pub title: String,
    /// 0 at the top.
    pub depth: usize,
    /// `None` if it leads nowhere, or does something else.
    pub target: Option<Target>,
}

/// A link on a page.
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    pub rect: Rect,
    /// `None` if it leads nowhere, or does something else.
    pub target: Option<Target>,
}

fn target(document: &Document, dest: Dest, action: &Action) -> Option<Target> {
    let mut dest = dest;
    if dest.get_array().is_none() && action.has_dict() {
        match action.get_type() {
            ActionType::Uri => {
                let uri = action.get_uri(document);
                return Some(Target::Uri(
                    String::from_utf8_lossy(uri.as_bytes()).into_owned(),
                ));
            }
            // Not `GoToR`, which is a page of another file.
            ActionType::GoTo => dest = action.get_dest(document),
            _ => {}
        }
    }
    dest.get_array()?;
    let index = usize::try_from(dest.get_dest_page_index(document)).ok()?;
    let position = dest.get_xyz().and_then(|xyz| {
        Some(Point {
            x: xyz.x.unwrap_or(0.0),
            y: xyz.y?,
        })
    });
    Some(Target::Page { index, position })
}

pub(crate) fn outline(document: &Document) -> Vec<OutlineItem> {
    let tree = BookmarkTree::new(document);
    let mut items = Vec::new();
    // A damaged outline can lead back to itself.
    let mut seen = HashSet::new();
    let mut pending = vec![(tree.get_first_child(&Bookmark::new(None)), 0)];
    while let Some((bookmark, depth)) = pending.pop() {
        let Some(dict) = bookmark.get_dict() else {
            continue;
        };
        if items.len() >= MAX_ITEMS || !seen.insert(Rc::as_ptr(dict)) {
            continue;
        }
        items.push(OutlineItem {
            title: bookmark.get_title(),
            depth,
            target: target(
                document,
                bookmark.get_dest(document),
                &bookmark.get_action(),
            ),
        });
        pending.push((tree.get_next_sibling(&bookmark), depth));
        if depth + 1 < MAX_DEPTH {
            pending.push((tree.get_first_child(&bookmark), depth + 1));
        }
    }
    items
}

pub(crate) fn links(page: &page::page::Page) -> Vec<Link> {
    let document = page.get_document();
    let mut links = Vec::new();
    let mut position = 0;
    while let Some(link) = fpdfdoc::Link::enumerate(page.get_dict(), &mut position) {
        links.push(Link {
            rect: link.get_rect(),
            target: target(document, link.get_dest(document), &link.get_action()),
        });
    }
    links
}
