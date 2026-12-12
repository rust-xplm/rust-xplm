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

//! Fonts: the handle, the faces it draws with, and the text commands on a surface.
//!
//! A font is built once and painted with many times. [`Font`] owns the handle
//! `XPLMCreateFont` answers and the TrueType faces added to it; the four draws on
//! [`GraphicsContext`] paint with it, and the four measurements on `Font` answer what a
//! label will cost before anything is placed.
//!
//! Only the draws need a surface, which is what puts the rest of the file where a plugin
//! wants it: faces are read from disk and a layout is measured in `Plugin::start`, with the
//! simulator not yet drawing, and a draw callback then does nothing but paint. Those calls
//! carry `internal::SameThread` on the handle, so the main-thread rule they are documented
//! with is a named panic rather than an X-Plane exit; the draws cannot be reached off a
//! callback in the first place.
//!
//! Text is legal while a rotation is in effect.
//! [`GraphicsTransform::rotate`](crate::panel::GraphicsTransform::rotate) takes the clip
//! commands away; [`draw_text_rotated`](GraphicsContext::draw_text_rotated) turns one string
//! and leaves the coordinate system alone. Those are different things.

use super::context::{GraphicsContext, Phase, Rotation};
use super::{Color, Error};
use crate::geometry::Point;
use crate::internal::SameThread;
use std::ffi::{c_void, CString};
use std::mem;
use std::os::raw::c_int;
use std::ptr::NonNull;
use std::rc::Rc;

/// Which glyphs a [`Font`] rasterizes, chosen when it is created.
///
/// This is `XPLMCharSet_t`: it decides which glyphs are rasterized, so text outside the set a
/// font was made with is not available for it. There is no getter, so which set that was is
/// the plugin's to remember.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum CharSet {
    /// Digits 0-9 and common numeric punctuation only - what a numeric readout needs.
    Digits = xplm_sys::xplm_CharSetDigits as i32,

    /// The printable ASCII range, codes 32 to 126.
    Ascii = xplm_sys::xplm_CharSetASCII as i32,

    /// Full Unicode support; glyphs are rasterized on demand.
    Unicode = xplm_sys::xplm_CharSetUnicode as i32,
}

/// Where a drawn string sits relative to the position it was given.
///
/// This is `XPLMJustification_t`, and X-Plane states the rule completely: the position a
/// draw takes "is the baseline of the text at the anchor point determined by justification".
/// The anchor is horizontal; `y` is the baseline for all three.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum Justification {
    /// `x` is the left edge of the string.
    Left = xplm_sys::xplm_JustLeft as i32,

    /// `x` is the horizontal center of the string.
    Center = xplm_sys::xplm_JustCenter as i32,

    /// `x` is the right edge of the string.
    Right = xplm_sys::xplm_JustRight as i32,
}

/// The vertical dimensions of one line of a font at a size, in pixels.
///
/// This is what [`Font::metrics`] answers - `XPLMFontMetrics_t` without its `structSize`,
/// which this crate sets from `size_of` the C struct at every call.
#[derive(Debug, Copy, Clone, PartialEq)]
pub struct FontMetrics {
    /// Total line height including leading.
    pub line_height: f32,
    /// Baseline to the top of the tallest glyph.
    pub line_ascent: f32,
    /// Baseline to the bottom of the lowest descender. A distance below the baseline, so
    /// X-Plane gives it positive.
    pub line_descent: f32,
}

/// One X-Plane font: the handle `XPLMCreateFont` made, plus the faces added to it, released
/// by `XPLMDestroyFont` when this goes out of scope.
///
/// Every call on it is main-thread - guarded by `internal::SameThread`, as the crate's other
/// handles are - and none of them needs a drawing surface. The four text draws are on
/// [`GraphicsContext`] because they paint, and nothing here does.
///
/// **Not `Copy`, not `Clone`.** Nothing inside X-Plane refcounts a font handle, so a second
/// owner would be a second destroy and a set of copies pointing at freed memory. Share with
/// [`Rc`](std::rc::Rc)<`Font>`, which is what [`TextDrawParams`] holds for exactly that
/// reason, or pass `&Font`.
///
/// ```compile_fail
/// // No way to copy a font, so no way to destroy one twice.
/// # async fn demo() -> Result<(), xplm::panel::Error> {
/// let font = xplm::panel::Font::new(xplm::panel::CharSet::Ascii)?;
/// let second = font.clone();
/// # Ok(())
/// # }
/// ```
#[derive(Debug)]
pub struct Font {
    /// Never null: [`Font::new`] refuses the null that `XPLMCreateFont` can answer, so the
    /// calls below hand this to X-Plane without checking it again.
    handle: NonNull<c_void>,
    /// Debug-build guard for the main-thread rule; see `internal::SameThread`.
    created_on: SameThread,
}

