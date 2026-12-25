// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! Opens every PDF file of a directory and compares what this crate says
//! about its page labels, its outline and its links with what the real
//! PDFium said.
//!
//! ```text
//! cargo run --offline -p pdfium-rs-fpdfdoc --example corpus -- <corpus dir> <reference dir> [seconds per file]
//! ```
//!
//! The reference directory has, for each `<name>` in the corpus directory, a
//! file `<name>.json` that the program `ref.cpp` wrote with the real PDFium:
//! `{"error":N}` for a file that PDFium did not open, else an object with,
//! among others,
//!
//! * `"labels"`: `FPDF_GetPageLabel` of the first 2000 pages,
//! * `"outline"`: the outline in depth-first order, at most 5000 items and
//!   32 levels, each with `"depth"`, `"title"` and its target,
//! * `"text"`: for each of the first 3 pages an object with `"links"`: the
//!   link annotations as `FPDFLink_Enumerate` gives them, at most 500, each
//!   with `"rect"` and its target.
//!
//! A target is `"page"` (the page index of the destination, -1 without
//! one), `"uri"` (of a URI action) or `"action"` (the `PDFACTION_*` number
//! of another action).
//!
//! What is compared is made here by the steps that fpdfsdk/fpdf_doc.cpp
//! takes on top of core/fpdfdoc, in the order in which `ref.cpp` calls
//! them. Every difference is printed, then a summary. A file that panics,
//! or takes longer than the time limit, counts as a difference. A file
//! without a reference, or one that PDFium did not open, is still read, to
//! see that it does neither. The exit status is 1 if there is any
//! difference.
//!
//! After the comparison, what the reference has no answers for is gone
//! through as well, for the same reason: the annotations of the first 50
//! pages with their appearance streams and popups, the link at the centre
//! of each, the name trees, optional content, the metadata, the viewer
//! preferences and the actions. Of that only counts are printed.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use fpdfdoc::{
    AAction, AActionType, Action, ActionType, Annot, AnnotList, AppearanceMode, Bookmark,
    BookmarkTree, Dest, FileSpec, Link, LinkList, Metadata, NameTree, NumberTree, OcContext,
    PageLabel, UsageType, ViewerPreferences, get_annot_ap, get_annot_ap_no_fallback,
};
use fxcrt::PointF;
use fxcrt::stream::FileAccessStream;
use parser::{Dictionary, Document, Name, get_page_attr, to_name};

/// Files that the reference opened and the parser rightly does not: the
/// reference is of an older PDFium.
const REFUSED_BY_THE_PARSER: &[&str] = &["bug_585348292.pdf"];

/// What `ref.cpp` stops at.
const MAX_LABEL_PAGES: i32 = 2000;
const MAX_OUTLINE_ITEMS: usize = 5000;
const MAX_OUTLINE_DEPTH: i32 = 32;
const MAX_LINK_PAGES: i32 = 3;
const MAX_LINKS: usize = 500;

/// Where a bookmark or a link leads, as `dest()` of `ref.cpp` writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Target {
    Page(String),
    /// The URI, escaped as in the reference.
    Uri(String),
    Action(String),
}

impl std::fmt::Display for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Target::Page(page) => write!(f, "page {page}"),
            Target::Uri(uri) => write!(f, "uri \"{uri}\""),
            Target::Action(action) => write!(f, "action {action}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct OutlineItem {
    depth: String,
    /// The title, escaped as in the reference.
    title: String,
    target: Option<Target>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct LinkItem {
    /// Left, bottom, right, top with two decimals.
    rect: Vec<String>,
    target: Option<Target>,
}

/// What a file that opened says.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Opened {
    /// The labels, escaped as in the reference.
    labels: Vec<String>,
    outline: Vec<OutlineItem>,
    /// For each of the first pages its links, or `None` for a page that
    /// could not be loaded.
    links: Vec<Option<Vec<LinkItem>>>,
}

// --- The reference -------------------------------------------------------

/// A JSON value. Strings keep their escapes and numbers their digits: they
/// are compared as text with what is made here in the same way.
#[derive(Debug, Clone)]
enum Json {
    Other,
    Number(String),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    fn array(&self) -> &[Json] {
        match self {
            Json::Array(items) => items,
            _ => &[],
        }
    }

