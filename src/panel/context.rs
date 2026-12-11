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

//! The drawing surface, and the markers that decide which commands it has.
//!
//! Both marker axes apply to `GraphicsContext` and to `GraphicsTransform`, so they live
//! apart from both.

use super::private::Sealed;
use super::LineCap;
use crate::panel::GraphicsTransform;
use std::marker::PhantomData;

/// The zero-sized type a [`GraphicsContext`]'s lifetime is a borrow of, so a context
/// cannot outlive the callback that issued it. Never constructed.
struct Callback;

/// Whether a rotation can be in effect where this value is being used. What a value is
/// being *used for* is the other axis, [`Phase`].
pub trait Rotation: Sealed {}

/// No rotation is in effect, so the commands that need an axis-aligned rectangle - the
/// clip set - are reachable. Every surface X-Plane hands a draw callback starts here.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum Unrotated {}

/// A rotation is in effect, so the commands that need an axis-aligned rectangle are not
/// part of this value any more. Only [`GraphicsTransform::rotate`] yields one, and nothing
/// here goes back.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum Rotated {}

impl Sealed for Unrotated {}
impl Sealed for Rotated {}
impl Rotation for Unrotated {}
impl Rotation for Rotated {}

/// What a surface or a scope is being used *for*, which is a separate question from
/// [`Rotation`]: a recording may be taken rotated or not, and so may a stencil mask. Every
/// state on this axis takes commands away rather than giving any back.
pub trait Phase: Sealed {}

/// Painting into the state currently in force: the phase of a callback's root surface and
/// of every surface a [`perform`] hands to its closure.
///
/// [`perform`]: crate::panel::GraphicsTransform::perform
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum Drawing {}

impl Sealed for Drawing {}
impl Phase for Drawing {}

/// The phases in which something is actually being clipped.
///
/// A grouping trait rather than an `impl` block per phase per command: Rust has no negative
/// bounds, so one `impl<P: ClipTarget>` keeps the pairs in step by construction.
pub trait ClipTarget: Phase {}

impl ClipTarget for Drawing {}

/// The drawing surface: the panel-graphics state this callback paints into, and the only
/// way to reach a drawing command.
///
/// **Application code cannot construct one**, and that is deliberate: the only surfaces are
/// the ones X-Plane issues. A draw hook is handed one as its `&mut GraphicsContext`
/// argument - see
/// [`PanelDraw::panel_draw`](crate::avionics::PanelDraw::panel_draw) - and further ones come
/// from [`GraphicsTransform::perform`]. There is no `new` and no `Default`, and the borrow
/// `'p` dies with the callback, which is what makes "painting happens in a draw callback"
/// and "main thread only" rules a plugin cannot write around.
///
/// The markers default, so plugin code writes `GraphicsContext` or
/// `GraphicsContext<'_, Unrotated>` and spells out the phase only where it is not
/// [`Drawing`].
///
/// ```compile_fail
/// // Neither line compiles: there is no way to make a surface here.
/// let mut g = xplm::panel::GraphicsContext::new();
/// g.polygon(xplm::panel::Color::WHITE, &[xplm::panel::Vertex { x: 0.0, y: 0.0 }]);
/// ```
#[must_use = "a surface draws nothing until a command is called on it"]
pub struct GraphicsContext<'p, R: Rotation = Unrotated, P: Phase = Drawing> {
    /// The cap lines drawn through here end with; with `restored_cap`, this is the line-cap
    /// stack X-Plane does not have. See [`set_line_cap`].
    ///
    /// [`set_line_cap`]: GraphicsContext::set_line_cap
    line_cap: LineCap,
    /// The cap to re-issue when this surface ends: the one that was in force before it.
    restored_cap: LineCap,
    /// The borrow of the callback that issued this surface.
    _anchor: PhantomData<&'p mut Callback>,
    /// Ties the markers to the type; both are zero-sized and never values.
    _markers: PhantomData<(R, P)>,
    /// Main-thread only, like every handle in the crate.
    _not_send: PhantomData<*const ()>,
}

// No field may depend on a marker: later code in this module restates a surface's phase to
// hand it to a command set that exists for one phase only, and that is only sound while
// every instantiation has the same layout.
static_assert!(
    std::mem::size_of::<GraphicsContext<'_, Unrotated, Drawing>>()
        == std::mem::size_of::<GraphicsContext<'_, Rotated, Drawing>>()
);

