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

//! Scenery object loading, terrain probing and magnetic variation (wraps
//! `XPLMScenery.h`).
//!
//! # Objects
//!
//! X-Plane reference-counts `.obj` files: every successful load must be
//! balanced by a release, and any number of plugins and scenery packages can
//! share one object. [`Object`](crate::scenery::Object) makes that pairing
//! automatic - it owns exactly one reference and releases it on drop - so a
//! plugin cannot leak an art asset for the rest of the session or release one
//! that something else is still using.
//!
//! * [`Object::load`](crate::scenery::Object::load) loads synchronously
//!   (blocking the calling thread);
//!   [`Object::load_async`](crate::scenery::Object::load_async) loads in the
//!   background and delivers the result to a callback when the simulator is
//!   done.
//! * [`lookup_objects`](crate::scenery::lookup_objects) expands a
//!   scenery-library virtual path into the list of loadable paths that the
//!   simulator's library offers at a position.
//! * [`DrawInfo`](crate::scenery::DrawInfo) (and `DrawInfoDouble` with `xplm420`)
//!   is the pose - `position` plus `orientation`, in the crate's shared geometry
//!   types - that anything placing an object takes.
//!
//! # Terrain probing
//!
//! [`Probe`](crate::scenery::Probe) finds the physical scenery mesh under a
//! point: the terrain height, the surface slope, and how fast that ground is
//! moving (a probe on a carrier deck reports the deck's velocity). A hit is
//! reported as a [`ProbeHit`](crate::scenery::ProbeHit).
//!
//! # Magnetic variation
//!
//! [`magnetic_variation`](crate::scenery::magnetic_variation) gives the
//! declination at an arbitrary position;
//! [`deg_true_to_magnetic`](crate::scenery::deg_true_to_magnetic) and
//! [`deg_magnetic_to_true`](crate::scenery::deg_magnetic_to_true)
//! convert headings at the user's current position, so they match the
//! simulator's own instruments.
//!
//! Note that loading an object does not draw it: to place a loaded object, use
//! [`crate::instance`], which registers it with the simulator and after
//! which you only move it. The SDK's deprecated draw-objects entry point is
//! intentionally not wrapped.
//!
//! # Paths
//!
//! Object paths are **relative to the X-Plane (X-System) root folder**, not
//! absolute filesystem paths (unlike [`crate::flight::set_users_aircraft`]).
//! Use forward slashes: the crate enables `XPLM_USE_NATIVE_PATHS` during
//! `XPluginStart` for every plugin built with [`crate::xplane_plugin`], which
//! makes Unix-style separators correct on Windows as well.
//!
//! # Threading and call site
//!
//! Every call in this module is main-thread only and must be made from a
//! simulator callback, as the SDK requires.
//! [`Object`](crate::scenery::Object) and [`Probe`](crate::scenery::Probe) are
//! not `Send` or `Sync` (they store raw SDK handles), so neither can be moved
//! to another thread by accident. The `Vec<String>` that
//! [`lookup_objects`](crate::scenery::lookup_objects) returns is plain data and
//! may be stored freely.
//!
//! Objects that animate from custom datarefs require those datarefs to be
//! registered *before* the object is loaded, so such loads may need to be
//! deferred until the simulator is fully started.

use std::ffi::{CStr, CString};
use std::mem;
use std::os::raw::{c_char, c_int, c_void};

use crate::geometry::{EulerAngles, Vector3};
use crate::internal::SameThread;

mod magnetic;
mod terrain;

pub use magnetic::{deg_magnetic_to_true, deg_true_to_magnetic, magnetic_variation};
pub use terrain::{Probe, ProbeError, ProbeHit, ProbeType};

