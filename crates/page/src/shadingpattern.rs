// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_shadingpattern.cpp,
// cpdf_shadingpattern.h

//! Shadings: of a shading pattern (/PatternType 2) and of the `sh`
//! operator.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use fxcrt::{FloatRect, Matrix};
use parser::{Array, Dictionary, Document, Object};

use crate::colorspace::{ColorSpace, Family};
use crate::docpagedata::DocPageData;
use crate::function::Function;
use crate::pattern::PatternBase;

/// `ShadingType`. Values used in PDFs except for `Invalid`. Do not change.
/// (`kMaxShading`, 8, is the first value that is not a type.)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShadingType {
    Invalid = 0,
    FunctionBased = 1,
    Axial = 2,
    Radial = 3,
    FreeFormGouraudTriangleMesh = 4,
    LatticeFormGouraudTriangleMesh = 5,
    CoonsPatchMesh = 6,
    TensorProductPatchMesh = 7,
}

/// `ToShadingType`
fn to_shading_type(shading_type: i32) -> ShadingType {
    match shading_type {
        1 => ShadingType::FunctionBased,
        2 => ShadingType::Axial,
        3 => ShadingType::Radial,
        4 => ShadingType::FreeFormGouraudTriangleMesh,
        5 => ShadingType::LatticeFormGouraudTriangleMesh,
        6 => ShadingType::CoonsPatchMesh,
        7 => ShadingType::TensorProductPatchMesh,
        _ => ShadingType::Invalid,
    }
}

/// `IsMeshShading`
fn is_mesh_shading(shading_type: ShadingType) -> bool {
    matches!(
        shading_type,
        ShadingType::FreeFormGouraudTriangleMesh
            | ShadingType::LatticeFormGouraudTriangleMesh
            | ShadingType::CoonsPatchMesh
            | ShadingType::TensorProductPatchMesh
    )
}

/// What `CPDF_ShadingPattern::Load` sets.
#[derive(Debug)]
struct Loaded {
    shading_type: ShadingType,
    cs: Option<Rc<ColorSpace>>,
    functions: Rc<Vec<Option<Function>>>,
}

/// `CPDF_ShadingPattern`
#[derive(Debug)]
pub struct ShadingPattern {
    base: PatternBase,
    shading: bool,
    loaded: RefCell<Loaded>,
}

impl ShadingPattern {
    /// `CPDF_ShadingPattern(CPDF_Document* doc, RetainPtr<CPDF_Object>
    /// pPatternObj, bool bShading, const CFX_Matrix& parentMatrix)`.
    /// `pattern_obj` is a dictionary or a stream: with `shading` the
    /// shading itself, else a pattern that has a /Shading.
    pub(crate) fn new(
        document: Weak<Document>,
        pattern_obj: Object,
        shading: bool,
        parent_matrix: &Matrix,
    ) -> Self {
        let mut base = PatternBase::new(document, pattern_obj, parent_matrix);
        if !shading {
            base.set_pattern_to_form_matrix();
        }
        ShadingPattern {
            base,
            shading,
            loaded: RefCell::new(Loaded {
                shading_type: ShadingType::Invalid,
                cs: None,
                functions: Rc::new(Vec::new()),
            }),
        }
    }

    /// The members of `CPDF_Pattern`.
    pub fn base(&self) -> &PatternBase {
        &self.base
    }

    /// `CPDF_ShadingPattern::IsMeshShading`
    pub fn is_mesh_shading(&self) -> bool {
        is_mesh_shading(self.get_shading_type())
    }

    /// `CPDF_ShadingPattern::Load`: reads the functions, the colour space
    /// and the type of the shading, and checks that they go together.
    ///
    /// As in PDFium, a shading that has a valid type but failed the checks
    /// is taken for loaded when this is called again.
    pub fn load(&self) -> bool {
        if self.get_shading_type() != ShadingType::Invalid {
            return true;
        }

        let Some(shading_dict) = self.get_shading_dict() else {
            return false;
        };

        let mut functions = Vec::new();
        if let Some(func) = shading_dict.get_direct_object_for("Function") {
            if let Some(array) = func.as_array() {
                for i in 0..array.size().min(4) {
                    functions.push(Function::load(array.get_direct_object_at(i)));
                }
            } else {
                functions.push(Function::load(Some(func)));
            }
        }
        self.loaded.borrow_mut().functions = Rc::new(functions);

        let Some(cs_obj) = shading_dict.get_direct_object_for("ColorSpace") else {
            return false;
        };

        let cs = self
            .base
            .document()
            .as_deref()
            .and_then(DocPageData::from_document)
            .and_then(|page_data| page_data.get_color_space(Some(&cs_obj), None));
        self.loaded.borrow_mut().cs = cs.clone();

        // The color space is required and cannot be a Pattern space,
        // according to the ISO 32000-1:2008 spec, table 78.
        if cs.is_none_or(|cs| cs.get_family() == Family::Pattern) {
            return false;
        }

        self.loaded.borrow_mut().shading_type =
            to_shading_type(shading_dict.get_integer_for("ShadingType"));
        self.validate()
    }

