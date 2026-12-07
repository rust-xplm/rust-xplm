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
 * The above copyright notice and this permission notice shall be included in
 * all copies or substantial portions of the Software.
 *
 * THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
 * IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
 * FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL
 * THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR
 * OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE,
 * ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR
 * OTHER DEALINGS IN THE SOFTWARE.
 */
//! Reading and writing the simulated weather (wraps `XPLMWeather.h`).
//!
//! X-Plane 12's enhanced weather system separates two things this module keeps
//! apart: finding out what the simulator has decided the weather *is*
//! ([`weather_at_location`](crate::weather::weather_at_location),
//! [`metar_for_airport`](crate::weather::metar_for_airport)), and feeding it weather
//! data of your own (`batch` and `batch_with`, `xplm420`).
//!
//! The asymmetry is deliberate and worth internalizing before using either half. A
//! read returns the **output** of the simulator's own weather simulation, whose
//! internals are undocumented, so a value you set will not come back unchanged - not
//! even at the coordinates you set it at. `metar_for_airport` is a third thing
//! again: the last METAR X-Plane downloaded, which is neither the simulated weather
//! nor your data, and is `None` unless the simulator is in real-weather mode.
//!
//! # Layers
//!
//! [`WeatherInfo`](crate::weather::WeatherInfo) carries the SDK's fixed-size layer
//! arrays: [`NUM_WIND_LAYERS`](crate::weather::NUM_WIND_LAYERS) wind layers,
//! [`NUM_CLOUD_LAYERS`](crate::weather::NUM_CLOUD_LAYERS) cloud layers, and with
//! `xplm420` 13 temperature and dewpoint levels. Wind and cloud layers each carry
//! their own altitude, while the temperature and dewpoint levels sit at altitudes
//! the simulator picks globally (see the `sim/weather/region/atmosphere_alt_levels_m`
//! dataref), so these are three separate sets of altitudes and one tells you nothing
//! about another. Not every slot is always defined and the arrays say so in their
//! type - see [layer validity](crate::weather#layer-validity).
//!
//! # Layer validity
//!
//! The C struct cannot say "this layer does not exist", so the SDK falls back on
//! magic values - and X-Plane's own editor agrees: deleting a wind layer in the
//! weather screen leaves a **negative speed** in it, and deleting a cloud layer
//! leaves **zero coverage**. This module translates in both directions so the Rust
//! side says what it means: an absent layer is `None`.
//!
//! ```no_run
//! use xplm::weather::{CloudLayer, WeatherInfo, WindLayer};
//!
//! // A default report defines no layers at all.
//! let mut info = WeatherInfo::default();
//! assert!(info.wind_layers.iter().all(Option::is_none));
//!
//! info.wind_layers[0] = Some(WindLayer {
//!     alt_msl_m: 10.0,
//!     speed_mps: 4.0,
//!     ..Default::default()
//! });
//! info.cloud_layers[0] = Some(CloudLayer {
//!     coverage: 0.9,
//!     ..Default::default()
//! });
//! ```
//!
//! The translation lives in the conversions and nowhere else. Reading, a negative
//! wind speed or a coverage of 0.0 or less becomes `None`; writing, `None` becomes
//! the SDK's marker (`WIND_UNDEFINED_LAYER` for wind, zero coverage for cloud). The
//! consequence worth knowing: a layer cannot carry a negative speed on this side and
//! expect to survive a round trip, because the simulator's rule is that sign means
//! absence, not calm air.
//!
//! The temperature and dewpoint levels, with `xplm420`, follow the same shape by a
//! different rule: the header treats a level as a real measurement when it is warmer
//! than absolute zero, so reading, `-273.15` or colder becomes `None` and writing,
//! `None` becomes `TEMP_UNDEFINED_LAYER` (`xplm440`) - the value that
//! tells the simulator to leave its own temperature for that level alone. A
//! `WeatherInfo::default()` therefore states nothing about the atmosphere instead of
//! asking for 13 levels of 0 degrees Celsius.
//!
//! # Call site
//!
//! Every function here is main-thread, inside a simulator callback, and the SDK is
//! explicit that none of it is meant to run per frame: it asks for the
//! **pre**-flight-loop callback, which is
//! [`LoopPhase::BeforeFlightModel`](crate::flight_loop::LoopPhase::BeforeFlightModel).
//!
//! For a batch update the SDK is stricter still: the begin and the end must happen
//! inside the *same* callback - beginning one callback and ending it in a later one,
//! even within the same frame, is not allowed, and an unbalanced pair discards
//! everything the batch accumulated. `batch` makes that unreachable by construction:
//! it opens the batch, hands the caller only a borrow of its `WeatherUpdate`, and ends
//! the batch before it returns, so there is nothing to store and no batch to strand.
//!
//! # Feature gates
//!
//! The read side needs no feature, because the SDK added it in 4.0:
//! [`WeatherInfo`](crate::weather::WeatherInfo) with its base fields,
//! [`weather_at_location`](crate::weather::weather_at_location),
//! [`metar_for_airport`](crate::weather::metar_for_airport) and the two layer counts.
//!
//! `xplm420` adds the entire write path (`batch`, `batch_with`, `WeatherUpdate`,
//! `WeatherUpdateOptions`, the four setters and erasers), the 4.2 generation of
//! [`WeatherInfo`](crate::weather::WeatherInfo) fields (temperature and dewpoint
//! levels, tropopause, age, radius, vertical limit), `DEFAULT_WXR_RADIUS_NM`,
//! `DEFAULT_WXR_LIMIT_MSL_FT` and `WIND_UNDEFINED_LAYER`. `xplm440` adds
//! `snow_coverage_pct` and `TEMP_UNDEFINED_LAYER`.
//!
//! That growth is the SDK's struct gaining fields, and it is why every conversion
//! here stamps `structSize` from `size_of` rather than hardcoding a version: the same
//! Rust values keep their meaning on a simulator that knows fewer of them.

use std::ffi::CString;
use std::mem;
use std::os::raw::c_int;

#[cfg(feature = "xplm420")]
use std::cell::Cell;
#[cfg(feature = "xplm420")]
use std::marker::PhantomData;

/// How many wind layers a [`WeatherInfo`] carries.
pub const NUM_WIND_LAYERS: usize = xplm_sys::XPLM_NUM_WIND_LAYERS as usize;

/// How many cloud layers a [`WeatherInfo`] carries.
pub const NUM_CLOUD_LAYERS: usize = xplm_sys::XPLM_NUM_CLOUD_LAYERS as usize;

/// How many temperature and dewpoint levels a [`WeatherInfo`] carries (requires
/// `xplm420`). Their altitudes are chosen by the simulator, globally, rather than
/// being part of a report.
#[cfg(feature = "xplm420")]
pub const NUM_TEMPERATURE_LAYERS: usize = xplm_sys::XPLM_NUM_TEMPERATURE_LAYERS as usize;

/// The wind speed the simulator uses to mark a layer undefined (requires
/// `xplm420`).
///
/// This is a wire detail rather than something to assign: an absent layer is
/// `None` on the Rust side, and the conversions put this value in for you. It is
/// exported for code that inspects the C struct itself, and because the header
/// accepts *any* negative speed, so a foreign report may arrive with something
/// else in it. The same value is what an absent layer is written as; a test pins
/// the two together.
#[cfg(feature = "xplm420")]
pub const WIND_UNDEFINED_LAYER: f32 = xplm_sys::XPLM_WIND_UNDEFINED_LAYER as f32;

/// The temperature the simulator writes for a temperature or dewpoint level it has
/// no measurement for (requires `xplm440`).
///
/// Like [`WIND_UNDEFINED_LAYER`] this is a wire detail rather than something to
/// assign: a level with no value is `None` on the Rust side and the conversions put
/// this in for you. The header's actual rule is a threshold, anything warmer than
/// absolute zero counts as a measurement, and it advises staying below `-273.15`
/// itself to avoid precision trouble - which is why this is `-274` and why the read
/// path tests the threshold rather than this value.
#[cfg(feature = "xplm440")]
pub const TEMP_UNDEFINED_LAYER: f32 = xplm_sys::XPLM_TEMP_UNDEFINED_LAYER as f32;

/// The horizontal radius, in nautical miles, over which the simulator applies a
/// weather report by default (requires `xplm420`).
#[cfg(feature = "xplm420")]
pub const DEFAULT_WXR_RADIUS_NM: f32 = xplm_sys::XPLM_DEFAULT_WXR_RADIUS_NM as f32;

/// The vertical limit, in feet MSL, a weather report reaches by default (requires
/// `xplm420`).
#[cfg(feature = "xplm420")]
pub const DEFAULT_WXR_LIMIT_MSL_FT: f32 = xplm_sys::XPLM_DEFAULT_WXR_LIMIT_MSL_FT as f32;

