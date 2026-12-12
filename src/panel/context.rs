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
//! apart from both. The surface also owns the two pieces of X-Plane state that have no
//! stack and no getter - the line cap and the stencil selection - so that a scope can
//! leave them as it found them.

use super::private::Sealed;
use super::retained::Resource;
use super::LineCap;
use crate::panel::GraphicsTransform;
use std::marker::PhantomData;
use std::mem;
use std::rc::Rc;

/// The zero-sized type a [`GraphicsContext`]'s lifetime is a borrow of, so a context
/// cannot outlive the callback that issued it. Never constructed.
struct Callback;

/// Which stencil bits a mask selection tests against: the pair `XPLMUseStencilMask` takes,
/// as the surface remembers it.
///
/// X-Plane gives the stencil buffer no stack and no getter, and two of its commands state
/// "stencil testing must be off" as a precondition with nothing to query it - so the answer
/// lives here, which is the same reason [`GraphicsContext`] keeps a line cap.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(crate) struct StencilSelection {
    /// The reference pattern, as `XPLMUseStencilMask` received it.
    pub(crate) bits: u8,
    /// The bits of the stencil buffer that take part in the test.
    pub(crate) mask: u8,
}

impl StencilSelection {
    /// Stencil testing off - the SDK's own `(0, 0)`, and the state a callback both starts
    /// and ends in because X-Plane puts it there.
    pub(crate) const OFF: Self = StencilSelection { bits: 0, mask: 0 };

    /// The pair, as an `XPLMUseStencilMask` call received it.
    pub(crate) const fn new(bits: u8, mask: u8) -> Self {
        StencilSelection { bits, mask }
    }

    /// Whether anything is being clipped by a mask at all.
    pub(crate) const fn is_off(self) -> bool {
        self.bits == 0 && self.mask == 0
    }
}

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
pub trait Phase: Sealed {
    /// Whether a surface in this phase has to outlive what it was drawn with, and so holds a
    /// reference to each resource a command names.
    ///
    /// Only [`Recording`] does, because a replay happens later, at a site that has not been chosen
    /// yet. The other phases paint immediately and keep nothing, so a draw that takes a resource
    /// there clones nothing, allocates nothing and leaves the plugin's reference count alone.
    const CAPTURES_RESOURCES: bool;
}

/// Painting into the state currently in force: the phase of a callback's root surface and
/// of every surface a [`perform`] hands to its closure.
///
/// [`perform`]: crate::panel::GraphicsTransform::perform
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum Drawing {}

impl Sealed for Drawing {}
impl Phase for Drawing {
    const CAPTURES_RESOURCES: bool = false;
}

/// Painting into the stencil buffer instead of onto the screen, which is what
/// [`setup_stencil_mask`] puts a surface in for as long as its closure runs.
///
/// Every command the phase takes away follows from what X-Plane says the mode does: "drawing
/// commands write to the stencil buffer *instead of* to the screen". Nothing is being clipped, so
/// the clip set is not part of this value, and X-Plane forbids selecting or erasing a mask in the
/// middle of the pair, so neither of those is part of it either.
///
/// [`setup_stencil_mask`]: crate::panel::GraphicsContext::setup_stencil_mask
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum MaskSetup {}

impl Sealed for MaskSetup {}
impl Phase for MaskSetup {
    const CAPTURES_RESOURCES: bool = false;
}

