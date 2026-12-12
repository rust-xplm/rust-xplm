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

//! The base map for a navigation display or MFD, drawn into a plugin's own avionics panel.
//!
//! This is the layer stack under an ND: terrain, topography, water, airport runways and taxiways,
//! EGPWS terrain shading, and the three weather pictures. X-Plane draws them "with a transverse
//! Mercator projection centered near the map's datum", and the map "works on any aircraft,
//! regardless of whether the stock cockpit has an FMS or other avionics installed".
//!
//! [`MapDisplay`] is one map, with its own terrain tiles and GPU state, so a plugin can run
//! several views with different layers visible. [`GraphicsContext::draw_map`] paints one into a
//! rectangle. [`MapDrawInfo`] says which layers and where. [`MapCustomData`] describes the view
//! itself - center, range, orientation - when the plugin wants to set it instead of following the
//! simulator's own navigation display.
//!
//! # Queries that draw nothing
//!
//! [`MapDisplay::project`] turns a [`GeoPos2<f64>`](crate::geometry::GeoPos2) into a pixel position
//! and [`MapDisplay::unproject`] the other way; [`MapDisplay::scale_meter`] and
//! [`MapDisplay::north_heading`] size and turn symbology against the projection. X-Plane is
//! explicit that these need no surface: "Unlike XPLMMapDisplayDrawIn, this does not have to be
//! called from a drawing callback; it is equally valid from a click handler or a flight loop."
//! They are methods on the display for that reason. Every input they need - the display, the
//! [`MapDrawInfo`], the overrides - is something the caller already holds when drawing.
//!
//! Every query takes the same [`MapDrawInfo`] and the same overrides as the draw it belongs to.
//! That is X-Plane's requirement, and the reason these are grouped: "the projection you query is
//! provably the projection you drew - so your symbology cannot end up a frame or a zoom step out
//! of step with the terrain under it." Positions come back in the same space as the rectangle,
//! not through the transform stack. The drawing call that consumes them applies the transform,
//! and "applying it here as well would apply it twice".
//!
//! # Colors the aircraft owns
//!
//! Three layers take their colors from PNG color stripes: topography, EGPWS and NEXRAD. The
//! user's aircraft can replace each with a file of the same name in its `cockpit/EFIS/` folder.
//! X-Plane reads that folder once - "when you call XPLMCreateMapDisplay, and does not look
//! again. To use the stripes of a different aircraft, destroy the map display and create it
//! again."
//!
//! # Why drawing needs an unrotated surface
//!
//! `XPLMMapDisplayDrawIn` clips itself to the rectangle it is given. Once a rotation is in
//! effect that rectangle is no longer axis-aligned, so X-Plane makes the call an error there.
//! A [`SvtDisplay`](crate::panel::SvtDisplay) view obeys the same rule, so the gate is the same:
//! `GraphicsContext<'_, Unrotated, P>` with `P: ClipTarget`. A map draw can therefore be
//! captured into a [`RetainedDrawing`](crate::panel::RetainedDrawing), and such a recording then
//! needs a rotation-free replay site.

use super::context::{ClipTarget, Drawing, GraphicsContext, Rotation, Unrotated};
use super::{Error, SimSide};
use crate::geometry::{GeoPos2, Point, Rect};
use crate::internal::SameThread;
use std::mem;
use std::ops::{BitAnd, BitOr};
use std::os::raw::{c_int, c_void};
use std::ptr::NonNull;

/// The map layers that may be shown together.
///
/// X-Plane's `XPLMMapLayers` is one bit field for every layer, and it warns that "not all layers
/// can be combined". The five here are the ones it says may be: topography, terrain, water, the
/// raw elevation texture and the airport layout. The weather pictures and the EGPWS overlay fill
/// one slot between them, so they live in [`MapOverlay`]. There, picking two is not something a
/// plugin can write.
///
/// ```rust
/// # use xplm::panel::MapLayers;
/// let nd = MapLayers::TOPO | MapLayers::TERRAIN | MapLayers::WATER;
/// assert!(nd.contains(MapLayers::WATER));
/// assert!(!nd.contains(MapLayers::SAFE_TAXI));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct MapLayers(c_int);

impl MapLayers {
    /// No layers. This is also the `Default`, which is the set that draws nothing.
    pub const EMPTY: MapLayers = MapLayers(0);