/// Errors returned by the object-loading and library-lookup operations in this
/// module.
#[derive(thiserror::Error, Debug)]
pub enum ObjectError {
    /// The path contained an interior NUL byte and could not be passed to the
    /// simulator. This is a bug in the calling code, not a scenery condition.
    #[error("object path contains a null byte")]
    InvalidPath(#[from] std::ffi::NulError),

    /// The simulator refused the object: the file was not found or the `OBJ`
    /// data was invalid. For [`Object::load_async`] this is the only possible
    /// error.
    #[error("could not load object")]
    LoadFailed,
}

/// A loaded `.obj` scenery object, held by a reference this plugin owns.
///
/// Objects are reference-counted inside X-Plane and shared with scenery and
/// other plugins; this handle owns exactly one of those references and releases
/// it on drop, so the `XPLMLoadObject`/`XPLMUnloadObject` pairing the SDK
/// demands cannot be gotten wrong.
///
/// `Object` is deliberately **not** `Clone`: acquiring a second reference needs
/// an SDK call that can fail, which `Clone` cannot express. Share with
/// [`Rc`](std::rc::Rc)<`Object>` (cheap, and does not add a reference), or use
/// [`Object::try_clone`] when two independently-owned references are really
/// needed.
///
/// Not `Send` or `Sync`: it stores a raw SDK handle and all scenery operations
/// are main-thread only.
#[derive(Debug)]
pub struct Object {
    /// Never null: the only ways to build an `Object` reject a null handle.
    handle: xplm_sys::XPLMObjectRef,
    /// Retained so `Debug`/[`Object::path`] can report it and
    /// [`Object::try_clone`] can acquire a second reference. An async load
    /// keeps its own copy in the completion slot so the delivered `Object` can
    /// be built with it.
    path: CString,
    // Debug-build guard: this handle's release must run on the thread that
    // created it. See `internal::SameThread`.
    created_on: SameThread,
}

impl Object {
    /// Load an `OBJ` at `path`, which is **relative to the X-Plane (X-System)
    /// root folder** - see the [module docs](self) on paths. Objects sitting
    /// directly in the root folder may need a `./` prefix; putting art
    /// resources there is strongly discouraged by the SDK.
    ///
    /// This blocks the calling thread while the object loads, so prefer
    /// [`Object::load_async`] for anything large. Returns
    /// [`ObjectError::LoadFailed`] if the file is missing or the object data is
    /// invalid, and [`ObjectError::InvalidPath`] if `path` contains a NUL byte.
    ///
    /// If the object is already loaded, this acquires another reference to it
    /// (which may or may not be the same handle value - X-Plane does not
    /// promise handle stability, so never compare `Object`s by handle).
    pub fn load<P: AsRef<str>>(path: P) -> Result<Self, ObjectError> {
        let path = CString::new(path.as_ref())?;
        let handle = unsafe { xplm_sys::XPLMLoadObject(path.as_ptr()) };
        if handle.is_null() {
            return Err(ObjectError::LoadFailed);
        }
        Ok(Object {
            handle,
            path,
            created_on: SameThread::capture(),
        })
    }

    /// Start loading an `OBJ` in the background and return immediately; the
    /// simulator keeps flying while it loads. `done` is called exactly once, on
    /// the main thread from a simulator callback, with the loaded [`Object`] or
    /// [`ObjectError::LoadFailed`].
    ///
    /// The load **cannot be cancelled**: `done` always fires (unless the plugin
    /// is unloaded first) with the object it produced, so releasing an
    /// unwanted object means dropping the `Object` the callback hands over.
    /// Delivery is deferred while the plugin is disabled and happens when it is
    /// re-enabled. Because of that, `done` and everything it captures must be
    /// `'static`: they are held by this crate until delivery, not by the
    /// caller.
    ///
    /// The only synchronous failure is a NUL byte in `path`. If the plugin is
    /// unloaded before delivery, the simulator releases the object handle for us
    /// and never calls back, which leaves the completion slot (closure plus
    /// path) allocated until the process exits.
    ///
    /// ```no_run
    /// use xplm::scenery::{Object, ObjectError};
    ///
    /// // The closure's argument type has to be written out: `load_async` takes
    /// // any `ObjectLoaded`, and inference cannot work back from a blanket
    /// // impl.
    /// Object::load_async(
    ///     "Objects/mill.obj",
    ///     |result: Result<Object, ObjectError>| match result {
    ///         Ok(obj) => xplm::debugln!("[scenery] loaded {}", obj.path()),
    ///         Err(e) => xplm::debugln!("[scenery] load failed: {}", e),
    ///     },
    /// )
    /// .ok();
    /// ```
    pub fn load_async<P: AsRef<str>, F: ObjectLoaded>(path: P, done: F) -> Result<(), ObjectError> {
        let path = CString::new(path.as_ref())?;
        // The slot owns the path and the caller's closure, so delivery stays
        // valid on whatever schedule the simulator picks; the trampoline below
        // reclaims it.
        let slot = Box::new(PendingLoad {
            path,
            done: Box::new(done),
        });
        let path_ptr = slot.path.as_ptr();
        let slot = Box::into_raw(slot);
        unsafe {
            xplm_sys::XPLMLoadObjectAsync(path_ptr, Some(object_loaded_trampoline), slot.cast())
        };
        Ok(())
    }

    /// Acquire a second reference to the same object: a paired load plus a
    /// later release, both handled by the returned `Object`.
    ///
    /// Prefer sharing an [`Rc`](std::rc::Rc)<`Object>` - that costs nothing and
    /// adds no reference - and use this only where two owners must each be able
    /// to release independently.
    pub fn try_clone(&self) -> Result<Self, ObjectError> {
        let handle = unsafe { xplm_sys::XPLMLoadObject(self.path.as_ptr()) };
        if handle.is_null() {
            return Err(ObjectError::LoadFailed);
        }
        Ok(Object {
            handle,
            path: self.path.clone(),
            created_on: SameThread::capture(),
        })
    }

    /// The path this object was loaded from, relative to the X-Plane root
    /// folder. Intended for diagnostics: two handles for the same object can
    /// have been loaded through different paths (e.g. via a library lookup).
    pub fn path(&self) -> &str {
        // `path` always originates from a `&str`, so it is valid UTF-8 by
        // construction; the fallback only exists to avoid a panic path.
        self.path.to_str().unwrap_or_default()
    }

    /// The raw SDK handle, for interop with SDK entry points this crate does
    /// not wrap yet. The handle stays owned by `self`: never pass it to
    /// anything that would release it, and never use it after `self` is
    /// dropped.
    // Not public API yet (see the unit 8 design notes): `instance` uses it today,
    // `avionics` is the other intended in-crate consumer.
    pub(crate) fn as_raw(&self) -> xplm_sys::XPLMObjectRef {
        self.handle
    }

