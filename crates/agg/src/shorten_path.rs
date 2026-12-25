//----------------------------------------------------------------------------
// Anti-Grain Geometry - Version 2.3
// Copyright (C) 2002-2005 Maxim Shemanarev (http://www.antigrain.com)
//
// Permission to copy, use, modify, sell and distribute this software
// is granted provided this copyright notice appears in all copies.
// This software is provided "as is" without express or implied
// warranty, and with no claim as to its suitability for any purpose.
//
//----------------------------------------------------------------------------
// Contact: mcseem@antigrain.com
//          mcseemagg@yahoo.com
//          http://www.antigrain.com
//----------------------------------------------------------------------------
//
// Ported from PDFium: third_party/agg23/agg_shorten_path.h

use crate::vertex_sequence::{DistVertex, VertexSequence};

/// `shorten_path`: takes the length `s` off the end of the path.
pub fn shorten_path<T: DistVertex, const S: u32>(
    vs: &mut VertexSequence<T, S>,
    s: f32,
    closed: u32,
) {
    let mut s = s;
    if s > 0.0 && vs.size() > 1 {
        let mut d;
        let mut n = vs.size().wrapping_sub(2) as i32;
        while n != 0 {
            d = vs.value_at(n as u32).dist();
            if d > s {
                break;
            }
            vs.remove_last();
            s -= d;
            n -= 1;
        }
        if vs.size() < 2 {
            vs.remove_all();
        } else {
            let n = vs.size() - 1;
            let mut prev = vs.value_at(n - 1);
            let mut last = vs.value_at(n);
            d = (prev.dist() - s) / prev.dist();
            let x = prev.x() + (last.x() - prev.x()) * d;
            let y = prev.y() + (last.y() - prev.y()) * d;
            last.set_xy(x, y);
            let far_enough = prev.measure(&last);
            if let Some(v) = vs.get_mut(n - 1) {
                *v = prev;
            }
            if let Some(v) = vs.get_mut(n) {
                *v = last;
            }
            if !far_enough {
                vs.remove_last();
            }
            vs.close(closed != 0);
        }
    }
}
