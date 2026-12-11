// Licensed under either of:
/*
 * Apache License, Version 2.0:
 *
 * Copyright 2026 Sašo Kiselkov
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 * you may not use this file except in compliance with the License.
 * You may obtain a copy of the License at
 *
 *      http://www.apache.org/licenses/LICENSE-2.0
 *
 * Unless required by applicable law or agreed to in writing, software
 * distributed under the License is distributed on an "AS IS" BASIS,
 * WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
 * See the License for the specific language governing permissions and
 * limitations under the License.
 */
/*
 * MIT license:
 *
 * Copyright (c) 2026 Sašo Kiselkov
 *
 * Permission is hereby granted, free of charge, to any person obtaining a
 * copy of this software and associated documentation files (the "Software"),
 * to deal in the Software without restriction, including without limitation
 * the rights to use, copy, modify, merge, publish, distribute, sublicense,
 * and/or sell copies of the Software, and to permit persons to whom the
 * Software is furnished to do so, subject to the following conditions:
 *
 * The above copyright notice and this public notice shall be included in
 * all copies or substantial portions of the Software.
 *
 * THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
 * IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
 * FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
 * AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
 * LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
 * FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
 * DEALINGS IN THE SOFTWARE.
 */

//! The vector primitives: lines, strips, loops, polygons and quad strips.
//!
//! Nineteen C entry points become thirteen methods, because X-Plane spells a line width as
//! a second function (`XPLMLines`, `XPLMLinesWithWidth`) where Rust has `Option`. Argument
//! order is scalars first, the slice last.
//!
//! A `width` of `None` is X-Plane's default line width, `Some(w)` is `w` pixels. Nothing
//! validates `w`: the header states no range, so `Some(0.0)` is X-Plane's answer - unlike a
//! zero scale factor, which it does forbid and [`GraphicsTransform::scale`] refuses.
//!
//! [`GraphicsTransform::scale`]: crate::panel::GraphicsTransform::scale

use super::context::{GraphicsContext, Phase, Rotation};
use super::{Color, Vertex, VertexColor};

