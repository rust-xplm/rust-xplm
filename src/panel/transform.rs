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

//! The scoped change to drawing state: the verbs, what they record, and `perform`.
//!
//! Nothing reaches X-Plane until a `perform` runs, which is the whole design: a verb that
//! applied as it went would let an unapplied operation act on whatever drew next.

use super::context::{
    ClipTarget, Drawing, GraphicsContext, Phase, Rotated, Rotation, StencilSelection, Unrotated,
};
use super::LineCap;
use crate::geometry::{Point, Rect};
use std::marker::PhantomData;

/// The zero-sized type a [`GraphicsTransform`]'s lifetime is a loan *of`. Never
/// constructed.
struct SurfaceLoan;

/// Why a transform operation was refused before it reached X-Plane.
#[derive(thiserror::Error, Debug, Copy, Clone, PartialEq)]
pub enum TransformError {
    /// A coordinate, offset or angle that has to be a real number was `NaN` or infinite.
    #[error("{argument} must be a finite number, got {value}")]
    NotFinite {
        /// Which argument this crate was handed, named as the method spells it.
        argument: &'static str,
        /// The value that could not be used.
        value: f32,
    },
    /// `XPLMTransformScale`: "neither factor may be zero: a zero scale collapses the
    /// coordinate system onto a line, so a position expressed in it can no longer be
    /// recovered".
    #[error("{argument} may not be zero: it would collapse the coordinate system")]
    ZeroScale {
        /// Which factor was zero, named as `scale` spells it.
        argument: &'static str,
    },
}

/// One operation a scope has recorded and not yet applied.
///
/// One list rather than two - transforms and scissors apart - because a clip "is put
/// through the transform in force when you set it", so a scissor recorded after a translate
/// must be applied after it, as in C.
enum ScopeOp {
    Translate { dx: f32, dy: f32 },
    Rotate { center: Point<f32>, angle_deg: f32 },
    Scale { x: f32, y: f32 },
    ScissorSet { rect: Rect<i32> },
    ScissorIntersect { rect: Rect<i32> },
}

impl ScopeOp {
    /// Which of the two SDK stacks this operation belongs to.
    fn is_scissor(&self) -> bool {
        matches!(
            self,
            Self::ScissorSet { .. } | Self::ScissorIntersect { .. }
        )
    }

    /// Applies the operation, in the state the ones before it left in force.
    fn apply(&self) {
        match *self {
            Self::Translate { dx, dy } => unsafe { xplm_sys::XPLMTransformTranslate(dx, dy) },
            Self::Rotate { center, angle_deg } => unsafe {
                xplm_sys::XPLMTransformRotate(center.x(), center.y(), angle_deg)
            },
            Self::Scale { x, y } => unsafe { xplm_sys::XPLMTransformScale(x, y) },
            // `Rect`'s accessor is (left, top, bottom, right); both scissor entry points
            // take (left, top, right, bottom).
            Self::ScissorSet { rect } => {
                let (left, top, bottom, right) = rect.into_left_top_bottom_right();
                unsafe { xplm_sys::XPLMScissorSet(left, top, right, bottom) };
            }
            Self::ScissorIntersect { rect } => {
                let (left, top, bottom, right) = rect.into_left_top_bottom_right();
                unsafe { xplm_sys::XPLMScissorIntersect(left, top, right, bottom) };
            }
        }
    }
}

/// A scoped change to the drawing state, and the record of the verbs that made it.
///
/// Only [`GraphicsContext::transform`] builds one; like the surface, it cannot be
/// constructed by application code. The scope holds that surface on loan, so the surface
/// cannot be drawn into while the scope is open or being built. The verbs take `self` by
/// value and hand it back, so `perform` is the only way out of the type.
///
/// ```compile_fail
/// # fn frame(mut g: &mut xplm::panel::GraphicsContext<'_, xplm::panel::Unrotated>) {
/// // After `rotate`, the clip verbs are gone from this scope: the header's forbidden pair
/// // is not writable inside one, rather than merely discouraged.
/// let scope = g
///     .transform()
///     .rotate(xplm::geometry::Point::from_xy(50.0, 50.0), 45.0)
///     .expect("finite rotation");
/// scope.scissor_set(xplm::geometry::Rect::from_left_top_right_bottom(0, 100, 100, 0));
/// # }
/// ```
#[must_use = "a transform changes nothing until it is performed - and abandoning one is \
              harmless, because nothing is pushed before perform"]
