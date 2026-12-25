// Copyright 2018 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fxcrt/pauseindicator_iface.h

//! `PauseIndicatorIface`. It belongs to `fxcrt`, which does not have it yet;
//! until it does, this is the one the graphics engine uses.

/// `PauseIndicatorIface`: asked between steps of long work whether the work
/// should stop for now.
pub trait PauseIndicator {
    /// `NeedToPauseNow`
    fn need_to_pause_now(&mut self) -> bool;
}