    fn text(&self) -> String {
        match self {
            Json::Number(text) | Json::String(text) => text.clone(),
            _ => String::new(),
        }
    }
}

struct JsonParser<'a> {
    text: &'a str,
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.pos).copied()
    }

    fn skip_whitespace(&mut self) {
        while self.peek().is_some_and(|c| c.is_ascii_whitespace()) {
            self.pos += 1;
        }
    }

    fn expect(&mut self, c: u8) -> Option<()> {
        self.skip_whitespace();
        if self.peek()? != c {
            return None;
        }
        self.pos += 1;
        Some(())
    }

    /// A string, as it is written between its quotes.
    fn string(&mut self) -> Option<String> {
        self.expect(b'"')?;
        let start = self.pos;
        loop {
            match self.peek()? {
                b'"' => break,
                b'\\' => self.pos += 2,
                _ => self.pos += 1,
            }
        }
        let raw = self.text.get(start..self.pos)?.to_owned();
        self.pos += 1;
        Some(raw)
    }

    fn value(&mut self, depth: usize) -> Option<Json> {
        if depth > 64 {
            return None;
        }
        self.skip_whitespace();
        match self.peek()? {
            b'{' => {
                self.pos += 1;
                let mut entries = Vec::new();
                self.skip_whitespace();
                if self.peek()? == b'}' {
                    self.pos += 1;
                    return Some(Json::Object(entries));
                }
                loop {
                    let key = self.string()?;
                    self.expect(b':')?;
                    let value = self.value(depth + 1)?;
                    entries.push((key, value));
                    self.skip_whitespace();
                    match self.peek()? {
                        b',' => self.pos += 1,
                        b'}' => {
                            self.pos += 1;
                            return Some(Json::Object(entries));
                        }
                        _ => return None,
                    }
                }
            }
            b'[' => {
                self.pos += 1;
                let mut items = Vec::new();
                self.skip_whitespace();
                if self.peek()? == b']' {
                    self.pos += 1;
                    return Some(Json::Array(items));
                }
                loop {
                    items.push(self.value(depth + 1)?);
                    self.skip_whitespace();
                    match self.peek()? {
                        b',' => self.pos += 1,
                        b']' => {
                            self.pos += 1;
                            return Some(Json::Array(items));
                        }
                        _ => return None,
                    }
                }
            }
            b'"' => Some(Json::String(self.string()?)),
            _ => {
                // A number as `printf` writes it, which may be `nan` or
                // `inf`, or a word.
                let start = self.pos;
                while self
                    .peek()
                    .is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'+' | b'.'))
                {
                    self.pos += 1;
                }
                if self.pos == start {
                    return None;
                }
                let word = &self.text[start..self.pos];
                if word.starts_with(|c: char| c.is_ascii_digit() || c == '-')
                    || word.contains("nan")
                    || word.contains("inf")
                {
                    Some(Json::Number(word.to_owned()))
                } else {
                    Some(Json::Other)
                }
            }
        }
    }
}

fn target_of(json: &Json) -> Option<Target> {
    if let Some(page) = json.get("page") {
        return Some(Target::Page(page.text()));
    }
    if let Some(uri) = json.get("uri") {
        return Some(Target::Uri(uri.text()));
    }
    json.get("action")
        .map(|action| Target::Action(action.text()))
}

/// What the reference says of a file.
enum Reference {
    /// `FPDF_GetLastError` after a failed `FPDF_LoadDocument`.
    Error,
    Opened(Opened),
}

fn read_reference(path: &Path) -> Option<Reference> {
    let bytes = std::fs::read(path).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let json = JsonParser {
        text: &text,
        pos: 0,
    }
    .value(0)?;
    if json.get("error").is_some() {
        return Some(Reference::Error);
    }
    let labels = json.get("labels")?.array().iter().map(Json::text).collect();
    let outline = json
        .get("outline")?
        .array()
        .iter()
        .map(|item| OutlineItem {
            depth: item.get("depth").map(Json::text).unwrap_or_default(),
            title: item.get("title").map(Json::text).unwrap_or_default(),
            target: target_of(item),
        })
        .collect();
    let links = json
        .get("text")?
        .array()
        .iter()
        .map(|page| {
            page.get("links").map(|links| {
                links
                    .array()
                    .iter()
                    .map(|link| LinkItem {
                        rect: link
                            .get("rect")
                            .map(|rect| rect.array().iter().map(Json::text).collect())
                            .unwrap_or_default(),
                        target: target_of(link),
                    })
                    .collect()
            })
        })
        .collect();
    Some(Reference::Opened(Opened {
        labels,
        outline,
        links,
    }))
}