    /// Wraps an already-valid handle without going through the loader, so another
    /// module's tests can build an `Rc<Object>` without driving the load stubs.
    /// Makes no SDK call; dropping the result still releases the reference, so the
    /// handle must be one nothing else will free.
    #[cfg(test)]
    pub(crate) fn from_raw_for_test(handle: xplm_sys::XPLMObjectRef, path: &str) -> Self {
        Object {
            handle,
            path: CString::new(path).expect("test path without a NUL byte"),
            created_on: SameThread::capture(),
        }
    }
}

impl Drop for Object {
    fn drop(&mut self) {
        self.created_on
            .assert_same("scenery::Object (XPLMUnloadObject)");
        unsafe { xplm_sys::XPLMUnloadObject(self.handle) };
    }
}

/// State owned by one outstanding [`Object::load_async`] call, passed to the
/// simulator as the `refcon` and reclaimed by [`object_loaded_trampoline`].
struct PendingLoad {
    path: CString,
    done: Box<dyn ObjectLoaded>,
}

/// Trampoline passed to `XPLMLoadObjectAsync`; reclaims the [`PendingLoad`]
/// slot and hands the result to the caller's closure exactly once.
unsafe extern "C" fn object_loaded_trampoline(
    in_object: xplm_sys::XPLMObjectRef,
    in_refcon: *mut c_void,
) {
    if in_refcon.is_null() {
        crate::debugln!("[xplm::scenery] async object load delivered a null refcon; ignoring");
        return;
    }
    let pending = unsafe { Box::from_raw(in_refcon as *mut PendingLoad) };
    let PendingLoad { path, done } = *pending;
    let result = if in_object.is_null() {
        Err(ObjectError::LoadFailed)
    } else {
        Ok(Object {
            handle: in_object,
            path,
            // Captured inside the completion callback: if X-Plane ever delivered
            // this off the main thread, the guard reports the mismatch when the
            // object is released later on the main thread.
            created_on: SameThread::capture(),
        })
    };
    done.object_loaded(result);
}

/// Called exactly once when an [`Object::load_async`] load finishes, with the
/// loaded object or the reason it could not be loaded.
///
/// Blanket-implemented for `FnOnce(Result<Object, ObjectError>) + 'static`, so
/// a closure is normally all you need:
///
/// ```no_run
/// # fn go() {
/// use xplm::scenery::{Object, ObjectError};
///
/// xplm::scenery::Object::load_async(
///     "Objects/mill.obj",
///     |result: Result<Object, ObjectError>| {
///         if let Ok(obj) = result {
///             xplm::debugln!("[scenery] {} is ready", obj.path());
///         }
///     },
/// )
/// .ok();
/// # }
/// ```
pub trait ObjectLoaded: 'static {
    /// Consuming call: the implementation is dropped immediately afterwards.
    fn object_loaded(self: Box<Self>, result: Result<Object, ObjectError>);
}

impl<F> ObjectLoaded for F
where
    F: FnOnce(Result<Object, ObjectError>) + 'static,
{
    fn object_loaded(self: Box<Self>, result: Result<Object, ObjectError>) {
        (*self)(result);
    }
}

/// Look up every scenery-library object matching `virtual_path` (wildcards
/// allowed, e.g. `"/airport/objects/*"`) that may be used at
/// `latitude_deg`/`longitude_deg`.
///
/// Pass the position the object will actually be placed at, not a dummy value:
/// library packages may restrict their objects to certain regions, so only the
/// objects allowed at that position are offered.
///
/// The returned paths are relative to the X-Plane root folder, in the order the
/// simulator reported them, and can be handed straight to [`Object::load`]. A
/// lookup that matches nothing is an empty `Vec`, not an error; the only error
/// is a NUL byte in `virtual_path`.
///
/// `XPLMLookupObjects` enumerates every match *before* it returns, so all of the
/// work happens inside this call and the `Vec` is simply what it found. Call it
/// once and cache the result rather than looking up per frame.
///
/// Paths that are not valid UTF-8 are decoded with [`String::from_utf8_lossy`]:
/// such a path is not usable, but it must not sink the rest of the results.
///
/// ```no_run
/// # fn go() -> Result<(), xplm::scenery::ObjectError> {
/// let paths = xplm::scenery::lookup_objects("/airport/objects/*", 47.45, -122.31)?;
/// xplm::debugln!("[scenery] Library matched {} object path(s).", paths.len());
/// if let Some(path) = paths.iter().find(|path| path.ends_with(".obj")) {
///     let obj = xplm::scenery::Object::load(path)?;
///     xplm::debugln!("[scenery] loaded {} from the library", obj.path());
/// }
/// # Ok(())
/// # }
/// ```
pub fn lookup_objects(
    virtual_path: &str,
    latitude_deg: f32,
    longitude_deg: f32,
) -> Result<Vec<String>, ObjectError> {
    let path = CString::new(virtual_path)?;
    let mut found: Vec<String> = Vec::new();
    let sink: *mut Vec<String> = &mut found;
    unsafe {
        xplm_sys::XPLMLookupObjects(
            path.as_ptr(),
            latitude_deg,
            longitude_deg,
            Some(library_enumerator_trampoline),
            sink.cast::<c_void>(),
        )
    };
    // The header guarantees the enumerator has finished by now, so `sink` is
    // dead and `found` may be returned by value.
    Ok(found)
}