/// Capturing commands into a [`RetainedDrawing`] instead of rendering them. The four recording
/// functions - `record`, `try_record`, `record_rotatable` and `try_record_rotatable` - put a
/// surface in this phase for as long as their body runs.
///
/// Two things are missing from it. A [`TouchZone`](crate::panel::TouchZone) is X-Plane's own
/// prohibition ("a zone cannot be declared inside a `XPLMBeginRetainedDrawing` recording"), and the
/// stencil selection commands are per-frame drawing state, which a recording has no use for.
///
/// The clip set stays available, because a recording may contain a clipped scope: X-Plane says a
/// batch is legal while recording and describes a recording as possibly holding an inset display.
/// That is why [`ClipTarget`] covers this phase and not `MaskSetup`.
///
/// This is also the only phase whose surface keeps the resources it drew with; see
/// `CAPTURES_RESOURCES`.
///
/// [`RetainedDrawing`]: crate::panel::RetainedDrawing
/// [`RetainedDrawing::record`]: crate::panel::RetainedDrawing::record
/// [`RetainedDrawing::record_rotatable`]: crate::panel::RetainedDrawing::record_rotatable
///
/// ```compile_fail
/// # use xplm::panel::{RetainedDrawing, TouchZone, TouchZoneKind};
/// // Neither flavor's surface can declare a zone: X-Plane forbids the call while a recording is
/// // open, and nothing here has to check that to keep it impossible.
/// RetainedDrawing::record(|g| {
///     g.accumulate_touch_zone(TouchZone {
///         kind: TouchZoneKind::Nothing,
///         rect: xplm::geometry::Rect::from_left_top_right_bottom(0, 10, 10, 0),
///     });
/// });
/// ```
///
/// ```compile_fail
/// # use xplm::panel::RetainedDrawing;
/// // Nor can one select or erase a stencil mask: that is per-frame drawing state, and a recording
/// // has no frames of its own.
/// RetainedDrawing::record(|g| {
///     g.use_stencil_mask(0b0000_0001, 0b0000_0001);
/// });
/// ```
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum Recording {}

impl Sealed for Recording {}
impl Phase for Recording {
    const CAPTURES_RESOURCES: bool = true;
}

/// The phases in which something is actually being clipped.
///
/// A grouping trait rather than an `impl` block per phase per command: Rust has no negative
/// bounds, so one `impl<P: ClipTarget>` keeps the pairs in step by construction.
///
/// [`MaskSetup`] is absent: geometry that marks a stencil bit is not drawn to the screen, so there
/// is no rectangle for a scissor to clip. [`Recording`] is present, because a recording may contain
/// a clipped scope.
pub trait ClipTarget: Phase {}

impl ClipTarget for Drawing {}
impl ClipTarget for Recording {}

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
    /// The mask selection this surface will draw through, as far as this crate knows. A selection
    /// is per-scope state worth tracking; the eight masks it picks among are one shared buffer with
    /// nothing to read back, so they are not. See [`StencilSelection`] and [`use_stencil_mask`].
    ///
    /// [`use_stencil_mask`]: GraphicsContext::use_stencil_mask
    stencil: StencilSelection,
    /// The selection to re-issue when this surface ends: the one that was in force before it.
    restored_stencil: StencilSelection,
    /// What a recording was drawn with: one reference per distinct resource, so the finished
    /// [`RetainedDrawing`](crate::panel::RetainedDrawing) cannot outlive a font or an atlas. Only
    /// the [`Recording`] phase adds anything here; see [`report_resource`].
    ///
    /// The list is in every instantiation of the surface, not only the recording ones, because
    /// [`restated`](GraphicsContext::restated) turns one into another; that is only sound while no
    /// field depends on a marker.
    captured: Vec<Rc<dyn Resource>>,
    /// The borrow of the callback that issued this surface.
    _anchor: PhantomData<&'p mut Callback>,
    /// Ties the markers to the type; both are zero-sized and never values.
    _markers: PhantomData<(R, P)>,
    /// Main-thread only, like every handle in the crate.
    _not_send: PhantomData<*const ()>,
}