// --- This crate ----------------------------------------------------------

/// A wide string as `utf8()` of `ref.cpp` writes it into its JSON.
fn escape(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || c as u32 == 0x7F => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out
}

/// A number as `printf("%.2f")` writes it.
fn two_decimals(value: f32) -> String {
    if value.is_nan() {
        return "nan".to_owned();
    }
    if value.is_infinite() {
        return if value > 0.0 { "inf" } else { "-inf" }.to_owned();
    }
    format!("{:.2}", f64::from(value))
}

/// `CPDF_Page::IsValidPageDictLoose`
fn is_valid_page_dict_loose(page_dict: Option<&Rc<Dictionary>>) -> bool {
    let Some(page_dict) = page_dict else {
        return false;
    };
    let Some(page_type) = page_dict.get_object_for("Type") else {
        return true;
    };
    to_name(page_type.get_direct()).is_some_and(|name| name.get_string() == "Page")
}

/// What `FPDF_LoadPage` and `FPDF_GetPageSizeByIndexF` do to the document
/// before anything of this crate is asked: the dictionary of the page is
/// looked up, and a page without a /Type is given one (`CPDF_Page()`).
fn load_page(doc: &Document, page_index: i32) -> Option<Rc<Dictionary>> {
    let dict = doc.get_page_dictionary(page_index);
    if !is_valid_page_dict_loose(dict.as_ref()) {
        return None;
    }
    let dict = dict?;
    if !dict.key_exist("Type") {
        dict.set_for("Type", Name::new("Page"));
    }
    Some(dict)
}

/// `FPDFAction_GetType`
fn fpdf_action_get_type(action: &Action) -> u32 {
    match action.get_type() {
        ActionType::GoTo => 1,   // PDFACTION_GOTO
        ActionType::GoToR => 2,  // PDFACTION_REMOTEGOTO
        ActionType::GoToE => 5,  // PDFACTION_EMBEDDEDGOTO
        ActionType::Uri => 3,    // PDFACTION_URI
        ActionType::Launch => 4, // PDFACTION_LAUNCH
        _ => 0,                  // PDFACTION_UNSUPPORTED
    }
}

/// `FPDFBookmark_GetDest` and `FPDFLink_GetDest`, which are the same but
/// for where the destination and the action come from.
fn fpdf_get_dest(doc: &Document, dest: Dest, action: &Action) -> Dest {
    if dest.get_array().is_some() {
        return dest;
    }
    // If this is not directly associated with a dest, we try to get action.
    if !action.has_dict() {
        return Dest::new(None);
    }
    action.get_dest(doc)
}

/// `dest()` of `ref.cpp`: `dest` is what `FPDFBookmark_GetDest` or
/// `FPDFLink_GetDest` gave, `action` what `FPDFBookmark_GetAction` or
/// `FPDFLink_GetAction` gave.
fn target(doc: &Document, dest: Dest, action: &Action) -> Target {
    let mut dest = dest;
    if dest.get_array().is_none() && action.has_dict() {
        let action_type = fpdf_action_get_type(action);
        if action_type == 1 {
            // `FPDFAction_GetDest`
            dest = action.get_dest(doc);
        } else if action_type == 3 {
            // `FPDFAction_GetURIPath`
            let uri = action.get_uri(doc);
            return Target::Uri(escape(&fxcrt::widestring::from_latin1(uri.as_bytes())));
        } else {
            return Target::Action(action_type.to_string());
        }
    }
    let page = if dest.get_array().is_some() {
        // `FPDFDest_GetDestPageIndex`
        dest.get_dest_page_index(doc)
    } else {
        -1
    };
    Target::Page(page.to_string())
}

