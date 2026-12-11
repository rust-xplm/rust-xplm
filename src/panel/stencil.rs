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

//! Stencil masks: clipping drawing to a shape instead of to a rectangle.
//!
//! A scissor clips to an axis-aligned rectangle and cannot work at all while a rotation is in
//! effect. A stencil mask clips to whatever geometry you paint, rotated or not, and that is the
//! reason the module exists: a needle clipped to an instrument's face, a moving map clipped to a
//! round window, a picture clipped to a bezel that is not a box.
//!
//! There is no stack for it. The stencil buffer holds eight independent one-bit masks, a plugin
//! records into whichever bits it picked and selects among them as often as it likes: "you may
//! call this as often as you like within one drawing callback to switch between masks you have
//! recorded; each call replaces the previous test". A recorded mask stays in the buffer until it
//! is written over or erased, and X-Plane restores the state at the end of the callback - "for a
//! window it also clears any mask you recorded, so nothing you draw leaks into another window".
//!
//! # The window is the pair
//!
//! `XPLMBeginSetupStencilMask`/`XPLMEndSetupStencilMask` is a pair, so it is one scoped call
//! rather than two public functions: [`setup_stencil_mask`] opens the window, hands the closure a
//! surface in the [`MaskSetup`] phase, and closes it on the way out whichever way that closure
//! leaves. The closure's return value flows out, so a `?` written inside it leaves through the
//! caller, and a helper method can paint the shape and report about it:
//! `|stencil| self.paint_mask(stencil)`.
//!
//! # What the phase takes away
//!
//! [`MaskSetup`] is a phase of the surface rather than a flag checked at the call, and three
//! documented rules become unwritable because of it:
//!
//! - **Selecting or erasing a mask while painting one.** Both are documented as forbidden between
//!   the two halves of the pair, and both ask for a [`Drawing`] surface, which the window's
//!   closure does not have.
//! - **The clip set.** "While in setup mode, drawing commands write to the stencil buffer instead
//!   of to the screen", so nothing is being drawn to clip: [`ClipTarget`] excludes `MaskSetup`,
//!   and a scissor inside a window does not compile.
//! - **A window inside a window.** [`setup_stencil_mask`] itself asks for `Drawing`, so the
//!   nesting nobody can define the end of is not expressible either.
//!
//! What the phase gives back is the ordinary vocabulary of a surface: inside a window a plugin
//! paints polygons and images exactly as it would paint them on screen - that is the point of the
//! mode - and it can open a [`transform`] scope to move or turn the mask geometry.
//!
//! [`transform`]: crate::panel::GraphicsTransform::perform
//!
//! # Painting the shape: the alpha rules
//!
//! Color writing is off while the window is open, so no color drawn inside it reaches the screen
//! and its red, green and blue never matter. Alpha is different, because "a fragment whose final
//! alpha is exactly zero is thrown away before it can mark the stencil":
//!
//! - [`polygon`] and [`quadstrip`] forms are **not** alpha tested - "one drawn in a fully
//!   transparent color still marks the stencil exactly as an opaque one does" - so the geometry
//!   alone defines the mask.
//! - [`draw_image`] and the other atlas forms **are**: "the image's alpha channel cuts the shape
//!   of the mask, and this is the way to record a mask that is not simply a polygon". A tint whose
//!   alpha is zero records nothing at all.
//!
//! The test is against exactly zero, not a threshold: an alpha of 1 out of 255 marks as
//! completely as 255 does. There is nothing in between, because "the stencil is one bit per
//! channel, so a pixel is either in the mask or out of it".
//!
//! [`polygon`]: crate::panel::GraphicsContext::polygon
//! [`quadstrip`]: crate::panel::GraphicsContext::quadstrip
//! [`draw_image`]: crate::panel::GraphicsContext::draw_image
//!
//! # `bits` and `mask`
//!
//! Every command here takes the same two numbers: `bits`, the pattern to write or to test
//! against, and `mask`, which bits of the buffer take part. X-Plane states two rules about them -
//! both must be 0 to 255, and "every bit set in `bits` must also be set in `mask`, since a bit
//! outside the mask can never be written" - and breaking either "is an error, reported to Log.txt
//! and through your error callback, and the call is ignored: out-of-range values are not truncated
//! for you".
//!
//! The first rule is in the types: both arguments are `u8`, so a value that could not be stored
//! cannot be passed. The second cannot be, since any pair of `u8`s is representable and X-Plane
//! gives nothing back to inspect - so it is a debug assertion. A release build lets the pair
//! through to X-Plane, which is the milder of two outcomes: the alternative is panicking a
//! simulator over a mistake the simulator itself was going to log and ignore.
//!
//! Neither rule is about a bit you can see, which is why they are worth reading twice: `bits` is
//! not "the eighth mask" and `mask` is not "how many bits to write". Recording one mask is
//! `bits == mask` with one bit set; the pairs in between are for tests that compare several bits
//! at once.

