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
//! Two things here are not a frame: a [`Font`](crate::panel::Font) and a
//! [`TextureAtlas`](crate::panel::TextureAtlas). A font's handle, its faces, its metrics and its
//! measurements need no surface, and neither does filling an atlas with images or baking it, so
//! both belong in [`Plugin::start`](crate::plugin::Plugin::start), where reading art off disk
//! does. Only painting needs the surface a callback is handed.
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
//! That list is X-Plane's, and it is the whole rule: nothing else here cares about rotation. A
//! [`TextureSource`](crate::panel::TextureSource) is drawn into a rectangle but is not one of the
//! six, and a stencil mask clips to a shape rather than to an axis, so both halves of that family -
//! recording a mask and drawing through one - work while a rotation is in effect.
//!
//! [`rotate`]: crate::panel::GraphicsTransform::rotate
//!
//! # Phases
//!
//! The other marker on a surface is what that surface is being used *for*, and every state of it
//! takes commands away rather than giving any back.
//! [`Drawing`](crate::panel::Drawing) is a callback's own surface and
//! every scope's: painting into the state currently in force.
//! [`MaskSetup`](crate::panel::MaskSetup) is what
//! [`setup_stencil_mask`] hands its closure while geometry marks stencil bits instead of painting,
//! and the commands that may not run in the middle of that pair - selecting a mask, erasing them
//! all - are not part of it, which is how X-Plane's two "may not be called between
//! `XPLMBeginSetupStencilMask` and `XPLMEndSetupStencilMask`" become unwritable.
//!
//! [`setup_stencil_mask`]: crate::panel::GraphicsContext::setup_stencil_mask
//!
//! # Atlas states
//!
//! An atlas is either being filled or baked, and most of its routines say which of the two they
//! require - and because X-Plane defines **no return value** for a call made on the wrong side
//! of that line, there is nothing to check at the call. So the two halves are two types:
//! [`TextureAtlas`](crate::panel::TextureAtlas) takes images,
//! [`bake`](crate::panel::TextureAtlas::bake) answers
//! [`TextureAtlasBaked`](crate::panel::TextureAtlasBaked), which takes no more images, and a
//! draw command accepts nothing else.
//!
//! # Call-site and threading
//!
//! Everything here is "main thread, in callbacks" except
//! [`Color::rgba`](crate::panel::Color::rgba), which X-Plane marks thread-safe. Nothing
//! else is `Send` or `Sync`. For the calls that create or measure - fonts and atlases, what they
//! are made of and what they measure - "in callbacks" is X-Plane's way of saying the main
//! thread: they answer from [`Plugin::start`](crate::plugin::Plugin::start) like `Window::new`
//! does, and a handle carries the same `internal::SameThread` guard the crate's other handles
//! do.
//!
//! A [`TouchZone`](crate::panel::TouchZone) and its handler split the rule in two: registering
//! the handler is thread-safe, so it can be done while the device is being wired up from anywhere,
//! and every call to it is main-thread and inside the coordinate space of the frame that declared
//! the zone it fires for.
//!
//! A [`RetainedDrawing`](crate::panel::RetainedDrawing) follows the fonts and atlases it was drawn
//! from: making one is allowed anywhere the creates are, including a flight loop or
//! [`Plugin::start`](crate::plugin::Plugin::start), and replaying one is a draw call like any
//! other.
//!
//! An [`SvtDisplay`](crate::panel::SvtDisplay) and a [`MapDisplay`](crate::panel::MapDisplay)
//! split the same way: created at start-up, where each begins loading terrain tiles, and drawn from
//! a callback. A map adds a third kind of call - its projection and scale queries are valid outside
//! a callback, from a click handler or a flight loop - so they are methods on the display.

use std::mem;
use std::num::NonZeroU32;
use std::os::raw::c_int;

mod atlas;
mod context;
mod fonts;
mod imgui;
mod map_display;
mod primitives;
mod retained;
mod stencil;
mod svt;
mod texture_source;
mod touch;
mod transform;

