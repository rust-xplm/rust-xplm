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

//! Terrain Y-testing: locating the physical scenery mesh under a point
//! (the "Terrain Y-Testing" section of `XPLMScenery.h`).
//!
//! Implementation detail of [`crate::scenery`]; everything here is re-exported
//! from that module, so users write `xplm::scenery::Probe`.

use std::mem;
use std::os::raw::c_int;

use crate::geometry::Vector3;
use crate::internal::SameThread;

/// The algorithm a [`Probe`] uses to find terrain.
///
/// X-Plane defines one algorithm today, but the SDK reserves this as a type
/// ("future APIs will expose more flexible or powerful or useful probes"), so it
/// is an enum rather than a boolean.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum ProbeType {
    /// The Y probe reports the tallest physical scenery along the Y axis
    /// through the queried point.
    Y = xplm_sys::xplm_ProbeY as _,
}

impl ProbeType {
    fn as_xplm(self) -> xplm_sys::XPLMProbeType {
        self as xplm_sys::XPLMProbeType
    }
}

/// A terrain probe: selects a probing algorithm and caches query results.
///
/// Probing is expensive, so the SDK's performance guidance is worth following:
/// reuse one probe for nearby points instead of allocating a probe per point,
/// keep the number of live probes in the "hundreds" at most, and cache results
/// instead of probing every frame where that is possible.
///
/// Probing only covers the loaded scenery area (roughly 300x300 km around the
/// aircraft). Outside it, the SDK reports the height of a 0 MSL sphere rather
/// than terrain, so treat implausibly flat results as suspect instead of
/// trusting the hit.
///
/// ```no_run
/// use xplm::geometry::Vector3;
/// use xplm::scenery::{Probe, ProbeType};
///
/// let probe = Probe::new(ProbeType::Y);
/// if let Some(probe) = probe.as_ref() {
///     if let Ok(hit) = probe.probe(Vector3::new(0.0, 200.0, -50.0)) {
///         xplm::debugln!(
///             "[scenery] Ground at y={}, {}",
///             hit.location.y,
///             if hit.on_water { "water" } else { "land" }
///         );
///     }
/// }
/// ```
///
/// Not `Send` or `Sync`: it stores a raw SDK handle and all scenery operations
/// are main-thread only.
#[derive(Debug)]
pub struct Probe {
    /// Never null: [`Probe::new`] rejects a null handle.
    handle: xplm_sys::XPLMProbeRef,
    kind: ProbeType,
    // Debug-build guard: this handle's release must run on the thread that
    // created it. See `internal::SameThread`.
    created_on: SameThread,
}

impl Probe {
    /// Create a probe of the given type, or `None` if the simulator could not
    /// provide one.
    pub fn new(kind: ProbeType) -> Option<Self> {
        let handle = unsafe { xplm_sys::XPLMCreateProbe(kind.as_xplm()) };
        if handle.is_null() {
            return None;
        }
        Some(Probe {
            handle,
            kind,
            created_on: SameThread::capture(),
        })
    }

    /// The algorithm this probe uses.
    pub fn kind(&self) -> ProbeType {
        self.kind
    }

    /// Probe the terrain at `point`, in local (OpenGL/tangent-plane)
    /// coordinates.
    ///
    /// Returns the terrain position, slope and velocity on a hit;
    /// [`ProbeError::Missed`] when the call succeeds but there is no terrain
    /// under the point; [`ProbeError::Invalid`] when the simulator rejects the
    /// call, which indicates a programming error rather than a scenery
    /// condition.
    pub fn probe(&self, point: Vector3<f32>) -> Result<ProbeHit, ProbeError> {
        // Built here rather than taken from the caller so `structSize` can never
        // be wrong, per this crate's treatment of versioned SDK structs.
        let mut info = xplm_sys::XPLMProbeInfo_t {
            structSize: mem::size_of::<xplm_sys::XPLMProbeInfo_t>() as c_int,
            locationX: 0.0,
            locationY: 0.0,
            locationZ: 0.0,
            normalX: 0.0,
            normalY: 0.0,
            normalZ: 0.0,
            velocityX: 0.0,
            velocityY: 0.0,
            velocityZ: 0.0,
            is_wet: 0,
        };
        let result = unsafe {
            xplm_sys::XPLMProbeTerrainXYZ(self.handle, point.x, point.y, point.z, &mut info)
        };

        if result == xplm_sys::xplm_ProbeHitTerrain as c_int {
            Ok(ProbeHit {
                location: Vector3::new(info.locationX, info.locationY, info.locationZ),
                normal: Vector3::new(info.normalX, info.normalY, info.normalZ),
                velocity: Vector3::new(info.velocityX, info.velocityY, info.velocityZ),
                on_water: info.is_wet != 0,
            })
        } else if result == xplm_sys::xplm_ProbeMissed as c_int {
            Err(ProbeError::Missed)
        } else if result == xplm_sys::xplm_ProbeError as c_int {
            Err(ProbeError::Invalid)
        } else {
            crate::debugln!(
                "[xplm::scenery] Unknown XPLMProbeResult code {}; treating as Invalid",
                result
            );
            Err(ProbeError::Invalid)
        }
    }
}

