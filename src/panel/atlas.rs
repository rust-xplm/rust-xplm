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

//! Texture atlases: images packed into one GPU texture, and the five ways to draw one of
//! them.
//!
//! An atlas has two states and one transition, and the type carries which state a value is
//! in. [`TextureAtlas`] on its own means the atlas a plugin fills: images are added, nothing
//! is drawn. [`TextureAtlas::bake`] consumes it and answers [`TextureAtlasBaked`], which takes
//! no more images and is the only atlas a draw command accepts.
//!
//! The state is in the type rather than in a flag checked at the call, because this is the one
//! place in the module where the SDK says outright that checking is impossible:
//!
//! > An atlas is either being filled or baked, and most routines here have a precondition on
//! > which of the two it is ... a violated precondition is a bug in your plugin, so no return
//! > value is defined for one - do not write code that tests for it.
//!
//! So there is nothing to inspect and nothing to recover from: X-Plane reports a violated
//! precondition to the error callback and Log.txt, by which time it has happened. A
//! `baked: bool` plus a `debug_assert!` is the most a field could offer, and for two states with
//! one transition that is weaker than the marker pair above - which cannot be caught out, because
//! the calls that would make it wrong do not compile.
//!
//! Filling an atlas needs no drawing surface, so that is where it belongs: paths and decoded
//! pixels go in and the sheet is baked in [`Plugin::start`](crate::plugin::Plugin::start),
//! once, rather than on the first frame that wants an icon. [`TextureAtlas::image_size`]
//! answers before the bake too, which is when a layout usually wants to know what art it has
//! added but not yet packed measures.

use super::context::{GraphicsContext, Phase, Rotation};
use super::private::Sealed;
use super::{Color, Error, TextureVertex};
use crate::geometry::{Point, Rect, Size};
use crate::internal::SameThread;
use std::ffi::c_void;
use std::ffi::CString;
use std::marker::PhantomData;
use std::mem;
use std::num::NonZeroU32;
use std::os::raw::c_int;
use std::ptr::NonNull;
use std::rc::Rc;

/// Which half of an atlas's life a [`TextureAtlas`] is in. Sealed, like the drawing-state
/// markers: [`Unbaked`] and [`Baked`] are the whole set.
pub trait AtlasState: Sealed {}

/// Being filled: the `add_*` commands are reachable and no draw command is. What
/// [`TextureAtlas::new`] answers.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum Unbaked {}

/// Packed and uploaded, exactly once - and no image is added after that. What
/// [`TextureAtlas::bake`] answers, and the only state a draw command takes.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum Baked {}

impl Sealed for Unbaked {}
impl Sealed for Baked {}
impl AtlasState for Unbaked {}
impl AtlasState for Baked {}

/// One image in an atlas.
///
/// X-Plane numbers them from 0 and reserves `-1` for "the image could not be loaded", so the
/// `int` at the FFI edge is a `u32` here: the failure becomes an `Err` and the negative half of
/// the type stops existing. Only the four `add_*` commands produce one - and it is the same
/// value every `draw_image*` command wants, so one index space has one name.
///
/// An alias rather than a newtype: sealed, it could say "this came from an atlas" but never
/// "from which one", which is the part worth knowing.
pub type ImageIndex = u32;

