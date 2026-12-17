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

//! Textured triangle meshes, laid out the way Dear ImGui builds them.
//!
//! [`GraphicsContext::draw_calls`] hands X-Plane one vertex and index buffer plus a list of batches
//! against it. The layout matches `ImDrawData`, so an ImGui frame needs no conversion step.
//! [`Mesh`] is the buffer pair. [`DrawCall`] is one batch: which indices, which texture, which clip
//! rectangle. [`PanelTexture`] is the only texture a batch can name.
//!
//! # Positioning
//!
//! Positions and scissors are panel coordinates under the transform in force. X-Plane flips
//! nothing. ImGui counts from a window's top-left corner with Y downward, so the plugin sets that
//! space up first:
//!
//! ```rust
//! # use xplm::panel::{DrawCall, Error, GraphicsContext, Mesh, Unrotated};
//! # fn frame(
//! #     g: &mut GraphicsContext<'_, Unrotated>,
//! #     mesh: &Mesh<'_>,
//! #     calls: &[DrawCall],
//! #     screen_top: i32,
//! # ) {
//! let left = 0.0f32;
//! let top = screen_top as f32;
//! let batches: Result<(), Error> = g
//!     .transform()
//!     // `translate` and `scale` answer `TransformError`, and `Error` converts from nothing.
//!     // A real draw body propagates both; these two arguments cannot fail.
//!     .translate(left, top)
//!     .expect("a translate of two finite numbers")
//!     .scale(1.0, -1.0)
//!     .expect("a Y flip of -1.0 is not a zero scale")
//!     .perform(|scope| scope.draw_calls(mesh, calls));
//! # let _ = batches;
//! # }
//! ```
//!
//! A Y flip is a scale, and a scale leaves a surface [`Unrotated`], so the code above compiles. A
//! [`rotate`](crate::panel::GraphicsTransform::rotate) would not. Every batch carries its own
//! scissor rectangle, and X-Plane only takes that while the clip is axis-aligned.
//!
//! The transform is the plugin's, so a retained drawing captures the frame and not the window's
//! place. Replay it under the translate for where the window is now.
//!
//! # What a vertex is
//!
//! Five floats per vertex: `pos.x`, `pos.y`, `uv.x`, `uv.y`, then RGBA8 packed into one `uint32_t`
//! with R in the low byte. That is `ImDrawVert`, and X-Plane requires it: "the `vertices` array
//! must be `5 * vertex_count` floats long". [`Mesh`] takes the floats in a slice, so
//! `vertices.len()` must be a multiple of five; a length that is not answers
//! [`Error::MeshNotStrided`] instead of quietly describing fewer vertices than it was given.
//!
//! Vertex colors and texture pixels are straight alpha, not premultiplied. X-Plane says to submit
//! ImGui's own values, which is also what [`Color`](crate::panel::Color) carries: it is packed
//! ABGR, and that word's byte image on a little-endian host is R, G, B, A. So
//! [`Color::to_rgba_bytes`](crate::panel::Color::to_rgba_bytes) spells the fifth field of a vertex
//! the same way [`PanelTexture::new`] wants its pixels.
//!
//! UV coordinates are sampled with a bilinear filter, clamp-to-edge, and no mipmaps. A UV outside
//! `[0, 1]` reads an edge texel.
//!
//! # Scissor
//!
//! [`DrawCall::scissor`] is two opposite corners, `{x1, y1, x2, y2}`, in the same space as the
//! vertices. That is ImGui's `ClipRect`, and it is handed over as it came: the two corners are
//! called opposite, not lower-left and upper-right, so no order is assumed. X-Plane intersects it
//! with the scissor already in force, so a batch can narrow the clip and cannot escape it. A
//! rectangle with no width or no height draws nothing. X-Plane saves the scissor state on entry and
//! restores it on exit, so later calls in the same frame are unaffected.
//!
//! # Textures
//!
//! A batch names a texture made by `XPLMCreateTexture`. X-Plane's words on the alternatives:
//! "passing anything else (an `XPLMTextureAtlasRef`, say) is undefined behavior, not a no-op". A
//! [`DrawCall`] cannot hold one, because its texture is an [`Rc`]`<`[`PanelTexture`]`>`.
//!
//! Creating and destroying a texture is legal anywhere on the main thread, inside a draw callback
//! included: "It is safe to create and destroy textures every frame." One rule needs keeping: "Do
//! not destroy a texture that a retained drawing still uses - destroy the retained drawing first."
//! A recording keeps a reference to every texture it was given, as it does for fonts and atlases.
//! So a plugin cannot drop one too early by accident.
//!
//! # Two tiers of checking
//!
//! A batch is made of offsets, and X-Plane uses them unchecked. It "draws `element_count` indices
//! starting at `idx_offset`", and adds `vtx_offset` to each index it fetches. So both
//! [`GraphicsContext::draw_calls`] and [`GraphicsContext::draw_calls_unchecked`] check whatever
//! one integer comparison per batch can settle. A count that will not fit a `c_int` is refused as
//! the rest of this module refuses one.
//!
//! One bad batch fails the whole call and nothing is drawn. Skipping it instead would leave a frame
//! with a hole in it, which looks like a bug in the plugin's own drawing.
//!
//! The two methods differ in what they do with the index values.
//! [`GraphicsContext::draw_calls`] scans every one of them, and an index that fetches outside the
//! vertices answers [`Error::BatchFetchOutOfRange`], naming the batch, the index and the vertex
//! count.
//!
//! [`GraphicsContext::draw_calls_unchecked`] skips the scan. `XPLMDrawCalls` "uploads the mesh
//! only once" and passes both buffers to GL as they are, so the fetch is the GPU's: an index
//! outside the vertices is the driver reading past its own copy. It faults, and no `Err` can
//! report it afterwards. One comparison per index is cheap, but a frame's draw list runs to
//! thousands of them, so the call exists for indices from a known in-range source, such as
//! ImGui's own graphics backend. Hand-rolled batches are the case that is not, so the call is
//! `unsafe` and the obligation is written on it.
//!
//! A debug build runs the scan even for the unchecked call, and panics naming the batch, the
//! index and the count. It is a development aid, not a second contract: the release build has no
//! scan, so the obligation and the `unsafe` stand either way.

