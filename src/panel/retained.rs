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

//! Recording a sequence of panel-graphics commands once, and replaying them as one call.
//!
//! X-Plane brackets the capture with `XPLMBeginRetainedDrawing` and `XPLMEndRetainedDrawing`, and
//! this module closes that pair with a guard, so a recording body that fails or panics cannot leave
//! the session open. A recording may be made inside a draw callback or outside one.
//!
//! Two properties this module maintains:
//!
//! * **Where a recording may be replayed.** `record` and `try_record` leave the clip commands
//!   available to their body and yield [`PlaceUnrotated`]; `record_rotatable` and
//!   `try_record_rotatable` remove them and yield [`Anywhere`]. See [`ReplayMarker`].
//! * **What a recording holds.** A recording refers to the fonts and atlases its body drew with,
//!   and X-Plane calls replaying it after one of those is destroyed undefined behavior.
//!   [`RetainedDrawing`] keeps a strong reference to each, so a plugin cannot release a resource
//!   that a live recording used.

use super::atlas::TextureAtlasBaked;
use super::context::{GraphicsContext, Phase, Recording, Rotated, Rotation, Unrotated};
use super::fonts::Font;
use super::private::Sealed;
use crate::internal::SameThread;
use std::convert::Infallible;
use std::marker::PhantomData;
use std::os::raw::c_void;
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

/// A resource a recording can be drawn with, and therefore must keep alive.
///
/// This is the set X-Plane's capture rule names: texture atlases, fonts, textures from
/// `XPLMCreateTexture`, and other retained drawings. It is crate-internal because keeping them
/// alive is this crate's job, and no plugin needs to name the type.
///
/// `'static` is a supertrait because the list that holds them is type-erased
/// (`Vec<Rc<dyn Resource>>`) and owns its entries.
pub(crate) trait Resource: 'static {}

impl Resource for Font {}
impl Resource for TextureAtlasBaked {}
impl<M: ReplayMarker> Resource for RetainedDrawing<M> {}

/// Which rotation a replay site must provide.
///
/// [`PlaceUnrotated`] requires the site to be [`Unrotated`], the same requirement the
/// [`GraphicsContext`] marker states, and [`Anywhere`] requires nothing. On a surface the marker
/// describes the present; on a recording it describes what a later call needs.
///
/// The recording function decides the marker, because it decides which commands the body can reach:
/// `record` and `try_record` leave the clip commands in place, so their recordings may contain
/// something that needs an axis-aligned rectangle and get `PlaceUnrotated`; the two rotatable forms
/// remove them, so their recordings get `Anywhere`. [`draw_retained`] then checks the marker
/// against the surface, so choosing a flavor can only remove commands from a body - it cannot make
/// a recording replay somewhere illegal.
///
/// `'static` is a supertrait so that `RetainedDrawing<M>` can be stored in another recording's
/// capture list.
///
/// [`draw_retained`]: GraphicsContext::draw_retained
pub trait ReplayMarker: Sealed + 'static {}

/// Recorded on a surface that had the clip commands, so the recording may contain a scissor, a
/// batch or an inset display. Because those need an axis-aligned rectangle, X-Plane makes replaying
/// the drawing under a rotation an error, and this marker accepts only an [`Unrotated`] site.
/// Translate and scale are always fine.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum PlaceUnrotated {}

/// Recorded on a surface without the clip commands, so nothing in the recording needs an
/// axis-aligned rectangle. It can be replayed on any surface, including a [`Rotated`] one.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum Anywhere {}

impl Sealed for PlaceUnrotated {}
impl Sealed for Anywhere {}
impl ReplayMarker for PlaceUnrotated {}
impl ReplayMarker for Anywhere {}

/// Whether a recording marked `M` may be replayed on a surface with rotation `R`. An `Unrotated`
/// surface accepts either marker; a `Rotated` surface accepts only [`Anywhere`].
pub trait ReplayableAt<R: Rotation>: ReplayMarker {}