impl<R: Rotation, P: Phase> GraphicsContext<'_, R, P> {
    /// Draws disconnected line segments: every two vertices are one segment, the first from
    /// `v[0]` to `v[1]`, the second from `v[2]` to `v[3]`.
    ///
    /// `v.len()` must be even. An odd count is a bug in the calling code and X-Plane reports
    /// nothing, so it is asserted in a debug build.
    pub fn lines(&mut self, color: Color, width: Option<f32>, v: &[Vertex]) {
        debug_assert!(
            v.len().is_multiple_of(2),
            "lines: {} vertices, need pairs",
            v.len()
        );
        let (pointer, count) = (Vertex::as_sys(v), Vertex::count(v));
        match width {
            None => unsafe { xplm_sys::XPLMLines(color.as_raw(), pointer, count) },
            Some(w) => unsafe {
                xplm_sys::XPLMLinesWithWidth(color.as_raw(), w, pointer, count);
            },
        }
    }

    /// [`GraphicsContext::lines`], with a color per vertex, interpolated between them.
    pub fn lines_gradient(&mut self, width: Option<f32>, v: &[VertexColor]) {
        debug_assert!(
            v.len().is_multiple_of(2),
            "lines_gradient: {} vertices, need pairs",
            v.len()
        );
        let (pointer, count) = (VertexColor::as_sys(v), VertexColor::count(v));
        match width {
            None => unsafe { xplm_sys::XPLMLinesc(pointer, count) },
            Some(w) => unsafe { xplm_sys::XPLMLinescWithWidth(w, pointer, count) },
        }
    }

    /// [`GraphicsContext::lines`], dashed: `dash_length` of line, `dash_length` of gap,
    /// both in pixels, alternating.
    pub fn lines_stipple(&mut self, color: Color, dash_length: f32, width: f32, v: &[Vertex]) {
        debug_assert!(
            v.len().is_multiple_of(2),
            "lines_stipple: {} vertices, need pairs",
            v.len()
        );
        unsafe {
            xplm_sys::XPLMLinesStipple(
                color.as_raw(),
                Vertex::as_sys(v),
                Vertex::count(v),
                dash_length,
                width,
            );
        }
    }

    /// Draws a connected line strip: `v[0]` to `v[1]`, then `v[1]` to `v[2]`, and so on.
    /// The last vertex is *not* joined back to the first - that is
    /// [`GraphicsContext::line_loop`]. The header gives this family no minimum count, so
    /// none is asserted about.
    pub fn line_strip(&mut self, color: Color, width: Option<f32>, v: &[Vertex]) {
        let (pointer, count) = (Vertex::as_sys(v), Vertex::count(v));
        match width {
            None => unsafe { xplm_sys::XPLMLineStrip(color.as_raw(), pointer, count) },
            Some(w) => unsafe {
                xplm_sys::XPLMLineStripWithWidth(color.as_raw(), w, pointer, count);
            },
        }
    }

    /// [`GraphicsContext::line_strip`], with a color per vertex.
    pub fn line_strip_gradient(&mut self, width: Option<f32>, v: &[VertexColor]) {
        let (pointer, count) = (VertexColor::as_sys(v), VertexColor::count(v));
        match width {
            None => unsafe { xplm_sys::XPLMLineStripc(pointer, count) },
            Some(w) => unsafe { xplm_sys::XPLMLineStripcWithWidth(w, pointer, count) },
        }
    }

    /// [`GraphicsContext::line_strip`], dashed.
    pub fn line_strip_stipple(&mut self, color: Color, dash_length: f32, width: f32, v: &[Vertex]) {
        unsafe {
            xplm_sys::XPLMLineStripStipple(
                color.as_raw(),
                Vertex::as_sys(v),
                Vertex::count(v),
                dash_length,
                width,
            );
        }
    }

    /// Draws a connected line loop: as [`GraphicsContext::line_strip`], except that the
    /// last vertex joins back to the first.
    pub fn line_loop(&mut self, color: Color, width: Option<f32>, v: &[Vertex]) {
        let (pointer, count) = (Vertex::as_sys(v), Vertex::count(v));
        match width {
            None => unsafe { xplm_sys::XPLMLineLoop(color.as_raw(), pointer, count) },
            Some(w) => unsafe {
                xplm_sys::XPLMLineLoopWithWidth(color.as_raw(), w, pointer, count);
            },
        }
    }

    /// [`GraphicsContext::line_loop`], with a color per vertex.
    pub fn line_loop_gradient(&mut self, width: Option<f32>, v: &[VertexColor]) {
        let (pointer, count) = (VertexColor::as_sys(v), VertexColor::count(v));
        match width {
            None => unsafe { xplm_sys::XPLMLineLoopc(pointer, count) },
            Some(w) => unsafe { xplm_sys::XPLMLineLoopcWithWidth(w, pointer, count) },
        }
    }

    /// [`GraphicsContext::line_loop`], dashed.
    pub fn line_loop_stipple(&mut self, color: Color, dash_length: f32, width: f32, v: &[Vertex]) {
        unsafe {
            xplm_sys::XPLMLineLoopStipple(
                color.as_raw(),
                Vertex::as_sys(v),
                Vertex::count(v),
                dash_length,
                width,
            );
        }
    }

    /// Fills a convex polygon: the vertices are the outline and the interior takes
    /// `color`.
    ///
    /// `v.len()` must be at least 3, which is what the header asks for.
    pub fn polygon(&mut self, color: Color, v: &[Vertex]) {
        debug_assert!(
            v.len() >= 3,
            "polygon: {} vertices, need at least 3",
            v.len()
        );
        unsafe {
            xplm_sys::XPLMPolygon(color.as_raw(), Vertex::as_sys(v), Vertex::count(v));
        }
    }

    /// [`GraphicsContext::polygon`] with a color per vertex.
    pub fn polygon_gradient(&mut self, v: &[VertexColor]) {
        debug_assert!(
            v.len() >= 3,
            "polygon_gradient: {} vertices, need at least 3",
            v.len()
        );
        unsafe {
            xplm_sys::XPLMPolygonc(VertexColor::as_sys(v), VertexColor::count(v));
        }
    }

    /// Fills a series of connected quadrilaterals: `v[0]..v[3]` is the first, and the next
    /// shares its leading edge, so `v[2]..v[5]` is the second.
    ///
    /// `v.len()` must be even and at least 4, both of which the header states.
    pub fn quadstrip(&mut self, color: Color, v: &[Vertex]) {
        debug_assert!(
            v.len() >= 4 && v.len().is_multiple_of(2),
            "quadstrip: {} vertices, need an even count of at least 4",
            v.len()
        );
        unsafe {
            xplm_sys::XPLMQuadstrip(color.as_raw(), Vertex::as_sys(v), Vertex::count(v));
        }
    }

    /// [`GraphicsContext::quadstrip`] with a color per vertex.
    pub fn quadstrip_gradient(&mut self, v: &[VertexColor]) {
        debug_assert!(
            v.len() >= 4 && v.len().is_multiple_of(2),
            "quadstrip_gradient: {} vertices, need an even count of at least 4",
            v.len()
        );
        unsafe {
            xplm_sys::XPLMQuadstripc(VertexColor::as_sys(v), VertexColor::count(v));
        }
    }
}