use super::context::{ClipTarget, GraphicsContext, Unrotated};
use super::retained::Resource;
use super::Error;
use crate::internal::SameThread;
use std::num::NonZeroU32;
use std::os::raw::{c_int, c_void};
use std::ptr::NonNull;
use std::rc::Rc;

/// Floats per vertex: position, texture coordinates and one packed color.
const FLOATS_PER_VERTEX: usize = 5;

/// A texture a [`DrawCall`] can bind.
///
/// This is the handle `XPLMCreateTexture` answers, and X-Plane accepts nothing else for a batch.
/// It is released by `XPLMDestroyTexture` in [`Drop`].
///
/// The pixels are RGBA8, read top-to-bottom, "with byte order R, G, B, A per pixel".
/// [`Color::to_rgba_bytes`](crate::panel::Color::to_rgba_bytes) hands back four bytes in that
/// order.
///
/// Any width and height are accepted: "including non-power-of-two and 1-pixel-wide strips". That is
/// a statement about powers of two, not about zero, so the dimensions are `NonZeroU32` like every
/// other size in this module.
#[derive(Debug)]
pub struct PanelTexture {
    /// Never null: [`PanelTexture::new`] refuses the null `XPLMCreateTexture` can answer, so a
    /// batch hands this over without checking it.
    handle: NonNull<c_void>,
    /// Debug-build guard for the main-thread rule; see `internal::SameThread`. Creating and
    /// destroying are legal anywhere in a callback, which is why a texture can be made inside the
    /// draw that uses it.
    created_on: SameThread,
}