impl ReplayableAt<Unrotated> for PlaceUnrotated {}
impl ReplayableAt<Unrotated> for Anywhere {}
impl ReplayableAt<Rotated> for Anywhere {}

/// How making a recording failed.
///
/// [`ClosureFailed`](Self::ClosureFailed) carries the plugin's own error unchanged, so a body that
/// failed for a reason this crate cannot name is still matchable at the call site, and
/// [`source()`](std::error::Error::source) reaches it. Only the `try_` forms produce it: a body
/// given to `record` or `record_rotatable` returns nothing.
#[derive(thiserror::Error, Debug)]
pub enum RecordingError<E> {
    /// Another recording was already in progress. X-Plane was not told to start a session and the
    /// body never ran, so there is no half-open state and no side effect to undo.
    ///
    /// X-Plane forbids nesting recording sessions. It cannot be prevented at compile time, because
    /// recording takes no surface argument, so a nested call is a bug in the caller. It is reported
    /// rather than panicked on, because a panic inside a draw callback unwinds through X-Plane.
    #[error("a retained drawing is already being recorded")]
    RecordingNested,
    /// X-Plane opened the session but answered no drawing for it. The session was closed and there
    /// is nothing to destroy.
    #[error("XPLMEndRetainedDrawing returned no drawing")]
    CreationFailed,
    /// The body of a `try_` call returned an error, which is carried through unchanged. Any partial
    /// drawing X-Plane built is destroyed before this is returned.
    #[error("the recording closure failed: {0}")]
    ClosureFailed(#[source] E),
}

// Hand-written. This does not overlap the reflexive `From<T> for T`, because `E ==
// RecordingError<E>` has no solution, and the derive generates no `From` here (that would need
// `#[from]`), so there is nothing to conflict with. It gives plugins `?` from their own error into
// this one.
impl<E> From<E> for RecordingError<E> {
    fn from(error: E) -> Self {
        RecordingError::ClosureFailed(error)
    }
}

/// Set while a recording session is open, so a nested attempt can be refused before X-Plane is
/// called.
///
/// Process-wide rather than thread-local: every function in this module is main-thread only, so two
/// sessions on two threads are never legitimate. A thread-local would also be wrong in the case
/// that matters - a plugin that called `record` from its own worker thread while the main thread
/// was recording would see its own clear flag and interleave two sessions into X-Plane.
static RECORDING: AtomicBool = AtomicBool::new(false);

/// A recorded sequence of panel-graphics commands, replayable as one call.
///
/// Made by [`RetainedDrawing::record`], [`try_record`](RetainedDrawing::try_record),
/// [`record_rotatable`](RetainedDrawing::record_rotatable) or
/// [`try_record_rotatable`](RetainedDrawing::try_record_rotatable), and drawn by
/// [`GraphicsContext::draw_retained`] as often as needed: several times a frame, or across many
/// frames. The marker records which rotation the replay site must provide, so `draw_retained` can
/// be infallible.
///
/// Where a drawing lands is decided at the replay site, not at the recording site: X-Plane records
/// the drawing rather than the state around it, so a translate, scale or rotation here places it
/// and a scissor that happened to be set during recording is not part of it.
///
/// A recording also has to outlive the resources it was drawn with. X-Plane states a lifetime
/// constraint between two handles that no borrow check can see, because the recording refers to
/// handles it never borrowed:
///
/// > A retained drawing captures references to the texture atlases, fonts, textures (from
/// > XPLMCreateTexture) and other retained drawings used during recording. If you destroy any of
/// > those, you must destroy every retained drawing that uses it first - replaying a retained
/// > drawing that references a destroyed resource is undefined behavior, and may crash X-Plane.
///
/// So `RetainedDrawing` holds one strong reference per distinct resource, and releasing a font or
/// atlas that a live recording used is not something a plugin can do. X-Plane also allows the
/// reverse order within one callback: "Drawing with a resource and then destroying it in the same
/// callback is fine: X-Plane keeps whatever it still needs to finish that frame's drawing."
///
/// ```rust
/// # use std::convert::Infallible;
/// # use std::rc::Rc;
/// # use xplm::panel::{Anywhere, Color, RecordingError, RetainedDrawing, Vertex};
/// # fn build() -> Result<Rc<RetainedDrawing<Anywhere>>, RecordingError<Infallible>> {
/// // Nothing in this body can fail, so it is the plain form and the error type is `Infallible`.
/// let ring: Rc<RetainedDrawing<Anywhere>> = Rc::new(RetainedDrawing::record_rotatable(|g| {
///     g.polygon(
///         Color::WHITE,
///         &[
///             Vertex { x: 0.0, y: 0.0 },
///             Vertex { x: 40.0, y: 0.0 },
///             Vertex { x: 0.0, y: 40.0 },
///         ],
///     );
/// })?);
/// # Ok(ring)
/// # }
/// ```
pub struct RetainedDrawing<M: ReplayMarker> {
    /// Never null: the recording functions return `CreationFailed` when `XPLMEndRetainedDrawing`
    /// answers null, so replay and release do not check it.
    handle: NonNull<c_void>,
    /// One strong reference per distinct resource the body drew with, taken from the recording
    /// surface. See the type's note on X-Plane's capture rule.
    captured: Vec<Rc<dyn Resource>>,
    /// Debug-build guard for the main-thread rule; see `internal::SameThread`.
    created_on: SameThread,
    /// Ties the flavor to the type.
    _marker: PhantomData<M>,
}

// Hand-written, because the derive would require `M: Debug` for a parameter that is never a value.
// The list is type-erased, so `Debug` shows how many resources a recording holds.
impl<M: ReplayMarker> std::fmt::Debug for RetainedDrawing<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RetainedDrawing")
            .field("handle", &self.handle)
            .field("captured", &self.captured.len())
            .finish()
    }
}