/// X-Plane's addressing of an image set - `index + y * inCellsX + x`, cells numbered
/// row-major from the first cell the set command answered - as one function instead of
/// arithmetic every caller re-types.
///
/// ```rust
/// # use std::num::NonZeroU32;
/// # use xplm::panel::grid_cell;
/// // A 3x2 sprite sheet whose first cell `add_image_file_set` numbered 4.
/// let cells_x = NonZeroU32::new(3).unwrap();
/// assert_eq!(grid_cell(4, cells_x, 0, 0), 4);
/// assert_eq!(grid_cell(4, cells_x, 2, 0), 6);
/// assert_eq!(grid_cell(4, cells_x, 0, 1), 7);
/// assert_eq!(grid_cell(4, cells_x, 2, 1), 9);
/// ```
pub fn grid_cell(first: ImageIndex, cells_x: NonZeroU32, col: u32, row: u32) -> ImageIndex {
    // `u64` so the product cannot wrap before the clamp below, and saturating so an absurd row
    // count cannot overflow the sum either: below `ImageIndex::MAX` every step here is exact.
    let sheet_row = u64::from(row).saturating_mul(u64::from(cells_x.get()));
    let index = u64::from(first)
        .saturating_add(sheet_row)
        .saturating_add(u64::from(col));
    // A row or column past the end of the sheet addresses an image no `add_*` handed out, so
    // all there is to get right is not wrapping into a plausible low index instead.
    u32::try_from(index).unwrap_or(ImageIndex::MAX)
}

/// The baked half of [`TextureAtlas`], named so the draw signatures read plainly.
pub type TextureAtlasBaked = TextureAtlas<Baked>;

/// A texture atlas: images added while [`Unbaked`], baked once, drawn from as [`Baked`].
///
/// ```rust
/// # use std::num::NonZeroU32;
/// # use std::rc::Rc;
/// # use xplm::panel::{grid_cell, Error, ImageIndex, TextureAtlas, TextureAtlasBaked};
/// # fn load() -> Result<(Rc<TextureAtlasBaked>, ImageIndex, Option<u32>), Error> {
/// // No drawing surface anywhere in here: this is start-up work.
/// let mut atlas = TextureAtlas::new()?;
/// let icon = atlas.add_image_file("Resources/icons/compass.png")?;
/// let cells_x = NonZeroU32::new(2).unwrap();
/// let first_knob = atlas.add_image_file_set("Resources/icons/knobs.png", cells_x, cells_x)?;
/// // The other three cells of that 2x2 sheet are row-major from the answer above, and an image's
/// // size is already known here: packing does not resize anything.
/// let last_knob = grid_cell(first_knob, cells_x, 1, 1);
/// let width = atlas.image_size(last_knob).map(|size| size.width().get());
/// let atlas = Rc::new(atlas.bake());
/// Ok((atlas, icon, width))
/// # }
/// ```
///
/// **Not `Copy`, not `Clone`.** Nothing inside X-Plane refcounts an atlas handle, so a second
/// owner would be a second `XPLMDestroyTextureAtlas` and a set of copies pointing at a freed
/// GPU texture. Share with [`Rc`](std::rc::Rc), which is also what the draw commands ask for.
///
/// ```compile_fail
/// // No way to copy an atlas, so no way to destroy one twice.
/// # async fn demo() -> Result<(), xplm::panel::Error> {
/// let atlas = xplm::panel::TextureAtlas::new()?;
/// let second = atlas.clone();
/// # Ok(())
/// # }
/// ```
///
/// The two states are the other half of the same kind of guarantee: an unbaked atlas cannot be
/// drawn with, and a baked one cannot be given more images or baked again.
///
/// ```compile_fail
/// # fn demo(
/// #     g: &mut xplm::panel::GraphicsContext<'_, xplm::panel::Unrotated>,
/// #     unbaked: xplm::panel::TextureAtlas,
/// #     icon: u32,
/// # ) {
/// // `draw_image` takes `&Rc<TextureAtlasBaked>`, and an unbaked atlas is a different type.
/// g.draw_image(&std::rc::Rc::new(unbaked), icon, xplm::panel::Color::WHITE,
///     xplm::geometry::Point::from_xy(0.0, 0.0));
/// # }
/// ```
///
/// ```compile_fail
/// // The same rule from the other side: an atlas draws nothing by itself. Every image command is
/// // a method on the surface a draw callback is handed, so there is no `atlas.draw(..)` - which
/// // is what leaves the loading above free of a context.
/// # fn demo(atlas: &std::rc::Rc<xplm::panel::TextureAtlasBaked>) {
/// atlas.draw_image(
///     0,
///     xplm::panel::Color::WHITE,
///     xplm::geometry::Point::from_xy(0.0, 0.0),
/// );
/// # }
/// ```
///
/// ```compile_fail
/// # fn demo(unbaked: xplm::panel::TextureAtlas) {
/// // A second bake is not something that can happen to a baked atlas.
/// let baked = unbaked.bake();
/// let again = baked.bake();
/// # let _ = again;
/// # }
/// ```
///
/// ```compile_fail
/// # fn demo(mut unbaked: xplm::panel::TextureAtlas) {
/// // Nor can images be added after the sheet is packed: the adds belong to the value `bake`
/// // consumed.
/// let baked = unbaked.bake();
/// let late = unbaked.add_image_file("late.png");
/// # let _ = (baked, late);
/// # }
/// ```
#[derive(Debug)]
pub struct TextureAtlas<S: AtlasState = Unbaked> {
    /// Never null: [`TextureAtlas::new`] refuses the null that `XPLMCreateTextureAtlas` can
    /// answer, so every call below hands this to X-Plane without checking it again.
    handle: NonNull<c_void>,
    /// Debug-build guard for the main-thread rule; see `internal::SameThread`.
    created_on: SameThread,
    /// Which half of its life this value is in, with nothing stored for it: the state is a
    /// reason to compile or not compile, not a fact to read at run time.
    _state: PhantomData<S>,
}

