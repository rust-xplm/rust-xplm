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

//! Flight initialization and user-aircraft placement (wraps `XPLMPlanes.h`).
//!
//! The core of this module is the X-Plane 4.3.0 flight initialization API:
//! [`init_flight`](crate::flight::init_flight) ends the user's current
//! flight and starts a new one from a JSON configuration, and
//! [`update_flight`](crate::flight::update_flight) modifies parameters of
//! the ongoing flight. Both take the configuration in the format specified
//! by the [X-Plane Flight Initialization API article][spec] and return a
//! typed [`InitError`](crate::flight::InitError) on failure; detailed
//! human-readable diagnostics are sent to the crate's error callback (see
//! [`crate::error`]), never through the return value.
//!
//! [spec]: https://developer.x-plane.com/article/flight-initialization-api/
//!
//! With the optional `flight_config` Cargo feature (and `xplm430`), the
//! `config` submodule additionally provides a typed, `serde`-serialized
//! builder for those JSON configurations.
//!
//! # Call site restrictions
//!
//! The X-Plane SDK forbids initializing a flight from most plugin contexts.
//! Every flight-placing function in this module
//! ([`init_flight`](crate::flight::init_flight) /
//! [`update_flight`](crate::flight::update_flight) - directly or via the
//! `config` helpers - as well as the legacy
//! [`set_users_aircraft`](crate::flight::set_users_aircraft),
//! [`place_user_at_airport`](crate::flight::place_user_at_airport) and
//! [`place_user_at_location`](crate::flight::place_user_at_location)) may
//! only be called from:
//!
//! * command handlers,
//! * menu handlers,
//! * UI handlers (keyboard/mouse from windows/widgets),
//! * the **pre**-flightmodel processing callback.
//!
//! Never call them from the post-flightmodel processing callback, dataref
//! get/set handlers, or any drawing callback. Violating this can produce
//! undefined behavior inside the simulator, which is why these functions are
//! `unsafe`.

use std::ffi::CString;
use std::os::raw::{c_double, c_float};
// Only the 4.3.0 flight-initialization results arrive as `c_int`.
#[cfg(feature = "xplm430")]
use std::os::raw::c_int;

use xplm_sys;

/// Result of a flight initialization or update.
///
/// On failure, the SDK additionally reports a human-readable explanation to
/// the plugin error callback (see [`crate::error::set_error_handler`]); that
/// text is for debugging only and must not be parsed - use only this code for
/// control flow.
#[cfg(feature = "xplm430")]
#[derive(thiserror::Error, Debug, Clone, Copy, PartialEq, Eq)]
pub enum InitError {
    /// The provided JSON was invalid or contained arguments the simulator
    /// rejects (missing required field, unknown parameter, an interior NUL
    /// byte in the string, etc.). This indicates a bug in the calling code;
    /// check your plugin's error callback for the specific problem.
    #[error("invalid flight configuration (see the plugin error callback for details)")]
    Invalid,
    /// The requested aircraft could not be found on disk or loaded.
    #[error("the requested aircraft could not be found")]
    MissingAircraft,
    /// The requested aircraft livery could not be found.
    #[error("the requested livery could not be found")]
    MissingLivery,
    /// The requested airport was not found in X-Plane's airport database.
    #[error("the requested airport was not found")]
    MissingAirport,
    /// The requested ramp start was not found at the specified airport (e.g.
    /// it exists only in custom scenery that is not loaded).
    #[error("the requested ramp start was not found at the airport")]
    MissingRamp,
    /// The requested runway was not found at the specified airport.
    #[error("the requested runway was not found at the airport")]
    MissingRunway,
}

#[cfg(feature = "xplm430")]
fn result_to_res(code: xplm_sys::XPLMInitResult) -> Result<(), InitError> {
    if code == xplm_sys::xplm_Init_Success as c_int {
        Ok(())
    } else if code == xplm_sys::xplm_Init_Invalid as c_int {
        Err(InitError::Invalid)
    } else if code == xplm_sys::xplm_Init_MissingAircraft as c_int {
        Err(InitError::MissingAircraft)
    } else if code == xplm_sys::xplm_Init_MissingLivery as c_int {
        Err(InitError::MissingLivery)
    } else if code == xplm_sys::xplm_Init_MissingAirport as c_int {
        Err(InitError::MissingAirport)
    } else if code == xplm_sys::xplm_Init_MissingRamp as c_int {
        Err(InitError::MissingRamp)
    } else if code == xplm_sys::xplm_Init_MissingRunway as c_int {
        Err(InitError::MissingRunway)
    } else {
        crate::debugln!(
            "[xplm::flight] Unknown XPLMInitResult code {}; treating as Invalid",
            code
        );
        Err(InitError::Invalid)
    }
}