/// `outline()` of `ref.cpp`.
fn outline(
    doc: &Document,
    tree: &BookmarkTree<'_>,
    parent: &Bookmark,
    depth: i32,
    items: &mut Vec<OutlineItem>,
) {
    let mut bookmark = tree.get_first_child(parent);
    while bookmark.get_dict().is_some()
        && items.len() < MAX_OUTLINE_ITEMS
        && depth < MAX_OUTLINE_DEPTH
    {
        let action = bookmark.get_action();
        let dest = fpdf_get_dest(doc, bookmark.get_dest(doc), &action);
        items.push(OutlineItem {
            depth: depth.to_string(),
            title: escape(&bookmark.get_title()),
            target: Some(target(doc, dest, &action)),
        });
        outline(doc, tree, &bookmark, depth + 1, items);
        bookmark = tree.get_next_sibling(&bookmark);
    }
}

fn read(doc: &Document) -> Opened {
    let pages = doc.get_page_count();

    // `FPDF_GetPageSizeByIndexF`
    for page_index in 0..pages.min(MAX_LABEL_PAGES) {
        let _ = load_page(doc, page_index);
    }

    let page_label = PageLabel::new(doc);
    let labels = (0..pages.min(MAX_LABEL_PAGES))
        .map(|page_index| escape(&page_label.get_label(page_index).unwrap_or_default()))
        .collect();

    let mut items = Vec::new();
    let tree = BookmarkTree::new(doc);
    outline(doc, &tree, &Bookmark::new(None), 0, &mut items);

    let mut links = Vec::new();
    for page_index in 0..pages.min(MAX_LINK_PAGES) {
        let Some(page_dict) = load_page(doc, page_index) else {
            links.push(None);
            continue;
        };
        let mut page_links = Vec::new();
        let mut pos = 0;
        while let Some(link) = Link::enumerate(&page_dict, &mut pos) {
            if page_links.len() >= MAX_LINKS {
                break;
            }
            // `FPDFLink_GetAnnotRect`
            let rect = link.get_rect();
            let action = link.get_action();
            let dest = fpdf_get_dest(doc, link.get_dest(doc), &action);
            page_links.push(LinkItem {
                rect: [rect.left, rect.bottom, rect.right, rect.top]
                    .into_iter()
                    .map(two_decimals)
                    .collect(),
                target: Some(target(doc, dest, &action)),
            });
        }
        links.push(Some(page_links));
    }

    Opened {
        labels,
        outline: items,
        links,
    }
}

// --- What is not compared --------------------------------------------------

/// What `exercise` stops at.
const MAX_EXERCISE_PAGES: i32 = 50;
const MAX_EXERCISE_ITEMS: usize = 200;

/// What `exercise` came across, for the summary.
#[derive(Debug, Clone, Copy, Default)]
struct Exercised {
    annots: usize,
    popups: usize,
    appearances: usize,
    names: usize,
    groups: usize,
    hidden_groups: usize,
    metadata: usize,
    actions: usize,
}

impl Exercised {
    fn add(&mut self, other: &Exercised) {
        self.annots += other.annots;
        self.popups += other.popups;
        self.appearances += other.appearances;
        self.names += other.names;
        self.groups += other.groups;
        self.hidden_groups += other.hidden_groups;
        self.metadata += other.metadata;
        self.actions += other.actions;
    }
}

/// Asks an action everything.
fn exercise_action(doc: &Document, action: &Action, depth: usize, seen: &mut Exercised) {
    if !action.has_dict() || depth > 4 {
        return;
    }
    seen.actions += 1;
    let _ = action.get_type();
    let _ = action.get_dest(doc).get_dest_page_index(doc);
    let _ = action.get_file_path();
    let _ = action.get_uri(doc);
    let _ = action.get_hide_status();
    let _ = action.get_named_action();
    let _ = action.get_flags();
    let _ = action.has_fields();
    let _ = action.get_all_fields();
    let _ = action.maybe_get_javascript();
    let _ = action.get_javascript();
    for index in 0..action.get_sub_actions_count().min(8) {
        exercise_action(doc, &action.get_sub_action(index), depth + 1, seen);
    }
}

/// Asks the additional actions of a dictionary everything.
fn exercise_aaction(doc: &Document, dict: &Dictionary, seen: &mut Exercised) {
    let aa = AAction::new(dict.get_dict_for("AA"));
    if !aa.has_dict() {
        return;
    }
    for action_type in [
        AActionType::CursorEnter,
        AActionType::ButtonUp,
        AActionType::PageOpen,
        AActionType::OpenPage,
        AActionType::ClosePage,
        AActionType::KeyStroke,
        AActionType::Calculate,
        AActionType::CloseDocument,
        AActionType::DocumentOpen,
    ] {
        if aa.action_exist(action_type) {
            exercise_action(doc, &aa.get_action(action_type), 0, seen);
        }
    }
}