    /// `CPDF_ShadingPattern::GetShadingType`: `Invalid` until the shading
    /// is loaded.
    pub fn get_shading_type(&self) -> ShadingType {
        self.loaded.borrow().shading_type
    }

    /// `CPDF_ShadingPattern::IsShadingObject`: whether this is a shading
    /// that is not a pattern.
    pub fn is_shading_object(&self) -> bool {
        self.shading
    }

    /// `CPDF_ShadingPattern::GetShadingObject`: the shading, which is the
    /// /Shading of a pattern.
    pub fn get_shading_object(&self) -> Option<Object> {
        if self.shading {
            Some(self.base.pattern_obj().clone())
        } else {
            self.base
                .pattern_obj()
                .get_dict()?
                .get_direct_object_for("Shading")
        }
    }

    /// The dictionary of the shading: what the renderer reads the
    /// parameters of each type from (/Coords, /Domain, /Extend, ...).
    pub fn get_shading_dict(&self) -> Option<Rc<Dictionary>> {
        self.get_shading_object()?.get_dict()
    }

    /// The /Background of the shading: the components of a colour in its
    /// colour space. (In PDFium the renderer reads it from the dictionary.)
    pub fn get_background(&self) -> Option<Rc<Array>> {
        self.get_shading_dict()?.get_array_for("Background")
    }

    /// The /BBox of the shading, if it has one. (In PDFium the renderer
    /// reads it from the dictionary.)
    pub fn get_bbox(&self) -> Option<FloatRect> {
        let dict = self.get_shading_dict()?;
        dict.key_exist("BBox").then(|| dict.get_rect_for("BBox"))
    }

    /// `CPDF_ShadingPattern::GetCS`: `None` until the shading is loaded.
    pub fn get_cs(&self) -> Option<Rc<ColorSpace>> {
        self.loaded.borrow().cs.clone()
    }

    /// `CPDF_ShadingPattern::GetFuncs`: the functions of /Function, at most
    /// four; `None` in the place of one that is not valid. Empty until the
    /// shading is loaded.
    pub fn get_funcs(&self) -> Rc<Vec<Option<Function>>> {
        Rc::clone(&self.loaded.borrow().functions)
    }

    /// `CPDF_ShadingPattern::Validate`: constraints in ISO 32000-1:2008
    /// spec, section 8.7.4: Shading Patterns.
    fn validate(&self) -> bool {
        let loaded = self.loaded.borrow();
        let shading_type = loaded.shading_type;
        if shading_type == ShadingType::Invalid {
            return false;
        }

        // We expect to have a stream if our shading type is a mesh.
        if is_mesh_shading(shading_type)
            && !self.get_shading_object().is_some_and(|obj| obj.is_stream())
        {
            return false;
        }

        let Some(cs) = &loaded.cs else {
            return false;
        };

        // Validate color space
        if is_mesh_shading(shading_type) {
            if !loaded.functions.is_empty() && cs.get_family() == Family::Indexed {
                return false;
            }
        } else if cs.get_family() == Family::Indexed {
            return false;
        }

        let components = cs.component_count();
        match shading_type {
            ShadingType::FunctionBased => {
                // Either one 2-to-N function or N 2-to-1 functions.
                validate_functions(&loaded.functions, 1, 2, components)
                    || validate_functions(&loaded.functions, components, 2, 1)
            }
            ShadingType::Axial | ShadingType::Radial => {
                // Either one 1-to-N function or N 1-to-1 functions.
                validate_functions(&loaded.functions, 1, 1, components)
                    || validate_functions(&loaded.functions, components, 1, 1)
            }
            _ => {
                // Either no function, one 1-to-N function, or N 1-to-1
                // functions.
                loaded.functions.is_empty()
                    || validate_functions(&loaded.functions, 1, 1, components)
                    || validate_functions(&loaded.functions, components, 1, 1)
            }
        }
    }
}

/// `CPDF_ShadingPattern::ValidateFunctions`
fn validate_functions(
    functions: &[Option<Function>],
    expected_num_functions: u32,
    expected_num_inputs: u32,
    expected_num_outputs: u32,
) -> bool {
    if functions.len() != expected_num_functions as usize {
        return false;
    }

    // `FX_SAFE_UINT32`
    let mut total_outputs = Some(0_u32);
    for function in functions {
        let Some(function) = function else {
            return false;
        };

        if function.input_count() != expected_num_inputs
            || function.output_count() != expected_num_outputs
        {
            return false;
        }

        total_outputs = total_outputs.and_then(|total| total.checked_add(function.output_count()));
    }

    total_outputs.is_some()
}