    /// Elevation color scale, not taking aircraft altitude into account.
    pub const TOPO: MapLayers = MapLayers(xplm_sys::xplm_Map_Topo as c_int);

    /// Terrain elevation relative to the aircraft's altitude.
    pub const TERRAIN: MapLayers = MapLayers(xplm_sys::xplm_Map_Terrain as c_int);

    /// Lakes, rivers and coastlines.
    pub const WATER: MapLayers = MapLayers(xplm_sys::xplm_Map_Water as c_int);

    /// The raw 0-255 terrain elevation texture, for a plugin's own reading of the map.
    pub const RAW_ELEV: MapLayers = MapLayers(xplm_sys::xplm_Map_raw_elev as c_int);

    /// Airport runway and taxiway layouts. X-Plane notes these "are only visible at close-in zoom
    /// levels".
    pub const SAFE_TAXI: MapLayers = MapLayers(xplm_sys::xplm_Map_safe_taxi as c_int);

    /// True if every layer in `other` is in this set.
    #[must_use = "asking whether a set contains a layer and discarding the answer decides nothing"]
    pub const fn contains(self, other: MapLayers) -> bool {
        self.0 & other.0 == other.0
    }

    /// The bits to hand X-Plane. The field is private and there is no public constructor, so the
    /// only sets a plugin can name are the five layers above. `|` and `&` combine no other bit.
    pub(crate) const fn as_raw(self) -> c_int {
        self.0
    }
}

impl BitOr for MapLayers {
    type Output = MapLayers;

    fn bitor(self, other: MapLayers) -> MapLayers {
        MapLayers(self.0 | other.0)
    }
}

impl BitAnd for MapLayers {
    type Output = MapLayers;

    fn bitand(self, other: MapLayers) -> MapLayers {
        MapLayers(self.0 & other.0)
    }
}

/// The one layer that fills the map's picture slot: a weather layer or the EGPWS overlay.
///
/// X-Plane's rule is that "you cannot display weather radar and EGPWS at the same time" and "only
/// one of NEXRAD or Cloud Tops or Color IR can be displayed". Those four flags fill one slot, so
/// they are one enum here: a choice of zero or one, which is what X-Plane describes. Four bits
/// would ask the plugin to remember not to combine them. The rest of the layers live in
/// [`MapLayers`] and are drawn underneath.
///
/// `Nexrad` is the one whose colors the aircraft can replace, and X-Plane requires alpha in that
/// stripe file because "its transparent entries let the layers below show through".
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum MapOverlay {
    /// Radar composite reflectivity.
    Nexrad = xplm_sys::xplm_Map_Nexrad as i32,

    /// Grayscale cloud tops.
    Clouds = xplm_sys::xplm_Map_clouds as i32,

    /// Infrared false-color cloud tops. X-Plane says these colors are the ones the aircraft
    /// cannot replace, unlike the topography, EGPWS and NEXRAD stripes.
    ColorIr = xplm_sys::xplm_Map_color_IR as i32,

    /// Terrain warnings against the aircraft's altitude, trajectory and landing-gear position.
    /// Its colors come from the aircraft's `EGPWS.png` stripe, and [`MapCustomData`]'s terrain
    /// altitudes, brightness and [`EgpwsStyle`] describe how it is drawn.
    Egpws = xplm_sys::xplm_Map_EGPWS as i32,
}

static_assert!(MapOverlay::Nexrad as c_int == 1);
static_assert!(MapOverlay::Clouds as c_int == 2);
static_assert!(MapOverlay::ColorIr as c_int == 4);
static_assert!(MapOverlay::Egpws as c_int == 64);

impl MapOverlay {
    /// The bit X-Plane wants for this overlay.
    pub(crate) const fn as_raw(self) -> c_int {
        self as c_int
    }
}

/// How the EGPWS overlay draws its terrain.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, Default)]
#[repr(i32)]
pub enum EgpwsStyle {
    /// Small dithered blocks, which is how most airliner avionics draw it.
    #[default]
    Blocky = xplm_sys::xplm_EGPWS_Style_Blocky as i32,

    /// Smooth, curved terrain contours, which is how modern avionics draw it.
    Smooth = xplm_sys::xplm_EGPWS_Style_Smooth as i32,
}

static_assert!(EgpwsStyle::Blocky as c_int == 0);
static_assert!(EgpwsStyle::Smooth as c_int == 1);