/// Asks a destination everything.
fn exercise_dest(doc: &Document, dest: &Dest) {
    let _ = dest.get_dest_page_index(doc);
    let _ = dest.get_zoom_mode();
    let _ = dest.get_xyz();
    let _ = dest.get_scroll_position_array();
    for index in 0..dest.get_num_params().min(8) {
        let _ = dest.get_param(index);
    }
}

/// Whether what belongs to the group or membership dictionary is visible
/// in every usage.
fn check_visible(contexts: &[Rc<OcContext>], dict: &Rc<Dictionary>, seen: &mut Exercised) {
    seen.groups += 1;
    let mut visible = true;
    for context in contexts {
        visible &= context.check_ocg_dict_visible(Some(dict));
    }
    seen.hidden_groups += usize::from(!visible);
}

/// Goes through what the reference has no answers for, to see that
/// nothing panics or hangs: the annotations with their appearance streams
/// and popups, the links at a point, the name trees, optional content, the
/// metadata, the viewer preferences and the actions.
fn exercise(doc: &Rc<Document>) -> Exercised {
    let mut seen = Exercised::default();
    let root = doc.get_root();

    let view_ref = ViewerPreferences::new(doc);
    let _ = view_ref.is_direction_r2l();
    let _ = view_ref.print_scaling();
    let _ = view_ref.num_copies();
    let _ = view_ref.print_page_range();
    let _ = view_ref.duplex();
    let _ = view_ref.generic_name("ViewArea");

    if let Some(root) = &root {
        if let Some(stream) = root.get_stream_for("Metadata") {
            seen.metadata += 1;
            let _ = Metadata::new(stream).check_for_shared_form();
        }
        exercise_action(
            doc,
            &Action::new(root.get_dict_for("OpenAction")),
            0,
            &mut seen,
        );
        exercise_dest(
            doc,
            &Dest::create(doc, root.get_direct_object_for("OpenAction")),
        );
        exercise_aaction(doc, root, &mut seen);
        if let Some(labels) = root.get_dict_for("PageLabels") {
            let tree = NumberTree::new(labels);
            let _ = tree.lookup_value(0);
            let _ = tree.get_lower_bound(doc.get_page_count());
            let _ = tree.get_lower_bound(i32::MAX);
        }
    }

    for category in [&b"Dests"[..], b"JavaScript", b"EmbeddedFiles"] {
        let Some(tree) = NameTree::create(doc, category) else {
            continue;
        };
        let count = tree.get_count();
        for index in 0..count.min(MAX_EXERCISE_ITEMS) {
            let Some((value, name)) = tree.lookup_value_and_name(index) else {
                continue;
            };
            seen.names += 1;
            let _ = tree.lookup_value(&name);
            if category == b"Dests" {
                let bytes = fxcrt::widestring::to_utf8(&name);
                let dest = NameTree::lookup_named_dest(doc, &bytes);
                exercise_dest(doc, &Dest::new(dest));
            } else if category == b"EmbeddedFiles" {
                let spec = FileSpec::new(value);
                let _ = spec.get_file_name();
                let _ = spec.get_file_stream();
                let _ = spec.get_params_dict();
            } else {
                let action = Action::new(value.as_dictionary().cloned());
                exercise_action(doc, &action, 0, &mut seen);
            }
        }
    }
    if let Some(dests) = root.as_ref().and_then(|root| root.get_dict_for("Dests")) {
        for (key, _) in dests.entries().into_iter().take(MAX_EXERCISE_ITEMS) {
            seen.names += 1;
            exercise_dest(doc, &Dest::new(NameTree::lookup_named_dest(doc, &key)));
        }
    }

    let contexts = [
        OcContext::new(doc, UsageType::View),
        OcContext::new(doc, UsageType::Design),
        OcContext::new(doc, UsageType::Print),
        OcContext::new(doc, UsageType::Export),
    ];
    let groups = root
        .as_ref()
        .and_then(|root| root.get_dict_for("OCProperties"))
        .and_then(|oc_properties| oc_properties.get_array_for("OCGs"));
    if let Some(groups) = groups {
        for index in 0..groups.size().min(MAX_EXERCISE_ITEMS) {
            if let Some(group) = groups.get_dict_at(index) {
                check_visible(&contexts, &group, &mut seen);
            }
        }
    }

    let tree = BookmarkTree::new(doc);
    let mut bookmark = tree.get_first_child(&Bookmark::new(None));
    for _ in 0..MAX_EXERCISE_ITEMS {
        if bookmark.get_dict().is_none() {
            break;
        }
        let _ = bookmark.get_color();
        let _ = bookmark.get_style();
        let _ = bookmark.get_count();
        exercise_dest(doc, &bookmark.get_dest(doc));
        exercise_action(doc, &bookmark.get_action(), 0, &mut seen);
        bookmark = tree.get_next_sibling(&bookmark);
    }

    let link_list = LinkList::for_document(doc);
    for page_index in 0..doc.get_page_count().min(MAX_EXERCISE_PAGES) {
        let Some(page_dict) = load_page(doc, page_index) else {
            continue;
        };
        exercise_aaction(doc, &page_dict, &mut seen);

        // The marked content of the page names its groups in the
        // /Properties of its resources.
        let properties = get_page_attr(&page_dict, "Resources")
            .and_then(|resources| resources.as_dictionary().cloned())
            .and_then(|resources| resources.get_dict_for("Properties"));
        if let Some(properties) = properties {
            for (key, _) in properties.entries().into_iter().take(MAX_EXERCISE_ITEMS) {
                if let Some(dict) = properties.get_dict_for(&key) {
                    check_visible(&contexts, &dict, &mut seen);
                }
            }
        }

        // `CPDF_Page::GetPageWidth`, but for the rotation and the crop box.
        let media_box = get_page_attr(&page_dict, "MediaBox")
            .and_then(|media_box| media_box.as_array().map(|array| array.get_rect()));
        let page_width = match media_box {
            Some(mut rect) => {
                rect.normalize();
                if rect.is_empty() { 612.0 } else { rect.width() }
            }
            None => 612.0,
        };

        let list = AnnotList::new(doc, &page_dict, page_width);
        seen.annots += list.annot_count();
        seen.popups += list.count() - list.annot_count();
        for annot in list.iter() {
            let _ = annot.get_subtype();
            let _ = annot.get_flags();
            let _ = annot.is_hidden();
            let _ = annot.should_draw_annotation();
            let _ = annot.should_generate_ap();
            let _ = annot.get_popup_annot_rect();
            let _ = list.contains(annot);
            let dict = annot.get_annot_dict();
            for mode in [
                AppearanceMode::Normal,
                AppearanceMode::Rollover,
                AppearanceMode::Down,
            ] {
                seen.appearances += usize::from(get_annot_ap(dict, mode).is_some());
                let _ = get_annot_ap_no_fallback(dict, mode);
            }
            let _ = Annot::bounding_rect_from_quad_points(dict);
            let _ = Annot::rect_from_quad_points(dict, 0);
            if let Some(oc) = dict.get_dict_for("OC") {
                check_visible(&contexts, &oc, &mut seen);
            }
            exercise_action(doc, &Action::new(dict.get_dict_for("A")), 0, &mut seen);
            exercise_aaction(doc, dict, &mut seen);

            let link = Link::new(Rc::clone(dict));
            for index in 0..link.count_quad_points().min(8) {
                let _ = link.get_quad_points(index);
            }
            let rect = annot.get_rect();
            let centre = PointF::new(
                (rect.left + rect.right) / 2.0,
                (rect.bottom + rect.top) / 2.0,
            );
            if let Some((link, _)) = link_list.get_link_at_point(&page_dict, centre) {
                exercise_dest(doc, &link.get_dest(doc));
            }
        }
    }
    seen
}