// No field may depend on a marker: [`GraphicsContext::restated`] turns one instantiation into
// another, and that is a restatement rather than type punning only while every instantiation
// has the same size, the same alignment and the same field offsets. The markers are uninhabited
// and zero-sized, so they do, and `static_assert!` keeps it that way: a future field behind a
// marker would break here instead of silently mis-aiming every rule the phase axis buys.
macro_rules! assert_surface_layout_matches_the_root {
    ($rotation:ty, $phase:ty) => {
        static_assert!(
            std::mem::size_of::<GraphicsContext<'_, $rotation, $phase>>()
                == std::mem::size_of::<GraphicsContext<'_, Unrotated, Drawing>>()
        );
        static_assert!(
            std::mem::align_of::<GraphicsContext<'_, $rotation, $phase>>()
                == std::mem::align_of::<GraphicsContext<'_, Unrotated, Drawing>>()
        );
        // Size alone would still let a reordered field land somewhere else.
        static_assert!(
            std::mem::offset_of!(GraphicsContext<'_, $rotation, $phase>, line_cap)
                == std::mem::offset_of!(GraphicsContext<'_, Unrotated, Drawing>, line_cap)
        );
        static_assert!(
            std::mem::offset_of!(GraphicsContext<'_, $rotation, $phase>, restored_cap)
                == std::mem::offset_of!(GraphicsContext<'_, Unrotated, Drawing>, restored_cap)
        );
        static_assert!(
            std::mem::offset_of!(GraphicsContext<'_, $rotation, $phase>, stencil)
                == std::mem::offset_of!(GraphicsContext<'_, Unrotated, Drawing>, stencil)
        );
        static_assert!(
            std::mem::offset_of!(GraphicsContext<'_, $rotation, $phase>, restored_stencil)
                == std::mem::offset_of!(GraphicsContext<'_, Unrotated, Drawing>, restored_stencil)
        );
    };
}

assert_surface_layout_matches_the_root!(Rotated, Drawing);
assert_surface_layout_matches_the_root!(Unrotated, MaskSetup);
assert_surface_layout_matches_the_root!(Rotated, MaskSetup);
assert_surface_layout_matches_the_root!(Unrotated, Recording);
assert_surface_layout_matches_the_root!(Rotated, Recording);

impl<'p> GraphicsContext<'p, Unrotated, Drawing> {
    /// The surface a draw callback paints into.
    ///
    /// Drawing callbacks are not nested, so at the entry of one we are the outermost scope
    /// and the surface is unrotated; [`LineCap::Butt`] is what X-Plane fixes as the cap there,
    /// and stencil testing off is what it promises at the end of every callback, so none of the
    /// unstacked state is asked for.
    pub(crate) fn root() -> Self {
        GraphicsContext {
            line_cap: LineCap::default(),
            restored_cap: LineCap::default(),
            stencil: StencilSelection::OFF,
            restored_stencil: StencilSelection::OFF,
            captured: Vec::new(),
            _anchor: PhantomData,
            _markers: PhantomData,
            _not_send: PhantomData,
        }
    }
}

impl<'p, R: Rotation> GraphicsContext<'p, R, Recording> {
    /// The surface a recording body draws on, in either flavor.
    ///
    /// It starts at the same state a callback's root starts at - `Butt`, no stencil test - rather
    /// than copying the caller's, because X-Plane records the drawing and not the state around it.
    /// `R` is the flavor's marker, which is the only difference between the two entry points:
    /// `Unrotated` leaves the clip commands in place and `Rotated` removes them.
    pub(crate) fn recording_root() -> Self {
        GraphicsContext {
            line_cap: LineCap::default(),
            restored_cap: LineCap::default(),
            stencil: StencilSelection::OFF,
            restored_stencil: StencilSelection::OFF,
            captured: Vec::new(),
            _anchor: PhantomData,
            _markers: PhantomData,
            _not_send: PhantomData,
        }
    }
}

impl<'p, R: Rotation, P: Phase> GraphicsContext<'p, R, P> {
    /// The surface a `perform` scope paints into: the markers the scope ended with, and the
    /// unstacked state the surface it was opened from was drawing with.
    pub(crate) fn scoped(line_cap: LineCap, stencil: StencilSelection) -> Self {
        GraphicsContext {
            line_cap,
            restored_cap: line_cap,
            stencil,
            restored_stencil: stencil,
            captured: Vec::new(),
            _anchor: PhantomData,
            _markers: PhantomData,
            _not_send: PhantomData,
        }
    }

    /// Notes that a command used the resource behind `handle`. The four text forms, the five image
    /// forms and [`draw_retained`] all call it.
    ///
    /// Only a recording keeps anything: in the other two phases the body of this function is
    /// optimized away entirely, so a draw there neither clones a reference nor changes the plugin's
    /// own reference count.
    ///
    /// Inside a recording, the list holds one reference per distinct resource. A label loop can
    /// draw with the same font two hundred times; the capture rule only needs that font to stay
    /// alive, so one reference is enough.
    pub(crate) fn report_resource<T: Resource>(&mut self, handle: &Rc<T>) {
        if !P::CAPTURES_RESOURCES {
            return;
        }
        // Two steps because `Rc::clone` returns `Self`: the reference has to be counted as its own
        // type before it can be erased, or the compiler wants `&Rc<dyn Resource>` as the argument.
        let owned: Rc<T> = Rc::clone(handle);
        let held: Rc<dyn Resource> = owned;
        // Identity, not value: two atlases whose handles differ are two resources, and one atlas
        // reported twice is one reference.
        if !self.captured.iter().any(|kept| Rc::ptr_eq(kept, &held)) {
            self.captured.push(held);
        }
    }

    /// Takes the captured references out of this surface, for the recording that is about to own
    /// them.
    pub(crate) fn take_captured(&mut self) -> Vec<Rc<dyn Resource>> {
        mem::take(&mut self.captured)
    }

    /// The cap lines drawn through this surface end with.
    ///
    /// There is no line-cap getter, so the answer is what this crate asked for. A surface
    /// starts at [`LineCap::Butt`], the value X-Plane gives at the start of a callback.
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

    /// This same surface with its phase marker restated, which is how a command set that exists
    /// in one phase only is handed the surface it asks for.
    ///
    /// Nothing about the value changes and no second surface comes into being: the returned
    /// borrow is the same one, so the caller cannot draw through the original meanwhile and
    /// there is exactly one `Drop` for it. What makes this a restatement rather than type
    /// punning is the assertions beside the struct, which prove size, alignment and every state
    /// field's offset are the same in all instantiations - a phase change that was not
    /// layout-preserving would be a silent hole in every rule the phase axis buys.
    pub(crate) fn restated<Q: Phase>(&mut self) -> &mut GraphicsContext<'_, R, Q> {
        // SAFETY: the layouts are equal by those assertions, and the two types differ only in a
        // `PhantomData` of an uninhabited marker, which no code can read a value out of.
        unsafe { &mut *std::ptr::from_mut(self).cast::<GraphicsContext<'_, R, Q>>() }
    }

    /// The mask selection this surface believes is in force. X-Plane cannot answer that
    /// question, so it is this crate's own bookkeeping - which is why only the stencil commands
    /// may change it.
    pub(crate) fn stencil_in_force(&self) -> StencilSelection {
        self.stencil
    }

    /// Records the selection the caller has just asked X-Plane for. Issues nothing itself: the
    /// call belongs to the command that documents it.
    pub(crate) fn record_stencil_selection(&mut self, selection: StencilSelection) {
        self.stencil = selection;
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
        GraphicsTransform::new(self.line_cap, self.stencil)
    }
}

impl<R: Rotation, P: Phase> Drop for GraphicsContext<'_, R, P> {
    fn drop(&mut self) {
        // Only state this surface changed is written back; untouched state costs nothing. Both
        // of these are X-Plane state with no stack, so this is the stack.
        if self.line_cap != self.restored_cap {
            unsafe { xplm_sys::XPLMSetLineCap(self.restored_cap as _) };
        }
        if self.stencil != self.restored_stencil {
            // One re-issue covers both directions, because `(0, 0)` is the SDK's own spelling of
            // "not testing": it undoes a selection this surface made and puts back one it
            // cleared.
            unsafe {
                xplm_sys::XPLMUseStencilMask(
                    u32::from(self.restored_stencil.bits),
                    u32::from(self.restored_stencil.mask),
                )
            };
        }
    }
}