impl Font {
    /// Creates a font with no faces, ready for [`Font::add_face`].
    ///
    /// `Plugin::start` is the usual place for it: no surface is needed, because no pixels are
    /// touched.
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] naming `XPLMCreateFont` if X-Plane answers a null handle. X-Plane
    /// documents neither the failure nor a reason for one, so nothing further is known than
    /// that there is no font; keeping the null would move the failure into every call that
    /// later passes it to X-Plane.
    pub fn new(charset: CharSet) -> Result<Self, Error> {
        let created_on = SameThread::capture();
        let handle = unsafe { xplm_sys::XPLMCreateFont(charset as c_int) };
        NonNull::new(handle)
            .map(|handle| Font { handle, created_on })
            .ok_or(Error::Failed {
                call: "XPLMCreateFont",
            })
    }

    /// Adds a `.ttf` or `.otf` file to the faces this font draws from.
    ///
    /// Several faces form a fallback chain in the order they were added: "if a glyph is not
    /// found in the first face, subsequent faces are searched in the order they were added",
    /// so the sequence of these calls is part of what the font is. The faces are chosen here,
    /// while the font is still `&mut` and nothing is drawing with it.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidString`] if the path contains an interior NUL - a path that cannot
    /// reach X-Plane at all, which the call's bare 1/0 answer could not tell apart from a
    /// file X-Plane would not load. [`Error::FaceLoadFailed`] if X-Plane declined the file;
    /// the reason goes to the plugin's error callback and Log.txt, so it is not repeated.
    ///
    /// Either way the font is unchanged - "the font is left exactly as it was, so you can
    /// try another path" - which is why retrying with a different path is the recovery.
    /// What failure costs is worth knowing where it can happen: "Drawing with a font that
    /// has no faces draws nothing; it is not an error." A font whose faces all failed is a
    /// blank label, not a broken handle.
    pub fn add_face<P: AsRef<str>>(&mut self, ttf_path: P) -> Result<(), Error> {
        self.created_on.assert_same("panel::Font (XPLMFontAddFace)");
        let path = CString::new(ttf_path.as_ref())?;
        let added = unsafe { xplm_sys::XPLMFontAddFace(self.handle.as_ptr(), path.as_ptr()) };
        if added == 0 {
            Err(Error::FaceLoadFailed)
        } else {
            Ok(())
        }
    }

    /// The vertical dimensions of a line of this font at `size` pixels.
    ///
    /// Metrics depend on the face and the size and on no string, which is why this is the
    /// one measurement that cannot fail.
    pub fn metrics(&self, size: f32) -> FontMetrics {
        self.created_on
            .assert_same("panel::Font (XPLMFontGetMetrics)");
        // `structSize` is what X-Plane reads before it writes, and the three values start at
        // zero so a call that writes nothing answers zero rather than stack noise.
        let mut raw = xplm_sys::XPLMFontMetrics_t {
            structSize: mem::size_of::<xplm_sys::XPLMFontMetrics_t>() as c_int,
            lineHeight: 0.0,
            lineAscent: 0.0,
            lineDescent: 0.0,
        };
        unsafe { xplm_sys::XPLMFontGetMetrics(self.handle.as_ptr(), size, &mut raw) };
        FontMetrics {
            line_height: raw.lineHeight,
            line_ascent: raw.lineAscent,
            line_descent: raw.lineDescent,
        }
    }

    /// How wide `text` would be in pixels if drawn with this font at `size`. Nothing is
    /// drawn.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidString`] if `text` contains an interior NUL. Letting X-Plane stop at
    /// a terminator would measure less than the label, and a box sized from that looks like
    /// a layout bug in the plugin rather than a bad string.
    pub fn measure(&self, size: f32, text: &str) -> Result<f32, Error> {
        self.created_on
            .assert_same("panel::Font (XPLMFontMeasureString)");
        let text = CString::new(text)?;
        Ok(unsafe { xplm_sys::XPLMFontMeasureString(self.handle.as_ptr(), size, text.as_ptr()) })
    }

    /// How many lines `text` occupies when word-wrapped to `width` pixels at `size`.
    ///
    /// `width` is a float because `XPLMFontGetLineCount` takes one; the wrap box on
    /// [`GraphicsContext::draw_text_wrapped`] is an int. That asymmetry is X-Plane's.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidString`], as in [`Font::measure`].
    pub fn line_count(&self, size: f32, text: &str, width: f32) -> Result<usize, Error> {
        self.created_on
            .assert_same("panel::Font (XPLMFontGetLineCount)");
        let text = CString::new(text)?;
        let lines = unsafe {
            xplm_sys::XPLMFontGetLineCount(self.handle.as_ptr(), size, text.as_ptr(), width)
        };
        Ok(count(lines))
    }

    /// How many characters from the beginning of `text` fit in `width` pixels at `size`,
    /// measured left to right.
    ///
    /// X-Plane answers a character count and is handed bytes, so for the ASCII
    /// text a panel readout carries the two are the same and `text.split_at(n)` cuts where
    /// the answer says. With a multibyte UTF-8 string, check `str::is_char_boundary` before
    /// slicing.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidString`], as in [`Font::measure`].
    pub fn fit_forward(&self, size: f32, text: &str, width: f32) -> Result<usize, Error> {
        self.created_on
            .assert_same("panel::Font (XPLMFontFitForward)");
        let text = CString::new(text)?;
        let fits = unsafe {
            xplm_sys::XPLMFontFitForward(self.handle.as_ptr(), size, text.as_ptr(), width)
        };
        Ok(count(fits))
    }

    /// How many characters must be dropped from the beginning of `text` for the rest of it
    /// to fit in `width` pixels at `size` - the truncation for right-aligned readouts.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidString`], as in [`Font::measure`].
    pub fn fit_reverse(&self, size: f32, text: &str, width: f32) -> Result<usize, Error> {
        self.created_on
            .assert_same("panel::Font (XPLMFontFitReverse)");
        let text = CString::new(text)?;
        let skip = unsafe {
            xplm_sys::XPLMFontFitReverse(self.handle.as_ptr(), size, text.as_ptr(), width)
        };
        Ok(count(skip))
    }
}