/// Which way the map is turned.
///
/// These are the four values X-Plane gives for the field: "0=north up, 1=Track up, 2=Hdg up,
/// 3=custom". The C structure keeps the orientation and the custom heading in two fields, where a
/// plugin can make them disagree. `Custom` carries both, so a custom orientation with no heading
/// named is not something a plugin can write.
/// [`TouchZoneKind`](crate::panel::TouchZoneKind) pairs a kind with its payload the same way.
///
/// It derives no `Eq`. The payload is an `f32`, and a heading that is `NaN` is not equal to
/// itself - a claim about headings this crate has no business making.
#[derive(Debug, Copy, Clone, PartialEq, Default)]
pub enum MapOrientation {
    /// North at the top.
    #[default]
    NorthUp,

    /// Turned to the aircraft's ground track.
    TrackUp,

    /// Turned to the aircraft's heading.
    HeadingUp,

    /// Turned to a heading the plugin names: `Custom(deg)` puts `deg` true at the top. The number
    /// is a heading, not an amount to turn by - X-Plane's own example is that 90 "puts east at the
    /// top and true north to the left".
    Custom(
        /// The true heading that points up, in decimal degrees.
        f32,
    ),
}

impl MapOrientation {
    /// The `orientation` and `trueRotation` pair X-Plane's structure reads. The simulator ignores
    /// the heading unless the number is 3, so the three fieldless orientations answer zero. A
    /// caller should not be left believing another heading was in force.
    const fn to_raw(self) -> (c_int, f32) {
        match self {
            MapOrientation::NorthUp => (0, 0.0),
            MapOrientation::TrackUp => (1, 0.0),
            MapOrientation::HeadingUp => (2, 0.0),
            MapOrientation::Custom(deg) => (3, deg),
        }
    }
}

static_assert!(MapOrientation::NorthUp.to_raw().0 == 0);
static_assert!(MapOrientation::TrackUp.to_raw().0 == 1);
static_assert!(MapOrientation::HeadingUp.to_raw().0 == 2);
static_assert!(MapOrientation::Custom(90.0).to_raw().0 == 3);

/// What to create a [`MapDisplay`] with.
#[derive(Debug, Clone, Copy, Default)]
pub struct MapOptions {
    /// Which side's GPS position the map follows. X-Plane also uses this choice to pick which
    /// side's range and altitude the map reads when it is following the simulator, and which
    /// side's AHRS a [`SvtDisplay`](crate::panel::SvtDisplay) follows.
    pub side: SimSide,
}

/// The map's scale: one distance, measured twice - from the map's center out to the compass rose,
/// in panel pixels and in nautical miles.
///
/// X-Plane asks for the pair and says they go together: "roseRadius is the distance from the center
/// of the map out to the compass rose in pixels, and mapRange is that same distance in nautical
/// miles. So setting mapRange to 40 puts the rose edge 40 nm from the aircraft, exactly like the
/// range knob on a real EFIS control panel - and a centered rose therefore spans 80 nm across."
///
/// This pair is what turns a place on earth into a position on the panel, so neither half may be
/// zero. A range of zero nautical miles puts every place on earth the same distance from the
/// map's center. A radius of zero pixels gives the picture no size. Either way the conversion is
/// left with nothing to divide by, and it has to run in both directions. X-Plane states no
/// requirement here, and a draw has nothing to report back with, so the values are checked where
/// the pair is built.
///
/// Whether a compass rose is drawn at that radius is the plugin's business; the pair says how far
/// the map reaches.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapRose {
    radius_px: i32,
    range_nm: f32,
}

impl MapRose {
    /// The pair a frame's scale is made of: `radius_px` from the map's center to the rose, and
    /// `range_nm` for that same distance in the world.
    ///
    /// # Errors
    ///
    /// [`Error::BadRose`] unless both are greater than zero and `range_nm` is a finite number.
    ///
    /// ```rust
    /// # use xplm::panel::{Error, MapRose};
    /// let efis_40 = MapRose::new(80, 40.0).expect("80 pixels of rose shows 40 nm");
    /// assert_eq!(efis_40.range_nm(), 40.0);
    /// // A range of zero would make every place on earth equidistant from the map's center.
    /// assert!(matches!(MapRose::new(80, 0.0), Err(Error::BadRose { .. })));
    /// ```
    pub fn new(radius_px: i32, range_nm: f32) -> Result<Self, Error> {
        if radius_px <= 0 || !range_nm.is_finite() || range_nm <= 0.0 {
            return Err(Error::BadRose {
                radius_px,
                range_nm,
            });
        }
        Ok(MapRose {
            radius_px,
            range_nm,
        })
    }