fn open(path: &Path) -> Option<(Opened, Exercised)> {
    let file = FileAccessStream::create_from_filename(path).ok()?;
    let doc = Document::new(None, None);
    doc.load_doc(Rc::new(file), &"".into()).ok()?;
    // First what is compared: the rest changes the document, as it does
    // in PDFium.
    let opened = read(&doc);
    Some((opened, exercise(&doc)))
}

enum Run {
    Done(Option<(Opened, Exercised)>, Duration),
    Panicked,
    TimedOut,
}

fn run_with_limit(path: PathBuf, limit: Duration) -> Run {
    let (sender, receiver) = mpsc::channel();
    let start = Instant::now();
    let handle = std::thread::Builder::new()
        .name("corpus-file".into())
        .stack_size(8 * 1024 * 1024)
        .spawn(move || {
            let outcome = open(&path);
            let _ = sender.send(outcome);
        });
    let Ok(handle) = handle else {
        return Run::Panicked;
    };
    match receiver.recv_timeout(limit) {
        Ok(outcome) => {
            let _ = handle.join();
            Run::Done(outcome, start.elapsed())
        }
        Err(mpsc::RecvTimeoutError::Timeout) => Run::TimedOut,
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            let _ = handle.join();
            Run::Panicked
        }
    }
}