/// A count X-Plane answers as an `int`, in the `usize` that slices a `&str`.
///
/// Every one of these is documented as a count and so cannot be negative; a negative answer
/// from a call that failed to measure anything becomes zero rather than wrapping into a
/// number no string is that long.
fn count(raw: c_int) -> usize {
    usize::try_from(raw).unwrap_or(0)
}

impl Drop for Font {
    fn drop(&mut self) {
        self.created_on.assert_same("panel::Font (XPLMDestroyFont)");
        unsafe { xplm_sys::XPLMDestroyFont(self.handle.as_ptr()) };
    }
}

/// How a run of text looks: which font, which color, how tall.
///
/// These three travel together through a panel section far more often than any of them
/// changes, so they are one value, hoisted once per styled section; where the text goes and
/// how it lines up are per-call and stay arguments.
///
/// The font is counted rather than borrowed, for two reasons. A delegate stores one of these
/// next to the state it draws from, and an owned font lets it do that without proving a
/// borrow every frame; and X-Plane holds a font by handle alone, so keeping one alive as long
/// as anything drawn with it is the plugin's job - which a counted reference does and a
/// borrow cannot.
///
/// ```rust
/// # fn body(font: &std::rc::Rc<xplm::panel::Font>) {
/// let label = xplm::panel::TextDrawParams {
///     font: std::rc::Rc::clone(font),
///     color: xplm::panel::Color::WHITE,
///     size: 16.0,
/// };
/// // One refcount bump, then the variant the readout is drawn with.
/// let mut value = label.clone();
/// value.size = 24.0;
/// value.color = xplm::panel::Color::rgba(1.0, 0.75, 0.0, 1.0);
/// # let _ = (label, value);
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct TextDrawParams {
    /// The face set to draw with, counted: see the type's note on why the font is owned.
    pub font: Rc<Font>,
    /// The color of every glyph in the run.
    pub color: Color,
    /// Font size in pixels, the unit every other panel coordinate here uses.
    pub size: f32,
}