/// One of a report's wind layers.
#[derive(Debug, Copy, Clone, Default, PartialEq)]
pub struct WindLayer {
    /// Altitude MSL, meters
    pub alt_msl_m: f32,
    /// Wind speed, meters/sec.
    ///
    /// Keep this positive: a negative speed is the simulator's sign for "no layer
    /// here", so such a layer is read back as `None`. Express absence with `None`
    /// in [`WeatherInfo::wind_layers`] instead.
    pub speed_mps: f32,
    /// Wind direction, true degrees
    pub direction_deg: f32,
    /// Gust speed, meters/sec - a total speed, not an increase above `speed_mps`
    pub gust_mps: f32,
    /// Shear arc in degrees: half of it in either direction from `direction_deg`
    pub shear_deg: f32,
    /// Clear-air turbulence ratio
    pub turbulence: f32,
}

/// One of a report's cloud layers.
#[derive(Debug, Copy, Clone, Default, PartialEq)]
pub struct CloudLayer {
    /// Cloud type, as a float enum - the same values the weather datarefs use
    pub cloud_type: f32,
    /// Coverage ratio, 0.0 to 1.0.
    ///
    /// Must be greater than 0.0: a layer with no coverage is what the simulator
    /// reports for a deleted one, so this is read back as `None`.
    pub coverage: f32,
    /// Top of the layer, altitude MSL in meters
    pub alt_top_msl_m: f32,
    /// Base of the layer, altitude MSL in meters
    pub alt_base_msl_m: f32,
}

/// The weather conditions attached to a point.
///
/// One type serves both directions, as in the C API, so the fields note the cases
/// where they mean something different: the fields marked read-only are ignored by
/// the simulator when writing, and the 4.2 fields describe the report as a whole
/// rather than the point it describes.
///
/// The layer arrays hold `Option`s, because a layer that is not there is a normal
/// answer in both directions - see [the module
/// docs](crate::weather#layer-validity). [`Default`] therefore describes a report
/// with no wind and no cloud layers in it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WeatherInfo {
    /// Temperature at the given altitude, Celsius.
    ///
    /// A single ground-level value, which the simulator grades against the
    /// tropopause to fill the atmosphere; with `xplm420` the per-level
    /// `WeatherInfo::temp_layers_c` take precedence over it where they are `Some`.
    /// Writing uses the value whenever it is warmer than absolute zero, so
    /// unlike the layer arrays there is no way to say "no ground temperature"
    pub temperature_alt_c: f32,
    /// Dewpoint at the given altitude, Celsius, with the same notes as
    /// [`WeatherInfo::temperature_alt_c`]
    pub dewpoint_alt_c: f32,
    /// Pressure at the given altitude (QNH), Pascals. Pass 0.0 when setting to make
    /// the simulator use [`WeatherInfo::pressure_sl_pa`] instead
    pub pressure_alt_pa: f32,
    /// Precipitation rate at the given altitude. Read-only
    pub precip_rate_alt: f32,
    /// Wind direction at the given altitude, true degrees. Read-only
    pub wind_dir_alt: f32,
    /// Wind speed at the given altitude, meters/sec. Read-only
    pub wind_spd_alt_mps: f32,
    /// Turbulence ratio at the given altitude. Read-only
    pub turbulence_alt: f32,
    /// Height of water waves, meters
    pub wave_height_m: f32,
    /// Length of water waves, meters. Read-only
    pub wave_length_m: f32,
    /// Direction the water waves are coming from
    pub wave_dir_deg: i32,
    /// Speed of wave advance, meters/sec. Read-only
    pub wave_speed_mps: f32,
    /// Visibility at 0 altitude, meters
    pub visibility_m: f32,
    /// Precipitation ratio at 0 altitude
    pub precip_rate: f32,
    /// Climb rate from thermals, meters/sec
    pub thermal_climb_mps: f32,
    /// Sea-level pressure, Pascals. Used when setting only if
    /// [`WeatherInfo::pressure_alt_pa`] is 0.0
    pub pressure_sl_pa: f32,
    /// Wind by altitude, one entry per layer slot the SDK defines. `None` is a
    /// layer that is not there, whether the simulator left it empty or you are
    /// telling it to
    pub wind_layers: [Option<WindLayer>; NUM_WIND_LAYERS],
    /// Cloud by altitude, as [`WeatherInfo::wind_layers`]
    pub cloud_layers: [Option<CloudLayer>; NUM_CLOUD_LAYERS],

    /// Temperature by altitude, Celsius, at the simulator's global level altitudes
    /// (requires `xplm420`).
    ///
    /// `None` is a level this report has no temperature for: writing leaves the
    /// simulator's own value for that level alone, reading reports nothing measured.
    /// The levels are the atmosphere's, at altitudes unrelated to
    /// [`WeatherInfo::wind_layers`], and each array carries its own validity - a
    /// temperature can be known at a level where the dewpoint is not.
    #[cfg(feature = "xplm420")]
    pub temp_layers_c: [Option<f32>; NUM_TEMPERATURE_LAYERS],
    /// Dewpoint by altitude, Celsius, at the same altitudes as
    /// [`WeatherInfo::temp_layers_c`] and with the same meaning for `None`
    /// (requires `xplm420`)
    #[cfg(feature = "xplm420")]
    pub dewp_layers_c: [Option<f32>; NUM_TEMPERATURE_LAYERS],
    /// Altitude MSL of the tropopause, meters (requires `xplm420`)
    #[cfg(feature = "xplm420")]
    pub troposphere_alt_m: f32,
    /// Temperature of the tropopause, Celsius (requires `xplm420`)
    #[cfg(feature = "xplm420")]
    pub troposphere_temp_c: f32,
    /// Age of this report in seconds; the older it is, the less strongly it affects
    /// the resulting weather (requires `xplm420`)
    #[cfg(feature = "xplm420")]
    pub age_s: f32,
    /// Horizontal radius of effect, nautical miles (requires `xplm420`).
    /// [`DEFAULT_WXR_RADIUS_NM`] is the simulator's own default
    #[cfg(feature = "xplm420")]
    pub radius_nm: f32,
    /// Vertical limit of effect, feet MSL; it applies to everything in the report
    /// with an altitude component (requires `xplm420`)
    #[cfg(feature = "xplm420")]
    pub max_altitude_msl_ft: f32,

    /// Snow coverage, 0.0 to 1.0 (requires `xplm440`)
    #[cfg(feature = "xplm440")]
    pub snow_coverage_pct: f32,
}

/// How much detail the simulator's answer about the weather at a point is built from.
///
/// The C call reports this as a bool, and it is not a success code: the header says
/// the returned conditions are "the best data available" either way, so the two
/// variants differ in what they rest on, not in whether they can be used.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum WeatherDetail {
    /// The simulator's own regional estimate, interpolated from what it has nearby -
    /// no airport-specific report reached this point
    Estimated,
    /// Built from an airport-specific METAR, so the layers and levels behind it come
    /// from a real observation
    Detailed,
}

/// The on-wire marker for an undefined wind layer.
///
/// The SDK publishes this value only from 4.2 (re-exported as
/// [`WIND_UNDEFINED_LAYER`]), while recognizing it on a read has always been
/// necessary, so the crate keeps its own copy; a test pins the two together.
const WIND_UNDEFINED: f32 = -1.0;

/// Absolute zero in Celsius. The header's rule for a temperature or dewpoint level
/// is a threshold, not a value: warmer than this is a measurement, anything else
/// leaves that level alone.
#[cfg(feature = "xplm420")]
const ABSOLUTE_ZERO_C: f32 = -273.15;

/// What an absent temperature or dewpoint level is written as.
///
/// The SDK only publishes this from 4.4 (re-exported as
/// [`TEMP_UNDEFINED_LAYER`]), while recognizing it on a read has always been
/// necessary, so the crate keeps its own copy; a test pins the two together.
#[cfg(feature = "xplm420")]
const TEMP_UNDEFINED: f32 = -274.0;

/// Converts one temperature or dewpoint level, in either direction. The header
/// applies the same rules to both arrays, so both use these.
#[cfg(feature = "xplm420")]
fn atmosphere_level_to_sys(level: Option<f32>) -> f32 {
    level.unwrap_or(TEMP_UNDEFINED)
}

#[cfg(feature = "xplm420")]
fn atmosphere_level_from_sys(level: f32) -> Option<f32> {
    if level <= ABSOLUTE_ZERO_C {
        return None;
    }
    Some(level)
}

fn wind_to_sys(layer: Option<WindLayer>) -> xplm_sys::XPLMWeatherInfoWinds_t {
    match layer {
        Some(layer) => xplm_sys::XPLMWeatherInfoWinds_t {
            alt_msl: layer.alt_msl_m,
            speed: layer.speed_mps,
            direction: layer.direction_deg,
            gust_speed: layer.gust_mps,
            shear: layer.shear_deg,
            turbulence: layer.turbulence,
        },
        // Only the sign of `speed` carries the meaning; the rest of an absent
        // layer is left empty rather than guessed at.
        None => xplm_sys::XPLMWeatherInfoWinds_t {
            alt_msl: 0.0,
            speed: WIND_UNDEFINED,
            direction: 0.0,
            gust_speed: 0.0,
            shear: 0.0,
            turbulence: 0.0,
        },
    }
}