use super::context::{Drawing, GraphicsContext, MaskSetup, Rotation, StencilSelection};

impl<'p, R: Rotation> GraphicsContext<'p, R, Drawing> {
    /// Records a stencil mask from the shapes `draw` paints, and hands back what `draw`
    /// returned.
    ///
    /// Nothing the closure paints reaches the screen: inside the window the geometry marks the
    /// stencil bits `bits`/`mask` name, and
    /// [`use_stencil_mask`](crate::panel::GraphicsContext::use_stencil_mask) clips later drawing to
    /// wherever they were marked. The window is one call rather than a pair of them, so it closes
    /// on the way out whichever way the closure leaves - by value or by unwind - and this surface
    /// is on loan to the closure, so nothing else can draw through it meanwhile.
    ///
    /// The eight bits of the buffer are eight masks, so shapes can be recorded up front and
    /// selected from afterwards without being drawn again. The module's `bits`/`mask` and alpha
    /// sections say what the two arguments mean and what the colors inside the closure do.
    ///
    /// Writing into a bit replaces whatever was in it, and that is the whole story about ownership:
    /// the buffer is one per callback, shared by every scope in it, and nothing about a window's
    /// contents is undone when the scope that painted them ends. See
    /// [`use_stencil_mask`](crate::panel::GraphicsContext::use_stencil_mask) for the one piece of
    /// stencil state a scope does put back.
    ///
    /// In debug builds this panics if `bits` has a bit that `mask` does not, which X-Plane would
    /// report and ignore.
    ///
    /// ```rust
    /// # use xplm::panel::{Color, GraphicsContext, Unrotated, Vertex};
    /// # fn frame(g: &mut GraphicsContext<'_, Unrotated>) {
    /// let wedge = [
    ///     Vertex { x: 0.0, y: 0.0 },
    ///     Vertex { x: 60.0, y: 0.0 },
    ///     Vertex { x: 0.0, y: 60.0 },
    /// ];
    /// // Bit 1 holds the wedge. The polygon is not painted here: it marks the stencil.
    /// let corners = g.setup_stencil_mask(0b0000_0010, 0b0000_0010, |stencil| {
    ///     stencil.polygon(Color::WHITE, &wedge);
    ///     wedge.len()
    /// });
    /// assert_eq!(corners, 3);
    /// // Everything drawn from here is clipped to that wedge, until the test is stopped.
    /// g.use_stencil_mask(0b0000_0010, 0b0000_0010);
    /// # }
    /// ```
    ///
    /// ```compile_fail
    /// # use xplm::panel::{Color, GraphicsContext, Unrotated, Vertex};
    /// # fn frame(g: &mut GraphicsContext<'_, Unrotated>) {
    /// # let quad = [Vertex { x: 0.0, y: 0.0 }; 4];
    /// // A mask cannot be selected while one is being painted: X-Plane forbids it between
    /// // `XPLMBeginSetupStencilMask` and `XPLMEndSetupStencilMask`, and the phase is what makes
    /// // that unwritable rather than merely discouraged.
    /// g.setup_stencil_mask(0b0000_0001, 0b0000_0001, |stencil| {
    ///     stencil.polygon(Color::WHITE, &quad);
    ///     stencil.use_stencil_mask(0b0000_0001, 0b0000_0001);
    /// });
    /// # }
    /// ```
    ///
    /// ```compile_fail
    /// # use xplm::panel::{Color, GraphicsContext, Unrotated, Vertex};
    /// # fn frame(g: &mut GraphicsContext<'_, Unrotated>) {
    /// # let quad = [Vertex { x: 0.0, y: 0.0 }; 4];
    /// // Nor can a second window open inside one, for the same reason: the surface the closure
    /// // gets is no longer in the phase `setup_stencil_mask` asks for.
    /// g.setup_stencil_mask(0b0000_0001, 0b0000_0001, |stencil| {
    ///     stencil.setup_stencil_mask(0b0000_0010, 0b0000_0010, |inner| {
    ///         inner.polygon(Color::WHITE, &quad);
    ///     });
    /// });
    /// # }
    /// ```
    ///
    /// ```compile_fail
    /// # use xplm::panel::{GraphicsContext, Unrotated};
    /// # fn frame(g: &mut GraphicsContext<'_, Unrotated>) {
    /// // Erasing every mask is forbidden in the middle of the pair for the same reason: it is a
    /// // selection command, and a window's surface is not in the phase that has them.
    /// g.setup_stencil_mask(0b0000_0001, 0b0000_0001, |stencil| {
    ///     stencil.clear_stencil_mask();
    /// });
    /// # }
    /// ```
    ///
    /// ```compile_fail
    /// # use xplm::panel::{Color, GraphicsContext, Unrotated, Vertex};
    /// # fn frame(g: &mut GraphicsContext<'_, Unrotated>) {
    /// # let quad = [Vertex { x: 0.0, y: 0.0 }; 4];
    /// // And nothing is being clipped to the screen while geometry marks a bit, so the clip set
    /// // is not part of this surface either.
    /// g.setup_stencil_mask(0b0000_0001, 0b0000_0001, |stencil| {
    ///     stencil.transform().scissor_set(xplm::geometry::Rect::from_left_top_right_bottom(
    ///         0, 100, 100, 0,
    ///     )).perform(|inner| inner.polygon(Color::WHITE, &quad));
    /// });
    /// # }
    /// ```
    pub fn setup_stencil_mask<F, T>(&mut self, bits: u8, mask: u8, draw: F) -> T
    where
        F: FnOnce(&mut GraphicsContext<'_, R, MaskSetup>) -> T,
    {
        assert_bits_within_mask("XPLMBeginSetupStencilMask", bits, mask);
        // X-Plane asks that "stencil testing must be off (see XPLMUseStencilMask) when you call
        // this" and offers nothing to ask about it, so the surface's own record answers - and a
        // plugin that drew through one mask and came back for another is not left in the middle of
        // a documented must.
        self.stop_stencil_testing();
        let _window = SetupWindow::arm(bits, mask);
        // Setup mode tests nothing, and X-Plane leaves testing off when it ends, so whatever was
        // selected is gone from here on. Recorded before the closure runs rather than after, so a
        // closure that unwinds cannot leave the surface believing otherwise.
        self.record_stencil_selection(StencilSelection::OFF);
        draw(self.restated())
    }

    /// Clips everything drawn from here to the recorded mask `bits`/`mask` names, until the next
    /// call replaces the test.
    ///
    /// Only pixels where the stencil buffer matches the pattern are drawn, which is what makes a
    /// mask worth recording once and selecting repeatedly. `(0, 0)` stops testing entirely - and a
    /// plugin does not have to remember even that, since X-Plane stops it at the end of the
    /// callback. Selecting bits nothing was recorded into draws nothing at all: the test compares
    /// against the buffer, and an unwritten bit matches no pixel.
    ///
    /// X-Plane has no stack for this state, so the surface provides one: a scope that selects a
    /// mask re-issues what it inherited when it ends, and a selection made on a callback's own
    /// surface is left alone, because X-Plane turns that off for the callback either way.
    ///
    /// What that stack holds is the *selection*, and nothing else. The eight masks are one buffer,
    /// shared by every scope in the callback, and X-Plane gives no way to read it - so a nested
    /// scope that calls
    /// [`setup_stencil_mask`](crate::panel::GraphicsContext::setup_stencil_mask) over a bit has
    /// drawn its shapes into the same place the parent's were, and the parent's next selection of
    /// that bit clips to the nested geometry. A scope end cannot undo that any more than it could
    /// undo a polygon: what it guarantees is only that the pair closed and nothing is left in setup
    /// mode. So reserve a bit per mask, and let a sub-scope record into one only when its shapes
    /// owning that bit for the rest of the callback is what you meant - usually yes for a bit this
    /// plugin numbers itself, usually no for one a shared helper paints without knowing who else
    /// uses it.
    ///
    /// In debug builds this panics if `bits` has a bit that `mask` does not, which X-Plane would
    /// report and ignore.
    ///
    /// ```rust
    /// # use xplm::panel::{Color, GraphicsContext, Unrotated, Vertex};
    /// # fn frame(g: &mut GraphicsContext<'_, Unrotated>) {
    /// # let quad = [Vertex { x: 0.0, y: 0.0 }; 4];
    /// g.transform()
    ///     .rotate(xplm::geometry::Point::from_xy(50.0, 50.0), 30.0)
    ///     .expect("finite rotation")
    ///     .perform(|rotated| {
    ///         // The case the feature exists for, and the reason neither half of this family asks
    ///         // for an unrotated surface: a needle turned 30 degrees, clipped to a shape
    ///         // recorded in that same rotation.
    ///         rotated.use_stencil_mask(0b0000_0100, 0b0000_0100);
    ///         rotated.polygon(Color::WHITE, &quad);
    ///     });
    /// # }
    /// ```
    pub fn use_stencil_mask(&mut self, bits: u8, mask: u8) {
        assert_bits_within_mask("XPLMUseStencilMask", bits, mask);
        self.record_stencil_selection(StencilSelection::new(bits, mask));
        unsafe { xplm_sys::XPLMUseStencilMask(u32::from(bits), u32::from(mask)) };
    }

    /// Erases the whole stencil buffer, discarding all eight masks at once.
    ///
    /// "Because this throws away all eight masks at once, you rarely need it": to stop drawing
    /// through a mask use
    /// [`use_stencil_mask`](crate::panel::GraphicsContext::use_stencil_mask)`(0, 0)`, and to
    /// replace one, record over it. What it is for is a known starting state - "it is safe to call
    /// at any time as a way of asking for a known starting state, even if you have recorded
    /// nothing".
    ///
    /// Like a setup window, it wants stencil testing off, so a selection this surface made is
    /// cleared first and stays cleared: X-Plane documents the call itself as not changing whether
    /// testing is on, and the precondition has to be met before that is true. Re-select the mask
    /// if it was meant to stay.
    ///
    /// Its effect on the contents is shared in the same way as a window's, and wider: this one
    /// discards all eight masks, so a nested scope that asks for a known starting state takes the
    /// parent's masks with it, and no scope end puts them back.
    ///
    /// ```rust
    /// # use xplm::panel::{GraphicsContext, Unrotated};
    /// # fn frame(g: &mut GraphicsContext<'_, Unrotated>) {
    /// // Every mask this callback has recorded is gone, and the surface knows it: the next window
    /// // opens without a call to stop testing first.
    /// g.clear_stencil_mask();
    /// # }
    /// ```
    pub fn clear_stencil_mask(&mut self) {
        self.stop_stencil_testing();
        unsafe { xplm_sys::XPLMClearStencilMask() };
    }

    /// Stops stencil testing if this surface believes it is on.
    ///
    /// Two commands ask for that and there is no way to ask X-Plane about it, which is what the
    /// surface's record of the selection is for. The cost is one call, and only when there was
    /// something to undo.
    fn stop_stencil_testing(&mut self) {
        if self.stencil_in_force().is_off() {
            return;
        }
        self.record_stencil_selection(StencilSelection::OFF);
        unsafe { xplm_sys::XPLMUseStencilMask(0, 0) };
    }
}

/// The open half of a setup window: `EndSetup` runs once on the way out, whatever the closure did
/// on its way there.
///
/// A drop guard rather than a call after the closure, because a closure that leaves by `?` or by
/// panic would otherwise hand the next plugin in the process an SDK still in setup mode - and
/// every later drawing would mark a stencil instead of painting, with nothing logged about why
/// the screen went blank.
struct SetupWindow;

impl SetupWindow {
    /// Enters setup mode. The pair's other half is this value's `Drop`, so nothing between here
    /// and the end of the window can skip it.
    fn arm(bits: u8, mask: u8) -> Self {
        unsafe { xplm_sys::XPLMBeginSetupStencilMask(u32::from(bits), u32::from(mask)) };
        SetupWindow
    }
}

impl Drop for SetupWindow {
    fn drop(&mut self) {
        unsafe { xplm_sys::XPLMEndSetupStencilMask() };
    }
}

/// The one rule about the two arguments that `u8` cannot carry, checked before X-Plane is given
/// them. See the module's `bits`/`mask` section for why this asserts rather than returning `Err`,
/// and for what the range half of that rule became.
fn assert_bits_within_mask(entry: &str, bits: u8, mask: u8) {
    debug_assert!(
        bits & !mask == 0,
        "{entry}: every bit set in bits must also be set in mask, since a bit outside the mask \
         can never be written - bits={bits:#010b}, mask={mask:#010b}"
    );
    // A release build checks nothing and hands the same pair to X-Plane, which documents logging
    // it and ignoring the call; the arguments are here for the message above.
    let _ = (entry, bits, mask);
}