impl<'p> GraphicsContext<'p, Unrotated, Drawing> {
    /// The surface a draw callback paints into.
    ///
    /// Drawing callbacks are not nested, so at the entry of one we are the outermost scope
    /// and the surface is unrotated; [`LineCap::Butt`] is what the header fixes as the
    /// value there, so neither is asked for.
    pub(crate) fn root() -> Self {
        GraphicsContext {
            line_cap: LineCap::default(),
            restored_cap: LineCap::default(),
            _anchor: PhantomData,
            _markers: PhantomData,
            _not_send: PhantomData,
        }
    }
}

impl<'p, R: Rotation, P: Phase> GraphicsContext<'p, R, P> {
    /// The surface a `perform` scope paints into: the markers the scope ended with, and
    /// the cap the surface it was opened from was drawing with.
    pub(crate) fn scoped(line_cap: LineCap) -> Self {
        GraphicsContext {
            line_cap,
            restored_cap: line_cap,
            _anchor: PhantomData,
            _markers: PhantomData,
            _not_send: PhantomData,
        }
    }

    /// The cap lines drawn through this surface end with.
    ///
    /// There is no line-cap getter, so the answer is what this crate asked for. A surface
    /// starts at [`LineCap::Butt`], the header's value at the start of a callback.
    pub fn line_cap(&self) -> LineCap {
        self.line_cap
    }

    /// Sets the cap for lines drawn from here on.
    ///
    /// `XPLMSetLineCap` is immediate global state with no stack, so the surface provides
    /// one: when it ends, a cap it changed is re-issued to what it inherited, so a scope
    /// that changes the cap leaves it as it found it. The call itself is not buffered.
    ///
    /// ```rust
    /// # fn frame(mut g: &mut xplm::panel::GraphicsContext<'_, xplm::panel::Unrotated>) {
    /// assert_eq!(g.line_cap(), xplm::panel::LineCap::Butt);
    /// g.set_line_cap(xplm::panel::LineCap::Round);
    /// assert_eq!(g.line_cap(), xplm::panel::LineCap::Round);
    /// // Setting it back is not required: the surface restores it when the callback ends.
    /// # }
    /// ```
    pub fn set_line_cap(&mut self, cap: LineCap) {
        self.line_cap = cap;
        unsafe { xplm_sys::XPLMSetLineCap(cap as _) };
    }

    /// Opens a state change scoped to one closure, inheriting this surface's markers.
    ///
    /// Nothing is pushed yet, and the returned scope holds this surface on loan while it
    /// lives, so nothing can draw beside a scope being built and two cannot be open.
    ///
    /// ```compile_fail
    /// # fn frame(mut g: &mut xplm::panel::GraphicsContext<'_, xplm::panel::Unrotated>) {
    /// # let color = xplm::panel::Color::WHITE;
    /// # let quad = [xplm::panel::Vertex { x: 0.0, y: 0.0 }; 4];
    /// // Does not compile: `g` is on loan to `scope`, so nothing can draw through it while
    /// // the scope is being built.
    /// let scope = g.transform().translate(0.0, 10.0).expect("finite offset");
    /// g.polygon(color, &quad);
    /// scope.perform(|inner| inner.polygon(color, &quad));
    /// # }
    /// ```
    ///
    /// ```compile_fail
    /// # fn frame(mut g: &mut xplm::panel::GraphicsContext<'_, xplm::panel::Unrotated>) {
    /// // Nor does this: two scopes cannot be open from one surface.
    /// let first = g.transform();
    /// let second = g.transform();
    /// # first.perform(|_| ());
    /// # second.perform(|_| ());
    /// # }
    /// ```
    pub fn transform(&mut self) -> GraphicsTransform<'_, R, P> {
        GraphicsTransform::new(self.line_cap)
    }
}

impl<R: Rotation, P: Phase> Drop for GraphicsContext<'_, R, P> {
    fn drop(&mut self) {
        // Only a cap this surface changed is written back; an untouched one costs nothing.
        if self.line_cap != self.restored_cap {
            unsafe { xplm_sys::XPLMSetLineCap(self.restored_cap as _) };
        }
    }
}
