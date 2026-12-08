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
//! Tests for the `avionics` module: what the ownership markers do when a handle is
//! released, and the argument marshaling of every call in the shared manipulation set.
//! In its own file so the module's API surface stays readable as the later steps add
//! delegates and constructors.

use super::*;
use std::os::raw::c_void;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Mutex, MutexGuard};

// ---- FFI stubs -------------------------------------------------------
// Definitions for the XPLM symbols the module references, so the test binary links;
// behaviour is scripted through the statics below. These are process-wide and cargo
// runs tests in parallel, so every stub-touching test holds `serialized()`, locks are
// poison-tolerant, and the stubs *record* rather than assert: a panic inside an
// `extern "C"` function aborts the whole test binary instead of failing one test.

static STUB_LOCK: Mutex<()> = Mutex::new(());
/// Name of each avionics SDK call the stubs saw, in call order. One list rather than
/// a counter per symbol, because most tests here want "which calls, in what order"
/// and not just "how many".
static CALLS: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
/// Handle passed to the most recent call, as a `usize`, so a test can prove every
/// manipulation forwarded *this* handle and not another.
static LAST_HANDLE: Mutex<Option<usize>> = Mutex::new(None);
/// Device id requested of `XPLMGetAvionicsHandle`.
static LAST_DEVICE: Mutex<Option<i32>> = Mutex::new(None);
/// Handle `XPLMGetAvionicsHandle` returns; `None` models the null refusal.
static SCRIPT_HANDLE: Mutex<Option<usize>> = Mutex::new(None);
/// Scripted answers for the int-returning queries: bound, popup visible, popped out,
/// keyboard focus.
static SCRIPT_BOUND: AtomicI32 = AtomicI32::new(0);
static SCRIPT_POPUP_VISIBLE: AtomicI32 = AtomicI32::new(0);
static SCRIPT_POPPED_OUT: AtomicI32 = AtomicI32::new(0);
static SCRIPT_HAS_FOCUS: AtomicI32 = AtomicI32::new(0);
/// Scripted answers for the float queries.
static SCRIPT_RHEO: Mutex<f32> = Mutex::new(0.0);
static SCRIPT_BUS_VOLTS: Mutex<f32> = Mutex::new(0.0);
/// Whether the cursor is over the screen, and where.
static SCRIPT_CURSOR: Mutex<(bool, i32, i32)> = Mutex::new((false, 0, 0));
/// Scripted popup bounds, as `(left, top, right, bottom)`.
static SCRIPT_GEOMETRY: Mutex<[i32; 4]> = Mutex::new([0; 4]);
static SCRIPT_GEOMETRY_OS: Mutex<[i32; 4]> = Mutex::new([0; 4]);
/// Arguments the setters received.
static LAST_RHEO: Mutex<Option<f32>> = Mutex::new(None);
static LAST_POPUP_VISIBLE: Mutex<Option<i32>> = Mutex::new(None);
static LAST_GEOMETRY: Mutex<Option<[i32; 4]>> = Mutex::new(None);
static LAST_GEOMETRY_OS: Mutex<Option<[i32; 4]>> = Mutex::new(None);
/// One `XPLMCustomizeAvionics_t`, as the registration stub saw it.
static LAST_CUSTOMIZE: Mutex<Option<CustomizeCall>> = Mutex::new(None);
/// Which delegate's draw hooks ran, as `"<delegate>:<pass>:<device>"`.
static DRAW_EVENTS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// A draw slot exactly as X-Plane receives it. Recorded as a callable pointer so a test
/// can invoke the trampoline *through* the function pointer a registration installed.
type DrawHook = Option<unsafe extern "C" fn(xplm_sys::XPLMDeviceID, c_int, *mut c_void) -> c_int>;

/// A registration's arguments, with the slots that matter for assertions.
///
/// `refcon` is a `usize` rather than a pointer because this lives in a `Mutex` and a raw
/// pointer is not `Send`; function pointers are, so the draw slots stay callable.
#[derive(Copy, Clone)]
struct CustomizeCall {
    struct_size: c_int,
    device_id: xplm_sys::XPLMDeviceID,
    before: DrawHook,
    after: DrawHook,
    refcon: usize,
    /// How many of the SDK's nine input slots were non-null. A draw-only delegate has
    /// no input callbacks to register, so none of them may be filled: a stray pointer
    /// here is a callback X-Plane would call with nothing behind it.
    filled_input_slots: usize,
    #[cfg(feature = "xplm440")]
    content_type: xplm_sys::XPLMWindowContentType,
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

/// Distinct leaked one-byte allocations used as fake handles; never dereferenced.
fn fake_handle() -> *mut c_void {
    let leaked: *mut u8 = Box::leak(Box::new(0u8));
    leaked.cast::<c_void>()
}

/// Records a call and the handle it names.
fn saw(name: &'static str, handle: xplm_sys::XPLMAvionicsID) {
    record(&CALLS).push(name);
    *record(&LAST_HANDLE) = Some(handle as usize);
}

/// The calls recorded so far, in order.
fn calls() -> Vec<&'static str> {
    record(&CALLS).clone()
}

fn last_handle() -> Option<usize> {
    *record(&LAST_HANDLE)
}