    /// The distance from the map's center to the rose, in panel pixels. Always greater than zero.
    pub fn radius_px(&self) -> i32 {
        self.radius_px
    }

    /// That same distance, in nautical miles. Always a finite number greater than zero.
    pub fn range_nm(&self) -> f32 {
        self.range_nm
    }
}

/// The view to draw one map frame with, instead of the simulator's own navigation display.
///
/// X-Plane's description is exact: "where it is centered, how it is oriented, how far it reaches,
/// and what the terrain layers should shade against". Passing `None` to
/// [`GraphicsContext::draw_map`] or to a query follows the simulator, which X-Plane spells out
/// too: "centered on the user aircraft in the middle of the rectangle, rose radius half the
/// shorter side of it, range taken from the EFIS range knob, and track-up or north-up according
/// to the sim's map mode".
///
/// Like [`SvtCustomData`](crate::panel::SvtCustomData), an override here is all-or-nothing: the
/// structure has no per-field sentinel.
///
/// There is no `Default`, and that is deliberate. Every field here is the plugin's decision about
/// what the map should show. The fields that place and scale the view - `center`, `rose` - have no
/// value worth defaulting to. Write a block, or pass `None` and follow the simulator's own
/// navigation display.
#[derive(Debug, Clone, Copy)]
pub struct MapCustomData {
    /// The place the transverse Mercator projection is centered near, in decimal degrees. X-Plane
    /// keeps it as two floats, and calls it a datum only: the projection is centered *near* it. A
    /// plugin that centers the map on the aircraft has no reason to pick anything else.
    pub datum: GeoPos2<f32>,

    /// The point the map is centered on and rotates about, in panel coordinates - the same sense
    /// as a [`rotate`](crate::panel::GraphicsTransform::rotate) center. It is not relative to the
    /// rectangle, and it is the space [`MapDisplay::project`] answers in. For a map centered in
    /// its own rectangle it is `((left + right) / 2, (bottom + top) / 2)`.
    ///
    /// The center may sit on or outside the rectangle's edge: "pushing it down toward the bottom
    /// edge puts more of the map ahead of the aircraft, which is how an EFIS arc mode is laid
    /// out."
    pub center: Point<i32>,

    /// How far the map reaches, in pixels and in nautical miles: the pair that sets the scale, and
    /// the one part of a view a plugin cannot leave unset. See [`MapRose`] for why both halves are
    /// checked when it is built.
    pub rose: MapRose,

    /// Which way the map is turned.
    pub orientation: MapOrientation,

    /// Terrain altitude at which the EGPWS overlay warns red, in feet.
    pub terrain_warn_ft: f32,

    /// Terrain altitude at which the EGPWS overlay cautions yellow, in feet.
    pub terrain_caution_ft: f32,

    /// The aircraft's own altitude, in feet, which the terrain and EGPWS layers shade against.
    pub ownship_alt_ft: f32,

    /// Whether the landing gear is down, which the EGPWS overlay takes into account.
    pub gear_down: bool,

    /// Altitude of the nearest runway, in feet, which the EGPWS terrain display uses.
    pub nearest_rwy_elev_ft: f32,

    /// Brightness of the EGPWS overlay. X-Plane names no units and no range.
    pub egpws_brightness: f32,

    /// How the EGPWS overlay draws its terrain.
    pub egpws_style: EgpwsStyle,
}

impl MapCustomData {
    /// The `XPLMMapCustomData_t` X-Plane reads.
    ///
    /// `structSize` comes from the SDK's own type because X-Plane checks it. The rest is a local
    /// copy for this one call: "X-Plane never modifies the structure you pass."
    fn to_raw(self) -> xplm_sys::XPLMMapCustomData_t {
        let (orientation, true_rotation) = self.orientation.to_raw();
        xplm_sys::XPLMMapCustomData_t {
            structSize: mem::size_of::<xplm_sys::XPLMMapCustomData_t>() as c_int,
            datLat: self.datum.latitude,
            datLon: self.datum.longitude,
            centerX: self.center.x(),
            centerY: self.center.y(),
            roseRadius: self.rose.radius_px,
            mapRange: self.rose.range_nm,
            orientation,
            terrainWarn: self.terrain_warn_ft,
            terrainCaution: self.terrain_caution_ft,
            acfAlt: self.ownship_alt_ft,
            gearDown: i32::from(self.gear_down),
            trueRotation: true_rotation,
            nearestRwyElev: self.nearest_rwy_elev_ft,
            egpwsBrightness: self.egpws_brightness,
            egpwsStyle: self.egpws_style as c_int,
        }
    }
}

