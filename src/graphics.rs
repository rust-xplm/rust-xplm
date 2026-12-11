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
 * Permission is hereby granted, free of charge, to any pony obtaining a
 * copy of this software and associated documentation files (the "Software"),
 * to deal in the Software without restriction, including without limitation
 * the rights to use, copy, modify, merge, publish, distribute, sublicense,
 * and/or sell copies of the Software, and to permit ponies to whom the
 * Software is furnished to do so, subject to the following conditions:
 *
 * The above copyright notice and this permission notice shall be included in
 * all copies or substantial portions of the Software.
 *
 * THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
 * IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
 * FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL
 * THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
 * LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
 * FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
 * DEALINGS IN THE SOFTWARE.
 */

//! Simple drawing routines and X-Plane coordinate conversion (wraps
//! `XPLMGraphics.h`).
//!
//! These routines have two halves, and they do not share a call-site rule, so which
//! half a function comes from decides where it may be called:
//!
//! * **X-Plane coordinates** -
//!   [`local_to_world`](crate::graphics::local_to_world) and
//!   [`world_to_local`](crate::graphics::world_to_local) convert between the
//!   local scene coordinate system and latitude/longitude/elevation. They are
//!   pure math: they need no OpenGL context, so any simulator callback (a
//!   flight loop, a command handler) is a valid call site.
//! * **Drawing** - [`draw_string`](crate::graphics::draw_string),
//!   [`draw_translucent_dark_box`](crate::graphics::draw_translucent_dark_box)
//!   and the [`FontID`](crate::graphics::FontID) helpers. The SDK restricts
//!   every routine in this half that draws or sets drawing state to an OpenGL
//!   drawing callback, for example a window whose content type is
//!   `xplm_WindowContentTypeOpenGL`; they do not work from a panel-graphics
//!   callback.
//!
//! Positions travel as [`Vector3`](crate::geometry::Vector3) (local, meters) and
//! [`GeoPos3`](crate::geometry::GeoPos3) (geographic, degrees and meters MSL),
//! which document their own units as well.

use std::ffi::{CString, NulError};

use xplm_sys::{
    xplmFont_Basic, xplmFont_Proportional, XPLMDrawString, XPLMDrawTranslucentDarkBox,
    XPLMGetFontDimensions, XPLMMeasureString,
};

use crate::geometry::{GeoPos3, Vector3};

pub fn draw_translucent_dark_box(left: i32, top: i32, right: i32, bottom: i32) {
    unsafe { XPLMDrawTranslucentDarkBox(left, top, right, bottom) };
}

#[derive(Copy, Clone, Debug, Hash, PartialEq, Eq)]
#[repr(i32)]
pub enum FontID {
    Basic = xplmFont_Basic as _,
    Proportional = xplmFont_Proportional as _,
}

impl FontID {
    pub fn get_dimensions(self) -> FontDimensions {
        let (mut w, mut h, mut d) = (0, 0, 0);
        unsafe { XPLMGetFontDimensions(self as _, &mut w, &mut h, &mut d) };
        FontDimensions {
            char_width: w,
            char_height: h,
            digits_only: d != 0,
        }
    }
    pub fn measure_string<S: AsRef<str>>(self, text: S) -> f32 {
        let text = text.as_ref();
        let ptr = text.as_ptr();
        unsafe { XPLMMeasureString(self as _, ptr as *const _, text.len() as _) }
    }
}

#[derive(Copy, Clone, Debug, Default, Hash, PartialEq, Eq)]
pub struct FontDimensions {
    pub char_width: i32,
    pub char_height: i32,
    pub digits_only: bool,
}

pub fn draw_string<S: AsRef<str>>(
    color_rgb: &[f32; 3],
    x_off: i32,
    y_off: i32,
    text: S,
    mut word_wrap_width: Option<i32>,
    font: FontID,
) -> Result<(), NulError> {
    let mut color_rgb = *color_rgb;
    let text = CString::new(text.as_ref().as_bytes())?;
    let word_wrap_width: *mut i32 = if let Some(w) = word_wrap_width.as_mut() {
        w
    } else {
        std::ptr::null_mut()
    };
    unsafe {
        XPLMDrawString(
            color_rgb.as_mut_ptr(),
            x_off,
            y_off,
            text.as_ptr(),
            word_wrap_width,
            font as _,
        );
    }
    Ok(())
}

