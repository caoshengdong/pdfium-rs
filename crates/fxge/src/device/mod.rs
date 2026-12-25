// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! The render device (core/fxge/cfx_renderdevice, renderdevicedriver_iface,
//! cfx_drawutils, display_list_device_driver; `CFX_DefaultRenderDevice` is
//! `RenderDevice::create_for_bitmap` in this version of PDFium).

pub mod display_list_driver;
pub mod draw_utils;
pub mod driver;
pub mod render_device;

pub use display_list_driver::{DisplayList, DisplayListDeviceDriver};
pub use draw_utils::draw_focus_rect;
pub use driver::{Continuation, DeviceType, DriverResult, RenderDeviceDriver, StartResult};
pub use render_device::{BorderStyle, RenderDevice, StateRestorer};