/// Which layers a map shows and where on the panel it goes.
///
/// This is the value to hand [`GraphicsContext::draw_map`] and then every query about the same
/// frame. X-Plane asks for the same structure and the same overrides in both places so "the
/// projection you query is provably the projection you drew".
#[derive(Debug, Copy, Clone)]
pub struct MapDrawInfo {
    /// The layers that may be shown together.
    pub layers: MapLayers,

    /// The weather picture or EGPWS overlay, or `None` for neither. One slot, and this is the
    /// type that says so.
    pub overlay: Option<MapOverlay>,

    /// The bounding rectangle, in panel coordinates.
    pub rect: Rect<i32>,
}

impl MapDrawInfo {
    /// The `XPLMMapDrawInfo_t` X-Plane reads: the two halves above collapsed back into the one
    /// bit field X-Plane's `layers` parameter is.
    fn to_raw(self) -> xplm_sys::XPLMMapDrawInfo_t {
        let (left, top, bottom, right) = self.rect.into_left_top_bottom_right();
        let overlay = match self.overlay {
            Some(overlay) => overlay.as_raw(),
            None => 0,
        };
        xplm_sys::XPLMMapDrawInfo_t {
            structSize: mem::size_of::<xplm_sys::XPLMMapDrawInfo_t>() as c_int,
            layers: self.layers.as_raw() | overlay,
            left,
            top,
            right,
            bottom,
        }
    }
}

/// One map view, with the terrain tiles and GPU state that go with it.
///
/// Create it with [`MapDisplay::new`], draw it with [`GraphicsContext::draw_map`], and let it go
/// when the device that shows it is finished with. Each display loads its own tiles, so several
/// views with different layers are possible.
///
/// **Not `Copy`, not `Clone`.** Nothing inside X-Plane refcounts the handle, so a second owner
/// would be a second destroy. Share with [`Rc`](std::rc::Rc)<`MapDisplay>` if a device needs more
/// than one owner, the way [`Font`](crate::panel::Font) is shared.
#[derive(Debug)]
pub struct MapDisplay {
    /// Never null: [`MapDisplay::new`] refuses the null that `XPLMCreateMapDisplay` can answer,
    /// so drawing and querying hand this over without checking it.
    handle: NonNull<c_void>,
    /// Debug-build guard for the main-thread rule; see `internal::SameThread`. The queries are the
    /// calls this catches most often. They are legal outside a draw callback, so there is no
    /// surface to remind the caller which thread they belong to.
    created_on: SameThread,
}