// --- The comparison ------------------------------------------------------

fn show_target(target: &Option<Target>) -> String {
    match target {
        Some(target) => target.to_string(),
        None => "nothing".to_owned(),
    }
}

/// Prints the differences of the labels. Returns whether there is none.
fn compare_labels(name: &str, expected: &[String], actual: &[String]) -> bool {
    if expected == actual {
        return true;
    }
    if expected.len() != actual.len() {
        println!(
            "{name}: labels: PDFium has {}, here {}",
            expected.len(),
            actual.len()
        );
    }
    let mut shown = 0;
    for (index, (e, a)) in expected.iter().zip(actual).enumerate() {
        if e != a {
            println!("{name}: label of page {index}: PDFium \"{e}\", here \"{a}\"");
            shown += 1;
            if shown == 5 {
                println!("{name}: labels: more differences not shown");
                break;
            }
        }
    }
    false
}

/// Prints the differences of the outline. Returns whether there is none.
fn compare_outline(name: &str, expected: &[OutlineItem], actual: &[OutlineItem]) -> bool {
    if expected == actual {
        return true;
    }
    if expected.len() != actual.len() {
        println!(
            "{name}: outline: PDFium has {} items, here {}",
            expected.len(),
            actual.len()
        );
    }
    let mut shown = 0;
    for (index, (e, a)) in expected.iter().zip(actual).enumerate() {
        if e != a {
            println!(
                "{name}: outline item {index}: PDFium depth {} \"{}\" {}, here depth {} \"{}\" {}",
                e.depth,
                e.title,
                show_target(&e.target),
                a.depth,
                a.title,
                show_target(&a.target)
            );
            shown += 1;
            if shown == 5 {
                println!("{name}: outline: more differences not shown");
                break;
            }
        }
    }
    false
}