/// Trampoline passed to `XPLMLookupObjects`; appends one decoded path to the
/// vector this crate passed as the enumerator's `ref`.
///
/// Borrowing a stack `Vec` like this is sound only because the header promises
/// the enumerator is fully synchronous ("all calls complete before
/// `XPLMLookupObjects` returns"), which is also why [`lookup_objects`] can hand
/// back a plain `Vec` with no `Drop` impl and no heap state of its own.
unsafe extern "C" fn library_enumerator_trampoline(
    in_file_path: *const c_char,
    in_ref: *mut c_void,
) {
    if in_file_path.is_null() || in_ref.is_null() {
        crate::debugln!("[xplm::scenery] library enumerator delivered a null path; skipping");
        return;
    }
    let found = unsafe { &mut *(in_ref as *mut Vec<String>) };
    found.push(
        unsafe { CStr::from_ptr(in_file_path) }
            .to_string_lossy()
            .into_owned(),
    );
}

/// Position and orientation of an object in local (OpenGL/tangent-plane)
/// coordinates: the pose taken by everything that places an object, including
/// [`Instance::set_position`](crate::instance::Instance::set_position).
///
/// Both halves are the crate's shared geometry types, so a pose, a [`ProbeHit`]
/// and an instance's part offsets are all one vocabulary. Units are X-Plane's:
/// `position` is **meters** along the local frame's axes and `orientation` is
/// **degrees**, composed heading-then-pitch-then-roll;
/// [`crate::geometry::Vector3`] and [`crate::geometry::EulerAngles`] document the
/// axes, the composition order and the signs (including which axis counts as up).
///
/// Converting to the SDK's `XPLMDrawInfo_t` assigns by field name, so nothing here
/// depends on the order the C struct happens to list its six values in.
#[derive(Debug, Copy, Clone, Default, PartialEq)]
pub struct DrawInfo {
    /// Where the object goes, in local meters
    pub position: Vector3<f32>,
    /// How it is turned, in degrees
    pub orientation: EulerAngles<f32>,
}

impl DrawInfo {
    /// Creates a pose from a position and an orientation
    pub fn new(position: Vector3<f32>, orientation: EulerAngles<f32>) -> Self {
        DrawInfo {
            position,
            orientation,
        }
    }
}

impl From<DrawInfo> for xplm_sys::XPLMDrawInfo_t {
    fn from(info: DrawInfo) -> Self {
        xplm_sys::XPLMDrawInfo_t {
            structSize: mem::size_of::<xplm_sys::XPLMDrawInfo_t>() as c_int,
            x: info.position.x,
            y: info.position.y,
            z: info.position.z,
            pitch: info.orientation.pitch,
            heading: info.orientation.heading,
            roll: info.orientation.roll,
        }
    }
}

/// Double-precision [`DrawInfo`], for positions that must stay exact across
/// local coordinate system shifts (requires `xplm420`).
///
/// Both halves widen losslessly, so an `f32` pose becomes one of these by calling
/// `.into()` on each half; no dedicated pose conversion is needed, and nothing is
/// lost on the way.
#[cfg(feature = "xplm420")]
#[derive(Debug, Copy, Clone, Default, PartialEq)]
pub struct DrawInfoDouble {
    /// Where the object goes, in local meters
    pub position: Vector3<f64>,
    /// How it is turned, in degrees
    pub orientation: EulerAngles<f64>,
}

#[cfg(feature = "xplm420")]
impl DrawInfoDouble {
    /// Creates a pose from a position and an orientation
    pub fn new(position: Vector3<f64>, orientation: EulerAngles<f64>) -> Self {
        DrawInfoDouble {
            position,
            orientation,
        }
    }
}

#[cfg(feature = "xplm420")]
impl From<DrawInfoDouble> for xplm_sys::XPLMDrawInfoDouble_t {
    fn from(info: DrawInfoDouble) -> Self {
        xplm_sys::XPLMDrawInfoDouble_t {
            structSize: mem::size_of::<xplm_sys::XPLMDrawInfoDouble_t>() as c_int,
            x: info.position.x,
            y: info.position.y,
            z: info.position.z,
            pitch: info.orientation.pitch,
            heading: info.orientation.heading,
            roll: info.orientation.roll,
        }
    }
}