fn wind_from_sys(layer: xplm_sys::XPLMWeatherInfoWinds_t) -> Option<WindLayer> {
    if layer.speed < 0.0 {
        return None;
    }
    Some(WindLayer {
        alt_msl_m: layer.alt_msl,
        speed_mps: layer.speed,
        direction_deg: layer.direction,
        gust_mps: layer.gust_speed,
        shear_deg: layer.shear,
        turbulence: layer.turbulence,
    })
}

fn cloud_to_sys(layer: Option<CloudLayer>) -> xplm_sys::XPLMWeatherInfoClouds_t {
    match layer {
        Some(layer) => xplm_sys::XPLMWeatherInfoClouds_t {
            cloud_type: layer.cloud_type,
            coverage: layer.coverage,
            alt_top: layer.alt_top_msl_m,
            alt_base: layer.alt_base_msl_m,
        },
        // Zero coverage is what the simulator itself leaves behind for a deleted
        // layer, so it is what absence is written as.
        None => xplm_sys::XPLMWeatherInfoClouds_t {
            cloud_type: 0.0,
            coverage: 0.0,
            alt_top: 0.0,
            alt_base: 0.0,
        },
    }
}

fn cloud_from_sys(layer: xplm_sys::XPLMWeatherInfoClouds_t) -> Option<CloudLayer> {
    if layer.coverage <= 0.0 {
        return None;
    }
    Some(CloudLayer {
        cloud_type: layer.cloud_type,
        coverage: layer.coverage,
        alt_top_msl_m: layer.alt_top,
        alt_base_msl_m: layer.alt_base,
    })
}

/// Turns a [`WeatherInfo`] into the C struct, stamping `structSize` with the layout
/// this build compiles against.
impl From<WeatherInfo> for xplm_sys::XPLMWeatherInfo_t {
    fn from(info: WeatherInfo) -> Self {
        Self {
            structSize: mem::size_of::<xplm_sys::XPLMWeatherInfo_t>() as c_int,
            temperature_alt: info.temperature_alt_c,
            dewpoint_alt: info.dewpoint_alt_c,
            pressure_alt: info.pressure_alt_pa,
            precip_rate_alt: info.precip_rate_alt,
            wind_dir_alt: info.wind_dir_alt,
            wind_spd_alt: info.wind_spd_alt_mps,
            turbulence_alt: info.turbulence_alt,
            wave_height: info.wave_height_m,
            wave_length: info.wave_length_m,
            wave_dir: info.wave_dir_deg,
            wave_speed: info.wave_speed_mps,
            visibility: info.visibility_m,
            precip_rate: info.precip_rate,
            thermal_climb: info.thermal_climb_mps,
            pressure_sl: info.pressure_sl_pa,
            wind_layers: info.wind_layers.map(wind_to_sys),
            cloud_layers: info.cloud_layers.map(cloud_to_sys),
            #[cfg(feature = "xplm420")]
            temp_layers: info.temp_layers_c.map(atmosphere_level_to_sys),
            #[cfg(feature = "xplm420")]
            dewp_layers: info.dewp_layers_c.map(atmosphere_level_to_sys),
            #[cfg(feature = "xplm420")]
            troposphere_alt: info.troposphere_alt_m,
            #[cfg(feature = "xplm420")]
            troposphere_temp: info.troposphere_temp_c,
            #[cfg(feature = "xplm420")]
            age: info.age_s,
            #[cfg(feature = "xplm420")]
            radius_nm: info.radius_nm,
            #[cfg(feature = "xplm420")]
            max_altitude_msl_ft: info.max_altitude_msl_ft,
            #[cfg(feature = "xplm440")]
            snow_coverage_pct: info.snow_coverage_pct,
        }
    }
}

/// Reads every field the enabled SDK tier carries out of the C struct.
impl From<xplm_sys::XPLMWeatherInfo_t> for WeatherInfo {
    fn from(raw: xplm_sys::XPLMWeatherInfo_t) -> Self {
        WeatherInfo {
            temperature_alt_c: raw.temperature_alt,
            dewpoint_alt_c: raw.dewpoint_alt,
            pressure_alt_pa: raw.pressure_alt,
            precip_rate_alt: raw.precip_rate_alt,
            wind_dir_alt: raw.wind_dir_alt,
            wind_spd_alt_mps: raw.wind_spd_alt,
            turbulence_alt: raw.turbulence_alt,
            wave_height_m: raw.wave_height,
            wave_length_m: raw.wave_length,
            wave_dir_deg: raw.wave_dir,
            wave_speed_mps: raw.wave_speed,
            visibility_m: raw.visibility,
            precip_rate: raw.precip_rate,
            thermal_climb_mps: raw.thermal_climb,
            pressure_sl_pa: raw.pressure_sl,
            wind_layers: raw.wind_layers.map(wind_from_sys),
            cloud_layers: raw.cloud_layers.map(cloud_from_sys),
            #[cfg(feature = "xplm420")]
            temp_layers_c: raw.temp_layers.map(atmosphere_level_from_sys),
            #[cfg(feature = "xplm420")]
            dewp_layers_c: raw.dewp_layers.map(atmosphere_level_from_sys),
            #[cfg(feature = "xplm420")]
            troposphere_alt_m: raw.troposphere_alt,
            #[cfg(feature = "xplm420")]
            troposphere_temp_c: raw.troposphere_temp,
            #[cfg(feature = "xplm420")]
            age_s: raw.age,
            #[cfg(feature = "xplm420")]
            radius_nm: raw.radius_nm,
            #[cfg(feature = "xplm420")]
            max_altitude_msl_ft: raw.max_altitude_msl_ft,
            #[cfg(feature = "xplm440")]
            snow_coverage_pct: raw.snow_coverage_pct,
        }
    }
}

/// Reads the weather the simulator currently has at a location.
///
/// Returns the conditions and a [`WeatherDetail`] saying whether they rest on an
/// airport-specific METAR or on the simulator's regional estimate. Neither is a
/// failure: both carry the best numbers the simulator has, so the detail tells you
/// how much to trust the fine structure, not whether anything came back.
///
/// Two things the header insists on: this is the **output** of the internal weather
/// simulation, so never expect the numbers you set to come back, even at the
/// coordinates you set them at; and it works only within the simulator's current
/// region, not worldwide.
///
/// Not for per-frame use - call it from the pre-flight-loop callback
/// ([`LoopPhase::BeforeFlightModel`](crate::flight_loop::LoopPhase::BeforeFlightModel)).
///
/// ```no_run
/// use xplm::weather::{weather_at_location, WeatherDetail};
///
/// let (weather, detail) = weather_at_location(42.36, -71.01, 9.0);
/// match detail {
///     WeatherDetail::Detailed => println!("METAR visibility: {} m", weather.visibility_m),
///     WeatherDetail::Estimated => println!("regional visibility: {} m", weather.visibility_m),
/// }
/// ```
pub fn weather_at_location(
    latitude: f64,
    longitude: f64,
    altitude_m: f64,
) -> (WeatherInfo, WeatherDetail) {
    // The C struct is plain data - integers, floats and arrays of them - and the
    // header requires structSize on the way in, so zero it and stamp the size.
    let mut raw: xplm_sys::XPLMWeatherInfo_t = unsafe { mem::zeroed() };
    raw.structSize = mem::size_of::<xplm_sys::XPLMWeatherInfo_t>() as c_int;
    let detailed =
        unsafe { xplm_sys::XPLMGetWeatherAtLocation(latitude, longitude, altitude_m, &mut raw) };
    let detail = if detailed != 0 {
        WeatherDetail::Detailed
    } else {
        WeatherDetail::Estimated
    };
    (WeatherInfo::from(raw), detail)
}