/// Convert a configuration string for the SDK, mapping interior NUL bytes to
/// `InitError::Invalid` (a JSON string containing NUL is invalid anyway).
#[cfg(feature = "xplm430")]
fn config_to_cstring<S: AsRef<str>>(config_json: S) -> Result<CString, InitError> {
    CString::new(config_json.as_ref()).map_err(|_| InitError::Invalid)
}

/// Initialize a new flight, ending the user's current flight.
///
/// `config_json` uses the JSON format documented in the
/// [X-Plane Flight Initialization API article][spec]; a typed builder is
/// available under the `flight_config` feature in the `config` submodule.
///
/// [spec]: https://developer.x-plane.com/article/flight-initialization-api/
///
/// # Safety
///
/// X-Plane requires this to be called only in response to:
///
/// * command handlers,
/// * menu handlers,
/// * UI handlers (keyboard/mouse),
/// * the **pre**-flightmodel processing callback.
///
/// It must not be called from the post-flightmodel processing callback,
/// dataref get/set handlers, or any drawing callback, and it must be called
/// on the main thread. Calling it from any other context can result in
/// undefined behavior inside the simulator; the crate cannot check this
/// programmatically.
///
/// Returns [`InitError::Invalid`] if `config_json` contains an interior NUL
/// byte.
#[cfg(feature = "xplm430")]
pub unsafe fn init_flight<S: AsRef<str>>(config_json: S) -> Result<(), InitError> {
    let config = config_to_cstring(config_json)?;
    let code = unsafe { xplm_sys::XPLMInitFlight(config.as_ptr()) };
    result_to_res(code)
}

/// Update the user's ongoing flight, modifying some flight parameters.
///
/// `config_json` uses the same JSON format as [`init_flight`] (see the
/// [spec][spec]); all keys are optional in an update, and omitted keys leave
/// the corresponding parameters unchanged. The start location and aircraft
/// cannot be changed by an update - those require [`init_flight`].
///
/// [spec]: https://developer.x-plane.com/article/flight-initialization-api/
///
/// # Safety
///
/// Identical to [`init_flight`]: command handlers, menu handlers, UI
/// handlers, or the pre-flightmodel processing callback only, on the main
/// thread. Calling it from any other context can result in undefined
/// behavior inside the simulator.
#[cfg(feature = "xplm430")]
pub unsafe fn update_flight<S: AsRef<str>>(config_json: S) -> Result<(), InitError> {
    let config = config_to_cstring(config_json)?;
    let code = unsafe { xplm_sys::XPLMUpdateFlight(config.as_ptr()) };
    result_to_res(code)
}

/// Change the user's aircraft.
///
/// Note that this reinitializes the user to be on the nearest airport's first
/// runway; prefer [`init_flight`] (xplm430) for full control over
/// initialization.
///
/// **Warning:** unlike most of this crate, this takes a **full** filesystem
/// path (including the `.acf` extension), not a path relative to the X-Plane
/// folder (contrast [`crate::scenery`], whose object paths are relative).
/// Prefix relative paths with your X-Plane installation folder yourself.
///
/// # Safety
///
/// This initializes a flight, so the same call-site restrictions as for
/// [`init_flight`] apply: command handlers, menu handlers, UI handlers, or
/// the **pre**-flightmodel processing callback only, on the main thread.
/// Calling it from any other context (notably the post-flightmodel processing
/// callback, dataref get/set handlers, or any drawing callback) can result in
/// undefined behavior inside the simulator; the crate cannot check this
/// programmatically.
pub unsafe fn set_users_aircraft(acf_path: &str) {
    let path = match CString::new(acf_path) {
        Ok(path) => path,
        Err(_) => {
            crate::debugln!("[xplm::flight] set_users_aircraft: invalid path (interior NUL)");
            return;
        }
    };
    unsafe { xplm_sys::XPLMSetUsersAircraft(path.as_ptr()) };
}

/// Place the user at an airport, specified by its X-Plane airport ID (e.g.
/// `KBOS`).
///
/// Prefer [`init_flight`] (xplm430) for full control over initialization.
///
/// # Safety
///
/// This initializes a flight, so the same call-site restrictions as for
/// [`init_flight`] apply: command handlers, menu handlers, UI handlers, or
/// the **pre**-flightmodel processing callback only, on the main thread.
/// Calling it from any other context (notably the post-flightmodel processing
/// callback, dataref get/set handlers, or any drawing callback) can result in
/// undefined behavior inside the simulator; the crate cannot check this
/// programmatically.
pub unsafe fn place_user_at_airport(airport_id: &str) {
    let id = match CString::new(airport_id) {
        Ok(id) => id,
        Err(_) => {
            crate::debugln!("[xplm::flight] place_user_at_airport: invalid ID (interior NUL)");
            return;
        }
    };
    unsafe { xplm_sys::XPLMPlaceUserAtAirport(id.as_ptr()) };
}