impl RetainedDrawing<PlaceUnrotated> {
    /// Records a drawing, with the clip commands available to the body, as a
    /// `RetainedDrawing<PlaceUnrotated>`: one that can be replayed only where no rotation is in
    /// effect.
    ///
    /// The body returns nothing, so the only failures here are X-Plane's and the error type is
    /// `RecordingError<Infallible>`, whose `ClosureFailed` arm is never constructed. Use
    /// [`RetainedDrawing::try_record`] when the body can fail, which it can as soon as it draws
    /// text. A function that reports its own error type and records more than once should use the
    /// `try_` form throughout: the two error types differ only in that unreachable arm, so `?` does
    /// not convert between them.
    ///
    /// The body can still call `rotate`: inside a rotated scope the clip commands are absent, so a
    /// recording still cannot contain a scissor with a rotation applying to it. The marker
    /// describes the top level of the body, which is where this flavor leaves those commands
    /// available.
    ///
    /// The body gets no surface from the caller, because X-Plane allows recording from anywhere:
    /// "You can record anywhere - inside a draw callback, or outside one entirely (when your plugin
    /// is enabled, from a flight loop, and so on)". The consequence is that no marker can restrict
    /// where a recording is started:
    ///
    /// * It can be called inside a [`setup_stencil_mask`] window, where geometry marks a stencil
    ///   bit instead of painting. Don't: what such a recording replays is X-Plane's business, and a
    ///   call that takes no surface cannot see the window.
    /// * It can be called inside a rotated scope. The body gets a fresh unrotated surface, because
    ///   X-Plane records the drawing rather than the state around it.
    ///
    /// # Errors
    ///
    /// [`RecordingError::RecordingNested`] if a session is already open, in which case `draw` never
    /// runs. [`RecordingError::CreationFailed`] if X-Plane answers no drawing.
    /// [`RecordingError::ClosureFailed`] cannot happen: the body returns nothing.
    ///
    /// [`setup_stencil_mask`]: GraphicsContext::setup_stencil_mask
    ///
    /// ```rust
    /// # use std::rc::Rc;
    /// # use xplm::geometry::Point;
    /// # use xplm::panel::{
    /// #     Color, PlaceUnrotated, RecordingError, RetainedDrawing, TextureAtlasBaked,
    /// # };
    /// # fn build(art: &Rc<TextureAtlasBaked>)
    /// # -> Result<Rc<RetainedDrawing<PlaceUnrotated>>, RecordingError<std::convert::Infallible>> {
    /// // Art only, so the body has nothing to report. The recording keeps the atlas alive, so
    /// // the caller can release its own handle.
    /// let card = RetainedDrawing::record(|g| {
    ///     g.draw_image(art, 0, Color::WHITE, Point::from_xy(8.0, 8.0));
    /// })?;
    /// # Ok(Rc::new(card))
    /// # }
    /// ```
    #[must_use = "ignoring this Result means the drawing you thought you captured was \
                  never recorded"]
    pub fn record<F>(draw: F) -> Result<Self, RecordingError<Infallible>>
    where
        F: FnOnce(&mut GraphicsContext<'_, Unrotated, Recording>),
    {
        Self::capture(|surface| {
            draw(surface);
            Ok(())
        })
    }

    /// [`record`](Self::record), for a body that can fail. Its error comes back inside
    /// [`RecordingError::ClosureFailed`].
    ///
    /// `E` is the plugin's error type. A body that returns an error value settles it there; so does
    /// one whose result is returned into a known `RecordingError`. A body whose only failure comes
    /// from `?` does neither, because `?` converts into a type nothing else in the signature names,
    /// so those call sites annotate the closure (`|g| -> Result<(), MyErr> { .. }`) or the binding
    /// that receives the result.
    ///
    /// # Errors
    ///
    /// [`RecordingError::RecordingNested`] if a session is already open, in which case `draw` never
    /// runs. [`RecordingError::CreationFailed`] if X-Plane answers no drawing.
    /// [`RecordingError::ClosureFailed`] with whatever `draw` returned.
    ///
    /// ```rust
    /// # use std::rc::Rc;
    /// # use xplm::geometry::Point;
    /// # use xplm::panel::{
    /// #     Color, Error, Justification, PlaceUnrotated, RecordingError, RetainedDrawing,
    /// #     TextDrawParams, TextureAtlasBaked,
    /// # };
    /// # fn build(art: &Rc<TextureAtlasBaked>, label: &TextDrawParams)
    /// # -> Result<Rc<RetainedDrawing<PlaceUnrotated>>, RecordingError<Error>> {
    /// // The same card with a caption on it. `draw_text` is fallible, so this is the `try_` form,
    /// // and `E` is `Error` because that is what the body reports and what this function returns.
    /// let card = RetainedDrawing::try_record(|g| {
    ///     g.draw_image(art, 0, Color::WHITE, Point::from_xy(8.0, 8.0));
    ///     g.draw_text(label, Point::from_xy(12.0, 44.0), "IAS", Justification::Left)?;
    ///     Ok(())
    /// })?;
    /// # Ok(Rc::new(card))
    /// # }
    /// ```
    ///
    /// ```compile_fail
    /// # use xplm::geometry::Point;
    /// # use xplm::panel::{Justification, RetainedDrawing, TextDrawParams};
    /// # fn captioned(label: &TextDrawParams) {
    /// // Does not compile: the body draws text, which can fail, so it is a `try_record` body.
    /// RetainedDrawing::record(|g| {
    ///     g.draw_text(label, Point::from_xy(12.0, 44.0), "IAS", Justification::Left)?;
    /// });
    /// # }
    /// ```
    #[must_use = "ignoring this Result means the drawing you thought you captured was \
                  never recorded"]
    pub fn try_record<F, E>(draw: F) -> Result<Self, RecordingError<E>>
    where
        F: FnOnce(&mut GraphicsContext<'_, Unrotated, Recording>) -> Result<(), E>,
    {
        Self::capture(draw)
    }
}

impl RetainedDrawing<Anywhere> {
    /// Records a drawing that cannot contain anything axis-aligned, as a
    /// `RetainedDrawing<Anywhere>`: one that can be replayed anywhere, including on a surface
    /// placed by a rotation. X-Plane calls that one of the main reasons to use a recording.
    ///
    /// Because the body's context does not expose the operations that need an axis-aligned
    /// rectangle, the finished recording is safe to replay under a rotation. The body loses exactly
    /// those operations: no scissor, no batch, no inset display. That is the same restriction a
    /// draw inside a rotated scope already has, so a painter shared between displays can use this
    /// flavor without giving up anything it could have used at a rotated site.
    ///
    /// The body returns nothing, so the only failures here are X-Plane's and the error type is
    /// `RecordingError<Infallible>`. Use [`RetainedDrawing::try_record_rotatable`] when the body
    /// can fail.
    ///
    /// ```compile_fail
    /// # use xplm::geometry::Rect;
    /// # use xplm::panel::{Color, RetainedDrawing, Vertex};
    /// // Does not compile: neither rotatable form's body has a scissor.
    /// RetainedDrawing::record_rotatable(|g| {
    ///     g.transform()
    ///         .scissor_set(Rect::from_left_top_right_bottom(0, 40, 40, 0))
    ///         .expect("finite offset")
    ///         .perform(|inner| inner.polygon(Color::WHITE, &[Vertex { x: 0.0, y: 0.0 }; 3]));
    /// });
    /// ```
    ///
    /// # Errors
    ///
    /// [`RecordingError::RecordingNested`] if a session is already open, in which case `draw` never
    /// runs. [`RecordingError::CreationFailed`] if X-Plane answers no drawing.
    /// [`RecordingError::ClosureFailed`] cannot happen: the body returns nothing.
    ///
    /// ```rust
    /// # use std::rc::Rc;
    /// # use xplm::panel::{Anywhere, Color, RecordingError, RetainedDrawing, Vertex};
    /// # fn needle()
    /// # -> Result<Rc<RetainedDrawing<Anywhere>>, RecordingError<std::convert::Infallible>> {
    /// // The needle of an RMI: nothing axis-aligned, so the frame that draws it can be turned to
    /// // whatever heading the instrument is showing.
    /// let needle = RetainedDrawing::record_rotatable(|g| {
    ///     g.polygon(
    ///         Color::rgba(1.0, 0.0, 0.0, 1.0),
    ///         &[
    ///             Vertex { x: 0.0, y: -40.0 },
    ///             Vertex { x: 4.0, y: 0.0 },
    ///             Vertex { x: -4.0, y: 0.0 },
    ///         ],
    ///     );
    /// })?;
    /// # Ok(Rc::new(needle))
    /// # }
    /// ```
    #[must_use = "ignoring this Result means the drawing you thought you captured was \
                  never recorded"]
    pub fn record_rotatable<F>(draw: F) -> Result<Self, RecordingError<Infallible>>
    where
        F: FnOnce(&mut GraphicsContext<'_, Rotated, Recording>),
    {
        Self::capture(|surface| {
            draw(surface);
            Ok(())
        })
    }

    /// [`record_rotatable`](Self::record_rotatable), for a body that can fail. Its error comes back
    /// inside [`RecordingError::ClosureFailed`], and `E` follows the same rules as in
    /// [`RetainedDrawing::try_record`].
    ///
    /// # Errors
    ///
    /// As [`RetainedDrawing::try_record`].
    ///
    /// ```rust
    /// # use std::rc::Rc;
    /// # use xplm::geometry::Point;
    /// # use xplm::panel::{
    /// #     Anywhere, Color, Error, Justification, RecordingError, RetainedDrawing,
    /// #     TextDrawParams, Vertex,
    /// # };
    /// # fn dial(rose: &TextDrawParams)
    /// # -> Result<Rc<RetainedDrawing<Anywhere>>, RecordingError<Error>> {
    /// // A needle with its heading printed on it: the label makes the body fallible, and the
    /// // finished dial still turns with the case that replays it.
    /// let dial = RetainedDrawing::try_record_rotatable(|g| {
    ///     g.polygon(
    ///         Color::rgba(1.0, 0.0, 0.0, 1.0),
    ///         &[
    ///             Vertex { x: 0.0, y: -40.0 },
    ///             Vertex { x: 4.0, y: 0.0 },
    ///             Vertex { x: -4.0, y: 0.0 },
    ///         ],
    ///     );
    ///     g.draw_text(rose, Point::from_xy(0.0, 44.0), "N", Justification::Center)?;
    ///     Ok(())
    /// })?;
    /// # Ok(Rc::new(dial))
    /// # }
    /// ```
    #[must_use = "ignoring this Result means the drawing you thought you captured was \
                  never recorded"]
    pub fn try_record_rotatable<F, E>(draw: F) -> Result<Self, RecordingError<E>>
    where
        F: FnOnce(&mut GraphicsContext<'_, Rotated, Recording>) -> Result<(), E>,
    {
        Self::capture(draw)
    }
}

impl<M: ReplayMarker> RetainedDrawing<M> {
    /// The four entry points' shared machinery: open a session, run the body on a recording
    /// surface, then close the session and keep what the body drew with. The two infallible forms
    /// arrive here with a body that has nothing to report.
    fn capture<R: Rotation, F, E>(draw: F) -> Result<Self, RecordingError<E>>
    where
        F: FnOnce(&mut GraphicsContext<'_, R, Recording>) -> Result<(), E>,
    {
        // Checked before anything is opened, so a nested attempt leaves no half-open session and no
        // side effect of the plugin's own drawing code.
        let mut session = match Session::open() {
            Some(session) => session,
            None => return Err(RecordingError::RecordingNested),
        };

        let (outcome, captured) = {
            let mut surface = GraphicsContext::recording_root();
            let outcome = draw(&mut surface);
            // Dropped while the session is still open, so the state it restores is restored inside
            // the recording rather than applied to whatever the caller was drawing with.
            let captured = surface.take_captured();
            drop(surface);
            (outcome, captured)
        };

        let handle = session.finish();
        match outcome {
            Ok(()) => NonNull::new(handle)
                .map(|handle| RetainedDrawing {
                    handle,
                    captured,
                    created_on: SameThread::capture(),
                    _marker: PhantomData,
                })
                .ok_or(RecordingError::CreationFailed),
            Err(error) => {
                // X-Plane built a drawing from a body that did not finish, and nobody can use it:
                // destroy it rather than returning the error with the drawing still allocated.
                if let Some(handle) = NonNull::new(handle) {
                    unsafe { xplm_sys::XPLMDestroyRetainedDrawing(handle.as_ptr()) };
                }
                Err(RecordingError::ClosureFailed(error))
            }
        }
    }
}

impl<M: ReplayMarker> Drop for RetainedDrawing<M> {
    fn drop(&mut self) {
        self.created_on
            .assert_same("panel::RetainedDrawing (XPLMDestroyRetainedDrawing)");
        unsafe { xplm_sys::XPLMDestroyRetainedDrawing(self.handle.as_ptr()) };
        // The captured references are released after this handle, which is the order X-Plane's
        // capture rule asks for: destroy a recording before anything it was drawn from.
    }
}

/// One open recording session. `Drop` ends it, so a body that fails or panics cannot leave the
/// session open.
///
/// A guard rather than a call after the body, because X-Plane's own handling of a session left open
/// is to report it and discard the drawing, which leaves the handle nowhere anyone can reach.
struct Session {
    /// Whether `XPLMEndRetainedDrawing` still has to run. Cleared by [`Session::finish`], so the
    /// guard ends the session exactly once.
    open: bool,
}

impl Session {
    /// Opens a session, unless one is open already. The nested case is answered by `None` before
    /// X-Plane is called.
    fn open() -> Option<Self> {
        if RECORDING
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return None;
        }
        unsafe { xplm_sys::XPLMBeginRetainedDrawing() };
        Some(Session { open: true })
    }

    /// Ends the session and returns the handle X-Plane built, which is null when the drawing could
    /// not be built.
    fn finish(&mut self) -> *mut c_void {
        debug_assert!(
            self.open,
            "a recording session is closed once: XPLMEndRetainedDrawing twice over one session \
             would end a session somebody else has open by now"
        );
        self.open = false;
        unsafe { xplm_sys::XPLMEndRetainedDrawing() }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if self.open {
            let handle = unsafe { xplm_sys::XPLMEndRetainedDrawing() };
            // The body never finished, so this handle has no owner: destroy it.
            if let Some(handle) = NonNull::new(handle) {
                unsafe { xplm_sys::XPLMDestroyRetainedDrawing(handle.as_ptr()) };
            }
        }
        RECORDING.store(false, Ordering::Release);
    }
}

impl<R: Rotation, P: Phase> GraphicsContext<'_, R, P> {
    /// Replays `drawing` once, using the state this surface is drawing with.
    ///
    /// The commands were issued once, during recording, so this is cheap enough to call every frame
    /// and more than once per frame. Where the drawing lands is decided here: translate and scale
    /// always work, and a [`Rotated`] surface accepts a recording made by either rotatable form.
    ///
    /// The gate is on the argument's marker rather than the surface's, because `XPLMDrawRetained`
    /// is the only call on X-Plane's axis-aligned list where the risk is in the argument: the rule
    /// is "if the retained drawing contains any of the above". A mismatch is a compile error here,
    /// where a runtime check would have returned an error.
    ///
    /// Replaying while another recording is in progress is allowed. X-Plane's capture rule includes
    /// "other retained drawings used during recording", so recordings can be composed, and the
    /// outer recording then keeps the inner one alive.
    ///
    /// ```rust
    /// # use std::rc::Rc;
    /// # use xplm::panel::{Anywhere, GraphicsContext, RetainedDrawing};
    /// # fn frame(g: &mut GraphicsContext<'_>, needle: &Rc<RetainedDrawing<Anywhere>>)
    /// # -> Result<(), xplm::panel::TransformError> {
    /// // Turn a recording to a heading. The scope does nothing except place it.
    /// g.transform()
    ///     .rotate(xplm::geometry::Point::from_xy(100.0, 100.0), 30.0)?
    ///     .perform(|inner| inner.draw_retained(needle));
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// ```compile_fail
    /// # use std::rc::Rc;
    /// # use xplm::panel::{GraphicsContext, PlaceUnrotated, RetainedDrawing};
    /// # fn frame(g: &mut GraphicsContext<'_>, card: &Rc<RetainedDrawing<PlaceUnrotated>>) {
    /// // Does not compile: `card` may contain something axis-aligned, and this surface is
    /// // rotated.
    /// g.transform()
    ///     .rotate(xplm::geometry::Point::from_xy(100.0, 100.0), 30.0)
    ///     .expect("finite rotation")
    ///     .perform(|inner| inner.draw_retained(card));
    /// # }
    /// ```
    pub fn draw_retained<M: ReplayableAt<R>>(&mut self, drawing: &Rc<RetainedDrawing<M>>) {
        self.report_resource(drawing);
        unsafe { xplm_sys::XPLMDrawRetained(drawing.handle.as_ptr()) };
    }
}
