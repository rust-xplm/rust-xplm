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

//! Panel graphics: X-Plane's 2-D drawing toolkit for avionics screens and instrument
//! panels (wraps the PANEL GRAPHICS section of `XPLMPanelGraphics.h`, which the SDK
//! added in 4.4, so the whole module needs `xplm440`).
//!
//! A device whose content type is [`PanelGraphics`](crate::avionics::PanelGraphics) is
//! handed one of these surfaces inside its draw hooks and paints into it. It is not
//! [`crate::graphics`]' OpenGL drawing: the toolkit buffers primitives and X-Plane renders
//! them at the end of the callback, so no GL state is touched and none of `graphics`'
//! routines mean anything here. Positions are panel coordinates - X to the right, Y upward,
//! the origin the device's own.
//!
//! The one thing here that is not a frame is a [`Font`](crate::panel::Font): the handle, its
//! faces, its metrics and its measurements need no surface, so they belong in
//! [`Plugin::start`](crate::plugin::Plugin::start), where reading a font file off disk does.
//! Only painting needs the surface a callback is handed.
//!
//! # Two types
//!
//! [`GraphicsContext`](crate::panel::GraphicsContext) is the surface, and every drawing
//! command is a method on it. [`GraphicsTransform`](crate::panel::GraphicsTransform) is a
//! scoped change to the state that surface draws with - translate, rotate, scale, clip -
//! and it draws nothing: [`perform`](crate::panel::GraphicsTransform::perform) pushes,
//! replays what the scope recorded, runs a closure and pops. Painting with an operation
//! that was recorded but never applied does not compile.
//!
//! Neither type has a public constructor, which is what makes three documented rules
//! type-level facts with no runtime state watching them: painting happens in a callback (a
//! surface is a borrow of a value this crate owns for exactly one), the API is
//! main-thread-only (`!Send`, and nowhere else to get one), and no rotation can be in force
//! unless the value you hold says so.
//!
//! # Rotation
//!
//! While a rotation is in effect, "you may not use any routine that works with an
//! axis-aligned rectangle - scissors, touch zones, `XPLMDrawCalls`, and the SVT and map
//! draw-ins", "decided by whether you called this function, not by the angle you passed" -
//! so a rotation of zero degrees counts. [`rotate`] yields a `Rotated` scope, whose closure
//! gets a `Rotated` surface, on which those commands are not part of the type.
//! Setting a clip and *then* rotating stays legal.
//!
//! [`rotate`]: crate::panel::GraphicsTransform::rotate
//!
//! # Call-site and threading
//!
//! Everything here is "main thread, in callbacks" except
//! [`Color::rgba`](crate::panel::Color::rgba), which the header marks thread-safe. Nothing
//! else is `Send` or `Sync`. For the calls that create or measure - fonts, their faces and
//! their numbers - "in callbacks" is X-Plane's way of saying the main thread: they answer from
//! [`Plugin::start`](crate::plugin::Plugin::start) like `Window::new` does, and a handle
//! carries the same `internal::SameThread` guard the crate's other handles do.

use std::mem;
use std::os::raw::c_int;

mod context;
mod fonts;
mod primitives;
mod transform;

pub use context::{ClipTarget, Drawing, GraphicsContext, Phase, Rotated, Rotation, Unrotated};
pub use fonts::{CharSet, Font, FontMetrics, Justification, TextDrawParams};
pub use transform::{GraphicsTransform, TransformError};

/// Sealing for the marker traits: the state sets are exhaustive, so nothing outside this
/// crate can widen which commands a surface has.
mod private {
    pub trait Sealed {}
}

/// The failures this module reports: an operation X-Plane could not perform, and a string
/// this crate could not hand to C.
///
/// What is deliberately not here is a rejected coordinate or scale factor: that is
/// [`TransformError`], a bad argument rather than a failed operation, and `Copy` along with
/// it.
///
/// [`TransformError`]: crate::panel::TransformError
#[derive(thiserror::Error, Debug, Clone)]
pub enum Error {
    /// An `XPLMCreate*` call answered a null handle, which is that operation having failed.
    /// None of them documents a null or gives a reason, so the message names the operation
    /// and stops there.
    #[error("{call} failed")]
    Failed {
        /// The SDK call that failed, as it is spelled in the header.
        call: &'static str,
    },