// An atlas is its handle plus the debug-only thread guard, and changing the state marker
// changes which methods exist and not one byte of the value.
static_assert!(
    mem::size_of::<TextureAtlas<Unbaked>>()
        == mem::size_of::<usize>() + mem::size_of::<SameThread>()
);
static_assert!(mem::size_of::<TextureAtlas<Unbaked>>() == mem::size_of::<TextureAtlas<Baked>>());
static_assert!(mem::align_of::<TextureAtlas<Unbaked>>() == mem::align_of::<TextureAtlas<Baked>>());

impl TextureAtlas<Unbaked> {
    /// Creates an empty atlas, ready to be filled and then baked.
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] naming `XPLMCreateTextureAtlas` if X-Plane answers a null handle.
    /// X-Plane documents neither the failure nor a reason for one, so nothing further is known
    /// than that there is no atlas.
    // `Default` is what clippy asks a no-argument `new` for, and a creator that can fail
    // cannot have one.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Result<Self, Error> {
        let created_on = SameThread::capture();
        let handle = unsafe { xplm_sys::XPLMCreateTextureAtlas() };
        NonNull::new(handle)
            .map(|handle| TextureAtlas {
                handle,
                created_on,
                _state: PhantomData,
            })
            .ok_or(Error::Failed {
                call: "XPLMCreateTextureAtlas",
            })
    }

    /// Loads a PNG file and adds it as one image, answering the index it was given.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidString`] if the path contains an interior NUL - a path that cannot reach
    /// X-Plane at all, which the `int` this answers could not tell apart from a file X-Plane
    /// declined. [`Error::ImageLoadFailed`] for the file X-Plane declined, whose entire answer
    /// is "the image could not be loaded", so nothing more is carried here either.
    pub fn add_image_file<P: AsRef<str>>(&mut self, path: P) -> Result<ImageIndex, Error> {
        self.created_on
            .assert_same("panel::TextureAtlas (XPLMTextureAtlasAddImageFile)");
        let path = CString::new(path.as_ref())?;
        indexed(unsafe {
            xplm_sys::XPLMTextureAtlasAddImageFile(self.handle.as_ptr(), path.as_ptr())
        })
    }

    /// Loads a PNG file, divides it into `cells_x` columns by `cells_y` rows, and adds each
    /// cell as its own image: sprite sheets and image strips.
    ///
    /// The answer is the index of the **first cell, the top-left one**; the rest follow in
    /// row-major order, so the cell at column `x`, row `y` is
    /// [`grid_cell(first, cells_x, x, y)`](grid_cell).
    ///
    /// # Errors
    ///
    /// [`Error::InvalidString`] and [`Error::ImageLoadFailed`], as in
    /// [`TextureAtlas::add_image_file`], plus [`Error::TooLarge`] for a cell count that cannot
    /// be expressed as the positive `c_int` X-Plane takes.
    pub fn add_image_file_set<P: AsRef<str>>(
        &mut self,
        path: P,
        cells_x: NonZeroU32,
        cells_y: NonZeroU32,
    ) -> Result<ImageIndex, Error> {
        self.created_on
            .assert_same("panel::TextureAtlas (XPLMTextureAtlasAddImageFileSet)");
        let path = CString::new(path.as_ref())?;
        let (cells_x, cells_y) = (positive(cells_x, "cells_x")?, positive(cells_y, "cells_y")?);
        indexed(unsafe {
            xplm_sys::XPLMTextureAtlasAddImageFileSet(
                self.handle.as_ptr(),
                path.as_ptr(),
                cells_x,
                cells_y,
            )
        })
    }

    /// Adds one image from raw pixels, answering the index it was given: RGBA, four bytes per
    /// pixel, rows ordered top to bottom.
    ///
    /// What the bytes *mean* is X-Plane's contract and cannot be inspected from a slice, so it
    /// is documented instead: four bytes per pixel in that order, one row after another, the
    /// top row first. [`Color::to_rgba_bytes`] answers a color in exactly that order, which is
    /// the one spelling to reach for when a buffer is painted from colors rather than read from
    /// a decoder.
    ///
    /// # Errors
    ///
    /// [`Error::BufferSizeMismatch`] unless `rgba` is exactly `width * height * 4` bytes,
    /// checked here before X-Plane is given anything: `as_ptr()` drops the length and X-Plane
    /// proceeds from the dimensions, so a short buffer is an out-of-bounds read inside the
    /// simulator rather than a rejected call. Nothing is added on the way out.
    /// [`Error::TooLarge`] for a dimension that cannot be expressed as the positive `c_int`
    /// X-Plane takes - unreachable in practice, because a buffer that long does not exist for
    /// the length check to accept.
    ///
    /// ```compile_fail
    /// # async fn demo(mut atlas: xplm::panel::TextureAtlas) -> Result<(), xplm::panel::Error> {
    /// let rgba = [0u8; 4 * 8 * 8];
    /// // Plain integers are refused, so a `0` width - and the zero-sized image it would ask
    /// // X-Plane for - cannot be written at this call.
    /// atlas.add_image(&rgba, 8, 8)?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn add_image(
        &mut self,
        rgba: &[u8],
        width: NonZeroU32,
        height: NonZeroU32,
    ) -> Result<ImageIndex, Error> {
        self.created_on
            .assert_same("panel::TextureAtlas (XPLMTextureAtlasAddImage)");
        check_rgba_len(rgba, width, height)?;
        let (width, height) = (positive(width, "width")?, positive(height, "height")?);
        indexed(unsafe {
            xplm_sys::XPLMTextureAtlasAddImage(self.handle.as_ptr(), rgba.as_ptr(), width, height)
        })
    }

    /// [`TextureAtlas::add_image`] from raw pixels, divided into a grid of cells the way
    /// [`TextureAtlas::add_image_file_set`] divides a file.
    ///
    /// `width` and `height` are the **whole sheet's** dimensions, not a cell's, so the buffer
    /// is `width * height * 4` bytes with the cell count appearing nowhere in that. Sized per
    /// cell is the natural mistake and the one the SDK's wording leaves room for.
    ///
    /// # Errors
    ///
    /// As [`TextureAtlas::add_image`], plus [`Error::TooLarge`] for a cell count that cannot be
    /// expressed as a positive `c_int`.
    pub fn add_image_set(
        &mut self,
        rgba: &[u8],
        width: NonZeroU32,
        height: NonZeroU32,
        cells_x: NonZeroU32,
        cells_y: NonZeroU32,
    ) -> Result<ImageIndex, Error> {
        self.created_on
            .assert_same("panel::TextureAtlas (XPLMTextureAtlasAddImageSet)");
        check_rgba_len(rgba, width, height)?;
        let (width, height) = (positive(width, "width")?, positive(height, "height")?);
        let (cells_x, cells_y) = (positive(cells_x, "cells_x")?, positive(cells_y, "cells_y")?);
        indexed(unsafe {
            xplm_sys::XPLMTextureAtlasAddImageSet(
                self.handle.as_ptr(),
                rgba.as_ptr().cast(),
                width,
                height,
                cells_x,
                cells_y,
            )
        })
    }

    /// Packs everything added so far into a GPU texture, in the only moment that is legal for
    /// it: after the last image, before the first draw.
    ///
    /// The unbaked atlas is consumed and the same handle comes back as a
    /// [`TextureAtlasBaked`] - the half that can be drawn with, which can never be baked again:
    /// "an atlas is baked exactly once, and takes no more images after that".
    ///
    /// Infallible: `XPLMTextureAtlasBake` has nothing to report, and the precondition it
    /// guarded is now unrepresentable. Of everything in this file, this is the one call that
    /// touches the GPU, so an example that bakes at start-up is the live check that X-Plane is
    /// ready for it there; the adds that came before it are CPU work and need nothing live.
    #[must_use = "the baked atlas is the value that can be drawn with; dropping the result \
                  releases the atlas"]
    pub fn bake(self) -> TextureAtlasBaked {
        self.created_on
            .assert_same("panel::TextureAtlas (XPLMTextureAtlasBake)");
        unsafe { xplm_sys::XPLMTextureAtlasBake(self.handle.as_ptr()) };
        let baked = TextureAtlas {
            handle: self.handle,
            created_on: self.created_on,
            _state: PhantomData,
        };
        // The handle moves to the baked value, whose `Drop` is then the one place it is
        // released. Forgetting `self` is what keeps this exactly one `XPLMDestroyTextureAtlas`:
        // dropping both would be a double free, and moving the fields out of `self` instead is
        // not allowed of a type that has a `Drop`.
        mem::forget(self);
        baked
    }
}

