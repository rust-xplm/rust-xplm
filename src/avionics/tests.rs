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
    }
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
    assert_eq!(
        <SimCustomized as Ownership>::RELEASE_CALL,
        Some("XPLMUnregisterAvionicsCallbacks")
    );
    assert_eq!(
        <Created as Ownership>::RELEASE_CALL,
        Some("XPLMDestroyAvionics")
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