/// Clears recorded state. The list is cleared rather than counted against a snapshot,
/// because every test here owns the whole sequence via `serialized()`.
fn reset() {
    record(&CALLS).clear();
    *record(&LAST_HANDLE) = None;
    *record(&LAST_DEVICE) = None;
    *record(&SCRIPT_HANDLE) = None;
    *record(&SCRIPT_RHEO) = 0.0;
    *record(&SCRIPT_BUS_VOLTS) = 0.0;
    *record(&SCRIPT_CURSOR) = (false, 0, 0);
    *record(&SCRIPT_GEOMETRY) = [0; 4];
    *record(&SCRIPT_GEOMETRY_OS) = [0; 4];
    *record(&LAST_RHEO) = None;
    *record(&LAST_POPUP_VISIBLE) = None;
    *record(&LAST_GEOMETRY) = None;
    *record(&LAST_GEOMETRY_OS) = None;
    *record(&LAST_CUSTOMIZE) = None;
    record(&DRAW_EVENTS).clear();
    SCRIPT_BOUND.store(0, Ordering::SeqCst);
    SCRIPT_POPUP_VISIBLE.store(0, Ordering::SeqCst);
    SCRIPT_POPPED_OUT.store(0, Ordering::SeqCst);
    SCRIPT_HAS_FOCUS.store(0, Ordering::SeqCst);
}

/// A handle for the pilot's MCDU, with the SDK stubs scripted to hand out a distinct
/// non-null pointer.
fn borrowed() -> Avionics<SimOwned, SimContent> {
    *record(&SCRIPT_HANDLE) = Some(fake_handle() as usize);
    Avionics::for_device(DeviceId::Mcdu1).expect("stubbed handle should be granted")
}