impl<R: Rotation, P: Phase> GraphicsContext<'_, R, P> {
    /// Draws `text` with its baseline at `at`, anchored as `just` says.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidString`] if `text` contains an interior NUL, which is a string that
    /// cannot be handed to C rather than a draw that went wrong. It is the only failure any
    /// of the four text draws has, and a caption written as a literal can never produce it:
    /// the `?` there is uniformity, not a branch.
    ///
    /// ```rust
    /// # use xplm::geometry::Point;
    /// # use xplm::panel::{Color, GraphicsContext, Justification, TextDrawParams, Unrotated};
    /// # fn frame(g: &mut GraphicsContext<'_, Unrotated>, params: &TextDrawParams)
    /// # -> Result<(), xplm::panel::Error> {
    /// g.draw_text(params, Point::from_xy(8.0, 44.0), "IAS", Justification::Left)?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn draw_text(
        &mut self,
        params: &TextDrawParams,
        at: Point<f32>,
        text: &str,
        just: Justification,
    ) -> Result<(), Error> {
        let text = CString::new(text)?;
        self.report_resource(&params.font);
        unsafe {
            xplm_sys::XPLMFontDrawString(
                params.font.handle.as_ptr(),
                params.color.as_raw(),
                params.size,
                at.x(),
                at.y(),
                text.as_ptr(),
                just as c_int,
            );
        }
        Ok(())
    }

    /// [`GraphicsContext::draw_text`] with each character occupying exactly `spacing_px`
    /// pixels instead of the glyph's own advance - what keeps a numeric readout from
    /// shifting as the digits change.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidString`], as in [`GraphicsContext::draw_text`].
    pub fn draw_text_fixed(
        &mut self,
        params: &TextDrawParams,
        at: Point<f32>,
        text: &str,
        spacing_px: i32,
        just: Justification,
    ) -> Result<(), Error> {
        let text = CString::new(text)?;
        self.report_resource(&params.font);
        unsafe {
            xplm_sys::XPLMFontDrawStringFixedSpacing(
                params.font.handle.as_ptr(),
                params.color.as_raw(),
                params.size,
                at.x(),
                at.y(),
                text.as_ptr(),
                spacing_px,
                just as c_int,
            );
        }
        Ok(())
    }

    /// [`GraphicsContext::draw_text`] with word wrapping: text is broken at word
    /// boundaries to fit `wrap_width` pixels, and lines stack downward from `at` spaced by
    /// the font's line height.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidString`], as in [`GraphicsContext::draw_text`].
    /// [`Error::TooLarge`] if `wrap_width` cannot be expressed as the positive `c_int`
    /// X-Plane takes, rather than a wrap into a negative box.
    pub fn draw_text_wrapped(
        &mut self,
        params: &TextDrawParams,
        at: Point<f32>,
        text: &str,
        wrap_width: u32,
        just: Justification,
    ) -> Result<(), Error> {
        let wrap_width = c_int::try_from(wrap_width).map_err(|_| Error::TooLarge {
            argument: "wrap_width",
            value: wrap_width as u64,
        })?;
        let text = CString::new(text)?;
        self.report_resource(&params.font);
        unsafe {
            xplm_sys::XPLMFontDrawStringWordWrapped(
                params.font.handle.as_ptr(),
                params.color.as_raw(),
                params.size,
                at.x(),
                at.y(),
                text.as_ptr(),
                wrap_width,
                just as c_int,
            );
        }
        Ok(())
    }

    /// [`GraphicsContext::draw_text`], turned `angle_deg` degrees clockwise about the anchor
    /// point.
    ///
    /// This rotates the string, not the coordinate system, so unlike
    /// [`GraphicsTransform::rotate`](crate::panel::GraphicsTransform::rotate) it takes nothing
    /// away and is available from a surface that still has its clip commands.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidString`], as in [`GraphicsContext::draw_text`].
    pub fn draw_text_rotated(
        &mut self,
        params: &TextDrawParams,
        at: Point<f32>,
        text: &str,
        angle_deg: f32,
        just: Justification,
    ) -> Result<(), Error> {
        let text = CString::new(text)?;
        self.report_resource(&params.font);
        unsafe {
            xplm_sys::XPLMFontDrawStringRotated(
                params.font.handle.as_ptr(),
                params.color.as_raw(),
                params.size,
                at.x(),
                at.y(),
                text.as_ptr(),
                angle_deg,
                just as c_int,
            );
        }
        Ok(())
    }
}