pub use atlas::{
    grid_cell, AtlasState, Baked, ImageIndex, ImagePlacement, TextureAtlas, TextureAtlasBaked,
    Unbaked,
};
pub use context::{
    ClipTarget, Drawing, GraphicsContext, MaskSetup, Phase, Recording, Rotated, Rotation, Unrotated,
};
pub use fonts::{CharSet, Font, FontMetrics, Justification, TextDrawParams};
pub use imgui::{DrawCall, Mesh, PanelTexture};
pub use map_display::{
    EgpwsStyle, MapCustomData, MapDisplay, MapDrawInfo, MapLayers, MapOptions, MapOrientation,
    MapOverlay, MapRose,
};
pub use retained::{
    Anywhere, PlaceUnrotated, RecordingError, ReplayMarker, ReplayableAt, RetainedDrawing,
};
pub use svt::{HsiSource, SimSide, SvtCustomData, SvtDisplay, SvtFeatures, SvtOptions};
pub use texture_source::TextureSource;
pub use touch::{MouseButton, TouchEvent, TouchHandler, TouchZone, TouchZoneKind};
pub use transform::{GraphicsTransform, TransformError};

// The two pieces a device handle needs to register a touch handler: the boxed closure's address
// is the `refcon`, and the trampoline is the callback X-Plane is given. They live here with the
// event they decode, and only `avionics` reaches them - which is the only thing that can own a
// panel-graphics screen today.
pub(crate) use touch::{touch_event_hook, TouchRegistration};

/// Sealing for the marker traits: the state sets are exhaustive, so nothing outside this
/// crate can widen which commands a surface has.
mod private {
    pub trait Sealed {}
}

