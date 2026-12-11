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

//! The simulator's own textures: the displays it renders itself, drawn into a panel with
//! nothing to load and no handle to keep alive.
//!
//! An [`TextureAtlas`](crate::panel::TextureAtlas) image is art the plugin supplied; a
//! [`TextureSource`] is a live texture the simulator draws - the weather radar displays. There
//! is nothing to create, no size to ask for, no bake to wait for and nothing to keep alive: the
//! enum names the texture and the two commands below paint it, at any point in a frame.
//!
//! The one surprise is a silent one: "If the aircraft does not have the requested hardware
//! (e.g. no weather radar installed), the draw call is silently skipped." So a radar page drawn
//! in an aircraft with no radar shows whatever was underneath it, and there is no error to
//! report - which is why the sensible shape here is a placeholder drawn first, covered by the
//! texture when there is one to cover it.

use super::context::{GraphicsContext, Phase, Rotation};
use super::{Color, TextureVertex};
use crate::geometry::Rect;
use std::os::raw::c_int;

/// A stock simulator texture, identified by nothing but which one it is.
///
/// This is `XPLMTextureSource`. There is no handle behind a variant and no way to ask the
/// simulator for the texture's size, so a page that draws one sizes it from its own panel
/// layout.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum TextureSource {
    /// The pilot-side weather radar display.
    WeatherRadar1 = xplm_sys::xplm_Texture_WeatherRadar1 as i32,

    /// The copilot-side weather radar display.
    WeatherRadar2 = xplm_sys::xplm_Texture_WeatherRadar2 as i32,
}

impl<R: Rotation, P: Phase> GraphicsContext<'_, R, P> {
    /// Draws a stock simulator texture stretched or compressed to fill `rect` exactly.
    ///
    /// `tint` is multiplied into the texture, as in [`GraphicsContext::draw_image`]. The
    /// rectangle is a `Rect<i32>` because the entry point behind this takes four `int`s, where
    /// the atlas draw-ins take four `float`s.
    ///
    /// A rotation does not take this command away: the header's list of calls that need an
    /// axis-aligned rectangle - scissors, touch zones, `draw_calls`, the SVT and map draw-ins -
    /// does not include the texture sources, so a radar page can be drawn from a `Rotated`
    /// surface.
    ///
    /// ```rust
    /// # use xplm::geometry::Rect;
    /// # use xplm::panel::{Color, GraphicsContext, TextureSource, Unrotated};
    /// # fn frame(g: &mut GraphicsContext<'_, Unrotated>) {
    /// g.draw_texture_in(
    ///     TextureSource::WeatherRadar1,
    ///     Color::WHITE,
    ///     Rect::from_left_top_right_bottom(20, 220, 220, 20),
    /// );
    /// # }
    /// ```
    pub fn draw_texture_in(&mut self, tex: TextureSource, tint: Color, rect: Rect<i32>) {
        unsafe {
            xplm_sys::XPLMTextureSourceDrawIn(
                tex as c_int,
                tint.as_raw(),
                rect.left(),
                rect.top(),
                rect.right(),
                rect.bottom(),
            );
        }
    }

    /// [`GraphicsContext::draw_texture_in`] onto an arbitrary triangle-strip mesh, in the same
    /// shape as [`GraphicsContext::draw_image_mesh`] - and since texture coordinates are always
    /// relative to the texture being drawn, one `&[TextureVertex]` serves both.
    ///
    /// `mesh` must be at least three vertices, asserted in a debug build as it is there.
    pub fn draw_texture_mesh(&mut self, tex: TextureSource, tint: Color, mesh: &[TextureVertex]) {
        debug_assert!(
            mesh.len() >= 3,
            "draw_texture_mesh: {} vertices, a triangle strip needs at least 3",
            mesh.len()
        );
        unsafe {
            xplm_sys::XPLMTextureSourceDrawMesh(
                tex as c_int,
                tint.as_raw(),
                TextureVertex::as_sys(mesh),
                TextureVertex::count(mesh),
            );
        }
    }
}

// The variants' discriminants come from the SDK's constants, so what is worth pinning is those
// constants against the numbers the header writes beside them: a header change here would move
// every draw to the other pilot's display, and nothing at run time could tell them apart.
static_assert!(xplm_sys::xplm_Texture_WeatherRadar1 as i32 == 0);
static_assert!(xplm_sys::xplm_Texture_WeatherRadar2 as i32 == 1);
