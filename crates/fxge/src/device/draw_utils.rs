// Copyright 2020 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxge/cfx_drawutils.cpp, cfx_drawutils.h

//! `CFX_DrawUtils`

use fxcrt::{FloatRect, Matrix, PointF};

use super::render_device::RenderDevice;
use crate::dib::argb_encode;
use crate::fill_render_options::FillRenderOptions;
use crate::graphstate::GraphStateData;
use crate::path::{Path, PathPointType};

/// `CFX_DrawUtils::DrawFocusRect`: a dotted black frame around
/// `view_bounding_box`.
pub fn draw_focus_rect(
    render_device: &mut RenderDevice,
    user_to_device: &Matrix,
    view_bounding_box: &FloatRect,
) {
    let mut path = Path::new();
    path.append_point(
        PointF::new(view_bounding_box.left, view_bounding_box.top),
        PathPointType::Move,
    );
    path.append_point(
        PointF::new(view_bounding_box.left, view_bounding_box.bottom),
        PathPointType::Line,
    );
    path.append_point(
        PointF::new(view_bounding_box.right, view_bounding_box.bottom),
        PathPointType::Line,
    );
    path.append_point(
        PointF::new(view_bounding_box.right, view_bounding_box.top),
        PathPointType::Line,
    );
    path.append_point(
        PointF::new(view_bounding_box.left, view_bounding_box.top),
        PathPointType::Line,
    );

    let mut graph_state_data = GraphStateData::default();
    graph_state_data.set_dash_array(vec![1.0]);

    render_device.draw_path(
        &path,
        Some(user_to_device),
        Some(&graph_state_data),
        0,
        argb_encode(255, 0, 0, 0),
        &FillRenderOptions::even_odd_options(),
    );
}
