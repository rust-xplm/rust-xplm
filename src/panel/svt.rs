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

//! Synthetic vision: X-Plane's 3-D terrain view, drawn into a panel rectangle.
//!
//! This is the scene behind a modern PFD. [`SvtDisplay`] is one view, with its own terrain
//! tiles and GPU state, and [`GraphicsContext::draw_svt`] paints it into a rectangle. Each display
//! loads its own tiles around the user aircraft, so a plugin can show a pilot-side and a
//! copilot-side view at different scales from the one aircraft.
//!
//! Two properties of the renderer are worth knowing before using it:
//!
//! * Magnification and size are separate. `pixels_per_degree` sets the scale, and the rectangle
//!   only says where the view lands: "drawing into a bigger rectangle at the same scale shows
//!   _more_ of the world at the same magnification rather than zooming in, and to zoom you
//!   change the scale, not the rectangle". X-Plane also recommends picking the scale your pitch
//!   ladder uses, so the 3-D horizon lines up with the artificial horizon beside it.
//! * Which layers are drawn is chosen per draw call, not per display, so one display can serve a
//!   terrain-only view and a terrain-plus-traffic view ([`SvtFeatures`]).
//!
//! A display that is still loading tiles draws nothing: "You can draw it as soon as tiles are
//! available; before that, the draw call is a no-op." There is no way to ask whether they have
//! arrived, so this crate does not pretend to know.
//!
//! # Where the display is created
//!
//! `XPLMCreateSVTDisplay` is main-thread only, like the other creators in this module, so a
//! display is normally built in [`Plugin::start`](crate::plugin::Plugin::start) together with the
//! fonts and atlases it will be drawn next to, and released by [`Drop`]. Drawing it is a draw
//! call and needs the callback's surface.
//!
//! # Why drawing needs an unrotated surface
//!
//! `XPLMSVTDisplayDrawIn` clips itself to the rectangle it is given. An axis-aligned rectangle
//! cannot describe a rotated one, so X-Plane makes the call an error while a rotation is in
//! effect. That is the same rule the scissors obey, so it is the same gate:
//! `GraphicsContext<'_, Unrotated, P>` with `P: ClipTarget`. Translate and scale place the view
//! freely, a rotation scope does not contain it, and because [`ClipTarget`] includes
//! [`Recording`](crate::panel::Recording) a view can be captured into a
//! [`RetainedDrawing`](crate::panel::RetainedDrawing) - which then requires a rotation-free
//! replay site.

use super::context::{ClipTarget, GraphicsContext, Unrotated};
use super::Error;
use crate::geometry::Rect;
use crate::internal::SameThread;
use std::mem;
use std::ops::{BitAnd, BitOr};
use std::os::raw::{c_int, c_void};
use std::ptr::NonNull;

/// Which layers of the synthetic-vision scene a draw call renders.
///
/// X-Plane's `XPLMSVTFeatures` is a bit field, so this is one too: combine with `|`, test with
/// [`contains`](SvtFeatures::contains), and intersect with `&`. The bit numbers are X-Plane's.
///
/// ```rust
/// # use xplm::panel::SvtFeatures;
/// let pfd = SvtFeatures::TERRAIN | SvtFeatures::RUNWAYS | SvtFeatures::HORIZON_HEADING;
/// assert!(pfd.contains(SvtFeatures::TERRAIN));
/// assert!(!pfd.contains(SvtFeatures::TRAFFIC));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct SvtFeatures(c_int);

impl SvtFeatures {
    /// No layers. This is also the `Default`, which is the set that draws nothing.
    pub const EMPTY: SvtFeatures = SvtFeatures(0);

    /// 3-D terrain mesh with elevation coloring.
    pub const TERRAIN: SvtFeatures = SvtFeatures(xplm_sys::xplm_SVT_Terrain as c_int);

    /// Runway outlines, centerline stripes and numbers.
    pub const RUNWAYS: SvtFeatures = SvtFeatures(xplm_sys::xplm_SVT_Runways as c_int);