pub struct GraphicsTransform<'p, R: Rotation = Unrotated, P: Phase = Drawing> {
    /// What to replay, in recorded order. An empty `Vec` allocates nothing, so the bare
    /// `g.transform().perform(..)` bracket costs no call and no heap.
    ops: Vec<ScopeOp>,
    /// The cap in force on the surface this scope came from. The surface is on loan, so it
    /// cannot change meanwhile; the scope's own surface starts and ends here.
    line_cap: LineCap,
    /// The mask selection in force on that same surface, inherited for the same reason and by
    /// the same mechanism: `XPLMUseStencilMask` is state with no stack, and a scope that
    /// changes it has to leave it as it found it.
    stencil: StencilSelection,
    _loan: PhantomData<&'p mut SurfaceLoan>,
    /// Ties the markers to the type; see `GraphicsContext`'s field of the same name.
    _markers: PhantomData<(R, P)>,
    /// Main-thread only, like the surface it is borrowed from.
    _not_send: PhantomData<*const ()>,
}

impl<'p, R: Rotation, P: Phase> GraphicsTransform<'p, R, P> {
    /// Starts an empty scope on a surface with the unstacked state `line_cap` and `stencil`.
    /// Only [`GraphicsContext::transform`] may.
    pub(crate) fn new(line_cap: LineCap, stencil: StencilSelection) -> Self {
        GraphicsTransform {
            ops: Vec::new(),
            line_cap,
            stencil,
            _loan: PhantomData,
            _markers: PhantomData,
            _not_send: PhantomData,
        }
    }

    /// Offsets subsequent drawing; positive right, positive up, in pixels.
    ///
    /// # Errors
    ///
    /// [`TransformError::NotFinite`] if either offset is `NaN` or an infinity - a `NaN` in
    /// the matrix poisons everything drawn after it, so it is reported here rather than as
    /// a rectangle that never appears.
    pub fn translate(mut self, dx: f32, dy: f32) -> Result<Self, TransformError> {
        finite("dx", dx)?;
        finite("dy", dy)?;
        self.ops.push(ScopeOp::Translate { dx, dy });
        Ok(self)
    }

    /// Scales subsequent drawing about the current origin. Negative factors are accepted
    /// and mirror the drawing, as the header says.
    ///
    /// # Errors
    ///
    /// [`TransformError::NotFinite`] or [`TransformError::ZeroScale`], for the first
    /// argument that fails, in the order the arguments are written.
    pub fn scale(mut self, x: f32, y: f32) -> Result<Self, TransformError> {
        finite("scale x", x)?;
        if x == 0.0 {
            return Err(TransformError::ZeroScale {
                argument: "scale x",
            });
        }
        finite("scale y", y)?;
        if y == 0.0 {
            return Err(TransformError::ZeroScale {
                argument: "scale y",
            });
        }
        self.ops.push(ScopeOp::Scale { x, y });
        Ok(self)
    }