impl PanelTexture {
    /// Creates a texture from RGBA8 pixels.
    ///
    /// # Errors
    ///
    /// [`Error::BufferSizeMismatch`] unless `rgba` is exactly `width * height * 4` bytes.
    /// `XPLMCreateTexture` is given a pointer and two dimensions, so the slice's length is gone by
    /// the time it is called. X-Plane reads the number of bytes its own signature implies. A
    /// short buffer is an out-of-bounds read inside the simulator, not a rejected call.
    /// Nothing is created on the way out, so a refusal leaves no handle to destroy.
    ///
    /// [`Error::TooLarge`] for a dimension that cannot be expressed as the positive `c_int`
    /// X-Plane takes.
    ///
    /// [`Error::Failed`] naming `XPLMCreateTexture` if X-Plane answers a null handle.
    pub fn new(rgba: &[u8], width: NonZeroU32, height: NonZeroU32) -> Result<Self, Error> {
        super::check_rgba_len(rgba, width, height)?;
        let (width, height) = (
            positive(u64::from(width.get()), "width")?,
            positive(u64::from(height.get()), "height")?,
        );
        let created_on = SameThread::capture();
        let handle =
            NonNull::new(unsafe { xplm_sys::XPLMCreateTexture(rgba.as_ptr(), width, height) })
                .ok_or(Error::Failed {
                    call: "XPLMCreateTexture",
                })?;
        Ok(PanelTexture { handle, created_on })
    }
}

impl Drop for PanelTexture {
    fn drop(&mut self) {
        self.created_on
            .assert_same("panel::PanelTexture (XPLMDestroyTexture)");
        unsafe { xplm_sys::XPLMDestroyTexture(self.handle.as_ptr()) };
    }
}

impl Resource for PanelTexture {}

/// One batch of an index buffer to draw: where to start, how far to go, and under what clip.
///
/// The three counts are X-Plane's own numbers, used as given, which is why
/// [`GraphicsContext::draw_calls`] checks them against the [`Mesh`] before dispatching anything.
/// They are `u32` rather than the `int`s of `XPLMDrawCall_t`. A negative `idx_offset` is outside
/// the buffer by definition. A negative `element_count` is not a count, so that half of the type
/// carries no meaning. Zero is meaningful and allowed: "Zero is allowed and
/// produces no output". Crossing to C is a checked conversion, so a value above `i32::MAX` answers
/// [`Error::TooLarge`] rather than arriving as one of the negatives the type exists to prevent.
#[derive(Debug, Clone)]
pub struct DrawCall {
    /// The texture to bind. X-Plane accepts only a `PanelTexture` handle here. The `Rc` is what a
    /// recording takes its reference from, as the fonts and atlases are.
    pub texture: Rc<PanelTexture>,

    /// The clip rectangle: two opposite corners, `{x1, y1, x2, y2}`, in the same space as the
    /// vertices. ImGui's `ClipRect` as it came, intersected with the scissor already in force.
    pub scissor: [f32; 4],

    /// First index of [`Mesh::indices`] to use.
    pub idx_offset: u32,

    /// How many indices to consume. Must be a multiple of three, because a triangle is three
    /// indices. Zero draws nothing.
    pub element_count: u32,

    /// Added to every index this batch fetches, which lets one [`Mesh`] hold several sub-meshes
    /// whose indices are written from their own start. Matches `glDrawElementsBaseVertex`.
    pub vtx_offset: u32,
}

impl DrawCall {
    /// The `XPLMDrawCall_t` for this batch, after its window and its triangle count are checked
    /// against `mesh`. `index` is the batch's position in the list, which is what the errors name.
    fn to_raw(&self, mesh: &Mesh<'_>, index: usize) -> Result<xplm_sys::XPLMDrawCall_t, Error> {
        // The window X-Plane reads out of the index buffer. Added in `u64` so that the sum of two
        // large `u32`s cannot wrap into a passing comparison.
        let end = u64::from(self.idx_offset) + u64::from(self.element_count);
        let limit = mesh.indices.len() as u64;
        if end > limit {
            return Err(Error::BatchOutOfRange {
                index,
                what: "indices",
                given: end,
                limit: mesh.indices.len(),
            });
        }
        if !self.element_count.is_multiple_of(3) {
            return Err(Error::BatchNotTriangles {
                index,
                element_count: self.element_count,
            });
        }
        Ok(xplm_sys::XPLMDrawCall_t {
            tex_ref: self.texture.handle.as_ptr(),
            scissors: self.scissor,
            idx_offset: positive(u64::from(self.idx_offset), "idx_offset")?,
            element_count: positive(u64::from(self.element_count), "element_count")?,
            vtx_offset: positive(u64::from(self.vtx_offset), "vtx_offset")?,
        })
    }
}