    /// Obstacle markers: towers, masts and the like.
    pub const OBSTACLES: SvtFeatures = SvtFeatures(xplm_sys::xplm_SVT_Obstacles as c_int);

    /// Flight path guidance hoops along the active route.
    pub const FLIGHT_PATH: SvtFeatures = SvtFeatures(xplm_sys::xplm_SVT_FlightPath as c_int);

    /// TCAS traffic symbols.
    pub const TRAFFIC: SvtFeatures = SvtFeatures(xplm_sys::xplm_SVT_Traffic as c_int);

    /// Airport identification signs near airports.
    pub const AIRPORT_SIGNS: SvtFeatures = SvtFeatures(xplm_sys::xplm_SVT_AirportSigns as c_int);

    /// ILS approach guidance hoops.
    pub const ILS_HOOPS: SvtFeatures = SvtFeatures(xplm_sys::xplm_SVT_ILSHoops as c_int);

    /// Horizon line and heading reference.
    pub const HORIZON_HEADING: SvtFeatures =
        SvtFeatures(xplm_sys::xplm_SVT_HorizonHeading as c_int);

    /// Every layer X-Plane defines here.
    pub const ALL: SvtFeatures = SvtFeatures(xplm_sys::xplm_SVT_All as c_int);

    /// True if every layer in `other` is in this set.
    ///
    /// `EMPTY` is contained in every set, which is the same answer `XPLMSVTFeatures` gives for
    /// a mask of zero.
    #[must_use = "asking whether a set contains a layer and discarding the answer decides nothing"]
    pub const fn contains(self, other: SvtFeatures) -> bool {
        self.0 & other.0 == other.0
    }

    /// The bits to hand X-Plane. The field is private and there is no public constructor, so the
    /// only sets a plugin can name are the layers above - plus whatever `|` and `&` combine from
    /// them.
    pub(crate) const fn as_raw(self) -> c_int {
        self.0
    }
}

// X-Plane defines `ALL` as 255, which today is the union of the eight layers above. This says so
// in the build: when a later SDK adds a ninth flag, 255 stops being everything and the assertion
// is where that surfaces.
static_assert!(
    SvtFeatures::ALL.0
        == SvtFeatures::TERRAIN.0
            | SvtFeatures::RUNWAYS.0
            | SvtFeatures::OBSTACLES.0
            | SvtFeatures::FLIGHT_PATH.0
            | SvtFeatures::TRAFFIC.0
            | SvtFeatures::AIRPORT_SIGNS.0
            | SvtFeatures::ILS_HOOPS.0
            | SvtFeatures::HORIZON_HEADING.0
);

impl BitOr for SvtFeatures {
    type Output = SvtFeatures;

    fn bitor(self, other: SvtFeatures) -> SvtFeatures {
        SvtFeatures(self.0 | other.0)
    }
}

impl BitAnd for SvtFeatures {
    type Output = SvtFeatures;

    fn bitand(self, other: SvtFeatures) -> SvtFeatures {
        SvtFeatures(self.0 & other.0)
    }
}

/// Which side of the cockpit a synthetic-vision or map view follows.
///
/// X-Plane has two values for this on both creators, and describes them the same way: "0 for
/// pilot-side AHRS, 1 for copilot-side AHRS" on a synthetic-vision view, and "0 for pilot-side
/// GPS position, 1 for copilot-side GPS position" on a map. One enum covers both, so neither
/// argument can be an arbitrary `int`.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, Default)]
#[repr(i32)]
pub enum SimSide {
    /// The pilot's side: the pilot's AHRS for a synthetic-vision view, the pilot's GPS position
    /// for a map.
    #[default]
    Pilot = 0,

    /// The copilot's side.
    Copilot = 1,
}

static_assert!(SimSide::Pilot as c_int == 0);
static_assert!(SimSide::Copilot as c_int == 1);