impl<S: AtlasState> TextureAtlas<S> {
    /// The size in pixels of one image or cell.
    ///
    /// Legal in either state and the same answer in both, because "packing an atlas never
    /// resizes your images". Before the bake is the usual time to want it: that is when a panel
    /// is being laid out around art that has been added and not yet packed.
    ///
    /// `None` for an index this atlas does not have. X-Plane defines no answer for one, and a
    /// pixel count of zero or less is not a size any atlas built through these signatures can
    /// hold, so `Option` carries "no such image" and `NonZeroU32` carries the rest - which is
    /// to say a plugin never sanity-checks a size it got from here.
    ///
    /// ```rust
    /// # use xplm::panel::{ImageIndex, TextureAtlas, Unbaked};
    /// # fn layout(atlas: &TextureAtlas<Unbaked>, icon: ImageIndex) -> f32 {
    /// // Measured before the bake, because this is where the case gets its width.
    /// match atlas.image_size(icon) {
    ///     Some(size) => size.width().get() as f32,
    ///     None => 0.0,
    /// }
    /// # }
    /// ```
    pub fn image_size(&self, index: ImageIndex) -> Option<Size<NonZeroU32>> {
        self.created_on
            .assert_same("panel::TextureAtlas (XPLMTextureAtlasGetImageWidth/Height)");
        let index = c_int::try_from(index).ok()?;
        let width = pixels(unsafe {
            xplm_sys::XPLMTextureAtlasGetImageWidth(self.handle.as_ptr(), index)
        })?;
        let height = pixels(unsafe {
            xplm_sys::XPLMTextureAtlasGetImageHeight(self.handle.as_ptr(), index)
        })?;
        Some(Size::from_wh(width, height))
    }
}