/// The vertex and index buffers one or more [`DrawCall`]s share.
///
/// Both counts X-Plane reads are taken from the slice lengths, so the C struct cannot disagree with
/// the buffers it points at. That is all of `XPLMMesh_t`'s documented precondition, and it is
/// unnameable here. The offsets and index values in a [`DrawCall`] are the part that can still
/// disagree, so they are checked.
#[derive(Debug, Clone, Copy)]
pub struct Mesh<'a> {
    /// Vertex data, five floats per vertex: `pos.x`, `pos.y`, `uv.x`, `uv.y`, then the packed
    /// color. Its length must be a multiple of five.
    pub vertices: &'a [f32],

    /// Triangle indices, 16-bit unsigned, which is `ImDrawIdx` at its default.
    pub indices: &'a [u16],
}

impl Mesh<'_> {
    /// The `XPLMMesh_t` X-Plane reads.
    ///
    /// # Errors
    ///
    /// [`Error::MeshNotStrided`] for a vertex slice that is not a whole number of vertices, and
    /// [`Error::TooLarge`] for a count that cannot be expressed as the positive `c_int` X-Plane
    /// takes.
    fn to_raw(self) -> Result<xplm_sys::XPLMMesh_t, Error> {
        if !self.vertices.len().is_multiple_of(FLOATS_PER_VERTEX) {
            return Err(Error::MeshNotStrided {
                floats: self.vertices.len(),
            });
        }
        Ok(xplm_sys::XPLMMesh_t {
            vertex_count: positive(
                (self.vertices.len() / FLOATS_PER_VERTEX) as u64,
                "vertex_count",
            )?,
            vertices: self.vertices.as_ptr(),
            index_count: positive(self.indices.len() as u64, "index_count")?,
            indices: self.indices.as_ptr(),
        })
    }

    /// Checks that every index in one batch's window, plus that batch's `vtx_offset`, stays
    /// within the mesh's vertices.
    ///
    /// The window was already checked by [`DrawCall::to_raw`], so the slice below is in bounds;
    /// what is left is the values inside it. The scan runs while the batches are being converted,
    /// so a refused batch is answered at the call, before X-Plane is reached, rather than in the
    /// driver on a user's machine.
    fn check_draw_call_indices(&self, call: &DrawCall, batch: usize) -> Result<(), Error> {
        let vertices = (self.vertices.len() / FLOATS_PER_VERTEX) as u64;
        let start = call.idx_offset as usize;
        let end = start + call.element_count as usize;
        for value in &self.indices[start..end] {
            // The sum is added in `u64`, so a large index and a large `vtx_offset` cannot wrap
            // into a comparison that passes.
            let fetch = u64::from(*value) + u64::from(call.vtx_offset);
            if fetch >= vertices {
                return Err(Error::BatchFetchOutOfRange {
                    index: batch,
                    value: *value,
                    vtx_offset: call.vtx_offset,
                    fetch,
                    limit: vertices,
                });
            }
        }
        Ok(())
    }
}