/// Which navaid the synthetic-vision CDI follows when [`SvtCustomData`] overrides the simulator.
///
/// X-Plane's entire comment on the field is "HSI source override." and gives no values, so the
/// numbers come from the dataref it overrides:
/// `sim/cockpit2/radios/actuators/HSI_source_select_pilot`, listed in the simulator's own
/// `Resources/plugins/DataRefs.txt` as a writable `int` used as an enum, "HSI source to display:
/// 0 for Nav1, 1 for Nav2, 2 for GPS1, 3 for GPS2."
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, Default)]
#[repr(i32)]
pub enum HsiSource {
    /// Nav 1. This is the dataref's 0, and so the `Default`.
    #[default]
    Nav1 = 0,

    /// Nav 2.
    Nav2 = 1,

    /// GPS 1.
    Gps1 = 2,

    /// GPS 2.
    Gps2 = 3,
}

static_assert!(HsiSource::Nav1 as c_int == 0);
static_assert!(HsiSource::Nav2 as c_int == 1);
static_assert!(HsiSource::Gps1 as c_int == 2);
static_assert!(HsiSource::Gps2 as c_int == 3);

/// What to create an [`SvtDisplay`] with.
///
/// There is no `Default`: the only scale one could give, 0.0, is a scale X-Plane refuses, so a
/// defaulted value would be a value [`SvtDisplay::new`] rejects.
#[derive(Debug, Clone, Copy)]
pub struct SvtOptions {
    /// Which side's attitude the view follows.
    pub side: SimSide,

    /// Vertical scale in pixels per degree, measured at the center of the display. X-Plane
    /// requires a value greater than zero and names 14.0 for the G1000 PFD. [`SvtDisplay::new`]
    /// checks it.
    pub pixels_per_degree: f32,
}

/// Aircraft state to draw one view with, instead of the simulator's own.
///
/// X-Plane reads the whole structure for one draw call, and no field has a value meaning "keep the
/// simulator's", so an override is all-or-nothing: you cannot take the simulator's altitude and
/// override only the heading. Passing `None` to [`GraphicsContext::draw_svt`] follows the
/// simulator; passing `Some` supplies all of this.
///
/// Because `Default` fills the numbers with zeros, a defaulted value is *not* a neutral one: it
/// draws level flight at mean sea level, on Nav 1.
#[derive(Debug, Clone, Copy, Default)]
pub struct SvtCustomData {
    /// Pitch, in degrees.
    pub pitch_deg: f32,

    /// Roll or bank, in degrees.
    pub roll_deg: f32,

    /// Magnetic heading, in degrees.
    pub heading_mag_deg: f32,

    /// Magnetic variation, in degrees.
    pub mag_var_deg: f32,

    /// Indicated altitude, in feet.
    pub indicated_alt_ft: f32,

    /// Altimeter setting, in inches of mercury.
    pub baro_setting_inhg: f32,

    /// What the CDI follows. See [`HsiSource`] for where these numbers come from.
    pub hsi_source: HsiSource,

    /// Horizontal CDI deviation, in dots.
    pub hdef_dots: f32,

    /// Vertical glideslope deviation, in dots.
    pub vdef_dots: f32,
}

impl SvtCustomData {
    /// The `XPLMSVTCustomData_t` X-Plane reads.
    ///
    /// `structSize` comes from the SDK's own type because X-Plane checks it. The rest is a local
    /// copy for this one call: "X-Plane never modifies the structure you pass."
    fn to_raw(self) -> xplm_sys::XPLMSVTCustomData_t {
        xplm_sys::XPLMSVTCustomData_t {
            structSize: mem::size_of::<xplm_sys::XPLMSVTCustomData_t>() as c_int,
            pitchDeg: self.pitch_deg,
            rollDeg: self.roll_deg,
            headingMagDeg: self.heading_mag_deg,
            magVarDeg: self.mag_var_deg,
            indicatedAltFt: self.indicated_alt_ft,
            baroSettingInHg: self.baro_setting_inhg,
            hsiSource: self.hsi_source as c_int,
            hdefDots: self.hdef_dots,
            vdefDots: self.vdef_dots,
        }
    }
}