#[cfg(test)]
#[allow(non_snake_case)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::ptr;
    use std::rc::Rc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Mutex, MutexGuard};

    // ---- FFI stubs -------------------------------------------------------
    // Definitions for the XPLM symbols referenced by this module, so the test
    // binary links; behavior is scripted via the statics below. The statics are
    // process-wide and tests run in parallel, so every stub-touching test must
    // hold `STUB_LOCK` (see `serialized`).

    static STUB_LOCK: Mutex<()> = Mutex::new(());
    static LOAD_CALLS: AtomicUsize = AtomicUsize::new(0);
    static ASYNC_CALLS: AtomicUsize = AtomicUsize::new(0);
    static LOOKUP_CALLS: AtomicUsize = AtomicUsize::new(0);
    /// Set only while `XPLMLookupObjects` is invoking the enumerator.
    static ENUMERATING: AtomicBool = AtomicBool::new(false);
    /// Make the next synchronous load fail, whatever the path.
    static FAIL_NEXT_LOAD: AtomicBool = AtomicBool::new(false);
    static LAST_LOAD_PATH: Mutex<Option<String>> = Mutex::new(None);
    /// (address, thread) pairs passed to `XPLMUnloadObject`, in call order. The thread is part of
    /// it because the stub is process-wide: every `Object` in the test binary is released through
    /// it, including the ones other modules' tests hold.
    static UNLOADED: Mutex<Vec<(usize, std::thread::ThreadId)>> = Mutex::new(Vec::new());
    /// (path, callback, refcon) of each `XPLMLoadObjectAsync` call, oldest
    /// first; tests pop these to deliver a load result by hand.
    static PENDING_ASYNC: Mutex<Vec<PendingAsync>> = Mutex::new(Vec::new());
    /// Scripted library lookup results (raw bytes, so invalid UTF-8 can be
    /// tested), served by the `XPLMLookupObjects` stub.
    static LOOKUP_RESULTS: Mutex<Vec<Vec<u8>>> = Mutex::new(Vec::new());
    static LAST_LOOKUP: Mutex<Option<(String, f32, f32)>> = Mutex::new(None);

    struct PendingAsync {
        path: String,
        callback: xplm_sys::XPLMObjectLoaded_f,
        refcon: usize,
    }

    /// Distinct, leaked one-byte allocations, so each fake object handle is
    /// unique. Never dereferenced.
    fn fake_handle() -> xplm_sys::XPLMObjectRef {
        let leaked: *mut u8 = Box::leak(Box::new(0u8));
        leaked.cast::<c_void>()
    }

    /// Serializes the tests that use the process-wide stub statics.
    fn serialized() -> MutexGuard<'static, ()> {
        STUB_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Locks one of the recording statics, tolerating poisoning: a stub must
    /// never panic itself, because a panic across an `extern "C"` boundary
    /// aborts the whole test binary instead of failing one test.
    fn record<T>(mutex: &'static Mutex<T>) -> MutexGuard<'static, T> {
        mutex
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Clears recorded state. Call at the top of any test that inspects it; all
    /// stub-touching tests hold [`serialized`], so this cannot race with another.
    fn reset() {
        *record(&LAST_LOAD_PATH) = None;
        record(&UNLOADED).clear();
        record(&PENDING_ASYNC).clear();
        record(&LOOKUP_RESULTS).clear();
        *record(&LAST_LOOKUP) = None;
        FAIL_NEXT_LOAD.store(false, Ordering::SeqCst);
    }

    /// Snapshot of the stub call counters, deliberately excluding releases. An unload total is
    /// nobody's to assert: other modules' `Object`s reach this same stub whenever they drop.
    /// Assert about a handle with `unloads_of`, or about this thread with `unloads_here`.
    fn counters() -> (usize, usize, usize) {
        (
            LOAD_CALLS.load(Ordering::SeqCst),
            ASYNC_CALLS.load(Ordering::SeqCst),
            LOOKUP_CALLS.load(Ordering::SeqCst),
        )
    }

    /// How many times `XPLMUnloadObject` saw this exact handle. Every fake handle is a leaked
    /// allocation and none are reused, so the count belongs to this object alone, whichever thread
    /// released it.
    fn unloads_of(handle: xplm_sys::XPLMObjectRef) -> usize {
        let handle = handle as usize;
        record(&UNLOADED)
            .iter()
            .filter(|(seen, _)| *seen == handle)
            .count()
    }

    /// How many times `XPLMUnloadObject` was called by the calling thread, for the cases with no
    /// handle to name - a load that produced nothing cannot have unloaded anything. A foreign
    /// release can only come from a thread that is alive while this one runs, so thread ids are
    /// distinct here even though they are only unique among live threads.
    fn unloads_here() -> usize {
        let here = std::thread::current().id();
        record(&UNLOADED)
            .iter()
            .filter(|(_, id)| *id == here)
            .count()
    }

    #[no_mangle]
    pub unsafe extern "C" fn XPLMLoadObject(in_path: *const c_char) -> xplm_sys::XPLMObjectRef {
        LOAD_CALLS.fetch_add(1, Ordering::SeqCst);
        let path = unsafe { CStr::from_ptr(in_path) }
            .to_string_lossy()
            .into_owned();
        *record(&LAST_LOAD_PATH) = Some(path.clone());
        if FAIL_NEXT_LOAD.swap(false, Ordering::SeqCst) || path.contains("MISSING") {
            return ptr::null_mut();
        }
        fake_handle()
    }

    #[no_mangle]
    pub unsafe extern "C" fn XPLMUnloadObject(in_object: xplm_sys::XPLMObjectRef) {
        record(&UNLOADED).push((in_object as usize, std::thread::current().id()));
    }

    #[no_mangle]
    pub unsafe extern "C" fn XPLMLoadObjectAsync(
        in_path: *const c_char,
        in_callback: xplm_sys::XPLMObjectLoaded_f,
        in_refcon: *mut c_void,
    ) {
        ASYNC_CALLS.fetch_add(1, Ordering::SeqCst);
        record(&PENDING_ASYNC).push(PendingAsync {
            path: unsafe { CStr::from_ptr(in_path) }
                .to_string_lossy()
                .into_owned(),
            callback: in_callback,
            refcon: in_refcon as usize,
        });
    }

    #[no_mangle]
    pub unsafe extern "C" fn XPLMLookupObjects(
        in_path: *const c_char,
        in_latitude: f32,
        in_longitude: f32,
        enumerator: xplm_sys::XPLMLibraryEnumerator_f,
        in_ref: *mut c_void,
    ) -> c_int {
        LOOKUP_CALLS.fetch_add(1, Ordering::SeqCst);
        *record(&LAST_LOOKUP) = Some((
            unsafe { CStr::from_ptr(in_path) }
                .to_string_lossy()
                .into_owned(),
            in_latitude,
            in_longitude,
        ));
        let scripted = record(&LOOKUP_RESULTS).clone();
        let Some(enumerate) = enumerator else {
            return 0;
        };
        ENUMERATING.store(true, Ordering::SeqCst);
        let mut count = 0;
        for path in &scripted {
            let Ok(path) = CString::new(path.clone()) else {
                continue; // A scripted entry with a NUL is a bug in the test.
            };
            unsafe { enumerate(path.as_ptr(), in_ref) };
            count += 1;
        }
        ENUMERATING.store(false, Ordering::SeqCst);
        count
    }

    // ---- Tests: synchronous loading -------------------------------------

    #[test]
    fn load_owns_one_reference_released_on_drop() {
        let _guard = serialized();
        reset();
        let (loads, _, _) = counters();
        let obj = Object::load("Objects/mill.obj").expect("stub load should succeed");
        assert_eq!(LOAD_CALLS.load(Ordering::SeqCst), loads + 1);
        assert_eq!(
            *record(&LAST_LOAD_PATH),
            Some("Objects/mill.obj".to_string()),
            "path must reach the SDK byte-for-byte"
        );

        let handle = obj.handle;
        assert_eq!(unloads_of(handle), 0);
        let moved = obj; // Moving must not release the reference early.
        assert_eq!(unloads_of(handle), 0);
        drop(moved);
        assert_eq!(
            unloads_of(handle),
            1,
            "the one reference must be released exactly once"
        );
    }

    /// The debug guard is wired into the release path, not merely available: an
    /// object dropped on a thread other than the one that loaded it must panic
    /// *before* `XPLMUnloadObject` is reached.
    #[cfg(debug_assertions)]
    #[test]
    fn drop_on_another_thread_panics_before_the_sdk_call() {
        let _guard = serialized();
        reset();
        let object = Object::load("Objects/mill.obj").expect("stub load should succeed");
        let handle = object.handle;

        // `Object` is `!Send` (and so is a raw pointer), so reaching another thread
        // needs the kind of `unsafe` an object stashed in a `static`, or leaked with
        // `Box::into_raw` and reclaimed later, would effectively perform.
        struct SendPtr(*mut Object);
        // SAFETY: test-only stand-in for the leak-a-handle pattern above; the object
        // is dropped exactly once, in the spawned thread.
        unsafe impl Send for SendPtr {}
        // Taken through a method, not `raw.0`: a field path in the closure body would
        // capture the `!Send` raw pointer itself instead of the wrapper.
        impl SendPtr {
            fn into_raw(self) -> *mut Object {
                self.0
            }
        }

        let raw = SendPtr(Box::into_raw(Box::new(object)));
        let panicked = std::thread::spawn(move || {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                drop(unsafe { Box::from_raw(raw.into_raw()) });
            }))
            .is_err()
        })
        .join()
        .expect("the guard must panic, not abort the process");

        assert!(
            panicked,
            "dropping an object off its loading thread must panic in a debug build"
        );
        assert_eq!(
            unloads_of(handle),
            0,
            "the guard must fire before the SDK call, not after it"
        );
    }

    #[test]
    fn failed_load_owns_nothing() {
        let _guard = serialized();
        reset();
        let (loads, _, _) = counters();
        let released = unloads_here();
        assert!(matches!(
            Object::load("Objects/MISSING.obj"),
            Err(ObjectError::LoadFailed)
        ));
        assert_eq!(LOAD_CALLS.load(Ordering::SeqCst), loads + 1);
        assert_eq!(
            unloads_here(),
            released,
            "a failed load must never be unloaded"
        );
    }

    #[test]
    fn try_clone_adds_and_later_releases_a_reference() {
        let _guard = serialized();
        reset();
        let (loads, _, _) = counters();
        let first = Object::load("Objects/mill.obj").unwrap();
        let second = first.try_clone().unwrap();
        assert_eq!(LOAD_CALLS.load(Ordering::SeqCst), loads + 2);
        assert_eq!(second.path(), first.path());
        assert_ne!(first.handle, second.handle);

        // A reference we cannot acquire is reported, not swallowed.
        FAIL_NEXT_LOAD.store(true, Ordering::SeqCst);
        assert!(matches!(first.try_clone(), Err(ObjectError::LoadFailed)));

        let (first_handle, second_handle) = (first.handle, second.handle);
        drop(first);
        assert_eq!(
            (unloads_of(first_handle), unloads_of(second_handle)),
            (1, 0),
            "releasing one reference must not release the other"
        );
        drop(second);
        assert_eq!(
            (unloads_of(first_handle), unloads_of(second_handle)),
            (1, 1),
            "each acquired reference must be released exactly once"
        );
    }

    #[test]
    fn nul_paths_never_reach_the_sdk() {
        let _guard = serialized();
        reset();
        let (loads, asyncs, lookups) = counters();
        let released = unloads_here();
        assert!(matches!(
            Object::load("bad\0.obj"),
            Err(ObjectError::InvalidPath(_))
        ));
        assert!(matches!(
            Object::load_async("bad\0.obj", |_: Result<Object, ObjectError>| {}),
            Err(ObjectError::InvalidPath(_))
        ));
        assert!(matches!(
            lookup_objects("/airport/bad\0*", 0.0, 0.0),
            Err(ObjectError::InvalidPath(_))
        ));
        assert_eq!(
            (
                LOAD_CALLS.load(Ordering::SeqCst),
                ASYNC_CALLS.load(Ordering::SeqCst),
                LOOKUP_CALLS.load(Ordering::SeqCst),
            ),
            (loads, asyncs, lookups),
            "a rejected path must not reach the SDK at all"
        );
        assert_eq!(unloads_here(), released);
    }

    // ---- Tests: asynchronous loading ------------------------------------

    #[test]
    fn async_load_delivers_a_loaded_object() {
        let _guard = serialized();
        reset();
        let (loads, asyncs, _) = counters();
        let delivered: Rc<RefCell<Option<Result<Object, ObjectError>>>> = Rc::default();
        let sink = Rc::clone(&delivered);

        Object::load_async("Objects/tower.obj", move |result| {
            *sink.borrow_mut() = Some(result);
        })
        .expect("async load should start");
        assert_eq!(ASYNC_CALLS.load(Ordering::SeqCst), asyncs + 1);
        assert_eq!(
            LOAD_CALLS.load(Ordering::SeqCst),
            loads,
            "async loading must not go through XPLMLoadObject"
        );

        let pending = record(&PENDING_ASYNC).pop().expect("stub recorded call");
        assert_eq!(pending.path, "Objects/tower.obj");
        // Deliver successfully: the closure (and its captured state) must
        // still be alive on the crate's schedule, not the caller's.
        assert!(
            pending.callback.is_some(),
            "the async API must pass a callback"
        );
        let handle = fake_handle();
        let callback = pending.callback.unwrap();
        unsafe { callback(handle, pending.refcon as *mut c_void) };

        let delivered = delivered.borrow_mut().take().expect("closure ran");
        let obj = delivered.expect("delivery should be Ok");
        assert_eq!(obj.path(), "Objects/tower.obj");
        assert_eq!(obj.handle as usize, handle as usize);
        assert_eq!(unloads_of(obj.handle), 0);
        let delivered_handle = obj.handle;
        drop(obj);
        assert_eq!(
            unloads_of(delivered_handle),
            1,
            "a delivered object owns exactly one reference"
        );
    }

    #[test]
    fn async_failure_reclaims_the_completion_slot() {
        let _guard = serialized();
        reset();
        let (loads, asyncs, _) = counters();
        let released = unloads_here();
        let delivered: Rc<RefCell<Option<bool>>> = Rc::default();
        let sink = Rc::clone(&delivered);
        // Counts how often the closure (and its captured state) was dropped,
        // i.e. proves the trampoline reclaimed the slot.
        let dropped = Rc::new(AtomicUsize::new(0));
        let guard = SlotDropped(Rc::clone(&dropped));

        Object::load_async(
            "Objects/MISSING.obj",
            move |result: Result<Object, ObjectError>| {
                *sink.borrow_mut() = Some(result.is_ok());
                drop(guard);
            },
        )
        .unwrap();
        assert_eq!(ASYNC_CALLS.load(Ordering::SeqCst), asyncs + 1);

        let pending = record(&PENDING_ASYNC).pop().unwrap();
        let callback = pending.callback.unwrap();
        // Deliver a null object: the header says the callback fires with NULL
        // when the load failed.
        unsafe { callback(ptr::null_mut(), pending.refcon as *mut c_void) };

        assert_eq!(*delivered.borrow(), Some(false), "closure saw the failure");
        assert_eq!(dropped.load(Ordering::SeqCst), 1, "slot must be reclaimed");
        assert_eq!(LOAD_CALLS.load(Ordering::SeqCst), loads);
        assert_eq!(
            unloads_here(),
            released,
            "a null delivery owns no reference to release"
        );
    }

    struct SlotDropped(Rc<AtomicUsize>);

    impl Drop for SlotDropped {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    // ---- Tests: library lookup -----------------------------------------

    #[test]
    fn lookup_returns_every_path_once_the_call_returns() {
        let _guard = serialized();
        reset();
        *record(&LOOKUP_RESULTS) = scripts(&["a/one.obj", "b/two.obj", "c/three.obj"]);
        let (loads, asyncs, lookups) = counters();

        let paths = lookup_objects("/airport/objects/*", 47.45, -122.31).unwrap();
        assert_eq!(LOOKUP_CALLS.load(Ordering::SeqCst), lookups + 1);
        assert!(
            !ENUMERATING.load(Ordering::SeqCst),
            "the SDK enumerator must have finished during the call"
        );
        assert_eq!(
            *record(&LAST_LOOKUP),
            Some(("/airport/objects/*".to_string(), 47.45, -122.31))
        );
        let _ = (loads, asyncs);

        // Everything is already there, in the simulator's order, and
        // untransformed so it can go straight into `Object::load`.
        assert_eq!(
            paths,
            [
                "a/one.obj".to_string(),
                "b/two.obj".to_string(),
                "c/three.obj".to_string()
            ]
        );
    }

    #[test]
    fn lookup_results_compose_like_any_owned_vec() {
        let _guard = serialized();
        reset();
        *record(&LOOKUP_RESULTS) = scripts(&[
            "objects/windmill.obj",
            "objects/silo.obj",
            "objects/not-an-obj.txt",
        ]);

        let mut paths = lookup_objects("objects/*", 0.0, 0.0).unwrap();
        let base_names: Vec<String> = paths
            .iter()
            .filter(|path| path.ends_with(".obj"))
            .map(|path| path.rsplit('/').next().unwrap().to_string())
            .collect();
        assert_eq!(
            base_names,
            ["windmill.obj".to_string(), "silo.obj".to_string()]
        );

        paths.sort();
        assert_eq!(
            paths.first().map(String::as_str),
            Some("objects/not-an-obj.txt")
        );
        let set = paths
            .into_iter()
            .collect::<std::collections::BTreeSet<String>>();
        assert_eq!(set.len(), 3);
        assert!(set.contains("objects/silo.obj"));
    }

    #[test]
    fn empty_lookup_is_an_empty_vec_and_bad_bytes_survive() {
        let _guard = serialized();
        reset();
        *record(&LOOKUP_RESULTS) = Vec::new();
        assert!(lookup_objects("/nothing/here/*", 1.0, 2.0)
            .unwrap()
            .is_empty());

        // 0xe9 is not valid UTF-8; it must degrade to a replacement character
        // instead of failing the lookup or panicking.
        *record(&LOOKUP_RESULTS) = vec![b"caf\xe9.obj".to_vec(), b"fine.obj".to_vec()];
        assert_eq!(
            lookup_objects("/*", 1.0, 2.0).unwrap(),
            ["caf\u{FFFD}.obj".to_string(), "fine.obj".to_string()]
        );
    }

    // ---- Tests: pose carriers ------------------------------------------

    #[test]
    fn draw_info_marshals_with_struct_size() {
        // A distinct value per component, so a mis-named half or a transposed axis
        // cannot pass: the C struct lists `pitch, heading, roll` and this type does
        // not, which is precisely what this conversion has to get right.
        let info = DrawInfo::new(Vector3::new(1.0, 2.0, 3.0), EulerAngles::new(5.0, 4.0, 6.0));
        let sys: xplm_sys::XPLMDrawInfo_t = info.into();
        assert_eq!(
            sys.structSize,
            mem::size_of::<xplm_sys::XPLMDrawInfo_t>() as c_int
        );
        assert_eq!((sys.x, sys.y, sys.z), (1.0, 2.0, 3.0));
        assert_eq!((sys.pitch, sys.heading, sys.roll), (4.0, 5.0, 6.0));
    }

    #[cfg(feature = "xplm420")]
    #[test]
    fn a_pose_widens_into_the_double_form_componentwise() {
        // What `DrawInfoDouble`'s doc promises: no precision is lost on the way,
        // and no conversion helper is needed.
        let narrow = DrawInfo::new(
            Vector3::new(1.5f32, -2.5, 3.5),
            EulerAngles::new(90.5, 4.5, -6.5),
        );
        let wide = DrawInfoDouble {
            position: narrow.position.into(),
            orientation: narrow.orientation.into(),
        };
        assert_eq!(wide.position, Vector3::new(1.5f64, -2.5, 3.5));
        assert_eq!(wide.orientation, EulerAngles::new(90.5f64, 4.5, -6.5));
    }

    #[cfg(feature = "xplm420")]
    #[test]
    fn draw_info_double_marshals_with_struct_size() {
        let info = DrawInfoDouble::new(
            Vector3::new(1.5, -2.5, 3.5),
            EulerAngles::new(5.5, 4.5, 6.5),
        );
        let sys: xplm_sys::XPLMDrawInfoDouble_t = info.into();
        assert_eq!(
            sys.structSize,
            mem::size_of::<xplm_sys::XPLMDrawInfoDouble_t>() as c_int
        );
        assert_eq!((sys.x, sys.y, sys.z), (1.5, -2.5, 3.5));
        assert_eq!((sys.pitch, sys.heading, sys.roll), (4.5, 5.5, 6.5));
    }

    fn scripts(paths: &[&str]) -> Vec<Vec<u8>> {
        paths.iter().map(|path| path.as_bytes().to_vec()).collect()
    }
}