impl MapDisplay {
    /// Creates a map and starts loading terrain tiles for the user aircraft's present position.
    ///
    /// This is also when X-Plane reads the user's aircraft folder for the color stripes of
    /// topography, EGPWS and NEXRAD. It does not look again, so following a different aircraft's
    /// stripes means destroying this map and creating another.
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] naming `XPLMCreateMapDisplay` if X-Plane answers a null handle. X-Plane
    /// documents neither the failure nor a reason for one.
    pub fn new(opts: MapOptions) -> Result<Self, Error> {
        let created_on = SameThread::capture();
        let mut params = xplm_sys::XPLMCreateMap_t {
            structSize: mem::size_of::<xplm_sys::XPLMCreateMap_t>() as c_int,
            pilotIndex: opts.side as c_int,
        };
        let handle = unsafe { xplm_sys::XPLMCreateMapDisplay(&mut params) };
        NonNull::new(handle)
            .map(|handle| MapDisplay { handle, created_on })
            .ok_or(Error::Failed {
                call: "XPLMCreateMapDisplay",
            })
    }

    /// Where `place` lands on the map that `info` and `overrides` describe, in panel coordinates.
    ///
    /// The answer is in the same space as `info`'s rectangle and is not put through the transform
    /// stack. That is what a drawing call wants: the call applies the transform itself, so
    /// applying it here as well would apply it twice.
    ///
    /// The same `info` and `overrides` as the draw produce the same projection, and X-Plane says
    /// the order does not matter: "project your symbols, draw the map, then draw the symbols on
    /// top - lines up exactly, with no need to cache anything between frames."
    ///
    /// `None` means there is no position for this place on this map. X-Plane gives two reasons
    /// and one answer: the tiles have not loaded yet, or the point is off this map's picture.
    ///
    /// ```rust
    /// # use xplm::geometry::Point;
    /// # use xplm::geometry::GeoPos2;
    /// # use xplm::panel::{MapCustomData, MapDisplay, MapDrawInfo};
    /// # fn symbology(map: &MapDisplay, view: MapDrawInfo, overrides: Option<MapCustomData>,
    /// #               fields: &[GeoPos2<f64>]) {
    /// let on_screen: Vec<Point<f32>> = fields
    ///     .iter()
    ///     .filter_map(|field| map.project(view, overrides, *field))
    ///     .collect();
    /// # }
    /// ```
    pub fn project(
        &self,
        info: MapDrawInfo,
        overrides: Option<MapCustomData>,
        place: GeoPos2<f64>,
    ) -> Option<Point<f32>> {
        self.created_on
            .assert_same("panel::MapDisplay (XPLMMapDisplayProject)");
        let mut raw_info = info.to_raw();
        let mut raw_overrides = overrides.map(MapCustomData::to_raw);
        let pointer = match raw_overrides.as_mut() {
            Some(raw) => raw,
            None => std::ptr::null_mut(),
        };
        let mut x = 0.0f32;
        let mut y = 0.0f32;
        let answered = unsafe {
            xplm_sys::XPLMMapDisplayProject(
                self.handle.as_ptr(),
                &mut raw_info,
                pointer,
                place.latitude,
                place.longitude,
                &mut x,
                &mut y,
            )
        };
        documented_success(answered).then_some(Point::from_xy(x, y))
    }

    /// The place under `at` on the map that `info` and `overrides` describe.
    ///
    /// This is [`MapDisplay::project`]'s inverse, and `at` is in the same untransformed space.
    /// X-Plane names its two uses and says neither needs adjusting. The position a
    /// [`TouchEvent`](crate::panel::TouchEvent) reports is already in the space the zone was
    /// declared in, and a plugin culling its own symbology already holds untransformed drawing
    /// coordinates. So the rule is X-Plane's own: "running the transform stack over the input - in
    /// either direction - would be the bug".
    ///
    /// `None` means the tiles have not loaded yet, or the point "does not correspond to anywhere
    /// on the earth" - which happens at the edges of the projection's picture.
    pub fn unproject(
        &self,
        info: MapDrawInfo,
        overrides: Option<MapCustomData>,
        at: Point<f32>,
    ) -> Option<GeoPos2<f64>> {
        self.created_on
            .assert_same("panel::MapDisplay (XPLMMapDisplayUnproject)");
        let mut raw_info = info.to_raw();
        let mut raw_overrides = overrides.map(MapCustomData::to_raw);
        let pointer = match raw_overrides.as_mut() {
            Some(raw) => raw,
            None => std::ptr::null_mut(),
        };
        let mut latitude = 0.0f64;
        let mut longitude = 0.0f64;
        let answered = unsafe {
            xplm_sys::XPLMMapDisplayUnproject(
                self.handle.as_ptr(),
                &mut raw_info,
                pointer,
                at.x(),
                at.y(),
                &mut latitude,
                &mut longitude,
            )
        };
        documented_success(answered).then_some(GeoPos2::new(latitude, longitude))
    }

    /// How many pixels one meter occupies at `at` on the map that `info` and `overrides`
    /// describe.
    ///
    /// X-Plane's use for it is sizing symbology and range rings so "they stay correct as the
    /// range changes". The answer is per point because a transverse Mercator picture does not
    /// scale uniformly across itself.
    ///
    /// `None` is X-Plane's unloaded answer: it documents 0 for a map whose tiles have not loaded,
    /// and a real scale is never zero.
    pub fn scale_meter(
        &self,
        info: MapDrawInfo,
        overrides: Option<MapCustomData>,
        at: Point<f32>,
    ) -> Option<f32> {
        self.created_on
            .assert_same("panel::MapDisplay (XPLMMapDisplayScaleMeter)");
        let mut raw_info = info.to_raw();
        let mut raw_overrides = overrides.map(MapCustomData::to_raw);
        let pointer = match raw_overrides.as_mut() {
            Some(raw) => raw,
            None => std::ptr::null_mut(),
        };
        let pixels = unsafe {
            xplm_sys::XPLMMapDisplayScaleMeter(
                self.handle.as_ptr(),
                &mut raw_info,
                pointer,
                at.x(),
                at.y(),
            )
        };
        (pixels != 0.0).then_some(pixels)
    }

    /// The angle, in degrees clockwise from straight up on the display, at which true north lies
    /// at `at`. Add it to a true heading to get the angle to draw that heading at.
    ///
    /// X-Plane accounts for both halves of the problem here: the map's own rotation - "a
    /// heading-up map is turned to put the aircraft's nose at the top" - and "the projection's
    /// convergence, which tilts north away from vertical as you move away from the map's center".
    ///
    /// This one keeps X-Plane's zero rather than turning it into `None`, the way
    /// [`MapDisplay::scale_meter`] does. For a scale, 0 can only mean unloaded. For a heading, 0
    /// is also the honest answer: north is straight up at the center of a north-up map. Turning it
    /// into `None` would be wrong half the time, and no caller could tell which half.
    pub fn north_heading(
        &self,
        info: MapDrawInfo,
        overrides: Option<MapCustomData>,
        at: Point<f32>,
    ) -> f32 {
        self.created_on
            .assert_same("panel::MapDisplay (XPLMMapDisplayGetNorthHeading)");
        let mut raw_info = info.to_raw();
        let mut raw_overrides = overrides.map(MapCustomData::to_raw);
        let pointer = match raw_overrides.as_mut() {
            Some(raw) => raw,
            None => std::ptr::null_mut(),
        };
        unsafe {
            xplm_sys::XPLMMapDisplayGetNorthHeading(
                self.handle.as_ptr(),
                &mut raw_info,
                pointer,
                at.x(),
                at.y(),
            )
        }
    }
}

