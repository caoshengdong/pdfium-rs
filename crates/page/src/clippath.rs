// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_clippath.cpp, cpdf_clippath.h

//! `CPDF_ClipPath`: the clip of the graphics state: paths, and the texts of
//! the text rendering modes 4 to 7.

use std::rc::Rc;

use fxcrt::{FloatRect, Matrix};
use fxge::fill_render_options::FillType;

use crate::path::Path;
use crate::textobject::TextObject;

/// `CPDF_ClipPath::PathData`
///
/// The texts are shared where PDFium copies them with the data; a text that
/// is changed is copied then ([`ClipPath::transform`]).
#[derive(Debug, Clone, Default)]
struct PathData {
    path_and_type_list: Vec<(Path, FillType)>,
    text_list: Vec<Option<Rc<TextObject>>>,
}

/// `CPDF_ClipPath`: a `SharedCopyOnWrite<PathData>`. The clip is the
/// intersection of all paths and of all layers of text; a layer is the
/// union of the texts up to a `None`.
#[derive(Debug, Clone, Default)]
pub struct ClipPath {
    ref_: Option<Rc<PathData>>,
}

impl PartialEq for ClipPath {
    /// `operator==`: whether the two share their data.
    fn eq(&self, other: &Self) -> bool {
        match (&self.ref_, &other.ref_) {
            (None, None) => true,
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }
}

impl ClipPath {
    /// `CPDF_ClipPath()`: no clip.
    pub fn new() -> Self {
        Self::default()
    }

    /// `CPDF_ClipPath::Emplace`
    pub fn emplace(&mut self) {
        self.ref_ = Some(Rc::default());
    }

    /// `CPDF_ClipPath::SetNull`
    pub fn set_null(&mut self) {
        self.ref_ = None;
    }

    /// `CPDF_ClipPath::HasRef`
    pub fn has_ref(&self) -> bool {
        self.ref_.is_some()
    }

    fn get_private_copy(&mut self) -> &mut PathData {
        Rc::make_mut(self.ref_.get_or_insert_with(Default::default))
    }

    /// The paths with their fill types. Empty without data, which PDFium
    /// needs in all getters.
    pub fn paths(&self) -> &[(Path, FillType)] {
        self.ref_
            .as_ref()
            .map_or(&[], |data| &data.path_and_type_list)
    }

    /// The texts; `None` ends a layer.
    pub fn texts(&self) -> &[Option<Rc<TextObject>>] {
        self.ref_.as_ref().map_or(&[], |data| &data.text_list)
    }

    /// `CPDF_ClipPath::GetPathCount`
    pub fn get_path_count(&self) -> usize {
        self.paths().len()
    }

    /// `CPDF_ClipPath::GetPath`
    pub fn get_path(&self, i: usize) -> Option<&Path> {
        self.paths().get(i).map(|(path, _)| path)
    }

    /// `CPDF_ClipPath::GetClipType`
    pub fn get_clip_type(&self, i: usize) -> FillType {
        self.paths()
            .get(i)
            .map_or(FillType::NoFill, |(_, fill_type)| *fill_type)
    }

    /// `CPDF_ClipPath::GetTextCount`: the texts and the ends of the layers.
    pub fn get_text_count(&self) -> usize {
        self.texts().len()
    }

    /// `CPDF_ClipPath::GetText`: `None` at the end of a layer.
    pub fn get_text(&self, i: usize) -> Option<&Rc<TextObject>> {
        self.texts().get(i)?.as_ref()
    }

    /// `CPDF_ClipPath::GetClipBox`
    pub fn get_clip_box(&self) -> FloatRect {
        let mut rect = FloatRect::default();
        let mut started = false;
        if let Some(((first, _), others)) = self.paths().split_first() {
            rect = first.get_bounding_box();
            for (path, _) in others {
                rect.intersect(&path.get_bounding_box());
            }
            started = true;
        }

        let mut layer_rect = FloatRect::default();
        let mut layer_started = false;
        for text in self.texts() {
            if let Some(text) = text {
                let text_rect = FloatRect::from_rect(&text.get_bbox());
                if layer_started {
                    layer_rect.union(&text_rect);
                } else {
                    layer_rect = text_rect;
                    layer_started = true;
                }
            } else {
                if started {
                    rect.intersect(&layer_rect);
                } else {
                    rect = layer_rect;
                    started = true;
                }
                layer_started = false;
            }
        }
        rect
    }

    /// `CPDF_ClipPath::AppendPath`
    pub fn append_path(&mut self, path: Path, fill_type: FillType) {
        self.get_private_copy()
            .path_and_type_list
            .push((path, fill_type));
    }