/// Place the user at a specific location after performing any necessary
/// scenery loads.
///
/// As with in-air starts from the X-Plane UI, the aircraft always starts with
/// its engines running, regardless of the `sim/operation/prefs/startup_running`
/// preference. Prefer [`init_flight`] (xplm430) for full control.
///
/// # Safety
///
/// This initializes a flight, so the same call-site restrictions as for
/// [`init_flight`] apply: command handlers, menu handlers, UI handlers, or
/// the **pre**-flightmodel processing callback only, on the main thread.
/// Calling it from any other context (notably the post-flightmodel processing
/// callback, dataref get/set handlers, or any drawing callback) can result in
/// undefined behavior inside the simulator; the crate cannot check this
/// programmatically.
pub unsafe fn place_user_at_location(
    latitude_degrees: f64,
    longitude_degrees: f64,
    elevation_meters_msl: f32,
    heading_degrees_true: f32,
    speed_meters_per_second: f32,
) {
    unsafe {
        xplm_sys::XPLMPlaceUserAtLocation(
            latitude_degrees as c_double,
            longitude_degrees as c_double,
            elevation_meters_msl as c_float,
            heading_degrees_true as c_float,
            speed_meters_per_second as c_float,
        );
    }
}

#[cfg(feature = "flight_config")]
pub mod config;