impl<P: ClipTarget> GraphicsContext<'_, Unrotated, P> {
    /// Draws `calls` against `mesh`, one GPU dispatch per batch and one mesh upload.
    ///
    /// X-Plane takes this while drawing, so it is a method on the surface: from a draw callback,
    /// or while recording a retained drawing. It is not available under a rotation. Every batch
    /// carries a scissor rectangle, and X-Plane asks for an axis-aligned clip to put them in - the
    /// same rule [`GraphicsContext::draw_svt`] and [`GraphicsContext::draw_map`] follow. A
    /// recording that contains one is therefore only replayable where no rotation is in effect; see
    /// [`PlaceUnrotated`](crate::panel::PlaceUnrotated).
    ///
    /// An empty `calls` is what X-Plane calls a no-op: `inCount = 0`. A batch whose
    /// `element_count` is zero is a no-op for that batch.
    ///
    /// Every index in every batch is checked against the mesh's vertices, and one that fetches
    /// outside them refuses the call with [`Error::BatchFetchOutOfRange`]. The scan is one
    /// comparison per index, so if the indices come from a known in-range source, such as ImGui's
    /// own graphics backend, [`GraphicsContext::draw_calls_unchecked`] skips it.
    ///
    /// # Errors
    ///
    /// [`Error::MeshNotStrided`] if `mesh`'s vertex slice is not a whole number of vertices, and
    /// [`Error::TooLarge`] for a count or offset above `i32::MAX`.
    ///
    /// [`Error::BatchOutOfRange`] for a batch whose `idx_offset` plus `element_count` reaches past
    /// `mesh.indices`, [`Error::BatchNotTriangles`] for one whose `element_count` is not a multiple
    /// of three, and [`Error::BatchFetchOutOfRange`] for one whose indices, plus its `vtx_offset`,
    /// fetch outside `mesh.vertices`. All three name the batch, because a frame with two hundred of
    /// them is not helped by "an offset is bad". Any one of them refuses the call, and nothing is
    /// drawn.
    ///
    /// ```rust
    /// # use xplm::panel::{DrawCall, GraphicsContext, Mesh, Unrotated};
    /// # fn frame(
    /// #     g: &mut GraphicsContext<'_, Unrotated>,
    /// #     mesh: &Mesh<'_>,
    /// #     calls: &[DrawCall],
    /// # ) {
    /// // The `Result` covers every check, the index values included. `perform` hands
    /// // back whatever the closure returned, so the call's own `Result` comes out with it.
    /// let batches = g
    ///     .transform()
    ///     .scale(1.0, -1.0)
    ///     .expect("a Y flip of -1.0 is not a zero scale")
    ///     .perform(|scope| scope.draw_calls(mesh, calls));
    /// # let _ = batches;
    /// # }
    /// ```
    ///
    /// ```compile_fail
    /// # use xplm::geometry::Point;
    /// # use xplm::panel::{DrawCall, GraphicsContext, Mesh, Unrotated};
    /// # fn frame(g: &mut GraphicsContext<'_, Unrotated>, mesh: &Mesh<'_>, calls: &[DrawCall]) {
    /// // Does not compile: every batch carries a scissor rectangle, and this scope is rotated.
    /// g.transform()
    ///     .rotate(Point::from_xy(100.0, 100.0), 30.0)
    ///     .expect("a fixed rotation")
    ///     .perform(|inner| inner.draw_calls(mesh, calls));
    /// # }
    /// ```
    ///
    /// ```compile_fail
    /// # use xplm::panel::{DrawCall, GraphicsContext, Mesh, Unrotated};
    /// # fn frame(g: &mut GraphicsContext<'_, Unrotated>, mesh: &Mesh<'_>, calls: &[DrawCall]) {
    /// // Does not compile: inside a stencil-mask window geometry goes to the stencil buffer, so
    /// // there is no clip in force for a batch's own scissor to be narrowed by.
    /// g.setup_stencil_mask(0b0000_0001, 0b0000_0001, |stencil| {
    ///     stencil.draw_calls(mesh, calls);
    /// });
    /// # }
    /// ```
    pub fn draw_calls(&mut self, mesh: &Mesh<'_>, calls: &[DrawCall]) -> Result<(), Error> {
        self.draw_calls_inner(mesh, calls, true)
    }

    /// Draws `calls` against `mesh`, skipping the check of the index values.
    ///
    /// This is [`GraphicsContext::draw_calls`] with the per-index scan removed, and everything
    /// else the same: the offsets are still checked, they answer the same errors, and one bad
    /// batch fails the whole call. The scan is one comparison per index, and a frame's draw list
    /// runs to thousands of them, so this call exists for indices from a known in-range source,
    /// such as ImGui's own graphics backend. When in doubt, call [`GraphicsContext::draw_calls`].
    ///
    /// # Safety
    ///
    /// Every index in `mesh.indices[idx_offset .. idx_offset + element_count]`, plus that batch's
    /// `vtx_offset`, must be less than `mesh.vertices.len() / 5`.
    ///
    /// Out of range, the indices are the vertex assembler reading past the driver's copy of the
    /// vertex buffer. It faults inside the driver and takes the rendering context with it, so
    /// X-Plane goes too. Nothing is logged, and no `Err` can arrive afterwards. ImGui builds lists
    /// whose indices are already in range. Hand-rolled batches may not be, so the promise is the
    /// caller's and the call is `unsafe`.
    ///
    /// A debug build runs the scan here too, and panics naming the batch, the index and the vertex
    /// count. It is a development aid, not a second contract: the release build has no scan, so
    /// the promise and the `unsafe` stand either way.
    ///
    /// ```rust
    /// # use xplm::panel::{DrawCall, GraphicsContext, Mesh, Unrotated};
    /// # fn frame(
    /// #     g: &mut GraphicsContext<'_, Unrotated>,
    /// #     mesh: &Mesh<'_>,
    /// #     calls: &[DrawCall],
    /// # ) {
    /// // `unsafe` covers the index values, which a release build does not check. The `Result`
    /// // covers the offsets, which it always checks. Neither replaces the other. `perform` hands
    /// // back whatever the closure returned, so the batch's own `Result` comes out with it.
    /// let batches = g
    ///     .transform()
    ///     .scale(1.0, -1.0)
    ///     .expect("a Y flip of -1.0 is not a zero scale")
    ///     .perform(|scope| unsafe { scope.draw_calls_unchecked(mesh, calls) });
    /// # let _ = batches;
    /// # }
    /// ```
    pub unsafe fn draw_calls_unchecked(
        &mut self,
        mesh: &Mesh<'_>,
        calls: &[DrawCall],
    ) -> Result<(), Error> {
        self.draw_calls_inner(mesh, calls, false)
    }

    /// The body both draw-call methods share. `check_indices` picks what happens to the index
    /// values: `true` scans them and refuses with an error; `false` trusts the caller, but a debug
    /// build still scans and panics, as a development aid.
    fn draw_calls_inner(
        &mut self,
        mesh: &Mesh<'_>,
        calls: &[DrawCall],
        check_indices: bool,
    ) -> Result<(), Error> {
        let raw_mesh = mesh.to_raw()?;
        let raw_calls = calls
            .iter()
            .enumerate()
            .map(|(index, call)| {
                let raw = call.to_raw(mesh, index)?;
                if check_indices {
                    mesh.check_draw_call_indices(call, index)?;
                }
                // A debug build scans the values even for the unchecked call, so a plugin that
                // ignores the `Result` still meets the bug at the call, before X-Plane is
                // reached, rather than in the driver on a user's machine.
                #[cfg(debug_assertions)]
                if !check_indices {
                    if let Err(error) = mesh.check_draw_call_indices(call, index) {
                        panic!("draw_calls_unchecked: {error}");
                    }
                }
                Ok(raw)
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let count = positive(calls.len() as u64, "calls")?;

        // Only a call that will actually be dispatched reports its textures. A refused call drew
        // nothing, so it should not leave references behind in the recording that made it.
        for call in calls {
            self.report_resource(&call.texture);
        }

        unsafe { xplm_sys::XPLMDrawCalls(&raw_mesh, count, raw_calls.as_ptr()) };
        Ok(())
    }
}

/// A count or dimension as the positive `c_int` X-Plane asks for.
///
/// `usize` lengths as well as `u32` offsets come through here, so every crossing to C is checked in
/// one place.
fn positive(value: u64, argument: &'static str) -> Result<c_int, Error> {
    c_int::try_from(value).map_err(|_| Error::TooLarge { argument, value })
}