/// True for the answer X-Plane documents as success.
///
/// `XPLMMapDisplayProject`, `XPLMMapDisplayUnproject` and `XPLMMapDisplayGetTerrainAltitudes` are
/// documented as 1-or-0 (true-or-false) and X-Plane says what the outputs are in each case.
/// Anything else is treated as no answer, because that is the reading the documented values
/// support and the outputs of an undocumented value are not.
fn documented_success(answer: c_int) -> bool {
    answer == 1
}

impl Drop for MapDisplay {
    fn drop(&mut self) {
        self.created_on
            .assert_same("panel::MapDisplay (XPLMDestroyMapDisplay)");
        unsafe { xplm_sys::XPLMDestroyMapDisplay(self.handle.as_ptr()) };
    }
}

impl<P: ClipTarget> GraphicsContext<'_, Unrotated, P> {
    /// Renders `map` into the rectangle of `info`, with the layers in it.
    ///
    /// The map fits its own projection to that rectangle - "no transform stack manipulation is
    /// needed" - and translate and scale still place and size it. A rotation does not. X-Plane
    /// lists `XPLMMapDisplayDrawIn` with the calls that need an axis-aligned rectangle, because
    /// the map clips itself to it. That is why this method is not available on a rotated surface
    /// or inside a rotation scope.
    ///
    /// `overrides` is `None` to follow the simulator's own navigation display, or `Some` to
    /// describe the view. See [`MapCustomData`] for what each field means and for what following
    /// the simulator looks like.
    ///
    /// Tiles that have not finished loading draw nothing, and the call has no return value, so
    /// this method reports nothing either.
    ///
    /// ```rust
    /// # use xplm::geometry::{GeoPos2, Rect};
    /// # use xplm::panel::{
    /// #     Color, GraphicsContext, MapCustomData, MapDisplay, MapDrawInfo, MapLayers, MapOverlay,
    /// #     Unrotated, Vertex,
    /// # };
    /// # fn frame(
    /// #     mut g: &mut GraphicsContext<'_, Unrotated>,
    /// #     map: &MapDisplay,
    /// #     own: MapCustomData,
    /// # ) {
    /// let view = MapDrawInfo {
    ///     layers: MapLayers::TOPO | MapLayers::WATER,
    ///     overlay: Some(MapOverlay::Nexrad),
    ///     rect: Rect::from_left_top_right_bottom(0, 200, 200, 0),
    /// };
    /// let approach = GeoPos2::new(46.503, 15.9232);
    /// // Project first, then draw the map, then the symbology: X-Plane says the two line up with
    /// // nothing cached between them, and a place off the picture is simply not returned.
    /// let at = map.project(view, Some(own), approach);
    /// g.draw_map(map, view, Some(own));
    /// if let Some(at) = at {
    ///     g.lines(
    ///         Color::WHITE,
    ///         Some(1.0),
    ///         &[
    ///             Vertex {
    ///                 x: at.x() - 4.0,
    ///                 y: at.y(),
    ///             },
    ///             Vertex {
    ///                 x: at.x() + 4.0,
    ///                 y: at.y(),
    ///             },
    ///         ],
    ///     );
    /// }
    /// # }
    /// ```
    ///
    /// ```compile_fail
    /// # use xplm::geometry::Point;
    /// # use xplm::panel::{GraphicsContext, MapDisplay, MapDrawInfo};
    /// # fn frame(g: &mut GraphicsContext<'_>, map: &MapDisplay, view: MapDrawInfo)
    /// #     -> Result<(), xplm::panel::TransformError> {
    /// // Does not compile: the map clips itself to an axis-aligned rectangle, and this scope is
    /// // rotated.
    /// g.transform()
    ///     .rotate(Point::from_xy(100.0, 100.0), 30.0)?
    ///     .perform(|inner| inner.draw_map(map, view, None));
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// ```compile_fail
    /// # use xplm::panel::{GraphicsContext, MapDisplay, MapDrawInfo};
    /// # fn frame(g: &mut GraphicsContext<'_>, map: &MapDisplay, view: MapDrawInfo) {
    /// // Does not compile: inside a stencil-mask window geometry goes to the stencil buffer, so
    /// // there is no drawn rectangle for a self-clipping map to be part of.
    /// g.setup_stencil_mask(0b0000_0001, 0b0000_0001, |stencil| {
    ///     stencil.draw_map(map, view, None);
    /// });
    /// # }
    /// ```
    pub fn draw_map(
        &mut self,
        map: &MapDisplay,
        info: MapDrawInfo,
        overrides: Option<MapCustomData>,
    ) {
        let mut raw_info = info.to_raw();
        let mut raw_overrides = overrides.map(MapCustomData::to_raw);
        let pointer = match raw_overrides.as_mut() {
            Some(raw) => raw,
            None => std::ptr::null_mut(),
        };
        unsafe { xplm_sys::XPLMMapDisplayDrawIn(map.handle.as_ptr(), &mut raw_info, pointer) };
    }
}