// One `Drop` for both states: `Drop` cannot be specialized, and both halves release the same
// handle the same way here anyway.
impl<S: AtlasState> Drop for TextureAtlas<S> {
    fn drop(&mut self) {
        self.created_on
            .assert_same("panel::TextureAtlas (XPLMDestroyTextureAtlas)");
        unsafe { xplm_sys::XPLMDestroyTextureAtlas(self.handle.as_ptr()) };
    }
}

/// A dimension or cell count as the positive `c_int` X-Plane takes, refused rather than
/// wrapped.
///
/// A bare `as i32` would take 3_000_000_000 and hand over -1_294_967_296, which is the
/// negative size the `NonZeroU32` argument exists to make unrepresentable.
fn positive(value: NonZeroU32, argument: &'static str) -> Result<c_int, Error> {
    c_int::try_from(value.get()).map_err(|_| Error::TooLarge {
        argument,
        value: u64::from(value.get()),
    })
}

/// An image index X-Plane answered: its documented `-1` is "the image could not be loaded",
/// and any other negative is that same failure in a form X-Plane did not predict.
fn indexed(answer: c_int) -> Result<ImageIndex, Error> {
    u32::try_from(answer).map_err(|_| Error::ImageLoadFailed)
}

/// A pixel count as the type this module answers with, zero and anything unreachable included
/// in "no such image". See [`TextureAtlas::image_size`].
fn pixels(answer: c_int) -> Option<NonZeroU32> {
    NonZeroU32::new(u32::try_from(answer).ok()?)
}