/// The last METAR X-Plane downloaded for an airport, by ICAO identifier.
///
/// `None` when there is no such report: the simulator is not in real-weather mode,
/// the identifier is not one it knows, or `icao` carries an interior NUL and so
/// cannot be given to the SDK at all. And when it is `Some`, it is still not the
/// current weather - the header warns that conditions may have evolved a long way
/// since the report was downloaded.
///
/// Not for per-frame use - call it from the pre-flight-loop callback
/// ([`LoopPhase::BeforeFlightModel`](crate::flight_loop::LoopPhase::BeforeFlightModel)).
///
/// ```no_run
/// use xplm::weather::metar_for_airport;
///
/// match metar_for_airport("KBOS") {
///     Some(metar) => println!("{metar}"),
///     None => println!("no downloaded report - real weather is off"),
/// }
/// ```
pub fn metar_for_airport(icao: &str) -> Option<String> {
    let Some(id) = CString::new(icao).ok() else {
        crate::debugln!("[xplm::weather] metar_for_airport: invalid ID (interior NUL)");
        return None;
    };
    let mut raw = xplm_sys::XPLMFixedString150_t { buffer: [0; 150] };
    unsafe { xplm_sys::XPLMGetMETARForAirport(id.as_ptr(), &mut raw) };
    // Scan the fixed buffer instead of trusting it to be terminated: the SDK may
    // fill all 150 bytes, and reading past them would be undefined behavior.
    let bytes: Vec<u8> = raw
        .buffer
        .iter()
        .take_while(|&&byte| byte != 0)
        .map(|&byte| byte as u8)
        .collect();
    // A METAR is never an empty report, so an untouched buffer means the simulator
    // has nothing for this airport rather than a zero-length answer.
    if bytes.is_empty() {
        return None;
    }
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// How a [`batch`] ends: whether it replaces or adds to what this plugin already set,
/// and how soon the simulator recalculates.
///
/// Both fields default to the SDK's own defaults, so
/// `WeatherUpdateOptions { update_immediately: true, ..Default::default() }` is the
/// usual way to name just one of them.
#[cfg(feature = "xplm420")]
#[derive(Debug, Copy, Clone, Default, PartialEq)]
pub struct WeatherUpdateOptions {
    /// Keep the reports this plugin already set and add to them, instead of clearing
    /// them all before applying this batch (default: clear)
    pub incremental: bool,
    /// Recalculate the weather as soon as the batch ends, instead of letting it take
    /// effect the next time the weather updates (default: next update).
    ///
    /// The normal mode of the API is to set weather that applies a minute or two in
    /// the future, precisely so a mid-session change never makes the weather jump;
    /// `update_immediately` is for the first setup, where you want it now. The header
    /// warns that the delay is an implementation detail, so do not lean on its length
    /// either way.
    pub update_immediately: bool,
}

/// Applies several weather writes as one batch, so the simulator recalculates once.
///
/// The closure is handed a [`WeatherUpdate`] to write through; the batch ends when the
/// closure returns and before this function does, so nothing inside the closure can
/// observe the weather it wrote as applied - use the closure's return value to pass a
/// result out, which is what it is for. With a single write there is nothing to
/// batch: the free [`set_weather_at_location`] and friends work on their own.
///
/// A panic inside the closure still ends the batch - the SDK offers no way to abandon
/// one, so whatever the closure wrote is applied - and then unwinds on as usual.
///
/// Nesting a batch inside one is harmless but pointless: the inner writes join the
/// outer batch and the inner options are ignored, because the simulator pairs one
/// begin with one end.
///
/// Not for per-frame use - call it from the pre-flight-loop callback
/// ([`LoopPhase::BeforeFlightModel`](crate::flight_loop::LoopPhase::BeforeFlightModel)).
///
/// ```no_run
/// use xplm::weather::{batch, WeatherInfo};
///
/// batch(|update| {
///     update.set_at_airport("KBOS", &WeatherInfo::default());
///     update.erase_at_location(42.36, -71.01);
/// });
/// ```
///
/// There is deliberately nothing to keep: the borrow cannot outlive the call, so a
/// batch cannot be carried into a later frame, which is where the SDK says it would be
/// thrown away.
///
/// ```compile_fail
/// use xplm::weather::batch;
///
/// let mut stored = None;
/// batch(|update| stored = Some(update));
/// ```
#[cfg(feature = "xplm420")]
pub fn batch<F, R>(f: F) -> R
where
    F: FnOnce(&mut WeatherUpdate) -> R,
{
    batch_with(WeatherUpdateOptions::default(), f)
}

/// [`batch`] with the end-of-batch options spelled out.
///
/// ```no_run
/// use xplm::weather::{batch_with, WeatherInfo, WeatherUpdateOptions};
///
/// let written = batch_with(
///     WeatherUpdateOptions {
///         update_immediately: true,
///         ..Default::default()
///     },
///     |update| {
///         update.set_at_location(42.36, -71.01, 9.0, &WeatherInfo::default());
///         update.set_at_airport("KBOS", &WeatherInfo::default());
///         2
///     },
/// );
/// assert_eq!(written, 2);
/// ```
#[cfg(feature = "xplm420")]
pub fn batch_with<F, R>(options: WeatherUpdateOptions, f: F) -> R
where
    F: FnOnce(&mut WeatherUpdate) -> R,
{
    let mut update = WeatherUpdate::open(options);
    let result = f(&mut update);
    // Ending is the batch's last act, before anything is handed back.
    drop(update);
    result
}

/// One open batch of weather writes, obtained only from [`batch`] or [`batch_with`].
///
/// There is no way to make one directly, and that is the design: the SDK requires a
/// batch's begin and end to fall inside a single simulator callback and discards
/// everything the batch collected if they do not pair up, so a `WeatherUpdate` kept
/// past the callback would not be weather applied late - it would be weather thrown
/// away, with nothing to show for it. Handing out a borrow that cannot outlive the
/// closure leaves nothing to keep.
///
/// It is `!Send` for the same reason: a batch belongs to the thread and the callback
/// that opened it, and the borrow cannot cross either.
#[cfg(feature = "xplm420")]
pub struct WeatherUpdate {
    incremental: bool,
    update_immediately: bool,
    /// Only the outermost batch on this thread reaches the simulator - see [`batch`].
    outermost: bool,
    /// There is no raw handle to make this non-thread-safe by itself, so say it
    /// outright: the batch must end on the thread and in the callback that began it.
    main_thread_only: PhantomData<*const ()>,
}

#[cfg(feature = "xplm420")]
thread_local! {
    // Batches open on this thread. A batch is never leaked, never moved and never
    // outlives the call that opened it, so this cannot drift upward.
    static BATCH_DEPTH: Cell<u32> = const { Cell::new(0) };
}

#[cfg(feature = "xplm420")]
impl WeatherUpdate {
    /// Opens the SDK batch, unless one is already open on this thread - in which case
    /// this level is a pass-through and gets no begin call, so that the pairs the
    /// simulator sees still match.
    fn open(options: WeatherUpdateOptions) -> Self {
        let depth = BATCH_DEPTH.with(|depth| {
            let current = depth.get();
            depth.set(current + 1);
            current
        });
        if depth == 0 {
            unsafe { xplm_sys::XPLMBeginWeatherUpdate() };
        } else {
            crate::debugln!(
                "[xplm::weather] batch opened inside an open batch: these writes join \
                 the outer batch and its options are the ones the simulator sees"
            );
        }
        WeatherUpdate {
            incremental: options.incremental,
            update_immediately: options.update_immediately,
            outermost: depth == 0,
            main_thread_only: PhantomData,
        }
    }

    /// Adds a weather report at a ground position, as [`set_weather_at_location`].
    pub fn set_at_location(
        &mut self,
        latitude: f64,
        longitude: f64,
        ground_altitude_msl: f64,
        info: &WeatherInfo,
    ) {
        set_weather_at_location(latitude, longitude, ground_altitude_msl, info);
    }

    /// Sets an airport's weather, as [`set_weather_at_airport`].
    pub fn set_at_airport(&mut self, icao: &str, info: &WeatherInfo) {
        set_weather_at_airport(icao, info);
    }

    /// Removes one of this plugin's reports, as [`erase_weather_at_location`].
    pub fn erase_at_location(&mut self, latitude: f64, longitude: f64) {
        erase_weather_at_location(latitude, longitude);
    }

    /// Removes this plugin's weather for an airport, as [`erase_weather_at_airport`].
    pub fn erase_at_airport(&mut self, icao: &str) {
        erase_weather_at_airport(icao);
    }
}

#[cfg(feature = "xplm420")]
impl Drop for WeatherUpdate {
    fn drop(&mut self) {
        BATCH_DEPTH.with(|depth| depth.set(depth.get() - 1));
        if !self.outermost {
            // This level never opened a batch, so ending one is not its business.
            return;
        }
        // The only end this type can have, which is the point: it always runs, and it
        // always runs with the options the batch was opened with.
        unsafe {
            xplm_sys::XPLMEndWeatherUpdate(
                self.incremental as c_int,
                self.update_immediately as c_int,
            )
        };
    }
}

/// Sets the weather at a ground position and above it.
///
/// `ground_altitude_msl` is the elevation of the reporting station used to calibrate
/// QNH. It does **not** bound the report vertically: the weather applies from 0 MSL
/// up to `info`'s `max_altitude_msl_ft`.
///
/// Works with or without an open batch; inside [`batch`] the write joins the rest of
/// the batch. Not for per-frame use - the pre-flight-loop callback only.
#[cfg(feature = "xplm420")]
pub fn set_weather_at_location(
    latitude: f64,
    longitude: f64,
    ground_altitude_msl: f64,
    info: &WeatherInfo,
) {
    let mut raw = xplm_sys::XPLMWeatherInfo_t::from(info.clone());
    unsafe {
        xplm_sys::XPLMSetWeatherAtLocation(latitude, longitude, ground_altitude_msl, &mut raw)
    };
}

/// Sets an airport's weather, replacing the records other sources have for it -
/// downloaded METARs included - rather than being one more sample like
/// [`set_weather_at_location`].
///
/// `pressure_alt_pa` should be the station's QNH, or 0.0 to pass sea-level pressure
/// in `pressure_sl_pa` instead. Temperatures can be given either as single
/// ground-level values (`temperature_alt_c`, `dewpoint_alt_c`), which the simulator
/// grades against the tropopause, or - with `xplm420` - per level in
/// [`WeatherInfo::temp_layers_c`] and [`WeatherInfo::dewp_layers_c`], which take
/// precedence; a level that is `None` is left to the simulator. Passing 0 or lower
/// for
/// `troposphere_alt_m` makes the simulator derive it.
///
/// Works with or without an open batch. Not for per-frame use - the pre-flight-loop
/// callback only.
#[cfg(feature = "xplm420")]
pub fn set_weather_at_airport(icao: &str, info: &WeatherInfo) {
    let Some(id) = CString::new(icao).ok() else {
        crate::debugln!("[xplm::weather] set_weather_at_airport: invalid ID (interior NUL)");
        return;
    };
    let mut raw = xplm_sys::XPLMWeatherInfo_t::from(info.clone());
    unsafe { xplm_sys::XPLMSetWeatherAtAirport(id.as_ptr(), &mut raw) };
}

/// Removes the report this plugin created at exactly these coordinates.
///
/// The coordinates must match the ones used to create the record. This does not
/// mean "clear weather here": it just stops your record from being used, so other
/// sources apply again.
///
/// Works with or without an open batch. Not for per-frame use - the pre-flight-loop
/// callback only.
#[cfg(feature = "xplm420")]
pub fn erase_weather_at_location(latitude: f64, longitude: f64) {
    unsafe { xplm_sys::XPLMEraseWeatherAtLocation(latitude, longitude) };
}

/// Removes the weather this plugin set for an airport, letting other sources back in
/// (and not meaning "clear weather there").
///
/// Works with or without an open batch. Not for per-frame use - the pre-flight-loop
/// callback only.
#[cfg(feature = "xplm420")]
pub fn erase_weather_at_airport(icao: &str) {
    let Some(id) = CString::new(icao).ok() else {
        crate::debugln!("[xplm::weather] erase_weather_at_airport: invalid ID (interior NUL)");
        return;
    };
    unsafe { xplm_sys::XPLMEraseWeatherAtAirport(id.as_ptr()) };
}

#[cfg(test)]
#[allow(non_snake_case)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};
    use std::sync::{Mutex, MutexGuard};

    // ---- FFI stubs -------------------------------------------------------
    // Definitions for the XPLM symbols this module references, so the test binary
    // links; behavior is scripted through the statics below. They are process-wide
    // and cargo runs tests in parallel, so every stub-touching test holds
    // `serialized()`, the locks are poison-tolerant, and the stubs *record* rather
    // than assert: a panic inside an `extern "C"` function aborts the whole test
    // binary rather than failing one test.

    static STUB_LOCK: Mutex<()> = Mutex::new(());
    static GET_CALLS: AtomicUsize = AtomicUsize::new(0);
    /// What the stub hands back as `out_info`, and the flag it returns.
    static GET_SCRIPT: Mutex<Option<xplm_sys::XPLMWeatherInfo_t>> = Mutex::new(None);
    static GET_RETURNS: AtomicI32 = AtomicI32::new(0);
    /// The `structSize` the stub was given, which the header requires on reads too.
    static GET_STRUCT_SIZE: Mutex<Option<c_int>> = Mutex::new(None);
    static LAST_GET_WHERE: Mutex<Option<(f64, f64, f64)>> = Mutex::new(None);

    static METAR_CALLS: AtomicUsize = AtomicUsize::new(0);
    /// The bytes the stub writes into the 150-char buffer, NUL and all.
    static METAR_SCRIPT: Mutex<Vec<u8>> = Mutex::new(Vec::new());
    static LAST_METAR_ID: Mutex<Option<String>> = Mutex::new(None);

    #[cfg(feature = "xplm420")]
    static BEGIN_CALLS: AtomicUsize = AtomicUsize::new(0);
    #[cfg(feature = "xplm420")]
    static END_CALLS: AtomicUsize = AtomicUsize::new(0);
    #[cfg(feature = "xplm420")]
    /// The two flags of the last `XPLMEndWeatherUpdate`.
    static LAST_END_FLAGS: Mutex<Option<(c_int, c_int)>> = Mutex::new(None);
    #[cfg(feature = "xplm420")]
    static SET_LOCATION_CALLS: AtomicUsize = AtomicUsize::new(0);
    #[cfg(feature = "xplm420")]
    static SET_AIRPORT_CALLS: AtomicUsize = AtomicUsize::new(0);
    #[cfg(feature = "xplm420")]
    static ERASE_LOCATION_CALLS: AtomicUsize = AtomicUsize::new(0);
    #[cfg(feature = "xplm420")]
    static ERASE_AIRPORT_CALLS: AtomicUsize = AtomicUsize::new(0);
    #[cfg(feature = "xplm420")]
    static LAST_SET_WHERE: Mutex<Option<(f64, f64, f64)>> = Mutex::new(None);
    #[cfg(feature = "xplm420")]
    /// The `structSize` of the info block each setter last received.
    static LAST_SET_STRUCT_SIZE: Mutex<Option<c_int>> = Mutex::new(None);
    #[cfg(feature = "xplm420")]
    static LAST_SET_TEMPERATURE: Mutex<Option<f32>> = Mutex::new(None);
    #[cfg(feature = "xplm420")]
    static LAST_AIRPORT_ID: Mutex<Option<String>> = Mutex::new(None);

    fn serialized() -> MutexGuard<'static, ()> {
        STUB_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn record<T>(mutex: &'static Mutex<T>) -> MutexGuard<'static, T> {
        mutex
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Clears scripted state. Counters keep accumulating process-wide, which is why
    /// tests assert against `calls()`-style snapshots rather than absolutes.
    fn reset() {
        *record(&GET_SCRIPT) = None;
        GET_RETURNS.store(0, Ordering::SeqCst);
        *record(&GET_STRUCT_SIZE) = None;
        *record(&LAST_GET_WHERE) = None;
        *record(&METAR_SCRIPT) = Vec::new();
        *record(&LAST_METAR_ID) = None;
        #[cfg(feature = "xplm420")]
        {
            *record(&LAST_END_FLAGS) = None;
            *record(&LAST_SET_WHERE) = None;
            *record(&LAST_SET_STRUCT_SIZE) = None;
            *record(&LAST_SET_TEMPERATURE) = None;
            *record(&LAST_AIRPORT_ID) = None;
        }
    }

    fn get_calls() -> usize {
        GET_CALLS.load(Ordering::SeqCst)
    }

    fn metar_calls() -> usize {
        METAR_CALLS.load(Ordering::SeqCst)
    }

    /// A C struct with a different value in every field, so a dropped or swapped
    /// field cannot hide.
    fn scripted_raw(offset: f32) -> xplm_sys::XPLMWeatherInfo_t {
        // One literal naming every field the tier compiles, with no `Default` to fall
        // back on: a field that stops being listed here stops compiling, whereas a
        // quietly-zeroed field would still round-trip and hide the gap.
        let info = WeatherInfo {
            temperature_alt_c: offset + 1.0,
            dewpoint_alt_c: offset + 2.0,
            pressure_alt_pa: offset + 3.0,
            precip_rate_alt: offset + 4.0,
            wind_dir_alt: offset + 5.0,
            wind_spd_alt_mps: offset + 6.0,
            turbulence_alt: offset + 7.0,
            wave_height_m: offset + 8.0,
            wave_length_m: offset + 9.0,
            wave_dir_deg: (offset + 10.0) as i32,
            wave_speed_mps: offset + 11.0,
            visibility_m: offset + 12.0,
            precip_rate: offset + 13.0,
            thermal_climb_mps: offset + 14.0,
            pressure_sl_pa: offset + 15.0,
            // Every third wind slot is left absent, so the round trip exercises both
            // halves of the Option translation and not just the values.
            wind_layers: std::array::from_fn(|index| {
                if index % 3 == 2 {
                    return None;
                }
                let base = offset + 100.0 * (index as f32 + 1.0);
                Some(WindLayer {
                    alt_msl_m: base + 1.0,
                    // Positive by construction: a negative speed would mean absent.
                    speed_mps: base + 2.0,
                    direction_deg: base + 3.0,
                    gust_mps: base + 4.0,
                    shear_deg: base + 5.0,
                    turbulence: base + 6.0,
                })
            }),
            cloud_layers: std::array::from_fn(|index| {
                if index % 2 == 1 {
                    return None;
                }
                let base = offset + 10.0 * (index as f32 + 1.0);
                Some(CloudLayer {
                    cloud_type: base + 1.0,
                    coverage: base + 2.0,
                    alt_top_msl_m: base + 3.0,
                    alt_base_msl_m: base + 4.0,
                })
            }),
            // Warmer than absolute zero to be a measurement at all, and every fourth
            // level absent so the threshold is crossed in both directions.
            #[cfg(feature = "xplm420")]
            temp_layers_c: std::array::from_fn(|index| {
                if index % 4 == 3 {
                    None
                } else {
                    Some(offset + 15.0 - 2.0 * index as f32)
                }
            }),
            #[cfg(feature = "xplm420")]
            dewp_layers_c: std::array::from_fn(|index| {
                if index % 4 == 0 {
                    None
                } else {
                    Some(offset + 5.0 - 2.0 * index as f32)
                }
            }),
            #[cfg(feature = "xplm420")]
            troposphere_alt_m: offset + 20.0,
            #[cfg(feature = "xplm420")]
            troposphere_temp_c: offset + 21.0,
            #[cfg(feature = "xplm420")]
            age_s: offset + 22.0,
            #[cfg(feature = "xplm420")]
            radius_nm: offset + 23.0,
            #[cfg(feature = "xplm420")]
            max_altitude_msl_ft: offset + 24.0,
            #[cfg(feature = "xplm440")]
            snow_coverage_pct: offset + 25.0,
        };
        xplm_sys::XPLMWeatherInfo_t::from(info)
    }

    /// A report carrying one recognizable value, so a test can prove the Rust fields
    /// are what reached the C struct.
    #[cfg(feature = "xplm420")]
    fn report_at(temperature_c: f32) -> WeatherInfo {
        WeatherInfo {
            temperature_alt_c: temperature_c,
            ..Default::default()
        }
    }

    #[no_mangle]
    pub unsafe extern "C" fn XPLMGetWeatherAtLocation(
        latitude: f64,
        longitude: f64,
        altitude_m: f64,
        out_info: *mut xplm_sys::XPLMWeatherInfo_t,
    ) -> c_int {
        GET_CALLS.fetch_add(1, Ordering::SeqCst);
        if out_info.is_null() {
            return 0;
        }
        let raw = unsafe { &mut *out_info };
        *record(&GET_STRUCT_SIZE) = Some(raw.structSize);
        *record(&LAST_GET_WHERE) = Some((latitude, longitude, altitude_m));
        if let Some(scripted) = *record(&GET_SCRIPT) {
            *raw = scripted;
        }
        GET_RETURNS.load(Ordering::SeqCst)
    }

    #[no_mangle]
    pub unsafe extern "C" fn XPLMGetMETARForAirport(
        airport_id: *const ::std::os::raw::c_char,
        out_metar: *mut xplm_sys::XPLMFixedString150_t,
    ) {
        METAR_CALLS.fetch_add(1, Ordering::SeqCst);
        *record(&LAST_METAR_ID) = if airport_id.is_null() {
            None
        } else {
            Some(
                unsafe { std::ffi::CStr::from_ptr(airport_id) }
                    .to_string_lossy()
                    .into_owned(),
            )
        };
        if out_metar.is_null() {
            return;
        }
        let buffer = unsafe { &mut *out_metar };
        // Deliberately leaves whatever was already in the buffer past the script, so
        // a reader that trusts the SDK to terminate the string can be caught.
        for (index, byte) in record(&METAR_SCRIPT).iter().copied().enumerate() {
            if index >= buffer.buffer.len() {
                break;
            }
            buffer.buffer[index] = byte as ::std::os::raw::c_char;
        }
    }

    #[cfg(feature = "xplm420")]
    #[no_mangle]
    pub unsafe extern "C" fn XPLMBeginWeatherUpdate() {
        BEGIN_CALLS.fetch_add(1, Ordering::SeqCst);
    }

    #[cfg(feature = "xplm420")]
    #[no_mangle]
    pub unsafe extern "C" fn XPLMEndWeatherUpdate(
        is_incremental: c_int,
        update_immediately: c_int,
    ) {
        END_CALLS.fetch_add(1, Ordering::SeqCst);
        *record(&LAST_END_FLAGS) = Some((is_incremental, update_immediately));
    }

    #[cfg(feature = "xplm420")]
    #[no_mangle]
    pub unsafe extern "C" fn XPLMSetWeatherAtLocation(
        latitude: f64,
        longitude: f64,
        ground_altitude_msl: f64,
        in_info: *mut xplm_sys::XPLMWeatherInfo_t,
    ) {
        SET_LOCATION_CALLS.fetch_add(1, Ordering::SeqCst);
        *record(&LAST_SET_WHERE) = Some((latitude, longitude, ground_altitude_msl));
        if !in_info.is_null() {
            let raw = unsafe { &*in_info };
            *record(&LAST_SET_STRUCT_SIZE) = Some(raw.structSize);
            *record(&LAST_SET_TEMPERATURE) = Some(raw.temperature_alt);
        }
    }

    #[cfg(feature = "xplm420")]
    #[no_mangle]
    pub unsafe extern "C" fn XPLMSetWeatherAtAirport(
        airport_id: *const ::std::os::raw::c_char,
        in_info: *mut xplm_sys::XPLMWeatherInfo_t,
    ) {
        SET_AIRPORT_CALLS.fetch_add(1, Ordering::SeqCst);
        *record(&LAST_AIRPORT_ID) = if airport_id.is_null() {
            None
        } else {
            Some(
                unsafe { std::ffi::CStr::from_ptr(airport_id) }
                    .to_string_lossy()
                    .into_owned(),
            )
        };
        if !in_info.is_null() {
            let raw = unsafe { &*in_info };
            *record(&LAST_SET_STRUCT_SIZE) = Some(raw.structSize);
            *record(&LAST_SET_TEMPERATURE) = Some(raw.temperature_alt);
        }
    }

    #[cfg(feature = "xplm420")]
    #[no_mangle]
    pub unsafe extern "C" fn XPLMEraseWeatherAtLocation(_latitude: f64, _longitude: f64) {
        ERASE_LOCATION_CALLS.fetch_add(1, Ordering::SeqCst);
    }

    #[cfg(feature = "xplm420")]
    #[no_mangle]
    pub unsafe extern "C" fn XPLMEraseWeatherAtAirport(airport_id: *const ::std::os::raw::c_char) {
        ERASE_AIRPORT_CALLS.fetch_add(1, Ordering::SeqCst);
        *record(&LAST_AIRPORT_ID) = if airport_id.is_null() {
            None
        } else {
            Some(
                unsafe { std::ffi::CStr::from_ptr(airport_id) }
                    .to_string_lossy()
                    .into_owned(),
            )
        };
    }

    // ---- Conversions -----------------------------------------------------

    #[test]
    fn round_trip_preserves_every_enabled_field() {
        // The point of the cfg-gated field lists: whatever this build compiles must
        // survive both directions, or a plugin's weather silently means something
        // else on the way to the simulator.
        let original = WeatherInfo::from(scripted_raw(0.0));
        let back = WeatherInfo::from(xplm_sys::XPLMWeatherInfo_t::from(original.clone()));
        assert_eq!(original, back);
    }

    #[test]
    fn to_sys_stamps_the_compiled_struct_size() {
        let raw = xplm_sys::XPLMWeatherInfo_t::from(WeatherInfo::default());
        assert_eq!(
            raw.structSize,
            mem::size_of::<xplm_sys::XPLMWeatherInfo_t>() as c_int
        );
    }

    #[test]
    fn layer_arrays_keep_their_order() {
        // Distinct values per layer, so a wrong index - or a length taken from the
        // wrong tier - shows up as a mismatch rather than as a plausible layer.
        let info = WeatherInfo::from(scripted_raw(0.0));
        let raw = xplm_sys::XPLMWeatherInfo_t::from(info.clone());
        let last_wind = NUM_WIND_LAYERS - 1;
        assert_eq!(
            wind_from_sys(raw.wind_layers[last_wind]),
            info.wind_layers[last_wind]
        );
        assert_eq!(
            cloud_from_sys(raw.cloud_layers[NUM_CLOUD_LAYERS - 1]),
            info.cloud_layers[NUM_CLOUD_LAYERS - 1]
        );
        #[cfg(feature = "xplm420")]
        {
            let last = NUM_TEMPERATURE_LAYERS - 1;
            assert_eq!(
                atmosphere_level_from_sys(raw.temp_layers[last]),
                info.temp_layers_c[last]
            );
            assert_eq!(
                atmosphere_level_from_sys(raw.dewp_layers[0]),
                info.dewp_layers_c[0]
            );
        }
    }

    #[test]
    fn a_default_report_defines_no_layers() {
        // Both the shape a write side starts from and the shape a read of an empty
        // region arrives in.
        let info = WeatherInfo::default();
        assert!(info.wind_layers.iter().all(Option::is_none));
        assert!(info.cloud_layers.iter().all(Option::is_none));
        #[cfg(feature = "xplm420")]
        {
            assert!(info.temp_layers_c.iter().all(Option::is_none));
            assert!(info.dewp_layers_c.iter().all(Option::is_none));
        }
    }

    #[cfg(feature = "xplm420")]
    #[test]
    fn a_default_report_leaves_the_atmosphere_alone() {
        // The trap this closes: a zeroed report used to send 0.0 for every level,
        // and 0.0 is warmer than absolute zero, so the simulator would read it as a
        // request for 13 levels of freezing air. Absence has to go out as the
        // marker instead.
        let raw = xplm_sys::XPLMWeatherInfo_t::from(WeatherInfo::default());
        for index in 0..NUM_TEMPERATURE_LAYERS {
            assert_eq!(raw.temp_layers[index], TEMP_UNDEFINED);
            assert_eq!(raw.dewp_layers[index], TEMP_UNDEFINED);
        }
    }

    #[cfg(feature = "xplm420")]
    #[test]
    fn levels_are_valid_on_their_own_either_side_of_absolute_zero() {
        // The header's rule is a threshold, and it applies to each array
        // separately: knowing the temperature at a level says nothing about the
        // dewpoint there.
        let mut raw = xplm_sys::XPLMWeatherInfo_t::from(WeatherInfo::default());
        raw.temp_layers[1] = -60.0;
        raw.dewp_layers[1] = TEMP_UNDEFINED;
        // Anything at or below absolute zero is no measurement, including the
        // threshold itself and markers a foreign source chose for itself.
        raw.temp_layers[2] = ABSOLUTE_ZERO_C;
        raw.dewp_layers[2] = -1_000.0;
        // And one degree of margin above it is a measurement.
        raw.temp_layers[3] = ABSOLUTE_ZERO_C + 1.0;

        let info = WeatherInfo::from(raw);
        assert_eq!(info.temp_layers_c[1], Some(-60.0));
        assert_eq!(info.dewp_layers_c[1], None);
        assert_eq!(info.temp_layers_c[2], None);
        assert_eq!(info.dewp_layers_c[2], None);
        assert_eq!(info.temp_layers_c[3], Some(ABSOLUTE_ZERO_C + 1.0));

        // Back out, the absence is the marker again and the measurement is itself.
        let back = xplm_sys::XPLMWeatherInfo_t::from(info);
        assert_eq!(back.temp_layers[1], -60.0);
        assert_eq!(back.dewp_layers[1], TEMP_UNDEFINED);
        assert_eq!(back.temp_layers[3], ABSOLUTE_ZERO_C + 1.0);
    }

    #[test]
    fn absent_layers_round_trip_through_the_sdk_markers() {
        // What the simulator's own weather editor leaves behind: a negative speed
        // for a deleted wind layer, zero coverage for a deleted cloud layer. Each
        // must read as `None`, and `None` must write back as exactly that marker,
        // or a plugin silently resurrects layers it never asked for.
        let mut info = WeatherInfo::default();
        info.wind_layers[4] = Some(WindLayer {
            speed_mps: 6.0,
            ..Default::default()
        });
        info.cloud_layers[2] = Some(CloudLayer {
            coverage: 0.5,
            ..Default::default()
        });

        let raw = xplm_sys::XPLMWeatherInfo_t::from(info.clone());
        assert_eq!(raw.wind_layers[4].speed, 6.0);
        assert_eq!(raw.wind_layers[5].speed, WIND_UNDEFINED);
        assert_eq!(raw.wind_layers[5].alt_msl, 0.0);
        assert_eq!(raw.cloud_layers[2].coverage, 0.5);
        assert_eq!(raw.cloud_layers[1].coverage, 0.0);
        // And back through the read path the absence survives.
        assert_eq!(WeatherInfo::from(raw), info);
    }

    #[test]
    fn the_simulators_markers_read_as_absent_layers() {
        // The read side on its own, with markers that are not the crate's own
        // choice: any negative speed and any non-positive coverage mean no layer.
        let mut raw = xplm_sys::XPLMWeatherInfo_t::from(WeatherInfo::default());
        raw.wind_layers[0].speed = -1.0;
        raw.wind_layers[0].alt_msl = 3_000.0;
        raw.wind_layers[1].speed = -0.5;
        raw.cloud_layers[0].coverage = 0.0;
        raw.cloud_layers[1].coverage = -1.0;

        let info = WeatherInfo::from(raw);
        assert_eq!(info.wind_layers[0], None);
        assert_eq!(info.wind_layers[1], None);
        assert_eq!(info.cloud_layers[0], None);
        assert_eq!(info.cloud_layers[1], None);

        // A speed of exactly zero is a real layer: calm air is not absence.
        let mut raw = xplm_sys::XPLMWeatherInfo_t::from(WeatherInfo::default());
        raw.wind_layers[2].speed = 0.0;
        raw.cloud_layers[2].coverage = f32::MIN_POSITIVE;
        let info = WeatherInfo::from(raw);
        assert_eq!(info.wind_layers[2].map(|layer| layer.speed_mps), Some(0.0));
        assert!(info.cloud_layers[2].is_some());
    }

    // ---- Reads -----------------------------------------------------------

    #[test]
    fn weather_at_location_passes_the_size_and_reports_the_detail() {
        let _guard = serialized();
        reset();

        *record(&GET_SCRIPT) = Some(scripted_raw(100.0));
        GET_RETURNS.store(1, Ordering::SeqCst);

        let before = get_calls();
        let (info, detail) = weather_at_location(42.36, -71.01, 9.5);
        assert_eq!(get_calls() - before, 1);
        assert_eq!(detail, WeatherDetail::Detailed, "1 is a detailed report");
        assert_eq!(
            *record(&LAST_GET_WHERE),
            Some((42.36, -71.01, 9.5)),
            "latitude, longitude and altitude must reach the SDK in order"
        );
        // The header requires structSize even on a read.
        assert_eq!(
            *record(&GET_STRUCT_SIZE),
            Some(mem::size_of::<xplm_sys::XPLMWeatherInfo_t>() as c_int)
        );
        assert_eq!(info.temperature_alt_c, 101.0);
        assert_eq!(info.visibility_m, 112.0);
        // Layers come back as `Option`s, with the scripted pattern's gaps intact.
        assert!(info.wind_layers[0].is_some());
        assert_eq!(info.wind_layers[2], None);
        assert_eq!(info.cloud_layers[1], None);

        // Zero is not a failure: the struct is still filled, so the estimate is a
        // real answer and the SDK's own wording is "best data available".
        GET_RETURNS.store(0, Ordering::SeqCst);
        let (info, detail) = weather_at_location(1.0, 2.0, 3.0);
        assert_eq!(
            detail,
            WeatherDetail::Estimated,
            "0 is the regional estimate"
        );
        assert_eq!(info.temperature_alt_c, 101.0);
    }

    #[test]
    fn metar_for_airport_stops_at_the_first_nul() {
        let _guard = serialized();
        reset();

        // A NUL in the middle, with stale bytes after it: the SDK fills a fixed
        // buffer, so anything past the terminator is not part of the answer.
        *record(&METAR_SCRIPT) = b"METAR KBOS 123Z 31008G18KT\x00leftover junk".to_vec();
        let before = metar_calls();

        assert_eq!(
            metar_for_airport("KBOS").as_deref(),
            Some("METAR KBOS 123Z 31008G18KT")
        );
        assert_eq!(metar_calls() - before, 1);
        assert_eq!(*record(&LAST_METAR_ID), Some("KBOS".to_string()));
    }

    #[test]
    fn metar_for_airport_answers_none_when_there_is_no_report() {
        let _guard = serialized();
        reset();

        // The simulator's "no report" is a buffer it never touched, and a METAR is
        // never empty, so that has to surface as `None` rather than a string a
        // caller would have to know to test the length of.
        *record(&METAR_SCRIPT) = Vec::new();
        assert_eq!(metar_for_airport("KBOS"), None);

        // Same for a buffer that is merely terminated at offset zero.
        *record(&METAR_SCRIPT) = vec![0];
        assert_eq!(metar_for_airport("KBOS"), None);
    }

    #[test]
    fn metar_for_airport_accepts_a_full_buffer_with_no_terminator() {
        // The scan stops at a NUL without trusting one to exist, so a report that
        // fills all 150 bytes is complete rather than unterminated garbage.
        let _guard = serialized();
        reset();

        *record(&METAR_SCRIPT) = b"METAR KBOS 123Z 31008G18KT 9SM FEW250 ".repeat(4);
        let report = metar_for_airport("KBOS").expect("a full buffer is still a report");
        assert_eq!(report.len(), 150, "the whole fixed buffer, no fewer bytes");
        assert!(report.starts_with("METAR KBOS"));
    }

    #[test]
    fn metar_for_airport_skips_the_sdk_call_on_an_interior_nul() {
        let _guard = serialized();
        reset();

        let before = metar_calls();
        assert_eq!(metar_for_airport("KB\0OS"), None);
        assert_eq!(metar_calls() - before, 0, "an unusable ID must not be sent");
    }

    // ---- Batch writes ----------------------------------------------------

    #[cfg(feature = "xplm420")]
    #[test]
    fn a_batch_begins_before_and_ends_after_the_closure() {
        let _guard = serialized();
        reset();

        let begin_before = BEGIN_CALLS.load(Ordering::SeqCst);
        let end_before = END_CALLS.load(Ordering::SeqCst);
        batch(|_| {
            // Nothing set, so the SDK's own defaults (clear, next update) are what
            // the end call sees.
            assert_eq!(
                BEGIN_CALLS.load(Ordering::SeqCst) - begin_before,
                1,
                "the batch opens before the closure runs, as the C API does"
            );
            assert_eq!(
                END_CALLS.load(Ordering::SeqCst) - end_before,
                0,
                "and stays open while the closure writes"
            );
        });
        assert_eq!(
            END_CALLS.load(Ordering::SeqCst) - end_before,
            1,
            "the batch ends inside the call, so no frame can see it open"
        );
        assert_eq!(*record(&LAST_END_FLAGS), Some((0, 0)));
    }

    #[cfg(feature = "xplm420")]
    #[test]
    fn the_options_reach_the_end_call() {
        let _guard = serialized();
        reset();

        for (incremental, immediate) in [(true, false), (false, true), (true, true)] {
            let before = END_CALLS.load(Ordering::SeqCst);
            batch_with(
                WeatherUpdateOptions {
                    incremental,
                    update_immediately: immediate,
                },
                |_| {},
            );
            assert_eq!(END_CALLS.load(Ordering::SeqCst) - before, 1);
            assert_eq!(
                *record(&LAST_END_FLAGS),
                Some((incremental as c_int, immediate as c_int))
            );
        }
    }

    #[cfg(feature = "xplm420")]
    #[test]
    fn a_batch_still_ends_when_the_closure_panics() {
        let _guard = serialized();
        reset();

        // A panic is the one thing a scoped API could get wrong: skipping the end
        // would leave the simulator holding an open batch that then swallows every
        // later write, from this or any other plugin.
        let before = END_CALLS.load(Ordering::SeqCst);
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            batch(|_| panic!("the callback failed mid-batch"));
        }))
        .is_err();
        assert!(panicked, "the panic must still reach the caller");
        assert_eq!(END_CALLS.load(Ordering::SeqCst) - before, 1);
    }

    #[cfg(feature = "xplm420")]
    #[test]
    fn a_batch_hands_back_what_the_closure_returned() {
        let _guard = serialized();
        reset();

        let written = batch(|update| {
            update.erase_at_airport("KBOS");
            7
        });
        assert_eq!(written, 7);

        // Including an error, which is how `?` inside a closure gets out.
        let result: Result<(), &str> = batch(|_| Err("no report to send"));
        assert_eq!(result, Err("no report to send"));
    }

    #[cfg(feature = "xplm420")]
    #[test]
    fn a_nested_batch_joins_the_outer_one() {
        let _guard = serialized();
        reset();

        // The simulator pairs one begin with one end, so nesting has to collapse to
        // the outer batch rather than send a second pair - and the outer options are
        // the ones the end call carries, because that is the batch being ended.
        let begin_before = BEGIN_CALLS.load(Ordering::SeqCst);
        let end_before = END_CALLS.load(Ordering::SeqCst);
        batch_with(
            WeatherUpdateOptions {
                incremental: true,
                update_immediately: false,
            },
            |outer| {
                outer.erase_at_airport("KBOS");
                let inner = batch_with(
                    WeatherUpdateOptions {
                        incremental: false,
                        update_immediately: true,
                    },
                    |inner| {
                        inner.erase_at_location(1.0, 2.0);
                        "inner wrote"
                    },
                );
                assert_eq!(inner, "inner wrote");
                assert_eq!(
                    END_CALLS.load(Ordering::SeqCst) - end_before,
                    0,
                    "the inner scope must not end the simulator's batch"
                );
            },
        );
        assert_eq!(BEGIN_CALLS.load(Ordering::SeqCst) - begin_before, 1);
        assert_eq!(END_CALLS.load(Ordering::SeqCst) - end_before, 1);
        assert_eq!(*record(&LAST_END_FLAGS), Some((1, 0)), "outer options win");
    }

    #[cfg(feature = "xplm420")]
    #[test]
    fn a_batch_leaves_nothing_open_behind_it() {
        let _guard = serialized();
        reset();

        // The nesting check counts batches, so a count left behind by the first batch
        // would silently turn every later batch into a nested no-op.
        let begin_before = BEGIN_CALLS.load(Ordering::SeqCst);
        let end_before = END_CALLS.load(Ordering::SeqCst);
        batch(|_| {});
        batch(|_| {});
        assert_eq!(BEGIN_CALLS.load(Ordering::SeqCst) - begin_before, 2);
        assert_eq!(END_CALLS.load(Ordering::SeqCst) - end_before, 2);
    }

    #[cfg(feature = "xplm420")]
    #[test]
    fn the_batch_forwards_coordinates_airports_and_the_compiled_size() {
        let _guard = serialized();
        reset();

        let info = report_at(17.5);
        batch(|update| {
            update.set_at_location(42.36, -71.01, 9.0, &info);
            assert_eq!(
                *record(&LAST_SET_WHERE),
                Some((42.36, -71.01, 9.0)),
                "the ground altitude is the station elevation, not a vertical limit"
            );
            assert_eq!(*record(&LAST_SET_TEMPERATURE), Some(17.5));
            assert_eq!(
                *record(&LAST_SET_STRUCT_SIZE),
                Some(mem::size_of::<xplm_sys::XPLMWeatherInfo_t>() as c_int)
            );

            update.set_at_airport("KBOS", &info);
            assert_eq!(*record(&LAST_AIRPORT_ID), Some("KBOS".to_string()));
            assert_eq!(*record(&LAST_SET_TEMPERATURE), Some(17.5));

            let before_erase_location = ERASE_LOCATION_CALLS.load(Ordering::SeqCst);
            update.erase_at_location(1.0, 2.0);
            assert_eq!(
                ERASE_LOCATION_CALLS.load(Ordering::SeqCst) - before_erase_location,
                1
            );

            let before_erase_airport = ERASE_AIRPORT_CALLS.load(Ordering::SeqCst);
            update.erase_at_airport("KBOS");
            assert_eq!(
                ERASE_AIRPORT_CALLS.load(Ordering::SeqCst) - before_erase_airport,
                1
            );
            assert_eq!(*record(&LAST_AIRPORT_ID), Some("KBOS".to_string()));
        });
    }

    #[cfg(feature = "xplm420")]
    #[test]
    fn an_unusable_airport_id_reaches_the_simulator_nowhere() {
        let _guard = serialized();
        reset();

        let before_set = SET_AIRPORT_CALLS.load(Ordering::SeqCst);
        let before_erase = ERASE_AIRPORT_CALLS.load(Ordering::SeqCst);
        set_weather_at_airport("KB\0OS", &report_at(1.0));
        erase_weather_at_airport("KB\0OS");
        assert_eq!(SET_AIRPORT_CALLS.load(Ordering::SeqCst) - before_set, 0);
        assert_eq!(ERASE_AIRPORT_CALLS.load(Ordering::SeqCst) - before_erase, 0);
    }

    #[cfg(feature = "xplm420")]
    #[test]
    fn the_free_setters_work_without_a_batch() {
        let _guard = serialized();
        reset();

        let begin_before = BEGIN_CALLS.load(Ordering::SeqCst);
        let end_before = END_CALLS.load(Ordering::SeqCst);
        let before = SET_LOCATION_CALLS.load(Ordering::SeqCst);
        set_weather_at_location(1.0, 2.0, 3.0, &report_at(4.0));
        assert_eq!(SET_LOCATION_CALLS.load(Ordering::SeqCst) - before, 1);

        // No batch was opened, so nothing may be ended on the plugin's behalf.
        assert_eq!(BEGIN_CALLS.load(Ordering::SeqCst) - begin_before, 0);
        assert_eq!(END_CALLS.load(Ordering::SeqCst) - end_before, 0);
    }

    // ---- Constants -------------------------------------------------------

    #[cfg(feature = "xplm420")]
    #[test]
    fn the_sentinels_and_defaults_match_the_header() {
        assert_eq!(WIND_UNDEFINED_LAYER, -1.0);
        // The crate's own copy, used by the write path on every rung, is the SDK's.
        assert_eq!(WIND_UNDEFINED, WIND_UNDEFINED_LAYER);
        assert_eq!(
            WIND_UNDEFINED_LAYER,
            xplm_sys::XPLM_WIND_UNDEFINED_LAYER as f32
        );
        assert_eq!(DEFAULT_WXR_RADIUS_NM, 30.0);
        assert_eq!(DEFAULT_WXR_LIMIT_MSL_FT, 10_000.0);
        // The counts are the arrays' lengths, which is what the round-trip tests
        // index through.
        assert_eq!(NUM_WIND_LAYERS, 13);
        assert_eq!(NUM_CLOUD_LAYERS, 3);
        assert_eq!(NUM_TEMPERATURE_LAYERS, 13);
    }

    #[cfg(feature = "xplm440")]
    #[test]
    fn the_temperature_sentinel_matches_the_header() {
        assert_eq!(TEMP_UNDEFINED_LAYER, -274.0);
        // The crate's own copy, used on every rung, is the SDK's.
        assert_eq!(TEMP_UNDEFINED, TEMP_UNDEFINED_LAYER);
        assert_eq!(
            TEMP_UNDEFINED_LAYER,
            xplm_sys::XPLM_TEMP_UNDEFINED_LAYER as f32
        );
    }
}