#[no_mangle]
pub unsafe extern "C" fn XPLMGetAvionicsHandle(
    in_device_id: xplm_sys::XPLMDeviceID,
) -> xplm_sys::XPLMAvionicsID {
    record(&CALLS).push("XPLMGetAvionicsHandle");
    *record(&LAST_DEVICE) = Some(in_device_id);
    let scripted = *record(&SCRIPT_HANDLE);
    scripted
        .map(|address| address as *mut c_void)
        .unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
pub unsafe extern "C" fn XPLMRegisterAvionicsCallbacksEx(
    in_params: *mut xplm_sys::XPLMCustomizeAvionics_t,
) -> xplm_sys::XPLMAvionicsID {
    record(&CALLS).push("XPLMRegisterAvionicsCallbacksEx");
    let params = unsafe { &*in_params };
    let input_slots = [
        params.bezelClickCallback.is_some(),
        params.bezelRightClickCallback.is_some(),
        params.bezelScrollCallback.is_some(),
        params.bezelCursorCallback.is_some(),
        params.screenTouchCallback.is_some(),
        params.screenRightTouchCallback.is_some(),
        params.screenScrollCallback.is_some(),
        params.screenCursorCallback.is_some(),
        params.keyboardCallback.is_some(),
    ];
    *record(&LAST_CUSTOMIZE) = Some(CustomizeCall {
        struct_size: params.structSize,
        device_id: params.deviceId,
        before: params.drawCallbackBefore,
        after: params.drawCallbackAfter,
        refcon: params.refcon as usize,
        filled_input_slots: input_slots.iter().filter(|filled| **filled).count(),
        #[cfg(feature = "xplm440")]
        content_type: params.contentType,
    });
    let scripted = *record(&SCRIPT_HANDLE);
    scripted
        .map(|address| address as *mut c_void)
        .unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
pub unsafe extern "C" fn XPLMUnregisterAvionicsCallbacks(in_avionics_id: xplm_sys::XPLMAvionicsID) {
    saw("XPLMUnregisterAvionicsCallbacks", in_avionics_id);
}

#[no_mangle]
pub unsafe extern "C" fn XPLMDestroyAvionics(in_handle: xplm_sys::XPLMAvionicsID) {
    saw("XPLMDestroyAvionics", in_handle);
}

#[no_mangle]
pub unsafe extern "C" fn XPLMIsAvionicsBound(in_handle: xplm_sys::XPLMAvionicsID) -> c_int {
    saw("XPLMIsAvionicsBound", in_handle);
    SCRIPT_BOUND.load(Ordering::SeqCst)
}

#[no_mangle]
pub unsafe extern "C" fn XPLMSetAvionicsBrightnessRheo(
    in_handle: xplm_sys::XPLMAvionicsID,
    brightness: f32,
) {
    saw("XPLMSetAvionicsBrightnessRheo", in_handle);
    *record(&LAST_RHEO) = Some(brightness);
}

#[no_mangle]
pub unsafe extern "C" fn XPLMGetAvionicsBrightnessRheo(in_handle: xplm_sys::XPLMAvionicsID) -> f32 {
    saw("XPLMGetAvionicsBrightnessRheo", in_handle);
    *record(&SCRIPT_RHEO)
}

#[no_mangle]
pub unsafe extern "C" fn XPLMGetAvionicsBusVoltsRatio(in_handle: xplm_sys::XPLMAvionicsID) -> f32 {
    saw("XPLMGetAvionicsBusVoltsRatio", in_handle);
    *record(&SCRIPT_BUS_VOLTS)
}

#[no_mangle]
pub unsafe extern "C" fn XPLMIsCursorOverAvionics(
    in_handle: xplm_sys::XPLMAvionicsID,
    out_x: *mut c_int,
    out_y: *mut c_int,
) -> c_int {
    saw("XPLMIsCursorOverAvionics", in_handle);
    let (over, x, y) = *record(&SCRIPT_CURSOR);
    // The out-params are documented as optional, so only write where the caller gave
    // us somewhere to write.
    if !out_x.is_null() {
        unsafe { *out_x = x };
    }
    if !out_y.is_null() {
        unsafe { *out_y = y };
    }
    c_int::from(over)
}

#[no_mangle]
pub unsafe extern "C" fn XPLMSetAvionicsPopupVisible(
    in_handle: xplm_sys::XPLMAvionicsID,
    in_visible: c_int,
) {
    saw("XPLMSetAvionicsPopupVisible", in_handle);
    *record(&LAST_POPUP_VISIBLE) = Some(in_visible);
}

#[no_mangle]
pub unsafe extern "C" fn XPLMIsAvionicsPopupVisible(in_handle: xplm_sys::XPLMAvionicsID) -> c_int {
    saw("XPLMIsAvionicsPopupVisible", in_handle);
    SCRIPT_POPUP_VISIBLE.load(Ordering::SeqCst)
}

#[no_mangle]
pub unsafe extern "C" fn XPLMPopOutAvionics(in_handle: xplm_sys::XPLMAvionicsID) {
    saw("XPLMPopOutAvionics", in_handle);
}

#[no_mangle]
pub unsafe extern "C" fn XPLMIsAvionicsPoppedOut(in_handle: xplm_sys::XPLMAvionicsID) -> c_int {
    saw("XPLMIsAvionicsPoppedOut", in_handle);
    SCRIPT_POPPED_OUT.load(Ordering::SeqCst)
}

#[no_mangle]
pub unsafe extern "C" fn XPLMTakeAvionicsKeyboardFocus(in_handle: xplm_sys::XPLMAvionicsID) {
    saw("XPLMTakeAvionicsKeyboardFocus", in_handle);
}

#[no_mangle]
pub unsafe extern "C" fn XPLMHasAvionicsKeyboardFocus(
    in_handle: xplm_sys::XPLMAvionicsID,
) -> c_int {
    saw("XPLMHasAvionicsKeyboardFocus", in_handle);
    SCRIPT_HAS_FOCUS.load(Ordering::SeqCst)
}

/// Fills the four out-params of a geometry getter from `values`, skipping the ones the
/// caller passed as NULL - the SDK allows either.
unsafe fn write_edges(values: &[i32; 4], edges: [*mut c_int; 4]) {
    for (value, edge) in values.iter().zip(edges) {
        if !edge.is_null() {
            unsafe { *edge = *value };
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn XPLMGetAvionicsGeometry(
    in_handle: xplm_sys::XPLMAvionicsID,
    out_left: *mut c_int,
    out_top: *mut c_int,
    out_right: *mut c_int,
    out_bottom: *mut c_int,
) {
    saw("XPLMGetAvionicsGeometry", in_handle);
    let values = *record(&SCRIPT_GEOMETRY);
    unsafe { write_edges(&values, [out_left, out_top, out_right, out_bottom]) };
}

#[no_mangle]
pub unsafe extern "C" fn XPLMSetAvionicsGeometry(
    in_handle: xplm_sys::XPLMAvionicsID,
    in_left: c_int,
    in_top: c_int,
    in_right: c_int,
    in_bottom: c_int,
) {
    saw("XPLMSetAvionicsGeometry", in_handle);
    *record(&LAST_GEOMETRY) = Some([in_left, in_top, in_right, in_bottom]);
}

#[no_mangle]
pub unsafe extern "C" fn XPLMGetAvionicsGeometryOS(
    in_handle: xplm_sys::XPLMAvionicsID,
    out_left: *mut c_int,
    out_top: *mut c_int,
    out_right: *mut c_int,
    out_bottom: *mut c_int,
) {
    saw("XPLMGetAvionicsGeometryOS", in_handle);
    let values = *record(&SCRIPT_GEOMETRY_OS);
    unsafe { write_edges(&values, [out_left, out_top, out_right, out_bottom]) };
}

#[no_mangle]
pub unsafe extern "C" fn XPLMSetAvionicsGeometryOS(
    in_handle: xplm_sys::XPLMAvionicsID,
    in_left: c_int,
    in_top: c_int,
    in_right: c_int,
    in_bottom: c_int,
) {
    saw("XPLMSetAvionicsGeometryOS", in_handle);
    *record(&LAST_GEOMETRY_OS) = Some([in_left, in_top, in_right, in_bottom]);
}

// ---- Device ids ------------------------------------------------------

#[test]
fn device_ids_carry_the_sdk_enumeration() {
    // The discriminants are the SDK's, and the numbering is not contiguous, so the
    // values are asserted rather than implied by the order.
    let expected: &[(DeviceId, i32)] = &[
        (DeviceId::Gns430_1, 0),
        (DeviceId::Gns430_2, 1),
        (DeviceId::Gns530_1, 2),
        (DeviceId::Gns530_2, 3),
        (DeviceId::Cdu739_1, 4),
        (DeviceId::Cdu739_2, 5),
        (DeviceId::G1000Pfd1, 6),
        (DeviceId::G1000Mfd, 7),
        (DeviceId::G1000Pfd2, 8),
        (DeviceId::Cdu815_1, 9),
        (DeviceId::Cdu815_2, 10),
        (DeviceId::PrimusPfd1, 11),
        (DeviceId::PrimusPfd2, 12),
        (DeviceId::PrimusMfd1, 13),
        (DeviceId::PrimusMfd2, 14),
        (DeviceId::PrimusMfd3, 15),
        (DeviceId::PrimusRmu1, 16),
        (DeviceId::PrimusRmu2, 17),
        (DeviceId::Mcdu1, 18),
        (DeviceId::Mcdu2, 19),
    ];
    for (id, value) in expected {
        assert_eq!(*id as i32, *value, "{id:?} discriminant");
        assert_eq!(id.as_xplm(), *value, "{id:?} as XPLMDeviceID");
        // And back again, because a callback hands us one of these as a plain `int`.
        assert_eq!(
            DeviceId::from_xplm(*value),
            Some(*id),
            "{id:?} must survive the round trip"
        );
    }
    // The list `from_xplm` searches must be exactly this enumeration: a variant left
    // out of it would come back as `None`, i.e. a device whose callbacks we ignore.
    let listed: Vec<DeviceId> = expected.iter().map(|(id, _)| *id).collect();
    assert_eq!(DeviceId::ALL, listed.as_slice());
}

#[test]
fn a_device_id_outside_the_enumeration_is_none() {
    // 23 is a hole X-Plane itself leaves (the Airbus MCDU 3 is 24, not 20), so an
    // in-range value genuinely can name nothing, and a made-up high value must not
    // wrap into a real device either.
    assert_eq!(DeviceId::from_xplm(23), None);
    assert_eq!(DeviceId::from_xplm(-1), None);
    assert_eq!(DeviceId::from_xplm(1000), None);
}

// ---- Getting a handle ------------------------------------------------

#[test]
fn for_device_asks_for_the_id_and_reports_the_handle() {
    let _guard = serialized();
    reset();
    let address = fake_handle() as usize;
    *record(&SCRIPT_HANDLE) = Some(address);

    let avionics =
        Avionics::for_device(DeviceId::G1000Mfd).expect("stubbed handle should be granted");

    assert_eq!(calls(), vec!["XPLMGetAvionicsHandle"]);
    assert_eq!(
        *record(&LAST_DEVICE),
        Some(7),
        "the compiled enum value must reach X-Plane"
    );
    assert_eq!(
        avionics.device(),
        DeviceId::G1000Mfd,
        "the handle must report the device it was made for"
    );
    assert_eq!(
        unsafe { avionics.handle() } as usize,
        address,
        "the raw handle must be the one X-Plane returned"
    );

    // Asserted by content rather than by one exact string, so that adding a field to
    // `Debug` later is not a test failure.
    let debug = format!("{avionics:?}");
    assert!(
        debug.contains("SimOwned"),
        "Debug must name the provenance, got {debug}"
    );
    assert!(
        debug.contains("G1000Mfd"),
        "Debug must name the device, got {debug}"
    );
    assert!(
        debug.contains(&format!("{:?}", address as *mut c_void)),
        "Debug must show the raw handle, so two handles are distinguishable, got {debug}"
    );
}

#[test]
fn for_device_reports_a_refusal_as_an_error() {
    let _guard = serialized();
    reset();
    *record(&SCRIPT_HANDLE) = None; // the null refusal

    assert!(matches!(
        Avionics::for_device(DeviceId::Mcdu1),
        Err(Error::CreateFailed)
    ));
    assert_eq!(
        calls(),
        vec!["XPLMGetAvionicsHandle"],
        "a refusal must still be exactly one request"
    );
}

// ---- Release behaviour ----------------------------------------------

#[test]
fn dropping_a_sim_owned_handle_calls_nothing() {
    let _guard = serialized();
    let avionics = borrowed();
    reset();

    drop(avionics);

    assert!(
        calls().is_empty(),
        "a handle that registered nothing must release nothing, got {calls:?}",
        calls = calls()
    );
}

#[test]
fn only_the_provenances_that_release_a_simulator_resource_name_a_call() {
    // The keystone of the marker design: destroying is something only a created
    // device's provenance can do, a customized handle releases exactly what it took,
    // and a borrowed one releases nothing - which is also why it is not guarded
    // against the wrong thread (there is no call to get wrong).
    assert_eq!(<SimOwned as Ownership>::RELEASE_CALL, None);
    // Both descriptions are what the same-thread guard prints, so they name the handle
    // and the call the panic was about to make.
    assert_eq!(
        <SimCustomized as Ownership>::RELEASE_CALL,
        Some("avionics::Avionics (XPLMUnregisterAvionicsCallbacks)")
    );
    assert_eq!(
        <Created as Ownership>::RELEASE_CALL,
        Some("avionics::Avionics (XPLMDestroyAvionics)")
    );
}

// ---- The shared manipulation set ------------------------------------

#[test]
fn every_manipulation_forwards_this_handles_handle() {
    let _guard = serialized();
    let avionics = borrowed();
    let address = unsafe { avionics.handle() } as usize;
    reset();

    let _ = avionics.is_bound();
    let _ = avionics.brightness_rheo();
    avionics.set_brightness_rheo(0.75);
    let _ = avionics.bus_volts_ratio();
    let _ = avionics.cursor_position();
    avionics.set_popup_visible(true);
    let _ = avionics.popup_visible();
    avionics.pop_out();
    let _ = avionics.is_popped_out();
    avionics.take_keyboard_focus();
    let _ = avionics.has_keyboard_focus();
    let _ = avionics.geometry();
    avionics.set_geometry(Rect::from_left_top_right_bottom(1, 2, 3, 4));
    let _ = avionics.geometry_os();
    avionics.set_geometry_os(Rect::from_left_top_right_bottom(5, 6, 7, 8));

    assert_eq!(
        calls(),
        vec![
            "XPLMIsAvionicsBound",
            "XPLMGetAvionicsBrightnessRheo",
            "XPLMSetAvionicsBrightnessRheo",
            "XPLMGetAvionicsBusVoltsRatio",
            "XPLMIsCursorOverAvionics",
            "XPLMSetAvionicsPopupVisible",
            "XPLMIsAvionicsPopupVisible",
            "XPLMPopOutAvionics",
            "XPLMIsAvionicsPoppedOut",
            "XPLMTakeAvionicsKeyboardFocus",
            "XPLMHasAvionicsKeyboardFocus",
            "XPLMGetAvionicsGeometry",
            "XPLMSetAvionicsGeometry",
            "XPLMGetAvionicsGeometryOS",
            "XPLMSetAvionicsGeometryOS",
        ],
        "each manipulation must reach exactly one SDK call"
    );
    assert_eq!(
        last_handle(),
        Some(address),
        "the last call must carry this handle"
    );
    assert_eq!(
        *record(&LAST_POPUP_VISIBLE),
        Some(1),
        "a visible popup must be requested as the SDK's 1"
    );
}

#[test]
fn releasing_keyboard_focus_passes_a_null_handle() {
    let _guard = serialized();
    reset();

    release_keyboard_focus();

    assert_eq!(calls(), vec!["XPLMTakeAvionicsKeyboardFocus"]);
    assert_eq!(
        last_handle(),
        Some(0),
        "focus is released with the SDK's null handle, not a device's"
    );
}

#[test]
fn brightness_rheo_reads_the_value_and_writes_the_request() {
    let _guard = serialized();
    let avionics = borrowed();
    reset();
    *record(&SCRIPT_RHEO) = 0.42;

    assert_eq!(avionics.brightness_rheo(), 0.42);
    avionics.set_brightness_rheo(0.25);
    assert_eq!(*record(&LAST_RHEO), Some(0.25));
}

#[test]
fn bus_volts_ratio_reports_only_real_ratios() {
    let _guard = serialized();
    let avionics = borrowed();
    reset();

    *record(&SCRIPT_BUS_VOLTS) = -1.0;
    assert_eq!(
        avionics.bus_volts_ratio(),
        None,
        "-1 is the SDK's 'not bound', not a voltage ratio"
    );

    *record(&SCRIPT_BUS_VOLTS) = 0.0;
    assert_eq!(
        avionics.bus_volts_ratio(),
        Some(0.0),
        "0 means no usable power, which is a real reading"
    );

    *record(&SCRIPT_BUS_VOLTS) = 0.62;
    assert_eq!(avionics.bus_volts_ratio(), Some(0.62));
}

#[test]
fn cursor_position_is_a_point_only_while_over_the_screen() {
    let _guard = serialized();
    let avionics = borrowed();
    reset();

    *record(&SCRIPT_CURSOR) = (false, 400, 300);
    assert!(
        avionics.cursor_position().is_none(),
        "the coordinates the SDK fills in mean nothing when the pointer is elsewhere"
    );

    *record(&SCRIPT_CURSOR) = (true, 400, 300);
    let position = avionics
        .cursor_position()
        .expect("cursor scripted over the screen");
    assert_eq!((position.x(), position.y()), (400, 300));
}

#[test]
fn the_boolean_queries_translate_their_flags() {
    let _guard = serialized();
    let avionics = borrowed();
    reset();

    SCRIPT_BOUND.store(1, Ordering::SeqCst);
    assert!(
        avionics.is_bound(),
        "a device in the current aircraft is bound"
    );
    SCRIPT_BOUND.store(0, Ordering::SeqCst);
    assert!(
        !avionics.is_bound(),
        "an absent device must not read as bound - and its popup is still driveable"
    );

    SCRIPT_POPUP_VISIBLE.store(0, Ordering::SeqCst);
    SCRIPT_POPPED_OUT.store(1, Ordering::SeqCst);
    SCRIPT_HAS_FOCUS.store(1, Ordering::SeqCst);
    assert!(!avionics.popup_visible());
    assert!(avionics.is_popped_out());
    assert!(avionics.has_keyboard_focus());

    SCRIPT_POPUP_VISIBLE.store(1, Ordering::SeqCst);
    SCRIPT_POPPED_OUT.store(0, Ordering::SeqCst);
    SCRIPT_HAS_FOCUS.store(0, Ordering::SeqCst);
    assert!(avionics.popup_visible());
    assert!(!avionics.is_popped_out());
    assert!(!avionics.has_keyboard_focus());

    avionics.set_popup_visible(false);
    assert_eq!(
        *record(&LAST_POPUP_VISIBLE),
        Some(0),
        "hiding must reach the SDK as 0"
    );
}

#[test]
fn geometry_reads_and_writes_the_four_edges_in_the_sdk_order() {
    let _guard = serialized();
    let avionics = borrowed();
    reset();

    // left, top, right, bottom - which is *not* the order `Rect` hands its four
    // coordinates back in, so the mapping is asserted on both sides.
    *record(&SCRIPT_GEOMETRY) = [10, 900, 500, 400];
    let geometry = avionics.geometry();
    assert_eq!((geometry.left(), geometry.top()), (10, 900));
    assert_eq!((geometry.right(), geometry.bottom()), (500, 400));

    avionics.set_geometry(Rect::from_left_top_right_bottom(10, 900, 500, 400));
    assert_eq!(
        *record(&LAST_GEOMETRY),
        Some([10, 900, 500, 400]),
        "the setter's parameter order is left, top, right, bottom"
    );

    *record(&SCRIPT_GEOMETRY_OS) = [20, 800, 600, 300];
    let os = avionics.geometry_os();
    assert_eq!((os.left(), os.top()), (20, 800));
    assert_eq!((os.right(), os.bottom()), (600, 300));

    avionics.set_geometry_os(Rect::from_left_top_right_bottom(20, 800, 600, 300));
    assert_eq!(*record(&LAST_GEOMETRY_OS), Some([20, 800, 600, 300]));
}

// ---- Customizing a built-in device ----------------------------------

/// A delegate that records the draw hooks X-Plane reaches and answers `before_draw`
/// from a script. The name is part of every event, so a test can tell two live
/// customizations apart even though both use this one type.
#[derive(Default)]
struct Recorder {
    name: &'static str,
    answer: BeforeDraw,
}

// No `impl AvionicsDelegate`: the root trait is blanket-implemented, so a delegate
// writes only the capability trait its hooks live in.
impl BuiltinDraw for Recorder {
    fn before_draw(&mut self, device: DeviceId) -> BeforeDraw {
        record(&DRAW_EVENTS).push(format!("{}:before:{device:?}", self.name));
        self.answer
    }

    fn after_draw(&mut self, device: DeviceId) {
        record(&DRAW_EVENTS).push(format!("{}:after:{device:?}", self.name));
    }
}

/// Customizes `device` with `recorder`, with the stubs scripted to accept the
/// registration.
fn customize_with(
    device: DeviceId,
    recorder: Recorder,
    draw_before: bool,
    draw_after: bool,
) -> Avionics<SimCustomized, OpenGl> {
    *record(&SCRIPT_HANDLE) = Some(fake_handle() as usize);
    Avionics::customize_gl(
        &CustomizeOptions {
            device,
            draw_before,
            draw_after,
        },
        recorder,
    )
    .expect("stubbed registration should be accepted")
}

/// A customized handle for `device` with both draw passes requested.
fn customized(device: DeviceId, name: &'static str) -> Avionics<SimCustomized, OpenGl> {
    customize_with(
        device,
        Recorder {
            name,
            answer: BeforeDraw::default(),
        },
        true,
        true,
    )
}

/// Takes the registration the stub recorded, so a test can inspect it and then call
/// back through it. Every recorded slot points into the handle's delegate box, so a
/// test must keep that handle alive until after its last call-back.
fn captured_customize() -> CustomizeCall {
    record(&LAST_CUSTOMIZE)
        .take()
        .expect("the registration stub should have recorded the struct")
}

#[test]
fn a_customization_fills_only_the_requested_draw_slots() {
    let _guard = serialized();
    reset();
    let address = fake_handle() as usize;
    *record(&SCRIPT_HANDLE) = Some(address);

    let before_only = Avionics::customize_gl(
        &CustomizeOptions {
            device: DeviceId::G1000Mfd,
            draw_before: true,
            draw_after: false,
        },
        Recorder {
            name: "probe",
            answer: BeforeDraw::default(),
        },
    )
    .expect("stubbed registration should be accepted");

    assert_eq!(
        calls(),
        vec!["XPLMRegisterAvionicsCallbacksEx"],
        "customizing is exactly one registration"
    );
    let call = captured_customize();
    assert_eq!(
        call.struct_size,
        mem::size_of::<xplm_sys::XPLMCustomizeAvionics_t>() as c_int,
        "X-Plane reads the struct size to decide which fields exist"
    );
    assert_eq!(call.device_id, DeviceId::G1000Mfd.as_xplm());
    assert!(call.before.is_some(), "the before pass was requested");
    assert!(
        call.after.is_none(),
        "an unrequested pass must stay a null slot, not a callback that does nothing"
    );
    assert_eq!(
        call.filled_input_slots, 0,
        "a delegate that cannot handle input must not have input registered for it"
    );
    assert_ne!(
        call.refcon, 0,
        "a callback that cannot find its delegate is worse than no callback"
    );
    #[cfg(feature = "xplm440")]
    assert_eq!(
        call.content_type,
        xplm_sys::xplm_WindowContentTypeOpenGL as xplm_sys::XPLMWindowContentType,
        "customize_gl is the OpenGL customizer"
    );

    // The handle is a real one for the device we asked about, and says so.
    assert_eq!(unsafe { before_only.handle() } as usize, address);
    assert_eq!(before_only.device(), DeviceId::G1000Mfd);
    let debug = format!("{before_only:?}");
    assert!(
        debug.contains("SimCustomized") && debug.contains("OpenGl"),
        "Debug must say whose device this is and how its screen is drawn, got {debug}"
    );

    // The mirror image: only the after pass.
    drop(before_only);
    let after_only = customize_with(
        DeviceId::Mcdu2,
        Recorder {
            name: "probe",
            answer: BeforeDraw::default(),
        },
        false,
        true,
    );
    let call = captured_customize();
    assert!(call.before.is_none(), "the before pass was not requested");
    assert!(call.after.is_some(), "the after pass was requested");
    assert_eq!(call.device_id, DeviceId::Mcdu2.as_xplm());
    drop(after_only);
}

#[test]
fn a_refused_customization_holds_nothing() {
    let _guard = serialized();
    reset();
    *record(&SCRIPT_HANDLE) = None; // the null refusal

    let refused = Avionics::customize_gl(
        &CustomizeOptions {
            device: DeviceId::Mcdu1,
            draw_before: true,
            draw_after: false,
        },
        Recorder {
            name: "probe",
            answer: BeforeDraw::default(),
        },
    );
    assert!(
        matches!(refused, Err(Error::AlreadyCustomized(DeviceId::Mcdu1))),
        "a null from the registration means this plugin already customizes that device"
    );
    assert_eq!(
        calls(),
        vec!["XPLMRegisterAvionicsCallbacksEx"],
        "a refused registration must be followed by neither an unregistering nor a destroy"
    );
}

#[test]
fn the_draw_trampoline_dispatches_on_the_pass_flag() {
    let _guard = serialized();
    reset();
    let avionics = customized(DeviceId::Mcdu1, "probe");
    let call = captured_customize();
    let before = call.before.expect("both passes were requested");
    let after = call.after.expect("both passes were requested");
    let device = call.device_id;

    // X-Plane says which pass it is calling for, and both slots got the same function,
    // so the flag - not the slot - is what decides which hook runs. The device id it
    // hands a callback is the one we registered, so that is what these calls pass.
    let returned = unsafe { before(device, 1, call.refcon as *mut c_void) };
    assert_eq!(
        *record(&DRAW_EVENTS),
        vec!["probe:before:Mcdu1".to_string()],
        "the before pass must reach before_draw for the device we registered"
    );
    assert_eq!(
        returned, 1,
        "the defaulted answer is to let X-Plane draw, i.e. the SDK's true"
    );

    record(&DRAW_EVENTS).clear();
    let returned = unsafe { after(device, 0, call.refcon as *mut c_void) };
    assert_eq!(
        *record(&DRAW_EVENTS),
        vec!["probe:after:Mcdu1".to_string()],
        "the after pass must reach after_draw"
    );
    assert_eq!(
        returned, 1,
        "the after pass returns nothing meaningful, so report the harmless answer"
    );

    // Any nonzero flag means "before", and any zero means "after": X-Plane is not
    // contractually limited to 0 and 1.
    record(&DRAW_EVENTS).clear();
    unsafe { before(device, 7, call.refcon as *mut c_void) };
    assert_eq!(
        *record(&DRAW_EVENTS),
        vec!["probe:before:Mcdu1".to_string()],
        "a nonzero pass flag is the before pass"
    );
    drop(avionics);
}

#[test]
fn before_draw_decides_whether_x_plane_still_draws() {
    let _guard = serialized();
    reset();
    let suppress = customize_with(
        DeviceId::Gns530_1,
        Recorder {
            name: "probe",
            answer: BeforeDraw::Suppress,
        },
        true,
        false,
    );
    let call = captured_customize();
    let hook = call.before.expect("the before pass was requested");

    assert_eq!(
        unsafe { hook(call.device_id, 1, call.refcon as *mut c_void) },
        0,
        "Suppress must reach X-Plane as its false, or the device draws twice"
    );
    drop(suppress);

    reset();
    let let_draw = customize_with(
        DeviceId::Gns530_1,
        Recorder {
            name: "probe",
            answer: BeforeDraw::LetXPlaneDraw,
        },
        true,
        false,
    );
    let call = captured_customize();
    let hook = call.before.expect("the before pass was requested");
    assert_eq!(
        unsafe { hook(call.device_id, 1, call.refcon as *mut c_void) },
        1,
        "LetXPlaneDraw must reach X-Plane as its true"
    );
    drop(let_draw);
}

#[test]
fn the_refcon_selects_the_delegate_that_registered() {
    let _guard = serialized();
    reset();
    let first = customized(DeviceId::Mcdu1, "first");
    let first_call = captured_customize();
    let second = customized(DeviceId::Gns530_1, "second");
    let second_call = captured_customize();

    assert_ne!(
        first_call.refcon, second_call.refcon,
        "two registrations must not share a delegate slot"
    );
    let first_hook = first_call.before.expect("both requested the before pass");
    let second_hook = second_call.before.expect("both requested the before pass");

    // Both registrations installed the *same* instantiated trampoline, so the only thing
    // that can tell these two delegates apart is the refcon.
    unsafe { first_hook(first_call.device_id, 1, first_call.refcon as *mut c_void) };
    assert_eq!(
        *record(&DRAW_EVENTS),
        vec!["first:before:Mcdu1".to_string()],
        "the first registration must reach its own delegate and its own device"
    );

    record(&DRAW_EVENTS).clear();
    unsafe { second_hook(second_call.device_id, 1, second_call.refcon as *mut c_void) };
    assert_eq!(
        *record(&DRAW_EVENTS),
        vec!["second:before:Gns530_1".to_string()],
        "and the second must not reach the first's delegate"
    );
    drop(first);
    drop(second);
}

#[test]
fn an_argument_we_cannot_name_reaches_no_delegate() {
    let _guard = serialized();
    reset();
    let avionics = customized(DeviceId::Mcdu1, "probe");
    let call = captured_customize();
    let hook = call.before.expect("the before pass was requested");

    // 23 names no built-in device, so there is no `DeviceId` to hand on. Report it and
    // let X-Plane draw: suppressing the device on the strength of a value we cannot
    // identify would turn a confusion into a blank screen.
    assert_eq!(
        unsafe { hook(23, 1, call.refcon as *mut c_void) },
        1,
        "an unrecognized device id must not suppress X-Plane's drawing"
    );
    record(&DRAW_EVENTS).clear();

    // Every registration this module makes names a live delegate, so a null refcon can
    // only be our own bug - and the answer to that is to report it, not to dereference
    // it.
    assert_eq!(
        unsafe { hook(call.device_id, 1, std::ptr::null_mut()) },
        1,
        "a null refcon must not reach a delegate either"
    );
    assert!(
        record(&DRAW_EVENTS).is_empty(),
        "neither unusable argument may reach a delegate, got {:?}",
        record(&DRAW_EVENTS)
    );
    drop(avionics);
}

#[test]
fn dropping_a_customized_handle_unregisters_rather_than_destroys() {
    let _guard = serialized();
    let avionics = customized(DeviceId::Mcdu2, "probe");
    let address = unsafe { avionics.handle() } as usize;
    reset();

    drop(avionics);

    assert_eq!(
        calls(),
        vec!["XPLMUnregisterAvionicsCallbacks"],
        "a customized handle releases exactly the callbacks it registered, and must          never call XPLMDestroyAvionics - the device belongs to X-Plane"
    );
    assert_eq!(
        last_handle(),
        Some(address),
        "the unregistering must name this handle, not some other customization"
    );
}

#[test]
fn a_customized_and_a_borrowed_handle_for_one_device_are_independent() {
    let _guard = serialized();
    reset();
    let borrowed_handle = borrowed();
    let customized_handle = customized(DeviceId::Mcdu1, "probe");
    reset();

    drop(customized_handle);
    assert_eq!(
        calls(),
        vec!["XPLMUnregisterAvionicsCallbacks"],
        "the customization is released by unregistering, which is its own resource"
    );

    SCRIPT_BOUND.store(1, Ordering::SeqCst);
    assert!(
        borrowed_handle.is_bound(),
        "the borrowed handle must still reach X-Plane after the customization went away"
    );
    assert_eq!(borrowed_handle.device(), DeviceId::Mcdu1);

    drop(borrowed_handle);
    assert_eq!(
        calls().last().copied(),
        Some("XPLMIsAvionicsBound"),
        "and releasing the borrowed handle still calls nothing"
    );
}

/// Only meaningful in a debug build, where the same-thread guard exists: the release of
/// a customized handle is the first avionics teardown that calls the SDK, so this is
/// what pins both the wiring and the message it prints.
#[cfg(debug_assertions)]
#[test]
fn dropping_a_customized_handle_on_another_thread_panics_before_unregistering() {
    let _guard = serialized();
    reset();
    let avionics = customized(DeviceId::Mcdu1, "probe");
    // The registration is legitimately in the log by now; what must never appear is the
    // unregistering the guard is supposed to refuse.
    reset();

    // `Avionics` is `!Send`, so reaching another thread needs the kind of `unsafe` a
    // handle stashed in a `static`, or leaked with `Box::into_raw` and reclaimed later,
    // effectively performs.
    struct SendPtr(*mut Avionics<SimCustomized, OpenGl>);
    // SAFETY: test-only stand-in for that pattern; the handle is dropped exactly once,
    // in the spawned thread.
    unsafe impl Send for SendPtr {}
    // Taken through a method, not `raw.0`: a field path in the closure body would
    // capture the `!Send` raw pointer itself instead of the wrapper.
    impl SendPtr {
        fn into_raw(self) -> *mut Avionics<SimCustomized, OpenGl> {
            self.0
        }
    }

    let raw = SendPtr(Box::into_raw(Box::new(avionics)));
    let message = std::thread::spawn(move || {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            drop(unsafe { Box::from_raw(raw.into_raw()) });
        }))
        .err()
        .map(|payload| {
            payload
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| {
                    payload
                        .downcast_ref::<&str>()
                        .map(|text| (*text).to_string())
                })
                .unwrap_or_default()
        })
        .expect("the guard must panic on the spawned thread")
    })
    .join()
    .expect("the guard must panic, not abort the process");

    assert!(
        message.contains("avionics::Avionics (XPLMUnregisterAvionicsCallbacks) must be released"),
        "the panic must name the handle and the call it was about to make, got: {message}"
    );
    assert!(
        message.contains("X-Plane's API is main-thread only"),
        "the panic must say why, got: {message}"
    );
    assert!(
        calls().is_empty(),
        "the guard must fire before the SDK call, not after it, got {:?}",
        calls()
    );
}