/// Converts a position in X-Plane's local scene coordinates into a geographic
/// world position (wraps the SDK's `XPLMLocalToWorld`).
///
/// # Units
///
/// `local` is meters in X-Plane's local OpenGL coordinate system (+Y up, origin
/// moving with the user's aircraft) - the same frame a
/// [`crate::scenery::ProbeHit`] reports in. The result is X-Plane's geographic
/// convention: latitude and longitude in **decimal degrees**, elevation in
/// **meters MSL** (mean sea level).
///
/// # Call site
///
/// The SDK marks both conversions "not thread-safe: use only from the main
/// thread, in callbacks", so call them the way the rest of this module is
/// called. They need no OpenGL context, unlike the drawing half of this module:
/// a flight-loop or command callback is fine.
///
/// # Precision
///
/// The SDK's own warning is worth repeating: world coordinates are *less
/// precise* than local ones, so avoid round-tripping local → world → local. If
/// a position is merely being carried around, keep the local `Vector3<f64>` and
/// convert only where lat/lon is really needed. Narrowing the result to
/// [`GeoPos3`] at `f32` precision costs more again, and is fallible - as is
/// narrowing the local [`Vector3`] back to `f32`.
///
/// ```no_run
/// use xplm::graphics;
/// use xplm::geometry::{GeoPos3, Vector3};
///
/// # fn report(local_hit: Vector3<f32>) {
/// // What a terrain probe or a placement pose gives you is single-precision
/// // local meters; widening is lossless, so the conversion can take it.
/// let local: Vector3<f64> = local_hit.into();
/// let world: GeoPos3<f64, f64> = graphics::local_to_world(local);
/// xplm::debugln!(
///     "[graphics] lat {}, lon {}, elevation {} m MSL",
///     world.latitude,
///     world.longitude,
///     world.elevation
/// );
/// # }
/// ```
pub fn local_to_world(local: Vector3<f64>) -> GeoPos3<f64, f64> {
    let mut world = GeoPos3::default();
    unsafe {
        xplm_sys::XPLMLocalToWorld(
            local.x,
            local.y,
            local.z,
            &mut world.latitude,
            &mut world.longitude,
            &mut world.elevation,
        );
    }
    world
}

/// Converts a geographic world position into X-Plane's local scene coordinates
/// (wraps the SDK's `XPLMWorldToLocal`).
///
/// # Units
///
/// `world` is latitude and longitude in **decimal degrees** and elevation in
/// **meters MSL** (mean sea level) - what
/// [`crate::scenery::magnetic_variation`] takes, and what
/// [`local_to_world`] returns. The result is meters in X-Plane's local OpenGL
/// coordinate system (+Y up, origin moving with the user's aircraft), the frame
/// [`crate::scenery::Probe::probe`] and object placement work in.
///
/// # Call site
///
/// The SDK marks both conversions "not thread-safe: use only from the main
/// thread, in callbacks". No OpenGL context is needed, unlike the drawing half
/// of this module.
///
/// # Precision
///
/// Everything is `f64` here, as the SDK declares it; note the SDK's warning
/// that the *world* half of the pair is the less precise one, so a
/// world → local → world round trip is not exact either. See
/// [`local_to_world`] for what the local-to-world direction costs.
///
/// ```no_run
/// use xplm::graphics;
/// use xplm::geometry::GeoPos3;
///
/// // Anywhere you have lat/lon and a meters-MSL height - a waypoint, a saved
/// // position, another plugin's dataref - becomes a local offset you can draw
/// // or probe with.
/// let waypoint = GeoPos3::new(47.45_f64, -122.31, 128.5);
/// let local = graphics::world_to_local(waypoint);
/// xplm::debugln!(
///     "[graphics] waypoint is at local ({}, {}, {}) m",
///     local.x,
///     local.y,
///     local.z
/// );
/// ```
pub fn world_to_local(world: GeoPos3<f64, f64>) -> Vector3<f64> {
    let mut local = Vector3::default();
    unsafe {
        xplm_sys::XPLMWorldToLocal(
            world.latitude,
            world.longitude,
            world.elevation,
            &mut local.x,
            &mut local.y,
            &mut local.z,
        );
    }
    local
}