impl<R: Rotation> GraphicsContext<'_, R, Drawing> {
    /// The lowest and highest terrain altitudes the EGPWS overlay of `map` is showing, in feet.
    ///
    /// X-Plane makes this a reading of what was drawn, not of the display. The altitudes "are
    /// only available if the map has been drawn with the xplm_Map_EGPWS layer" - so with
    /// [`MapOverlay::Egpws`] in the [`MapDrawInfo`] - and the call "must be called from within an
    /// avionics drawing callback". Holding a surface is what proves the callback, so this is a
    /// method on the surface and not on [`MapDisplay`] like the projection queries.
    ///
    /// A rotation is allowed: reading two numbers asks nothing of a rectangle. Recording is not,
    /// because a recording has drawn nothing, so there is no picture whose altitudes this could
    /// report. Neither is a stencil mask being painted.
    ///
    /// `None` is X-Plane's "not available", which covers a map drawn without the EGPWS overlay as
    /// well as one whose tiles have not loaded.
    ///
    /// ```compile_fail
    /// # use xplm::panel::{GraphicsContext, MapDisplay, PlaceUnrotated, RetainedDrawing};
    /// # fn capture(map: &MapDisplay) {
    /// // Does not compile: a recording has shown nothing, so there is nothing to read back.
    /// RetainedDrawing::<PlaceUnrotated>::record(|g| {
    ///     g.map_terrain_altitudes(map);
    /// });
    /// # }
    /// ```
    pub fn map_terrain_altitudes(&self, map: &MapDisplay) -> Option<(f32, f32)> {
        map.created_on
            .assert_same("panel::MapDisplay (XPLMMapDisplayGetTerrainAltitudes)");
        let mut min = 0.0f32;
        let mut max = 0.0f32;
        let answered = unsafe {
            xplm_sys::XPLMMapDisplayGetTerrainAltitudes(map.handle.as_ptr(), &mut min, &mut max)
        };
        documented_success(answered).then_some((min, max))
    }
}