/// Prints the differences of the links. Returns whether there is none.
fn compare_links(
    name: &str,
    expected: &[Option<Vec<LinkItem>>],
    actual: &[Option<Vec<LinkItem>>],
) -> bool {
    if expected == actual {
        return true;
    }
    if expected.len() != actual.len() {
        println!(
            "{name}: links: PDFium has {} pages, here {}",
            expected.len(),
            actual.len()
        );
    }
    for (page, (e, a)) in expected.iter().zip(actual).enumerate() {
        let (e, a) = match (e, a) {
            (Some(e), Some(a)) => (e, a),
            (None, None) => continue,
            (Some(_), None) => {
                println!("{name}: page {page}: PDFium loaded it, here it is not loaded");
                continue;
            }
            (None, Some(_)) => {
                println!("{name}: page {page}: PDFium did not load it, here it is loaded");
                continue;
            }
        };
        if e.len() != a.len() {
            println!(
                "{name}: page {page}: PDFium has {} links, here {}",
                e.len(),
                a.len()
            );
        }
        let mut shown = 0;
        for (index, (e, a)) in e.iter().zip(a).enumerate() {
            if e != a {
                println!(
                    "{name}: page {page} link {index}: PDFium [{}] {}, here [{}] {}",
                    e.rect.join(","),
                    show_target(&e.target),
                    a.rect.join(","),
                    show_target(&a.target)
                );
                shown += 1;
                if shown == 5 {
                    println!("{name}: page {page}: more differences not shown");
                    break;
                }
            }
        }
    }
    false
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("usage: corpus <corpus dir> <reference dir> [seconds per file]");
        return ExitCode::from(2);
    }
    let corpus_dir = PathBuf::from(&args[1]);
    let reference_dir = PathBuf::from(&args[2]);
    let limit = Duration::from_secs(args.get(3).and_then(|s| s.parse().ok()).unwrap_or(10));

    let mut files: Vec<PathBuf> = match std::fs::read_dir(&corpus_dir) {
        Ok(entries) => entries
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| path.is_file())
            .collect(),
        Err(error) => {
            eprintln!("cannot read {}: {error}", corpus_dir.display());
            return ExitCode::from(2);
        }
    };
    files.sort();

    let mut total = 0;
    let mut compared = 0;
    let mut skipped = 0;
    let mut not_opened_here = 0;
    let mut labels_agree = 0;
    let mut outline_agrees = 0;
    let mut links_agree = 0;
    let mut all_agree = 0;
    let mut panicked = 0;
    let mut timed_out = 0;
    let mut label_count = 0;
    let mut labelled_files = 0;
    let mut outline_count = 0;
    let mut outline_files = 0;
    let mut link_count = 0;
    let mut link_files = 0;
    let mut slowest: (Duration, String) = (Duration::ZERO, String::new());
    let mut opened_here = 0;
    let mut exercised = Exercised::default();

    for path in files {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let reference = read_reference(&reference_dir.join(format!("{name}.json")));
        total += 1;
        let actual = match run_with_limit(path, limit) {
            Run::Done(outcome, elapsed) => {
                if elapsed > slowest.0 {
                    slowest = (elapsed, name.clone());
                }
                outcome
            }
            Run::Panicked => {
                println!("{name}: PANIC");
                panicked += 1;
                continue;
            }
            Run::TimedOut => {
                println!("{name}: TIMEOUT after {} s", limit.as_secs());
                timed_out += 1;
                continue;
            }
        };
        let actual = actual.map(|(opened, seen)| {
            opened_here += 1;
            exercised.add(&seen);
            opened
        });
        // Only what the reference opened is compared.
        let Some(Reference::Opened(expected)) = reference else {
            continue;
        };
        if REFUSED_BY_THE_PARSER.contains(&name.as_str()) {
            skipped += 1;
            continue;
        }
        compared += 1;
        let Some(actual) = actual else {
            println!("{name}: PDFium opened it, here it does not open");
            not_opened_here += 1;
            continue;
        };

        let labels = compare_labels(&name, &expected.labels, &actual.labels);
        let outline = compare_outline(&name, &expected.outline, &actual.outline);
        let links = compare_links(&name, &expected.links, &actual.links);
        labels_agree += usize::from(labels);
        outline_agrees += usize::from(outline);
        links_agree += usize::from(links);
        all_agree += usize::from(labels && outline && links);

        let labels_here = expected
            .labels
            .iter()
            .filter(|label| !label.is_empty())
            .count();
        label_count += labels_here;
        labelled_files += usize::from(labels_here > 0);
        outline_count += expected.outline.len();
        outline_files += usize::from(!expected.outline.is_empty());
        let links_here: usize = expected.links.iter().flatten().map(Vec::len).sum();
        link_count += links_here;
        link_files += usize::from(links_here > 0);
    }

    println!();
    println!("files read:           {total}");
    println!("files compared:       {compared}");
    println!("skipped (see source): {skipped}");
    println!("not opened here:      {not_opened_here}");
    println!("labels agree:         {labels_agree}");
    println!("outline agrees:       {outline_agrees}");
    println!("links agree:          {links_agree}");
    println!("everything agrees:    {all_agree}");
    println!("panics:               {panicked}");
    println!("timeouts:             {timed_out}");
    println!(
        "in the reference:     {label_count} labels in {labelled_files} files, \
         {outline_count} outline items in {outline_files} files, \
         {link_count} links in {link_files} files"
    );
    println!(
        "not compared:         in the {opened_here} files that open here: {} annotations and {} popups made \
         for them, {} appearance streams, {} names of name trees, {} optional content groups \
         ({} not visible in every usage), {} metadata streams, {} actions",
        exercised.annots,
        exercised.popups,
        exercised.appearances,
        exercised.names,
        exercised.groups,
        exercised.hidden_groups,
        exercised.metadata,
        exercised.actions
    );
    println!(
        "slowest file:         {} ({} ms)",
        slowest.1,
        slowest.0.as_millis()
    );
    if all_agree == compared && panicked == 0 && timed_out == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}
