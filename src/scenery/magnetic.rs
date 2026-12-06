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

//! Magnetic variation (declination): the offset of magnetic north from true
//! north (the "Magnetic Variation" section of `XPLMScenery.h`).
//!
//! Implementation detail of [`crate::scenery`]; everything here is re-exported
//! from that module, so users write `xplm::scenery::magnetic_variation`.

/// X-Plane's simulated magnetic variation (declination), in degrees, at an
/// arbitrary position.
///
/// Use this for a point that is *not* the user's aircraft (a chart, a moving map,
/// an AI aircraft); the heading conversions below are the ones that match the
/// instruments, since they use the aircraft's own position.
///
/// The sign follows X-Plane's convention rather than necessarily the
/// aeronautical one, so cross-check against what the simulator's own compass
/// shows before presenting the value.
///
/// ```no_run
/// let declination = xplm::scenery::magnetic_variation(47.45, -122.31);
/// xplm::debugln!("[scenery] Declination here is {} degrees", declination);
/// ```
pub fn magnetic_variation(latitude_deg: f64, longitude_deg: f64) -> f32 {
    unsafe { xplm_sys::XPLMGetMagneticVariation(latitude_deg, longitude_deg) }
}

/// Convert a heading relative to true north into one relative to magnetic north
/// **at the user's current position**.
///
/// This is the pairing that matters: unlike [`magnetic_variation`] there are no
/// latitude/longitude arguments, because the simulator uses the aircraft's
/// position. Going to magnetic with one and back with the other would be wrong
/// anywhere the two differ.
pub fn deg_true_to_magnetic(heading_deg_true: f32) -> f32 {
    unsafe { xplm_sys::XPLMDegTrueToDegMagnetic(heading_deg_true) }
}

/// Convert a heading relative to magnetic north at the user's current position
/// back into a true heading. Inverse of [`deg_true_to_magnetic`].
pub fn deg_magnetic_to_true(heading_deg_magnetic: f32) -> f32 {
    unsafe { xplm_sys::XPLMDegMagneticToDegTrue(heading_deg_magnetic) }
}

#[cfg(test)]
#[allow(non_snake_case)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    // ---- FFI stubs -------------------------------------------------------
    // Process-wide statics, so the tests below serialize themselves; locks are
    // poison-tolerant because a panic inside an `extern "C"` function aborts the
    // whole test binary rather than failing one test. The stubs model a
    // constant 5 degree declination, which makes the round trip checkable.

    static STUB_LOCK: Mutex<()> = Mutex::new(());
    /// (latitude, longitude) received by the last `XPLMGetMagneticVariation`.
    static LAST_POSITION: Mutex<Option<(f64, f64)>> = Mutex::new(None);
    /// The heading each conversion last received.
    static LAST_TRUE_HEADING: Mutex<Option<f32>> = Mutex::new(None);
    static LAST_MAGNETIC_HEADING: Mutex<Option<f32>> = Mutex::new(None);

    const DECLINATION: f32 = 5.0;

    fn serialized() -> std::sync::MutexGuard<'static, ()> {
        STUB_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn record<T>(mutex: &'static Mutex<T>) -> std::sync::MutexGuard<'static, T> {
        mutex
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn reset() {
        *record(&LAST_POSITION) = None;
        *record(&LAST_TRUE_HEADING) = None;
        *record(&LAST_MAGNETIC_HEADING) = None;
    }

    #[no_mangle]
    pub unsafe extern "C" fn XPLMGetMagneticVariation(latitude: f64, longitude: f64) -> f32 {
        *record(&LAST_POSITION) = Some((latitude, longitude));
        // The simulator's value, reported for the position we were given.
        DECLINATION + (latitude as f32 / 1000.0) - (longitude.abs() as f32 / 1000.0)
    }

    #[no_mangle]
    pub unsafe extern "C" fn XPLMDegTrueToDegMagnetic(heading_degrees_true: f32) -> f32 {
        *record(&LAST_TRUE_HEADING) = Some(heading_degrees_true);
        heading_degrees_true - DECLINATION
    }

    #[no_mangle]
    pub unsafe extern "C" fn XPLMDegMagneticToDegTrue(heading_degrees_magnetic: f32) -> f32 {
        *record(&LAST_MAGNETIC_HEADING) = Some(heading_degrees_magnetic);
        heading_degrees_magnetic + DECLINATION
    }

    // ---- Tests ----------------------------------------------------------

    #[test]
    fn magnetic_variation_forwards_the_position() {
        let _guard = serialized();
        reset();

        let value = magnetic_variation(47.45, -122.31);
        assert_eq!(
            *record(&LAST_POSITION),
            Some((47.45, -122.31)),
            "the position must reach the SDK unchanged"
        );
        assert!(
            (value - DECLINATION).abs() > f32::EPSILON,
            "the result must be the simulator's value, not a constant"
        );
    }

    #[test]
    fn heading_conversions_forward_and_round_trip() {
        let _guard = serialized();
        reset();

        let magnetic = deg_true_to_magnetic(90.0);
        assert_eq!(*record(&LAST_TRUE_HEADING), Some(90.0));
        assert_eq!(magnetic, 90.0 - DECLINATION);

        let magnetic = deg_true_to_magnetic(10.0);
        assert_eq!(*record(&LAST_MAGNETIC_HEADING), None);
        let back = deg_magnetic_to_true(magnetic);
        assert_eq!(*record(&LAST_MAGNETIC_HEADING), Some(5.0));
        assert_eq!(back, 10.0, "the pair must invert each other");
    }
}