    /// `CPDF_ClipPath::AppendPathWithAutoMerge`: as
    /// [`append_path`](Self::append_path), but the path before is dropped
    /// if it is a rectangle that contains the new one.
    pub fn append_path_with_auto_merge(&mut self, path: Path, fill_type: FillType) {
        let data = self.get_private_copy();
        if let Some((old_path, _)) = data.path_and_type_list.last()
            && let Some(corner) = old_path.get_rect_opposite_corner()
        {
            let point0 = old_path.get_point(0);
            let old_rect = FloatRect::new(point0.x, point0.y, corner.x, corner.y);
            let new_rect = path.get_bounding_box();
            if old_rect.contains(&new_rect) {
                data.path_and_type_list.pop();
            }
        }
        self.append_path(path, fill_type);
    }

    /// `CPDF_ClipPath::AppendTexts`: adds a layer of texts and empties the
    /// list. A layer that would make it more than 1024 texts is dropped.
    pub fn append_texts(&mut self, texts: &mut Vec<Rc<TextObject>>) {
        /// `kMaxTextObjects`
        const MAX_TEXT_OBJECTS: usize = 1024;
        let data = self.get_private_copy();
        if data.text_list.len() + texts.len() <= MAX_TEXT_OBJECTS {
            data.text_list.extend(texts.drain(..).map(Some));
            data.text_list.push(None);
        }
        texts.clear();
    }

    /// `CPDF_ClipPath::CopyClipPath`: adds the paths of another clip.
    pub fn copy_clip_path(&mut self, that: &ClipPath) {
        if self == that || !that.has_ref() {
            return;
        }

        for (path, fill_type) in that.paths() {
            self.append_path(path.clone(), *fill_type);
        }
    }

    /// `CPDF_ClipPath::Transform`
    pub fn transform(&mut self, matrix: &Matrix) {
        let data = self.get_private_copy();
        for (path, _) in &mut data.path_and_type_list {
            path.transform(matrix);
        }

        for text in data.text_list.iter_mut().flatten() {
            Rc::make_mut(text).transform(matrix);
        }
    }
}

#[cfg(test)]
mod tests {
    // PDFium has no unit test for this file.
    use super::*;

    fn rect(left: f32, bottom: f32, right: f32, top: f32) -> Path {
        let mut path = Path::new();
        path.append_rect(left, bottom, right, top);
        path
    }

    #[test]
    fn auto_merge() {
        let mut clip = ClipPath::new();
        assert!(!clip.has_ref());
        assert_eq!(clip.get_clip_box(), FloatRect::default());
        clip.append_path_with_auto_merge(rect(0.0, 0.0, 10.0, 10.0), FillType::Winding);
        let outer = clip.clone();
        // Inside of the one before, which it replaces.
        clip.append_path_with_auto_merge(rect(1.0, 1.0, 9.0, 9.0), FillType::EvenOdd);
        assert_eq!(clip.get_path_count(), 1);
        assert_eq!(clip.get_clip_type(0), FillType::EvenOdd);
        // Not inside of it.
        clip.append_path_with_auto_merge(rect(5.0, 5.0, 20.0, 20.0), FillType::Winding);
        assert_eq!(clip.get_path_count(), 2);
        assert_eq!(clip.get_clip_box(), FloatRect::new(5.0, 5.0, 9.0, 9.0));
        // The copy is as it was.
        assert_eq!(outer.get_path_count(), 1);
        assert!(outer != clip);
        assert_eq!(outer.get_clip_box(), FloatRect::new(0.0, 0.0, 10.0, 10.0));
    }

    #[test]
    fn texts_are_limited() {
        let mut clip = ClipPath::new();
        let mut texts: Vec<_> = (0..1023).map(|_| Rc::new(TextObject::new())).collect();
        clip.append_texts(&mut texts);
        assert!(texts.is_empty());
        assert_eq!(clip.get_text_count(), 1024);
        assert!(clip.get_text(0).is_some());
        assert!(clip.get_text(1023).is_none());
        texts.push(Rc::new(TextObject::new()));
        clip.append_texts(&mut texts);
        assert!(texts.is_empty());
        assert_eq!(clip.get_text_count(), 1024);
    }

    #[test]
    fn copy_and_transform() {
        let mut clip = ClipPath::new();
        let mut other = ClipPath::new();
        clip.copy_clip_path(&other);
        assert!(!clip.has_ref());
        other.append_path(rect(0.0, 0.0, 1.0, 1.0), FillType::Winding);
        clip.copy_clip_path(&other);
        assert_eq!(clip.get_path_count(), 1);
        clip.transform(&Matrix::new(2.0, 0.0, 0.0, 2.0, 1.0, 1.0));
        assert_eq!(clip.get_clip_box(), FloatRect::new(1.0, 1.0, 3.0, 3.0));
        assert_eq!(other.get_clip_box(), FloatRect::new(0.0, 0.0, 1.0, 1.0));
    }
}
