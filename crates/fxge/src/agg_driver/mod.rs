// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! The AGG device (core/fxge/agg): the software renderer that draws paths
//! and images into a bitmap.

pub mod bitmap_composer;
pub mod clip_rgn;
pub mod device_driver;
pub mod image_renderer;

pub use bitmap_composer::AggBitmapComposer;
pub use clip_rgn::AggClipRgn;
pub use device_driver::AggDeviceDriver;
pub use image_renderer::AggImageRenderer;