/// One synthetic-vision view, with the terrain tiles and GPU state that go with it.
///
/// Create it with [`SvtDisplay::new`], draw it with [`GraphicsContext::draw_svt`], and let it go
/// when the device that shows it is finished with. Each display loads its own tiles, so several
/// views at different scales are possible.
///
/// **Not `Copy`, not `Clone`.** Nothing inside X-Plane refcounts the handle, so a second owner
/// would be a second destroy. Share with [`Rc`](std::rc::Rc)`<SvtDisplay>` if a device needs
/// more than one owner, the way [`Font`](crate::panel::Font) is shared.
#[derive(Debug)]
pub struct SvtDisplay {
    /// Never null: [`SvtDisplay::new`] refuses the null that `XPLMCreateSVTDisplay` can answer,
    /// so drawing hands this over without checking it.
    handle: NonNull<c_void>,
    /// Debug-build guard for the main-thread rule; see `internal::SameThread`.
    created_on: SameThread,
}

impl SvtDisplay {
    /// Creates a view and starts loading terrain tiles for the user aircraft's present position.
    ///
    /// # Errors
    ///
    /// [`Error::BadScale`] if `pixels_per_degree` is not a finite number greater than zero,
    /// which is what X-Plane requires. It is checked here because a view built on such a scale
    /// would show nothing useful and report nothing that explains it.
    ///
    /// [`Error::Failed`] naming `XPLMCreateSVTDisplay` if X-Plane answers a null handle. X-Plane
    /// documents neither the failure nor a reason for one.
    pub fn new(opts: SvtOptions) -> Result<Self, Error> {
        if !is_usable_scale(opts.pixels_per_degree) {
            return Err(Error::BadScale {
                argument: "pixels_per_degree",
                value: opts.pixels_per_degree,
            });
        }

        let created_on = SameThread::capture();
        let mut params = xplm_sys::XPLMCreateSVT_t {
            structSize: mem::size_of::<xplm_sys::XPLMCreateSVT_t>() as c_int,
            pilotIndex: opts.side as c_int,
            pixelsPerDegree: opts.pixels_per_degree,
        };
        let handle = unsafe { xplm_sys::XPLMCreateSVTDisplay(&mut params) };
        NonNull::new(handle)
            .map(|handle| SvtDisplay { handle, created_on })
            .ok_or(Error::Failed {
                call: "XPLMCreateSVTDisplay",
            })
    }
}

/// True for the scales X-Plane will take: a real number above zero.
///
/// X-Plane asks for a scale greater than zero, so zero and a negative number are refused. `NaN` and
/// the infinities fail the same test and have no scale to draw at, so they go with them.
fn is_usable_scale(pixels_per_degree: f32) -> bool {
    pixels_per_degree.is_finite() && pixels_per_degree > 0.0
}

impl Drop for SvtDisplay {
    fn drop(&mut self) {
        self.created_on
            .assert_same("panel::SvtDisplay (XPLMDestroySVTDisplay)");
        unsafe { xplm_sys::XPLMDestroySVTDisplay(self.handle.as_ptr()) };
    }
}