    /// Rotates about `center`, degrees positive counterclockwise.
    ///
    /// The one operation that changes what the rest of the module can promise, so it always
    /// changes the marker *to* [`Rotated`] - and never back, since X-Plane's matrix keeps
    /// the rotation until the scope pops it. Zero degrees counts: the header decides by the
    /// call, not the angle.
    ///
    /// The gates have edges, and this is where they are: a clip recorded *before* the
    /// rotation is fine, and a rotated surface still draws everything that needs no
    /// rectangle.
    ///
    /// # Errors
    ///
    /// [`TransformError::NotFinite`] if the center or the angle is `NaN` or an infinity. A
    /// large finite angle is not: normalizing it is X-Plane's.
    ///
    /// ```rust
    /// # fn frame(mut g: &mut xplm::panel::GraphicsContext<'_, xplm::panel::Unrotated>) {
    /// # let color = xplm::panel::Color::WHITE;
    /// # let quad = [xplm::panel::Vertex { x: 0.0, y: 0.0 }; 4];
    /// g.transform()
    ///     .scissor_set(xplm::geometry::Rect::from_left_top_right_bottom(0, 100, 100, 0))
    ///     .rotate(xplm::geometry::Point::from_xy(50.0, 50.0), 45.0)
    ///     .expect("finite rotation")
    ///     .perform(|rotated| {
    ///         rotated.polygon(color, &quad);
    ///         rotated.lines(color, Some(2.0), &quad);
    ///     });
    /// # }
    /// ```
    pub fn rotate(
        self,
        center: Point<f32>,
        angle_deg: f32,
    ) -> Result<GraphicsTransform<'p, Rotated, P>, TransformError> {
        finite("center.x", center.x())?;
        finite("center.y", center.y())?;
        finite("angle_deg", angle_deg)?;
        let mut rotated = self.retype::<Rotated>();
        rotated.ops.push(ScopeOp::Rotate { center, angle_deg });
        Ok(rotated)
    }

    /// Applies everything recorded, runs `f` inside it, restores everything, and returns
    /// what `f` returned. Consuming the transform ends the surface loan.
    ///
    /// Push, replay in recorded order, draw, then pop - the scissor stack first, so the
    /// clip is restored while the transform it was computed against is still in force. A
    /// scope that recorded nothing issues no call at all.
    ///
    /// ```rust
    /// # fn frame(mut g: &mut xplm::panel::GraphicsContext<'_, xplm::panel::Unrotated>) {
    /// # let color = xplm::panel::Color::WHITE;
    /// # let quad = [xplm::panel::Vertex { x: 0.0, y: 0.0 }; 4];
    /// // One scope, clipped and then translated: the rectangle is put through the
    /// // transform in force when it is set, which is what replaying in recorded order
    /// // preserves from C.
    /// let moved = g
    ///     .transform()
    ///     .scissor_set(xplm::geometry::Rect::from_left_top_right_bottom(0, 100, 100, 0))
    ///     .translate(10.0, 0.0)
    ///     .expect("finite offset")
    ///     .perform(|inner| {
    ///         inner.polygon(color, &quad);
    ///         1
    ///     });
    /// assert_eq!(moved, 1);
    /// # }
    /// ```
    pub fn perform<F, T>(self, f: F) -> T
    where
        F: FnOnce(&mut GraphicsContext<'_, R, P>) -> T,
    {
        // Reverse declaration order is the release order, which is also the reverse of what the
        // scope did: the surface drops first, so a cap or a mask selection the closure changed is
        // written back while the pushed state is still in force, and the pops come after -
        // unwinding included.
        let _stack = ScissorAndTransformStack::arm(&self.ops);
        let mut surface = GraphicsContext::scoped(self.line_cap, self.stencil);
        for op in &self.ops {
            op.apply();
        }
        f(&mut surface)
    }

    /// Moves the recording into a scope with different markers, which is what lets one impl
    /// block serve both the rotated and the unrotated case.
    fn retype<B: Rotation>(self) -> GraphicsTransform<'p, B, P> {
        GraphicsTransform {
            ops: self.ops,
            line_cap: self.line_cap,
            stencil: self.stencil,
            _loan: PhantomData,
            _markers: PhantomData,
            _not_send: PhantomData,
        }
    }
}

impl<P: ClipTarget> GraphicsTransform<'_, Unrotated, P> {
    /// Clips to `rect`, through the transform in force when it is applied - so, like every
    /// other verb here, recorded now and applied by `perform`. A transform recorded *after*
    /// this does not move the rectangle.
    pub fn scissor_set(mut self, rect: Rect<i32>) -> Self {
        self.ops.push(ScopeOp::ScissorSet { rect });
        self
    }

    /// Narrows the clip to the intersection with `rect`, so the same area or a smaller one.
    pub fn scissor_intersect(mut self, rect: Rect<i32>) -> Self {
        self.ops.push(ScopeOp::ScissorIntersect { rect });
        self
    }
}

/// The two SDK stacks, balanced for as long as one `perform` scope is open.
///
/// A drop guard rather than two calls, because `f` may unwind and an unbalanced push leaves
/// every later callback drawing against a matrix nobody owns. Each stack is pushed only for
/// the verbs that need it.
struct ScissorAndTransformStack {
    transform_pushed: bool,
    scissor_pushed: bool,
}

impl ScissorAndTransformStack {
    fn arm(ops: &[ScopeOp]) -> Self {
        let scissor_pushed = ops.iter().any(ScopeOp::is_scissor);
        let transform_pushed = ops.iter().any(|op| !op.is_scissor());
        if transform_pushed {
            unsafe { xplm_sys::XPLMTransformPush() };
        }
        if scissor_pushed {
            unsafe { xplm_sys::XPLMScissorPush() };
        }
        ScissorAndTransformStack {
            transform_pushed,
            scissor_pushed,
        }
    }
}

impl Drop for ScissorAndTransformStack {
    fn drop(&mut self) {
        if self.scissor_pushed {
            unsafe { xplm_sys::XPLMScissorPop() };
        }
        if self.transform_pushed {
            unsafe { xplm_sys::XPLMTransformPop() };
        }
    }
}

/// One finite-number check, naming the parameter that failed.
fn finite(argument: &'static str, value: f32) -> Result<(), TransformError> {
    if value.is_finite() {
        Ok(())
    } else {
        Err(TransformError::NotFinite { argument, value })
    }
}
