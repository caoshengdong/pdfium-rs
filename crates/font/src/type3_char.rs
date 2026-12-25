// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/font/cpdf_type3char.cpp, cpdf_type3char.h

//! A glyph of a Type 3 font.

use std::cell::{Cell, RefCell};
use std::fmt;
use std::rc::Rc;

use fxcrt::system::fxsys_roundf;
use fxcrt::{FloatRect, Matrix, Rect};
use fxge::dib::dibitmap::DIBitmap;

use crate::font::FormIface;

/// `kTextUnitInGlyphUnit`
const TEXT_UNIT_IN_GLYPH_UNIT: f32 = 1000.0;

/// `CPDF_Type3Char`
///
/// Its values are set by the content parser while the character procedure
/// runs, and by the renderer when it finds that the glyph is an image; so
/// they are in cells.
#[derive(Default)]
pub struct Type3Char {
    form: RefCell<Option<Rc<dyn FormIface>>>,
    bitmap: RefCell<Option<Rc<DIBitmap>>>,
    colored: Cell<bool>,
    width: Cell<i32>,
    image_matrix: Cell<Matrix>,
    bbox: Cell<Rect>,
}

impl fmt::Debug for Type3Char {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Type3Char")
            .field("has_form", &self.form.borrow().is_some())
            .field("has_bitmap", &self.bitmap.borrow().is_some())
            .field("colored", &self.colored)
            .field("width", &self.width)
            .field("bbox", &self.bbox)
            .finish()
    }
}

impl Type3Char {
    /// `CPDF_Type3Char()`
    pub fn new() -> Self {
        Self::default()
    }

    /// `TextUnitToGlyphUnit`
    pub fn text_unit_to_glyph_unit(text_unit: f32) -> f32 {
        text_unit * TEXT_UNIT_IN_GLYPH_UNIT
    }

    /// `TextUnitRectToGlyphUnitRect`
    pub fn text_unit_rect_to_glyph_unit_rect(rect: &mut FloatRect) {
        rect.scale(TEXT_UNIT_IN_GLYPH_UNIT);
    }

    /// `LoadBitmapFromSoleImageOfForm`: if the glyph is an image and nothing
    /// else, takes the image in place of the form. Whether the glyph has no
    /// form now.
    pub fn load_bitmap_from_sole_image_of_form(&self) -> bool {
        if self.bitmap.borrow().is_some() {
            return true;
        }
        let Some(form) = self.form() else {
            return true;
        };

        if self.colored.get() {
            return false;
        }

        let Some((bitmap, matrix)) = form.get_bitmap_and_matrix_from_sole_image_of_form() else {
            return false;
        };

        self.bitmap.replace(Some(bitmap));
        self.image_matrix.set(matrix);
        self.form.replace(None);
        true
    }

    /// `InitializeFromStreamData`: the operands of the operator `d0`
    /// (`colored`, with zeros for the last four) or `d1`: the width, a zero
    /// and the bounding box.
    pub fn initialize_from_stream_data(&self, colored: bool, data: &[f32; 6]) {
        let round = |value| fxsys_roundf(Self::text_unit_to_glyph_unit(value));
        self.colored.set(colored);
        self.width.set(round(data[0]));
        self.bbox.set(Rect {
            left: round(data[2]),
            bottom: round(data[3]),
            right: round(data[4]),
            top: round(data[5]),
        });
    }

    /// `Transform`
    pub(crate) fn transform(&self, form: &dyn FormIface, matrix: &Matrix) {
        self.width
            .set((self.width.get() as f32 * matrix.get_x_unit() + 0.5) as i32);

        let bbox = self.bbox.get();
        let char_rect = if bbox.right <= bbox.left || bbox.bottom >= bbox.top {
            let mut char_rect = form.calc_bounding_box();
            Self::text_unit_rect_to_glyph_unit_rect(&mut char_rect);
            char_rect
        } else {
            FloatRect::from_rect(&bbox)
        };

        self.bbox
            .set(matrix.transform_rect(&char_rect).to_rounded_fx_rect());
    }

    /// `WillBeDestroyed`: breaks cycles.
    pub(crate) fn will_be_destroyed(&self) {
        let form = self.form.take();
        // Dropped only now, for the form may hold the font of this glyph.
        drop(form);
    }

    /// `GetBitmap`: is there after
    /// [`load_bitmap_from_sole_image_of_form`](Self::load_bitmap_from_sole_image_of_form)
    /// if the glyph is an image.
    pub fn get_bitmap(&self) -> Option<Rc<DIBitmap>> {
        self.bitmap.borrow().clone()
    }

    /// `colored`: whether the glyph has its own colours.
    pub fn colored(&self) -> bool {
        self.colored.get()
    }

    /// `width`, in thousandths of an em.
    pub fn width(&self) -> i32 {
        self.width.get()
    }

    /// `matrix`: that of the [bitmap](Self::get_bitmap).
    pub fn matrix(&self) -> Matrix {
        self.image_matrix.get()
    }

    /// `bbox`, in thousandths of an em. `top` and `bottom` are as they come
    /// out of `CFX_FloatRect::ToRoundedFxRect`: `top` is the upper edge.
    pub fn bbox(&self) -> Rect {
        self.bbox.get()
    }

    /// `form`: the content of the glyph, unless it draws nothing or was
    /// replaced by a bitmap.
    pub fn form(&self) -> Option<Rc<dyn FormIface>> {
        self.form.borrow().clone()
    }

    /// `SetForm`
    pub(crate) fn set_form(&self, form: Rc<dyn FormIface>) {
        self.form.replace(Some(form));
    }
}