impl Drop for Probe {
    fn drop(&mut self) {
        self.created_on
            .assert_same("scenery::terrain::Probe (XPLMDestroyProbe)");
        unsafe { xplm_sys::XPLMDestroyProbe(self.handle) };
    }
}

/// What a successful [`Probe::probe`] reports about the terrain.
#[derive(Debug, Copy, Clone, Default, PartialEq)]
pub struct ProbeHit {
    /// The point on the terrain we hit, in local coordinates.
    pub location: Vector3<f32>,
    /// The normal of the surface we hit, i.e. the terrain slope.
    pub normal: Vector3<f32>,
    /// How fast that terrain is moving, in meters per second. Non-zero for
    /// moving scenery: probing a carrier deck reports the velocity of the point
    /// under the probe.
    pub velocity: Vector3<f32>,
    /// The surface hit is water rather than land.
    pub on_water: bool,
}

/// Why a [`Probe::probe`] call did not report terrain.
#[derive(thiserror::Error, Debug, Copy, Clone, PartialEq, Eq)]
pub enum ProbeError {
    /// The call succeeded, but there is no terrain under the point - perhaps it
    /// is off the side of the planet.
    #[error("no terrain at the probed point")]
    Missed,

    /// The simulator rejected the call. With one probe type and one query call
    /// there is nothing a caller can legitimately mismatch, so this means the
    /// probe handle is invalid - a bug in the caller, not a scenery condition.
    #[error("invalid terrain probe handle")]
    Invalid,
}