impl<P: ClipTarget> GraphicsContext<'_, Unrotated, P> {
    /// Renders `svt` into `rect`, with the layers in `features`.
    ///
    /// The view fits itself to the rectangle, so there is nothing to set up on the transform
    /// stack: "SVT sets up its own 3-D perspective projection to fit the rectangle". Translate
    /// and scale still place and size it, and a rotation does not: X-Plane lists
    /// `XPLMSVTDisplayDrawIn` with the calls that need an axis-aligned rectangle, which is why
    /// this method is not available on a rotated surface or inside a rotation scope.
    ///
    /// `overrides` is `None` to draw what the simulator is flying, or `Some` to draw a state you
    /// supply instead. See [`SvtCustomData`] for why that choice is all-or-nothing.
    ///
    /// Tiles that have not finished loading draw nothing. X-Plane gives nothing to ask about that,
    /// and the call has no return value, so this method reports nothing either.
    ///
    /// ```rust
    /// # use xplm::geometry::{Point, Rect};
    /// # use xplm::panel::{
    /// #     Color, GraphicsContext, SvtCustomData, SvtDisplay, SvtFeatures, Unrotated, Vertex,
    /// # };
    /// # fn frame(g: &mut GraphicsContext<'_, Unrotated>, view: &SvtDisplay, own: SvtCustomData) {
    /// let layers = SvtFeatures::TERRAIN
    ///     | SvtFeatures::RUNWAYS
    ///     | SvtFeatures::OBSTACLES
    ///     | SvtFeatures::HORIZON_HEADING;
    /// // The PFD view, following the aircraft.
    /// g.draw_svt(view, layers, Rect::from_left_top_right_bottom(60, 220, 220, 60), None);
    /// // The same view again beside it, flying the state this plugin computed instead.
    /// g.draw_svt(
    ///     view,
    ///     layers,
    ///     Rect::from_left_top_right_bottom(300, 220, 460, 60),
    ///     Some(own),
    /// );
    /// // The restriction belongs to a scope, not to the surface: once the rotated scope ends, the
    /// // view is available again.
    /// g.transform()
    ///     .rotate(Point::from_xy(160.0, 160.0), 45.0)
    ///     .expect("a finite angle")
    ///     .perform(|rotated| rotated.polygon(Color::WHITE, &[Vertex { x: 0.0, y: 0.0 }; 4]));
    /// g.draw_svt(view, layers, Rect::from_left_top_right_bottom(60, 220, 220, 60), None);
    /// # }
    /// ```
    ///
    /// ```compile_fail
    /// # use xplm::geometry::{Point, Rect};
    /// # use xplm::panel::{GraphicsContext, SvtDisplay, SvtFeatures};
    /// # fn frame(g: &mut GraphicsContext<'_>, view: &SvtDisplay,
    /// #           rect: Rect<i32>) -> Result<(), xplm::panel::TransformError> {
    /// // Does not compile: the view clips itself to an axis-aligned rectangle, and this scope is
    /// // rotated.
    /// g.transform()
    ///     .rotate(Point::from_xy(160.0, 160.0), 30.0)?
    ///     .perform(|inner| inner.draw_svt(view, SvtFeatures::TERRAIN, rect, None));
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// ```compile_fail
    /// # use xplm::geometry::Rect;
    /// # use xplm::panel::{GraphicsContext, SvtDisplay, SvtFeatures};
    /// # fn frame(g: &mut GraphicsContext<'_>, view: &SvtDisplay, rect: Rect<i32>) {
    /// // Does not compile: inside a stencil-mask window geometry goes to the stencil buffer and
    /// // not to the screen, so there is no drawn rectangle for a self-clipping view to be part of.
    /// g.setup_stencil_mask(0b0000_0001, 0b0000_0001, |stencil| {
    ///     stencil.draw_svt(view, SvtFeatures::TERRAIN, rect, None);
    /// });
    /// # }
    /// ```
    pub fn draw_svt(
        &mut self,
        svt: &SvtDisplay,
        features: SvtFeatures,
        rect: Rect<i32>,
        overrides: Option<SvtCustomData>,
    ) {
        // `Rect`'s accessor is (left, top, bottom, right); X-Plane asks for
        // (left, top, right, bottom).
        let (left, top, bottom, right) = rect.into_left_top_bottom_right();
        let mut raw = overrides.map(SvtCustomData::to_raw);
        let pointer = match raw.as_mut() {
            Some(raw) => raw,
            None => std::ptr::null_mut(),
        };
        unsafe {
            xplm_sys::XPLMSVTDisplayDrawIn(
                svt.handle.as_ptr(),
                features.as_raw(),
                left,
                top,
                right,
                bottom,
                pointer,
            )
        };
    }
}