/// The failures this module reports: an operation X-Plane could not perform, a string this
/// crate could not hand to C, art it would not take or did not match the dimensions it came
/// with, a size that cannot fit a `c_int`, and a mesh batch that reaches outside the mesh it was
/// given.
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
        /// The SDK call that failed, as X-Plane spells it.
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
    /// Only reachable with absurd values - the raw-pixel forms check their buffer length first,
    /// and no buffer that long exists - but the alternative is a wrap that hands X-Plane a
    /// negative size, which is the bug the argument type exists to prevent.
    #[error("{argument} must fit in a signed 32-bit int, got {value}")]
    TooLarge {
        /// Which argument was too big, named as the method spells it.
        argument: &'static str,
        /// The value that could not be expressed.
        value: u64,
    },

    /// A scale that cannot describe a view. X-Plane requires the pixels-per-degree scale of a
    /// synthetic-vision display to be greater than zero, and `NaN` or an infinity has no scale to
    /// draw at either. Checked before the call, because the alternative is a display that shows
    /// nothing and reports nothing that explains it.
    #[error("{argument} must be a finite number greater than zero, got {value}")]
    BadScale {
        /// Which argument was refused, named as the method spells it.
        argument: &'static str,
        /// The value that could not be used.
        value: f32,
    },

    /// A map's scale pair that cannot describe a view. The rose radius and the range are the same
    /// distance twice, so a zero on either side leaves the world-to-panel conversion nothing to
    /// divide by. A range of zero nautical miles puts every place on earth the same distance from
    /// the map's center. A `NaN` or an infinity is not a distance at all. Checked where the pair is
    /// built, because a draw has nothing to report with.
    #[error("a map's rose must be more than zero both ways: got {radius_px} px for {range_nm} nm")]
    BadRose {
        /// The pixel radius that was refused.
        radius_px: i32,
        /// The range in nautical miles that was refused.
        range_nm: f32,
    },

    /// The `XPLMTextureAtlasAddImage` family answered -1: "the image could not be loaded",
    /// which is all it says about why. The raw-pixel forms answer the same, and a buffer that
    /// reached them matched its dimensions, so there is nothing further to carry either.
    #[error("the atlas would not load that image")]
    ImageLoadFailed,

    /// A raw-pixel buffer whose length is not the `width * height * 4` X-Plane would read.
    ///
    /// The entry points take a pointer and dimensions and no length, so this is checked before
    /// anything is sent: a short buffer is an out-of-bounds read inside the simulator rather
    /// than a rejected call, and nothing about it would be logged. All four numbers are in the
    /// message because that is the difference between a bug report and a mystery.
    #[error("{provided} bytes of RGBA were given; a {width}x{height} image needs {expected}")]
    BufferSizeMismatch {
        /// Bytes the buffer actually holds.
        provided: usize,
        /// Bytes X-Plane would have read. `usize::MAX` for dimensions whose product exceeds any
        /// addressable buffer, which is still the same answer: not the buffer you gave.
        expected: usize,
        /// The width the buffer was added at.
        width: u32,
        /// The height the buffer was added at.
        height: u32,
    },

    /// Vertex data whose length is not a whole number of vertices. Each one is five floats, so a
    /// length with a remainder cannot be read as vertices: `vertices.len() / 5` would describe
    /// fewer of them than the slice holds, and the last two or three floats would go unused
    /// without a trace. Checked per call, because it is one comparison.
    #[error("{floats} floats of vertex data, which is not a whole number of 5-float vertices")]
    MeshNotStrided {
        /// Floats the slice holds.
        floats: usize,
    },

    /// A batch whose index window reaches outside the mesh's indices. `XPLMDrawCalls` uses
    /// `idx_offset` and `element_count` as given, and the window is the part of the plugin's own
    /// buffer X-Plane reads on the way to uploading it, so it is checked before anything is
    /// dispatched. The batch is named because a frame with two hundred of them is not helped by
    /// "an offset is bad", and because a refused call draws nothing, the first offender is the
    /// whole answer.
    #[error("batch {index} wants {given} {what}, and the mesh has {limit}")]
    BatchOutOfRange {
        /// Which batch, counting from zero in the order it was given.
        index: usize,
        /// Which buffer the window was read against, as the field spells it.
        what: &'static str,
        /// Where the window ends. Added in `u64`, so two large offsets cannot wrap into a
        /// comparison that passes.
        given: u64,
        /// How long that buffer is.
        limit: usize,
    },

    /// A batch whose index count is not a multiple of three. X-Plane states it as a requirement -
    /// "must be a multiple of 3 for triangles" - and does not enforce it, so a count of four
    /// would be sent and answered however GL likes. Zero is allowed, because that is documented as
    /// producing no output rather than as an error.
    #[error("batch {index} has {element_count} indices, which is not a whole number of triangles")]
    BatchNotTriangles {
        /// Which batch, counting from zero in the order it was given.
        index: usize,
        /// The count that is not a multiple of three.
        element_count: u32,
    },

    /// A batch that fetches a vertex outside the mesh's vertices. `XPLMDrawCalls` adds
    /// `vtx_offset` to every index it reads, and the sum is what the vertex assembler indexes
    /// with. Out of range, the driver reads past its own copy of the vertex buffer, and nothing
    /// can be reported afterwards. [`GraphicsContext::draw_calls`] checks every fetch and
    /// answers with this error; [`GraphicsContext::draw_calls_unchecked`] skips the scan.
    ///
    /// The batch, the index, the offset and the vertex count are all named, because a frame with
    /// two hundred batches is not helped by "an index is bad".
    #[error(
        "batch {index} fetches index {value} plus vtx_offset {vtx_offset} = {fetch}, and the \
             mesh has {limit} vertices"
    )]
    BatchFetchOutOfRange {
        /// Which batch, counting from zero in the order it was given.
        index: usize,
        /// The index value the batch fetched.
        value: u16,
        /// The offset `XPLMDrawCalls` adds to every index the batch fetches.
        vtx_offset: u32,
        /// The sum `XPLMDrawCalls` fetches with. Added in `u64`, so a large index and a large
        /// offset cannot wrap into a comparison that passes.
        fetch: u64,
        /// How many vertices the mesh has.
        limit: u64,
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
    /// `XPLMMakeColor`, which X-Plane marks **thread-safe** - the only call here that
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

/// A position in panel coordinates with the point of an image that lands on it, for the two
/// textured mesh commands.
///
/// This is `XPLMTextureVertex_t`; see [`Vertex`] on the layout. The texture coordinates are
/// always relative to the image being drawn, never to the atlas sheet it happened to be packed
/// into, which is why one array of these serves both
/// [`draw_image_mesh`](crate::panel::GraphicsContext::draw_image_mesh) and
/// [`draw_texture_mesh`](crate::panel::GraphicsContext::draw_texture_mesh).
#[derive(Debug, Default, Copy, Clone, PartialEq)]
#[repr(C)]
pub struct TextureVertex {
    /// Horizontal position in panel coordinates, pixels.
    pub x: f32,
    /// Vertical position in panel coordinates, pixels.
    pub y: f32,
    /// Horizontal texture coordinate, 0.0 at the image's left edge to 1.0 at its right.
    pub s: f32,
    /// Vertical texture coordinate, 0.0 at the image's bottom edge to 1.0 at its top.
    pub t: f32,
}

// All three vertex types go to X-Plane by pointer, so the layout is an obligation: `repr(C)`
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

static_assert!(mem::size_of::<TextureVertex>() == mem::size_of::<xplm_sys::XPLMTextureVertex_t>());
static_assert!(
    mem::align_of::<TextureVertex>() == mem::align_of::<xplm_sys::XPLMTextureVertex_t>()
);
static_assert!(
    mem::offset_of!(TextureVertex, x) == mem::offset_of!(xplm_sys::XPLMTextureVertex_t, x)
);
static_assert!(
    mem::offset_of!(TextureVertex, y) == mem::offset_of!(xplm_sys::XPLMTextureVertex_t, y)
);
static_assert!(
    mem::offset_of!(TextureVertex, s) == mem::offset_of!(xplm_sys::XPLMTextureVertex_t, s)
);
static_assert!(
    mem::offset_of!(TextureVertex, t) == mem::offset_of!(xplm_sys::XPLMTextureVertex_t, t)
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

impl TextureVertex {
    /// See [`Vertex::as_sys`].
    fn as_sys(vertices: &[TextureVertex]) -> *const xplm_sys::XPLMTextureVertex_t {
        vertices.as_ptr().cast()
    }

    /// See [`Vertex::count`]. Both mesh commands ask for at least three vertices, which the
    /// callers assert about before this runs.
    fn count(vertices: &[TextureVertex]) -> c_int {
        vertices.len() as c_int
    }
}

/// How many bytes one pixel of RGBA is, in the layout every raw-pixel entry point assumes:
/// "All images are stored as RGBA, 4 bytes per pixel", rows ordered top to bottom.
pub(crate) const BYTES_PER_PIXEL: usize = 4;

/// How many bytes X-Plane reads from a raw-pixel buffer of `width` x `height`, or `None` when
/// that many bytes cannot exist in one buffer.
///
/// The arithmetic is checked because the alternative is the one failure mode this precondition
/// exists to reject: a `* 4` that wrapped into a plausible expectation would wave a wrong-sized
/// buffer through. Both atlas adds take raw pixels with no length parameter and proceed from the
/// dimensions they were given, and so does 4.4's other raw-pixel entry point, so this is the one
/// place that number is written and no caller of it can disagree about what is demanded.
pub(crate) fn rgba_buffer_len(width: u32, height: u32) -> Option<usize> {
    let bytes = u64::from(width)
        .checked_mul(u64::from(height))?
        .checked_mul(BYTES_PER_PIXEL as u64)?;
    usize::try_from(bytes).ok()
}

/// Checks a raw-pixel buffer against the dimensions it is used with, before either reaches
/// X-Plane. See [`TextureAtlas::add_image`] and [`PanelTexture::new`] for why the length is
/// checked here rather than left to the simulator.
pub(crate) fn check_rgba_len(
    rgba: &[u8],
    width: NonZeroU32,
    height: NonZeroU32,
) -> Result<(), Error> {
    // Every dimension X-Plane can be told about multiplies out to a byte count that fits a
    // `usize` on a 64-bit host, and on any host where one does not, no `&[u8]` can be that long
    // either - so the ceiling is the truthful single number for "more than this buffer".
    let expected = rgba_buffer_len(width.get(), height.get()).unwrap_or(usize::MAX);
    if rgba.len() == expected {
        Ok(())
    } else {
        Err(Error::BufferSizeMismatch {
            provided: rgba.len(),
            expected,
            width: width.get(),
            height: height.get(),
        })
    }
}

#[cfg(test)]
mod tests;