/// An image index as X-Plane takes it.
///
/// Every index a plugin legitimately holds came from an `add_*`, and those are non-negative
/// `int`s X-Plane itself answered, so this only changes the value for an index that was
/// arithmetic gone past the end of a sheet - which X-Plane defines nothing about, asking as
/// it does for "an index that one of the add routines returned to you". Sent as `-1`, such an
/// index arrives as the value X-Plane already reads as "no image", which is what it means; sent
/// as a cast, it would arrive as some other negative and look like a different bug.
fn index_arg(index: ImageIndex) -> c_int {
    c_int::try_from(index).unwrap_or(-1)
}

/// Checks a raw-pixel buffer against the dimensions it is added with, before either reaches
/// X-Plane. See [`TextureAtlas::add_image`]'s errors.
fn check_rgba_len(rgba: &[u8], width: NonZeroU32, height: NonZeroU32) -> Result<(), Error> {
    // Every dimension X-Plane can be told about multiplies out to a byte count that fits a
    // `usize` on a 64-bit host, and on any host where one does not, no `&[u8]` can be that long
    // either - so the ceiling is the truthful single number for "more than this buffer".
    let expected = super::rgba_buffer_len(width.get(), height.get()).unwrap_or(usize::MAX);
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

/// Where an image goes when its own size is not the answer: the pivot inside the image, the
/// point in the panel it lands on, and the scale and turn applied about that pivot.
///
/// One value because these four describe one placement. `XPLMTextureAtlasDrawScaled` spells
/// them as seven loose floats, and seven loose floats at a call site is how a destination and a
/// pivot get swapped.
#[derive(Debug, Copy, Clone)]
pub struct ImagePlacement {
    /// The panel point that `pivot_in_image` lands on.
    pub at_panel: Point<f32>,
    /// The pivot, in pixels from the image's bottom-left corner. Turning a needle about its own
    /// centre is a pivot of half its size.
    pub pivot_in_image: Point<f32>,
    /// Scale about the pivot, `1.0` on each axis being native resolution. This is not
    /// [`GraphicsTransform::scale`](crate::panel::GraphicsTransform::scale), where a zero
    /// factor is refused: the entry point behind this one states no range, so nothing here
    /// does either.
    pub scale: Size<f32>,
    /// Clockwise turn in degrees, about the pivot.
    pub rotate_cw_deg: f32,
}

impl Default for ImagePlacement {
    /// The identity: the image's bottom-left corner on the origin, at native size and unturned.
    fn default() -> Self {
        ImagePlacement {
            at_panel: Point::from_xy(0.0, 0.0),
            pivot_in_image: Point::from_xy(0.0, 0.0),
            scale: Size::from_wh(1.0, 1.0),
            rotate_cw_deg: 0.0,
        }
    }
}

impl<R: Rotation, P: Phase> GraphicsContext<'_, R, P> {
    /// Draws one image at its native resolution, with its top-left corner at `top_left` and
    /// extending rightward and downward from there.
    ///
    /// `tint` is multiplied into the texture, so [`Color::WHITE`] - the identity X-Plane
    /// names - leaves the image exactly as the file made it, and anything else dims it.
    ///
    /// The atlas is counted rather than borrowed because anything that draws with it has to
    /// keep it alive: X-Plane holds an atlas by handle alone, so `Rc` is what says "someone can
    /// still draw with this" in the type, where a borrow says only "not after this call
    /// returns".
    ///
    /// ```rust
    /// # use std::rc::Rc;
    /// # use xplm::geometry::Point;
    /// # use xplm::panel::{
    /// #     Color, GraphicsContext, ImageIndex, TextureAtlasBaked, Unrotated,
    /// # };
    /// # fn frame(
    /// #     g: &mut GraphicsContext<'_, Unrotated>,
    /// #     atlas: &Rc<TextureAtlasBaked>,
    /// #     icon: ImageIndex,
    /// # ) {
    /// g.draw_image(atlas, icon, Color::WHITE, Point::from_xy(12.0, 200.0));
    /// # }
    /// ```
    pub fn draw_image(
        &mut self,
        atlas: &Rc<TextureAtlasBaked>,
        index: ImageIndex,
        tint: Color,
        top_left: Point<f32>,
    ) {
        let (x, y) = top_left.into_xy();
        self.report_resource(atlas);
        unsafe {
            xplm_sys::XPLMTextureAtlasDrawAt(
                atlas.handle.as_ptr(),
                index_arg(index),
                tint.as_raw(),
                x,
                y,
            );
        }
    }

    /// [`GraphicsContext::draw_image`], stretched or compressed to fill `rect` exactly.
    pub fn draw_image_in(
        &mut self,
        atlas: &Rc<TextureAtlasBaked>,
        index: ImageIndex,
        tint: Color,
        rect: Rect<f32>,
    ) {
        self.report_resource(atlas);
        unsafe {
            xplm_sys::XPLMTextureAtlasDrawIn(
                atlas.handle.as_ptr(),
                index_arg(index),
                tint.as_raw(),
                rect.left(),
                rect.top(),
                rect.right(),
                rect.bottom(),
            );
        }
    }

    /// [`GraphicsContext::draw_image_in`] with 9-slice scaling: the image is divided into a 3x3
    /// grid, its four corners drawn at native size, its four edges stretched along one axis and
    /// its center stretched both ways - which is what keeps a button's or a panel frame's border
    /// from smearing when the thing it is drawn into is not the size the art was made at.
    pub fn draw_image_stretched(
        &mut self,
        atlas: &Rc<TextureAtlasBaked>,
        index: ImageIndex,
        tint: Color,
        rect: Rect<f32>,
    ) {
        self.report_resource(atlas);
        unsafe {
            xplm_sys::XPLMTextureAtlasDrawStretched(
                atlas.handle.as_ptr(),
                index_arg(index),
                tint.as_raw(),
                rect.left(),
                rect.top(),
                rect.right(),
                rect.bottom(),
            );
        }
    }

    /// [`GraphicsContext::draw_image`] with arbitrary scale and rotation about a point inside
    /// the image: the pivot is lined up with `at_panel`, and scale and turn are applied about
    /// it.
    ///
    /// This turns the image, not the coordinate system, so unlike
    /// [`GraphicsTransform::rotate`](crate::panel::GraphicsTransform::rotate) it leaves nothing
    /// else behind - a needle can turn without the surface losing its clip commands.
    ///
    /// ```rust
    /// # use std::rc::Rc;
    /// # use xplm::geometry::Point;
    /// # use xplm::panel::{
    /// #     Color, GraphicsContext, ImageIndex, ImagePlacement, TextureAtlasBaked, Unrotated,
    /// # };
    /// # fn frame(
    /// #     g: &mut GraphicsContext<'_, Unrotated>,
    /// #     atlas: &Rc<TextureAtlasBaked>,
    /// #     needle: ImageIndex,
    /// #     degrees: f32,
    /// # ) {
    /// g.draw_image_scaled(
    ///     atlas,
    ///     needle,
    ///     Color::WHITE,
    ///     ImagePlacement {
    ///         at_panel: Point::from_xy(120.0, 120.0),
    ///         // A 32x8 needle image with its bearing end at its own center.
    ///         pivot_in_image: Point::from_xy(16.0, 4.0),
    ///         rotate_cw_deg: degrees,
    ///         ..Default::default()
    ///     },
    /// );
    /// # }
    /// ```
    pub fn draw_image_scaled(
        &mut self,
        atlas: &Rc<TextureAtlasBaked>,
        index: ImageIndex,
        tint: Color,
        placement: ImagePlacement,
    ) {
        let (x_panel, y_panel) = placement.at_panel.into_xy();
        let (x_atlas, y_atlas) = placement.pivot_in_image.into_xy();
        let (x_scale, y_scale) = placement.scale.into_wh();
        self.report_resource(atlas);
        unsafe {
            xplm_sys::XPLMTextureAtlasDrawScaled(
                atlas.handle.as_ptr(),
                index_arg(index),
                tint.as_raw(),
                x_panel,
                y_panel,
                x_atlas,
                y_atlas,
                x_scale,
                y_scale,
                placement.rotate_cw_deg,
            );
        }
    }

    /// [`GraphicsContext::draw_image`] onto an arbitrary triangle-strip mesh, every vertex
    /// carrying where it is in the panel and which point of the image lands on it.
    ///
    /// The texture coordinates are per image, never per sheet: X-Plane applies whatever packing
    /// the image ended up in, which is why one mesh can be drawn with any index without being
    /// rebuilt, and why the same `&[TextureVertex]` means the same thing to
    /// [`GraphicsContext::draw_texture_mesh`]. Coordinates outside 0.0..=1.0 are not clamped -
    /// they sample whatever image shares the sheet next door - so keep them in range.
    ///
    /// `mesh` must be at least three vertices, which a debug build asserts: X-Plane states the
    /// minimum and defines no answer below it, the same shape as
    /// [`GraphicsContext::lines`]'s even count.
    pub fn draw_image_mesh(
        &mut self,
        atlas: &Rc<TextureAtlasBaked>,
        index: ImageIndex,
        tint: Color,
        mesh: &[TextureVertex],
    ) {
        debug_assert!(
            mesh.len() >= 3,
            "draw_image_mesh: {} vertices, a triangle strip needs at least 3",
            mesh.len()
        );
        self.report_resource(atlas);
        unsafe {
            xplm_sys::XPLMTextureAtlasDrawMesh(
                atlas.handle.as_ptr(),
                index_arg(index),
                tint.as_raw(),
                TextureVertex::as_sys(mesh),
                TextureVertex::count(mesh),
            );
        }
    }
}