    /// A string with an interior NUL, which cannot reach X-Plane at all. One variant covers
    /// every place this module crosses a string - paths, font faces, drawn and measured
    /// text - because they fail the same way at the same boundary.
    #[error("string contains a NUL and cannot be passed to the SDK")]
    InvalidString(#[from] std::ffi::NulError),

    /// `XPLMFontAddFace` answered 0: the face could not be loaded. X-Plane sends the reason
    /// to the plugin's error callback and Log.txt and leaves the font exactly as it was, so
    /// this carries no detail, and another path can be tried.
    #[error("the font would not load that face")]
    FaceLoadFailed,

    /// A width or count that cannot be expressed as the positive `c_int` X-Plane asks for.
    /// Only reachable with absurd values, but the alternative is a wrap that hands X-Plane a
    /// negative one.
    #[error("{argument} must fit in a signed 32-bit int, got {value}")]
    TooLarge {
        /// Which argument was too big, named as the method spells it.
        argument: &'static str,
        /// The value that could not be expressed.
        value: u64,
    },
}

/// Runs one panel-graphics frame: builds the root surface, lends a borrow of it to `f`,
/// and releases it afterwards.
///
/// The only place a [`GraphicsContext`] comes from, and not public: the root is the proof
/// that X-Plane put a panel-graphics surface on screen for this frame.
pub(crate) fn panel_drawing<F, R>(f: F) -> R
where
    F: FnOnce(&mut GraphicsContext<'_, Unrotated>) -> R,
{
    // The root's `Drop` re-issues a line cap the callback changed.
    let mut root = GraphicsContext::root();
    f(&mut root)
}

/// A color, packed the way every panel-graphics drawing call wants it.
///
/// The SDK's description of the packing is "ABGR byte order (alpha in the high byte, red
/// in the low byte)". [`Color::rgba`] asks X-Plane for that word; the named constants are
/// the same packing written out, because a `const` cannot call into the simulator.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub struct Color(u32);

impl Default for Color {
    /// [`Color::TRANSPARENT`], the one default that cannot paint anything.
    fn default() -> Self {
        Color::TRANSPARENT
    }
}

impl Color {
    /// Packs four components, each 0.0 to 1.0, into a color.
    ///
    /// `XPLMMakeColor`, which the header marks **thread-safe** - the only call here that
    /// is. X-Plane clamps what is outside 0.0..=1.0, `NaN` included, so this always
    /// answers a color.
    pub fn rgba(r: f32, g: f32, b: f32, a: f32) -> Color {
        Color(unsafe { xplm_sys::XPLMMakeColor(r, g, b, a) })
    }

    /// Fully transparent black: nothing drawn with it leaves a pixel behind.
    pub const TRANSPARENT: Color = Color(0x0000_0000);

    /// Opaque black.
    pub const BLACK: Color = Color(0xFF00_0000);

    /// Opaque white.
    pub const WHITE: Color = Color(0xFFFF_FFFF);

    /// The packed ABGR word, i.e. what the SDK takes.
    pub const fn as_raw(self) -> u32 {
        self.0
    }

    /// The same color as four bytes in `R, G, B, A` order - what `XPLMCreateTexture` and
    /// the raw-pixel atlas adds want ("byte order R, G, B, A per pixel"), the opposite of
    /// the word's own order. A method rather than a transmute, so the platform is not
    /// someone else's problem.
    pub fn to_rgba_bytes(self) -> [u8; 4] {
        self.0.to_le_bytes()
    }
}

/// How a line ends at its first and last vertex.
///
/// X-Plane has no line-cap stack and no way to ask what the cap currently is, so the cap
/// in force is something this crate tracks for you - see
/// [`GraphicsContext::set_line_cap`].
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum LineCap {
    /// Straight edges at the start and end points. The value X-Plane puts in force at the
    /// start of a drawing callback, so it is what a surface here starts with too.
    #[default]
    Butt = xplm_sys::xplm_LineCapButt as i32,
    /// Half circles centered on the start and end points.
    Round = xplm_sys::xplm_LineCapRound as i32,
    /// Half squares centered on the start and end points.
    Square = xplm_sys::xplm_LineCapSquare as i32,
}

/// A position in panel coordinates, in pixels.
///
/// This is `XPLMVertex_t`, laid out like it (asserted below), because slices of it are
/// handed to X-Plane as that struct's own pointer.
#[derive(Debug, Default, Copy, Clone, PartialEq)]
#[repr(C)]
pub struct Vertex {
    /// Horizontal position in panel coordinates, pixels.
    pub x: f32,
    /// Vertical position in panel coordinates, pixels.
    pub y: f32,
}

/// A position with its own color, for the gradient forms of the primitives. Colors are
/// interpolated across the primitive between the vertices.
///
/// This is `XPLMVertexColor_t`; see [`Vertex`] on the layout.
#[derive(Debug, Default, Copy, Clone, PartialEq)]
#[repr(C)]
pub struct VertexColor {
    /// Horizontal position in panel coordinates, pixels.
    pub x: f32,
    /// Vertical position in panel coordinates, pixels.
    pub y: f32,
    /// The color of this vertex, interpolated to its neighbours.
    pub color: Color,
}

// Both vertex types go to X-Plane by pointer, so the layout is an obligation: `repr(C)`
// with the same field types in the same order pins size, alignment and every offset, and
// asserting all of it turns a future edit into a compile error rather than a wrong pixel.
static_assert!(mem::size_of::<Vertex>() == mem::size_of::<xplm_sys::XPLMVertex_t>());
static_assert!(mem::align_of::<Vertex>() == mem::align_of::<xplm_sys::XPLMVertex_t>());
static_assert!(mem::offset_of!(Vertex, x) == mem::offset_of!(xplm_sys::XPLMVertex_t, x));
static_assert!(mem::offset_of!(Vertex, y) == mem::offset_of!(xplm_sys::XPLMVertex_t, y));

static_assert!(mem::size_of::<VertexColor>() == mem::size_of::<xplm_sys::XPLMVertexColor_t>());
static_assert!(mem::align_of::<VertexColor>() == mem::align_of::<xplm_sys::XPLMVertexColor_t>());
static_assert!(mem::offset_of!(VertexColor, x) == mem::offset_of!(xplm_sys::XPLMVertexColor_t, x));
static_assert!(mem::offset_of!(VertexColor, y) == mem::offset_of!(xplm_sys::XPLMVertexColor_t, y));
static_assert!(
    mem::offset_of!(VertexColor, color) == mem::offset_of!(xplm_sys::XPLMVertexColor_t, color)
);

impl Vertex {
    /// This slice's first vertex, as the pointer type X-Plane's primitives take.
    ///
    /// Sound because the assertions above prove the two layouts identical.
    fn as_sys(vertices: &[Vertex]) -> *const xplm_sys::XPLMVertex_t {
        vertices.as_ptr().cast()
    }

    /// The length X-Plane wants. A vertex count cannot reach `c_int`'s ceiling short of a
    /// multi-gigabyte buffer, and these are per-frame calls, so it widens.
    fn count(vertices: &[Vertex]) -> c_int {
        vertices.len() as c_int
    }
}

impl VertexColor {
    /// See [`Vertex::as_sys`].
    fn as_sys(vertices: &[VertexColor]) -> *const xplm_sys::XPLMVertexColor_t {
        vertices.as_ptr().cast()
    }

    /// See [`Vertex::count`].
    fn count(vertices: &[VertexColor]) -> c_int {
        vertices.len() as c_int
    }
}

#[cfg(test)]
mod tests;