#[cfg(all(test, feature = "xplm430"))]
mod tests {
    use super::*;
    use std::ffi::CStr;
    use std::os::raw::c_char;
    use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};
    use std::sync::Mutex;

    // ---- FFI stubs -------------------------------------------------------

    static INIT_CALLS: AtomicUsize = AtomicUsize::new(0);
    static UPDATE_CALLS: AtomicUsize = AtomicUsize::new(0);
    static INIT_RESULT: AtomicI32 = AtomicI32::new(0);
    static UPDATE_RESULT: AtomicI32 = AtomicI32::new(0);
    static LAST_INIT_JSON: Mutex<Option<String>> = Mutex::new(None);
    static LAST_UPDATE_JSON: Mutex<Option<String>> = Mutex::new(None);
    static SET_AIRCRAFT_CALLS: AtomicUsize = AtomicUsize::new(0);
    static PLACE_AIRPORT_CALLS: AtomicUsize = AtomicUsize::new(0);
    static PLACE_LOCATION_CALLS: AtomicUsize = AtomicUsize::new(0);

    fn record_string(slot: &Mutex<Option<String>>, ptr: *const c_char) {
        *slot.lock().unwrap() = Some(
            unsafe { CStr::from_ptr(ptr) }
                .to_string_lossy()
                .into_owned(),
        );
    }

    #[no_mangle]
    pub unsafe extern "C" fn XPLMInitFlight(
        in_json_data: *const c_char,
    ) -> xplm_sys::XPLMInitResult {
        INIT_CALLS.fetch_add(1, Ordering::SeqCst);
        record_string(&LAST_INIT_JSON, in_json_data);
        INIT_RESULT.load(Ordering::SeqCst)
    }

    #[no_mangle]
    pub unsafe extern "C" fn XPLMUpdateFlight(
        in_json_data: *const c_char,
    ) -> xplm_sys::XPLMInitResult {
        UPDATE_CALLS.fetch_add(1, Ordering::SeqCst);
        record_string(&LAST_UPDATE_JSON, in_json_data);
        UPDATE_RESULT.load(Ordering::SeqCst)
    }

    #[no_mangle]
    pub unsafe extern "C" fn XPLMSetUsersAircraft(_in_aircraft_path: *const c_char) {
        SET_AIRCRAFT_CALLS.fetch_add(1, Ordering::SeqCst);
    }

    #[no_mangle]
    pub unsafe extern "C" fn XPLMPlaceUserAtAirport(_in_airport_code: *const c_char) {
        PLACE_AIRPORT_CALLS.fetch_add(1, Ordering::SeqCst);
    }

    #[no_mangle]
    pub unsafe extern "C" fn XPLMPlaceUserAtLocation(
        _latitude_degrees: c_double,
        _longitude_degrees: c_double,
        _elevation_meters_msl: c_float,
        _heading_degrees_true: c_float,
        _speed_meters_per_second: c_float,
    ) {
        PLACE_LOCATION_CALLS.fetch_add(1, Ordering::SeqCst);
    }

    // ---- Tests -----------------------------------------------------------

    #[test]
    fn result_mapping_covers_all_sdk_codes() {
        assert_eq!(result_to_res(xplm_sys::xplm_Init_Success as c_int), Ok(()));
        assert_eq!(
            result_to_res(xplm_sys::xplm_Init_Invalid as c_int),
            Err(InitError::Invalid)
        );
        assert_eq!(
            result_to_res(xplm_sys::xplm_Init_MissingAircraft as c_int),
            Err(InitError::MissingAircraft)
        );
        assert_eq!(
            result_to_res(xplm_sys::xplm_Init_MissingLivery as c_int),
            Err(InitError::MissingLivery)
        );
        assert_eq!(
            result_to_res(xplm_sys::xplm_Init_MissingAirport as c_int),
            Err(InitError::MissingAirport)
        );
        assert_eq!(
            result_to_res(xplm_sys::xplm_Init_MissingRamp as c_int),
            Err(InitError::MissingRamp)
        );
        assert_eq!(
            result_to_res(xplm_sys::xplm_Init_MissingRunway as c_int),
            Err(InitError::MissingRunway)
        );
        // Unknown codes degrade to Invalid.
        assert_eq!(result_to_res(99), Err(InitError::Invalid));
    }

    #[test]
    fn init_flight_forwards_json_and_maps_result() {
        // NOTE: single test on purpose; the FFI stub statics are process-wide.
        let json = r#"{"ramp_start":{"airport_id":"KPDX","ramp":"A1"}}"#;
        INIT_RESULT.store(0, Ordering::SeqCst);
        let before = INIT_CALLS.load(Ordering::SeqCst);
        assert_eq!(unsafe { init_flight(json) }, Ok(()));
        assert_eq!(INIT_CALLS.load(Ordering::SeqCst), before + 1);
        assert_eq!(*LAST_INIT_JSON.lock().unwrap(), Some(json.to_string()));

        INIT_RESULT.store(xplm_sys::xplm_Init_MissingRamp as c_int, Ordering::SeqCst);
        assert_eq!(unsafe { init_flight(json) }, Err(InitError::MissingRamp));

        // Interior NUL: refused as Invalid without ever calling the SDK.
        let before = INIT_CALLS.load(Ordering::SeqCst);
        assert_eq!(unsafe { init_flight("bad\0json") }, Err(InitError::Invalid));
        assert_eq!(INIT_CALLS.load(Ordering::SeqCst), before);
    }

    #[test]
    fn update_flight_forwards_json_and_maps_result() {
        let json = r#"{"engine_status":{"all_engines":{"running":true}}}"#;
        UPDATE_RESULT.store(0, Ordering::SeqCst);
        let before = UPDATE_CALLS.load(Ordering::SeqCst);
        assert_eq!(unsafe { update_flight(json) }, Ok(()));
        assert_eq!(UPDATE_CALLS.load(Ordering::SeqCst), before + 1);
        assert_eq!(*LAST_UPDATE_JSON.lock().unwrap(), Some(json.to_string()));

        UPDATE_RESULT.store(xplm_sys::xplm_Init_Invalid as c_int, Ordering::SeqCst);
        assert_eq!(unsafe { update_flight(json) }, Err(InitError::Invalid));
    }

    #[test]
    fn legacy_conveniences_forward_strings() {
        let before = SET_AIRCRAFT_CALLS.load(Ordering::SeqCst);
        unsafe { set_users_aircraft("Aircraft/foo.acf") };
        assert_eq!(SET_AIRCRAFT_CALLS.load(Ordering::SeqCst), before + 1);
        unsafe { set_users_aircraft("bad\0path") }; // skipped, no call
        assert_eq!(SET_AIRCRAFT_CALLS.load(Ordering::SeqCst), before + 1);

        let before = PLACE_AIRPORT_CALLS.load(Ordering::SeqCst);
        unsafe { place_user_at_airport("KBOS") };
        unsafe { place_user_at_airport("bad\0id") };
        assert_eq!(PLACE_AIRPORT_CALLS.load(Ordering::SeqCst), before + 1);

        let before = PLACE_LOCATION_CALLS.load(Ordering::SeqCst);
        unsafe { place_user_at_location(42.2, -72.1, 100.0, 310.0, 80.0) };
        assert_eq!(PLACE_LOCATION_CALLS.load(Ordering::SeqCst), before + 1);
    }
}