#[cfg(test)]
#[allow(non_snake_case)]
mod tests {
    use super::*;
    use std::os::raw::c_void;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Mutex, MutexGuard};

    // ---- FFI stubs -------------------------------------------------------
    // Definitions for the XPLM symbols referenced by this module, so the test
    // binary links; behavior is scripted via the statics below. These statics
    // are process-wide and cargo runs tests in parallel, so every
    // stub-touching test holds `serialized()`, and locks are poison-tolerant: a
    // panic inside an `extern "C"` function aborts the whole test binary
    // instead of failing one test. No assertions live inside the stubs either,
    // for the same reason - they record instead.

    static STUB_LOCK: Mutex<()> = Mutex::new(());
    static CREATE_CALLS: AtomicUsize = AtomicUsize::new(0);
    static DESTROY_CALLS: AtomicUsize = AtomicUsize::new(0);
    static PROBE_CALLS: AtomicUsize = AtomicUsize::new(0);
    static FAIL_NEXT_CREATE: AtomicBool = AtomicBool::new(false);
    static SAW_OUT_PARAM: AtomicBool = AtomicBool::new(false);
    static LAST_CREATE_TYPE: Mutex<Option<xplm_sys::XPLMProbeType>> = Mutex::new(None);
    /// Addresses passed to `XPLMDestroyProbe`, in call order.
    static DESTROYED: Mutex<Vec<usize>> = Mutex::new(Vec::new());
    /// (x, y, z, structSize) received by the last probe call.
    static LAST_PROBE_ARGS: Mutex<Option<(f32, f32, f32, c_int)>> = Mutex::new(None);
    /// The result code and out-parameters the next probe call reports.
    static REPLY: Mutex<Reply> = Mutex::new(Reply::new());

    /// What the probe stub answers with.
    struct Reply {
        result: xplm_sys::XPLMProbeResult,
        location: [f32; 3],
        normal: [f32; 3],
        velocity: [f32; 3],
        is_wet: c_int,
    }

    impl Reply {
        const fn new() -> Self {
            Reply {
                result: xplm_sys::xplm_ProbeHitTerrain as c_int,
                location: [0.0, 0.0, 0.0],
                normal: [0.0, 0.0, 0.0],
                velocity: [0.0, 0.0, 0.0],
                is_wet: 0,
            }
        }
    }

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

    /// Snapshot of the stub call counters, so assertions stay true no matter
    /// which test ran before.
    fn counters() -> (usize, usize, usize) {
        (
            CREATE_CALLS.load(Ordering::SeqCst),
            DESTROY_CALLS.load(Ordering::SeqCst),
            PROBE_CALLS.load(Ordering::SeqCst),
        )
    }

    /// Distinct, leaked one-byte allocations used as fake probe handles; never
    /// dereferenced.
    fn fake_handle() -> xplm_sys::XPLMProbeRef {
        let leaked: *mut u8 = Box::leak(Box::new(0u8));
        leaked.cast::<c_void>()
    }

    /// Clears recorded state (the call counters keep accumulating, which is why
    /// tests compare against [`counters`] snapshots).
    fn reset() {
        *record(&LAST_CREATE_TYPE) = None;
        record(&DESTROYED).clear();
        *record(&LAST_PROBE_ARGS) = None;
        *record(&REPLY) = Reply::new();
        FAIL_NEXT_CREATE.store(false, Ordering::SeqCst);
        SAW_OUT_PARAM.store(false, Ordering::SeqCst);
    }

    fn script_reply(reply: Reply) {
        *record(&REPLY) = reply;
    }

    #[no_mangle]
    pub unsafe extern "C" fn XPLMCreateProbe(
        in_probe_type: xplm_sys::XPLMProbeType,
    ) -> xplm_sys::XPLMProbeRef {
        CREATE_CALLS.fetch_add(1, Ordering::SeqCst);
        *record(&LAST_CREATE_TYPE) = Some(in_probe_type);
        if FAIL_NEXT_CREATE.swap(false, Ordering::SeqCst) {
            return std::ptr::null_mut();
        }
        fake_handle()
    }

    #[no_mangle]
    pub unsafe extern "C" fn XPLMDestroyProbe(in_probe: xplm_sys::XPLMProbeRef) {
        DESTROY_CALLS.fetch_add(1, Ordering::SeqCst);
        record(&DESTROYED).push(in_probe as usize);
    }

    #[no_mangle]
    pub unsafe extern "C" fn XPLMProbeTerrainXYZ(
        _in_probe: xplm_sys::XPLMProbeRef,
        in_x: f32,
        in_y: f32,
        in_z: f32,
        out_info: *mut xplm_sys::XPLMProbeInfo_t,
    ) -> xplm_sys::XPLMProbeResult {
        PROBE_CALLS.fetch_add(1, Ordering::SeqCst);
        SAW_OUT_PARAM.store(!out_info.is_null(), Ordering::SeqCst);
        if out_info.is_null() {
            return xplm_sys::xplm_ProbeError as c_int;
        }
        let info = unsafe { &mut *out_info };
        *record(&LAST_PROBE_ARGS) = Some((in_x, in_y, in_z, info.structSize));

        let reply = record(&REPLY);
        if reply.result == xplm_sys::xplm_ProbeHitTerrain as c_int {
            info.locationX = reply.location[0];
            info.locationY = reply.location[1];
            info.locationZ = reply.location[2];
            info.normalX = reply.normal[0];
            info.normalY = reply.normal[1];
            info.normalZ = reply.normal[2];
            info.velocityX = reply.velocity[0];
            info.velocityY = reply.velocity[1];
            info.velocityZ = reply.velocity[2];
            info.is_wet = reply.is_wet;
        }
        reply.result
    }

    // ---- Tests ----------------------------------------------------------

    #[test]
    fn probe_type_is_forwarded_and_null_create_yields_none() {
        let _guard = serialized();
        reset();
        let (creates, destroys, _) = counters();

        let probe = Probe::new(ProbeType::Y).expect("stub create should succeed");
        assert_eq!(CREATE_CALLS.load(Ordering::SeqCst), creates + 1);
        assert_eq!(
            *record(&LAST_CREATE_TYPE),
            Some(xplm_sys::xplm_ProbeY as c_int),
            "ProbeType::Y must carry the SDK discriminant"
        );
        assert_eq!(probe.kind(), ProbeType::Y);
        assert_eq!(DESTROY_CALLS.load(Ordering::SeqCst), destroys);
        drop(probe);
        assert_eq!(DESTROY_CALLS.load(Ordering::SeqCst), destroys + 1);

        FAIL_NEXT_CREATE.store(true, Ordering::SeqCst);
        assert!(Probe::new(ProbeType::Y).is_none());
        assert_eq!(CREATE_CALLS.load(Ordering::SeqCst), creates + 2);
        // A null probe owns nothing, so nothing may be destroyed for it.
        assert_eq!(DESTROY_CALLS.load(Ordering::SeqCst), destroys + 1);
    }

    #[test]
    fn destroy_pairs_each_probe_exactly_once() {
        let _guard = serialized();
        reset();
        let (creates, destroys, _) = counters();

        let first = Probe::new(ProbeType::Y).unwrap();
        let handle = first.handle as usize;
        let second = Probe::new(ProbeType::Y).unwrap();
        assert_eq!(CREATE_CALLS.load(Ordering::SeqCst), creates + 2);
        assert_eq!(DESTROY_CALLS.load(Ordering::SeqCst), destroys);

        drop(first);
        assert_eq!(DESTROY_CALLS.load(Ordering::SeqCst), destroys + 1);
        assert_eq!(*record(&DESTROYED), vec![handle]);

        drop(second);
        assert_eq!(DESTROY_CALLS.load(Ordering::SeqCst), destroys + 2);
        assert_eq!(record(&DESTROYED).len(), 2);
    }

    #[test]
    fn probe_forwards_the_point_and_sets_struct_size() {
        let _guard = serialized();
        reset();
        let (_, _, probes) = counters();

        let probe = Probe::new(ProbeType::Y).unwrap();
        probe.probe(Vector3::new(1.5, -2.5, 3.5)).unwrap();
        assert_eq!(PROBE_CALLS.load(Ordering::SeqCst), probes + 1);
        assert!(
            SAW_OUT_PARAM.load(Ordering::SeqCst),
            "the wrapper must pass a real out-parameter"
        );
        let (x, y, z, struct_size) = record(&LAST_PROBE_ARGS).expect("stub saw the call");
        assert_eq!((x, y, z), (1.5, -2.5, 3.5));
        assert_eq!(
            struct_size,
            mem::size_of::<xplm_sys::XPLMProbeInfo_t>() as c_int,
            "the SDK requires structSize to be set before the call"
        );
    }

    #[test]
    fn probe_hit_reports_every_field() {
        let _guard = serialized();
        reset();
        script_reply(Reply {
            location: [1.0, 2.0, 3.0],
            normal: [0.0, 1.0, 0.0],
            velocity: [4.0, 5.0, 6.0],
            is_wet: 1,
            ..Reply::new()
        });

        let probe = Probe::new(ProbeType::Y).unwrap();
        let hit = probe.probe(Vector3::default()).unwrap();
        assert_eq!(
            hit,
            ProbeHit {
                location: Vector3::new(1.0, 2.0, 3.0),
                normal: Vector3::new(0.0, 1.0, 0.0),
                velocity: Vector3::new(4.0, 5.0, 6.0),
                on_water: true,
            }
        );

        // `is_wet` is a C int, so zero means land, and untouched reply fields
        // must arrive as zeros rather than as uninitialized leftovers.
        script_reply(Reply::new());
        let dry = probe.probe(Vector3::default()).unwrap();
        assert!(!dry.on_water);
        assert_eq!(dry, ProbeHit::default());
    }

    #[test]
    fn missed_and_invalid_results_map_to_errors() {
        let _guard = serialized();
        reset();
        let (_, _, probes) = counters();
        let probe = Probe::new(ProbeType::Y).unwrap();

        script_reply(Reply {
            result: xplm_sys::xplm_ProbeMissed as c_int,
            ..Reply::new()
        });
        assert_eq!(
            probe.probe(Vector3::default()),
            Err(ProbeError::Missed),
            "a miss is a scenery condition, not API misuse"
        );

        script_reply(Reply {
            result: xplm_sys::xplm_ProbeError as c_int,
            ..Reply::new()
        });
        assert_eq!(probe.probe(Vector3::default()), Err(ProbeError::Invalid));

        // An unknown code must not be mistaken for a hit.
        script_reply(Reply {
            result: 99,
            ..Reply::new()
        });
        assert_eq!(probe.probe(Vector3::default()), Err(ProbeError::Invalid));

        assert_eq!(PROBE_CALLS.load(Ordering::SeqCst), probes + 3);
    }
}
