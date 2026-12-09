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
use std::ffi::CStr;
#[cfg(feature = "xplm440")]
use std::ffi::CString;
use std::os::raw::{c_char, c_void};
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
/// One `XPLMCreateAvionics_t`, as the creation stub saw it.
static LAST_CREATE: Mutex<Option<CreateCall>> = Mutex::new(None);
/// The url the `XPLMAvionicsSetURL` stub last received.
#[cfg(feature = "xplm440")]
static LAST_URL: Mutex<Option<String>> = Mutex::new(None);
/// The script the `XPLMAvionicsInjectScript` stub last received.
#[cfg(feature = "xplm440")]
static LAST_SCRIPT: Mutex<Option<String>> = Mutex::new(None);
/// The ignore-cache flag the refresh stub last received.
#[cfg(feature = "xplm440")]
static LAST_IGNORE_CACHE: Mutex<Option<c_int>> = Mutex::new(None);
/// Every `xplane.<name>` registration, in the order they were made.
#[cfg(feature = "xplm440")]
static BROWSER_FUNCTIONS: Mutex<Vec<RegisteredFunction>> = Mutex::new(Vec::new());
/// The text each `XPLMReturnString` call was handed, and the address the stub answered with.
/// Both are needed: the contract is that a browser callback returns the host's pointer
/// rather than a pointer to a buffer of its own, which is only checkable if the host's
/// addresses are recorded. Clearing them invalidates any pointer a test still holds, so
/// dereference one before the next `reset`.
#[cfg(feature = "xplm440")]
static RETURNED_JSON: Mutex<Vec<String>> = Mutex::new(Vec::new());
#[cfg(feature = "xplm440")]
static HOST_POINTERS: Mutex<Vec<usize>> = Mutex::new(Vec::new());
/// The host's own memory: every string `XPLMReturnString` was given, kept alive so the
/// pointers handed back stay readable while a test looks at them.
#[cfg(feature = "xplm440")]
static HOST_ANSWERS: Mutex<Vec<CString>> = Mutex::new(Vec::new());
/// What the page callbacks and JS hook recorded, in the order they arrived.
#[cfg(feature = "xplm440")]
static BROWSER_EVENTS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The page-lifecycle slots of a created device, as X-Plane receives them.
#[cfg(feature = "xplm440")]
type LoadFinishedFn =
    Option<unsafe extern "C" fn(xplm_sys::XPLMAvionicsID, *const c_char, *mut c_void)>;
/// The load-error slot, whose description X-Plane says may be null.
#[cfg(feature = "xplm440")]
type LoadErrorFn = Option<
    unsafe extern "C" fn(xplm_sys::XPLMAvionicsID, *const c_char, *const c_char, *mut c_void),
>;

/// One `XPLMAvionicsAddBrowserFunction`, as the stub saw it. The `refcon` is this crate's
/// registration record, so a test calling back through a slot has to pass the pair.
#[cfg(feature = "xplm440")]
#[derive(Clone)]
struct RegisteredFunction {
    name: String,
    function: xplm_sys::XPLMAvionicsBrowserCallback_f,
    refcon: usize,
}
/// Which delegate's draw hooks ran, as `"<delegate>:<pass>:<device>"`.
static DRAW_EVENTS: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// Which delegate's input hooks ran, as `"<delegate>:<hook>:<what was delivered>"`.
static INPUT_EVENTS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// A callback slot exactly as X-Plane receives it. Recorded as a callable pointer so a
/// test can invoke the trampoline *through* the function pointer a registration installed
/// rather than by calling the Rust function, which is what makes the assertions about
/// dispatch, argument decoding and `refcon` mean something.
type DrawHook = Option<unsafe extern "C" fn(xplm_sys::XPLMDeviceID, c_int, *mut c_void) -> c_int>;
/// The SDK's four click slots: screen and bezel, left button and right button.
type MouseFn =
    Option<unsafe extern "C" fn(c_int, c_int, xplm_sys::XPLMMouseStatus, *mut c_void) -> c_int>;
/// The two wheel slots.
type WheelFn = Option<unsafe extern "C" fn(c_int, c_int, c_int, c_int, *mut c_void) -> c_int>;
/// The two cursor slots.
type CursorFn =
    Option<unsafe extern "C" fn(c_int, c_int, *mut c_void) -> xplm_sys::XPLMCursorStatus>;
/// The keyboard slot.
type KeyboardFn = Option<
    unsafe extern "C" fn(c_char, xplm_sys::XPLMKeyFlags, c_char, *mut c_void, c_int) -> c_int,
>;

/// One recorded input slot, callable with the arguments X-Plane gives that shape. The
/// four shapes are four variants because that is all the tests can know: nothing in a
/// callback's arguments says which slot was called.
#[derive(Copy, Clone)]
enum InputSlot {
    Mouse(unsafe extern "C" fn(c_int, c_int, xplm_sys::XPLMMouseStatus, *mut c_void) -> c_int),
    Wheel(unsafe extern "C" fn(c_int, c_int, c_int, c_int, *mut c_void) -> c_int),
    Cursor(unsafe extern "C" fn(c_int, c_int, *mut c_void) -> xplm_sys::XPLMCursorStatus),
    Keyboard(
        unsafe extern "C" fn(c_char, xplm_sys::XPLMKeyFlags, c_char, *mut c_void, c_int) -> c_int,
    ),
}

impl InputSlot {
    fn mouse(slot: MouseFn) -> Self {
        InputSlot::Mouse(slot.expect("a customization registers all nine input slots"))
    }

    fn wheel(slot: WheelFn) -> Self {
        InputSlot::Wheel(slot.expect("a customization registers all nine input slots"))
    }

    fn cursor(slot: CursorFn) -> Self {
        InputSlot::Cursor(slot.expect("a customization registers all nine input slots"))
    }

    fn keyboard(slot: KeyboardFn) -> Self {
        InputSlot::Keyboard(slot.expect("a customization registers all nine input slots"))
    }

    /// Calls the trampoline this slot holds the way X-Plane would, with arguments this
    /// crate can name, and reports the answer as an `int` - which is what a cursor
    /// status already is.
    ///
    /// # Safety
    ///
    /// `refcon` must be this registration's, i.e. point at a delegate that is still alive.
    unsafe fn call_like_xplane(self, refcon: *mut c_void) -> i32 {
        match self {
            InputSlot::Mouse(hook) => unsafe { hook(3, 4, xplm_sys::xplm_MouseDown as _, refcon) },
            InputSlot::Wheel(hook) => unsafe { hook(3, 4, 0, 1, refcon) },
            InputSlot::Cursor(hook) => unsafe { hook(3, 4, refcon) },
            InputSlot::Keyboard(hook) => unsafe {
                hook(
                    b'a' as c_char,
                    xplm_sys::xplm_DownFlag as _,
                    xplm_sys::XPLM_VK_A as c_char,
                    refcon,
                    0,
                )
            },
        }
    }

    /// The answer a *null* slot of this shape gives X-Plane: the event is not ours, and
    /// the cursor is X-Plane's to choose. Every input hook's default must produce exactly
    /// this, or registering a callback for a delegate that handles no input would change
    /// how the simulator behaves.
    fn neutral(self) -> i32 {
        match self {
            InputSlot::Cursor(_) => xplm_sys::xplm_CursorDefault as i32,
            _ => 0,
        }
    }
}

/// The screen draw slot of a created device, as X-Plane receives it.
type ScreenDrawFn = Option<unsafe extern "C" fn(*mut c_void)>;
/// The bezel draw slot, with the ambient tint X-Plane suggests.
type BezelDrawFn = Option<unsafe extern "C" fn(f32, f32, f32, *mut c_void)>;
/// The brightness slot - the one a created device may leave null on purpose.
type BrightnessFn = Option<unsafe extern "C" fn(f32, f32, f32, *mut c_void) -> f32>;

/// One `XPLMCreateAvionics_t`, as the creation stub saw it.
///
/// The two identity strings are copied out: they point into `CString`s the caller drops
/// when `create_gl` returns, so recording the pointers would record dangling memory by
/// the time a test looks at them.
#[derive(Clone)]
struct CreateCall {
    struct_size: c_int,
    screen: (c_int, c_int),
    bezel: (c_int, c_int),
    screen_offset: (c_int, c_int),
    draw_on_demand: c_int,
    screen_draw: ScreenDrawFn,
    bezel_draw: BezelDrawFn,
    brightness: BrightnessFn,
    bezel_click: MouseFn,
    bezel_right_click: MouseFn,
    bezel_scroll: WheelFn,
    bezel_cursor: CursorFn,
    screen_touch: MouseFn,
    screen_right_touch: MouseFn,
    screen_scroll: WheelFn,
    screen_cursor: CursorFn,
    keyboard: KeyboardFn,
    device_id: String,
    device_name: String,
    refcon: usize,
    #[cfg(feature = "xplm440")]
    content_type: xplm_sys::XPLMWindowContentType,
    #[cfg(feature = "xplm440")]
    window_with_chrome: c_int,
    #[cfg(feature = "xplm440")]
    browser_finished: LoadFinishedFn,
    #[cfg(feature = "xplm440")]
    browser_error: LoadErrorFn,
}

impl CreateCall {
    /// How many of the SDK's nine input slots were non-null. The per-slot assertions
    /// belong to the customization tests, which drive them; here what matters is that a
    /// created device gets the same nine trampolines.
    fn filled_input_slots(&self) -> usize {
        [
            self.bezel_click.is_some(),
            self.bezel_right_click.is_some(),
            self.bezel_scroll.is_some(),
            self.bezel_cursor.is_some(),
            self.screen_touch.is_some(),
            self.screen_right_touch.is_some(),
            self.screen_scroll.is_some(),
            self.screen_cursor.is_some(),
            self.keyboard.is_some(),
        ]
        .iter()
        .filter(|filled| **filled)
        .count()
    }
}

/// A registration's arguments, with the slots that matter for assertions.
///
/// `refcon` is a `usize` rather than a pointer because this lives in a `Mutex` and a raw
/// pointer is not `Send`; function pointers are, so the callback slots stay callable.
#[derive(Copy, Clone)]
struct CustomizeCall {
    struct_size: c_int,
    device_id: xplm_sys::XPLMDeviceID,
    before: DrawHook,
    after: DrawHook,
    refcon: usize,
    // The SDK's nine input slots, under the names it gives them: a callback is not told
    // which slot called it, so a test has to call back through the particular slot it is
    // testing to see which hook the trampoline reaches.
    bezel_click: MouseFn,
    bezel_right_click: MouseFn,
    bezel_scroll: WheelFn,
    bezel_cursor: CursorFn,
    screen_touch: MouseFn,
    screen_right_touch: MouseFn,
    screen_scroll: WheelFn,
    screen_cursor: CursorFn,
    keyboard: KeyboardFn,
    #[cfg(feature = "xplm440")]
    content_type: xplm_sys::XPLMWindowContentType,
}

impl CustomizeCall {
    /// The nine input slots, named for the `DeviceInput` hook each one answers.
    fn input_slots(&self) -> [(&'static str, InputSlot); 9] {
        [
            ("screen_mouse", InputSlot::mouse(self.screen_touch)),
            (
                "screen_right_mouse",
                InputSlot::mouse(self.screen_right_touch),
            ),
            ("bezel_mouse", InputSlot::mouse(self.bezel_click)),
            (
                "bezel_right_mouse",
                InputSlot::mouse(self.bezel_right_click),
            ),
            ("screen_scroll", InputSlot::wheel(self.screen_scroll)),
            ("bezel_scroll", InputSlot::wheel(self.bezel_scroll)),
            ("screen_cursor", InputSlot::cursor(self.screen_cursor)),
            ("bezel_cursor", InputSlot::cursor(self.bezel_cursor)),
            ("keyboard", InputSlot::keyboard(self.keyboard)),
        ]
    }

    /// How many of the nine input slots were non-null. A slot left null here is one X-Plane
    /// would never ask us about.
    fn filled_input_slots(&self) -> usize {
        [
            self.bezel_click.is_some(),
            self.bezel_right_click.is_some(),
            self.bezel_scroll.is_some(),
            self.bezel_cursor.is_some(),
            self.screen_touch.is_some(),
            self.screen_right_touch.is_some(),
            self.screen_scroll.is_some(),
            self.screen_cursor.is_some(),
            self.keyboard.is_some(),
        ]
        .iter()
        .filter(|filled| **filled)
        .count()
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
    *record(&LAST_CREATE) = None;
    record(&DRAW_EVENTS).clear();
    record(&INPUT_EVENTS).clear();
    #[cfg(feature = "xplm440")]
    {
        *record(&LAST_URL) = None;
        *record(&LAST_SCRIPT) = None;
        *record(&LAST_IGNORE_CACHE) = None;
        record(&BROWSER_FUNCTIONS).clear();
        record(&RETURNED_JSON).clear();
        record(&HOST_POINTERS).clear();
        record(&HOST_ANSWERS).clear();
        record(&BROWSER_EVENTS).clear();
    }
    SCRIPT_BOUND.store(0, Ordering::SeqCst);
    SCRIPT_POPUP_VISIBLE.store(0, Ordering::SeqCst);
    SCRIPT_POPPED_OUT.store(0, Ordering::SeqCst);
    SCRIPT_HAS_FOCUS.store(0, Ordering::SeqCst);
}

/// Moves `value` onto another thread and drops it there, returning the panic message the
/// same-thread guard produced.
///
/// `#[should_panic]` inspects the test thread and would pass silently on a panic elsewhere,
/// so the capture is explicit. The boxing and the `Send` wrapper stand in for the real
/// mistake the guard exists for: a `!Send` handle stashed behind `unsafe` (in a `static`, in
/// a leaked box) and released wherever a callback happened to arrive.
#[cfg(debug_assertions)]
fn drop_on_another_thread<T: 'static>(value: T) -> String {
    struct SendPtr<T>(*mut T);
    // SAFETY: a test-only stand-in for that pattern; the value is dropped exactly once, in
    // the spawned thread.
    unsafe impl<T> Send for SendPtr<T> {}
    // Taken through a method, not `raw.0`: a field path in the closure body would capture
    // the `!Send` raw pointer itself instead of the wrapper.
    impl<T> SendPtr<T> {
        fn into_raw(self) -> *mut T {
            self.0
        }
    }

    let raw = SendPtr(Box::into_raw(Box::new(value)));
    std::thread::spawn(move || {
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
    .expect("the guard must panic, not abort the process")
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
    *record(&LAST_CUSTOMIZE) = Some(CustomizeCall {
        struct_size: params.structSize,
        device_id: params.deviceId,
        before: params.drawCallbackBefore,
        after: params.drawCallbackAfter,
        refcon: params.refcon as usize,
        bezel_click: params.bezelClickCallback,
        bezel_right_click: params.bezelRightClickCallback,
        bezel_scroll: params.bezelScrollCallback,
        bezel_cursor: params.bezelCursorCallback,
        screen_touch: params.screenTouchCallback,
        screen_right_touch: params.screenRightTouchCallback,
        screen_scroll: params.screenScrollCallback,
        screen_cursor: params.screenCursorCallback,
        keyboard: params.keyboardCallback,
        #[cfg(feature = "xplm440")]
        content_type: params.contentType,
    });
    let scripted = *record(&SCRIPT_HANDLE);
    scripted
        .map(|address| address as *mut c_void)
        .unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
pub unsafe extern "C" fn XPLMCreateAvionicsEx(
    in_params: *mut xplm_sys::XPLMCreateAvionics_t,
) -> xplm_sys::XPLMAvionicsID {
    record(&CALLS).push("XPLMCreateAvionicsEx");
    let params = unsafe { &*in_params };
    // Both strings are copied here for the reason in `CreateCall`; a null would be this
    // crate's bug, and is recorded as text no valid id could be rather than dereferenced.
    let string_of = |pointer: *const c_char| {
        if pointer.is_null() {
            "<null>".to_string()
        } else {
            unsafe { CStr::from_ptr(pointer) }
                .to_string_lossy()
                .into_owned()
        }
    };
    *record(&LAST_CREATE) = Some(CreateCall {
        struct_size: params.structSize,
        screen: (params.screenWidth, params.screenHeight),
        bezel: (params.bezelWidth, params.bezelHeight),
        screen_offset: (params.screenOffsetX, params.screenOffsetY),
        draw_on_demand: params.drawOnDemand,
        screen_draw: params.drawCallback,
        bezel_draw: params.bezelDrawCallback,
        brightness: params.brightnessCallback,
        bezel_click: params.bezelClickCallback,
        bezel_right_click: params.bezelRightClickCallback,
        bezel_scroll: params.bezelScrollCallback,
        bezel_cursor: params.bezelCursorCallback,
        screen_touch: params.screenTouchCallback,
        screen_right_touch: params.screenRightTouchCallback,
        screen_scroll: params.screenScrollCallback,
        screen_cursor: params.screenCursorCallback,
        keyboard: params.keyboardCallback,
        device_id: string_of(params.deviceID),
        device_name: string_of(params.deviceName),
        refcon: params.refcon as usize,
        #[cfg(feature = "xplm440")]
        content_type: params.contentType,
        #[cfg(feature = "xplm440")]
        window_with_chrome: params.windowWithChrome,
        #[cfg(feature = "xplm440")]
        browser_finished: params.browserLoadFinishedFunc,
        #[cfg(feature = "xplm440")]
        browser_error: params.browserLoadErrorFunc,
    });
    let scripted = *record(&SCRIPT_HANDLE);
    scripted
        .map(|address| address as *mut c_void)
        .unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
pub unsafe extern "C" fn XPLMAvionicsNeedsDrawing(in_handle: xplm_sys::XPLMAvionicsID) {
    saw("XPLMAvionicsNeedsDrawing", in_handle);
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

/// Copies a C string out of a stub argument. They all point into a caller's frame that is
/// gone by the time a test looks at them, so recording the pointer would record rubble.
#[cfg(feature = "xplm440")]
fn copied(pointer: *const c_char) -> Option<String> {
    (!pointer.is_null()).then(|| {
        unsafe { CStr::from_ptr(pointer) }
            .to_string_lossy()
            .into_owned()
    })
}

#[cfg(feature = "xplm440")]
#[no_mangle]
pub unsafe extern "C" fn XPLMAvionicsSetURL(
    in_avionics_id: xplm_sys::XPLMAvionicsID,
    in_url: *const c_char,
) {
    saw("XPLMAvionicsSetURL", in_avionics_id);
    *record(&LAST_URL) = copied(in_url);
}

#[cfg(feature = "xplm440")]
#[no_mangle]
pub unsafe extern "C" fn XPLMAvionicsRefresh(
    in_avionics_id: xplm_sys::XPLMAvionicsID,
    in_ignore_cache: c_int,
) {
    saw("XPLMAvionicsRefresh", in_avionics_id);
    *record(&LAST_IGNORE_CACHE) = Some(in_ignore_cache);
}

#[cfg(feature = "xplm440")]
#[no_mangle]
pub unsafe extern "C" fn XPLMAvionicsInjectScript(
    in_avionics_id: xplm_sys::XPLMAvionicsID,
    in_script: *const c_char,
) {
    saw("XPLMAvionicsInjectScript", in_avionics_id);
    *record(&LAST_SCRIPT) = copied(in_script);
}

#[cfg(feature = "xplm440")]
#[no_mangle]
pub unsafe extern "C" fn XPLMAvionicsAddBrowserFunction(
    in_avionics_id: xplm_sys::XPLMAvionicsID,
    in_name: *const c_char,
    in_function: xplm_sys::XPLMAvionicsBrowserCallback_f,
    in_refcon: *mut c_void,
) {
    saw("XPLMAvionicsAddBrowserFunction", in_avionics_id);
    record(&BROWSER_FUNCTIONS).push(RegisteredFunction {
        name: copied(in_name).unwrap_or_default(),
        function: in_function,
        refcon: in_refcon as usize,
    });
}

#[cfg(feature = "xplm440")]
#[no_mangle]
pub unsafe extern "C" fn XPLMReturnString(in_string: *const c_char) -> *const c_char {
    let text = CString::new(copied(in_string).unwrap_or_default())
        .expect("a copy of a string that was just NUL-terminated");
    // Moving the `CString` into the arena keeps its allocation, so this address stays good.
    let answer = text.as_ptr();
    record(&RETURNED_JSON).push(String::from_utf8_lossy(text.as_bytes()).into_owned());
    record(&HOST_POINTERS).push(answer as usize);
    record(&HOST_ANSWERS).push(text);
    answer
}

/// The address the host gave for the most recent `XPLMReturnString` call.
#[cfg(feature = "xplm440")]
fn host_answer() -> usize {
    *record(&HOST_POINTERS)
        .last()
        .expect("the host stub should have recorded an answer")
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
        // The 4.3 addition, and the reason `24` follows `19`: asserted as a value rather
        // than a successor, because a device filling that gap later is exactly what a
        // `last + 1` would get wrong.
        #[cfg(feature = "xplm430")]
        (DeviceId::Mcdu3, 24),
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
fn the_third_mcdu_exists_only_on_a_build_with_the_feature_that_declares_it() {
    // X-Plane added the third Airbus MCDU in 4.3, so this is the one device whose Rust
    // name depends on this crate's features rather than on the simulator - and the case
    // that decides what `ALL` means, since a feature set is a compile-time promise.
    #[cfg(feature = "xplm430")]
    {
        // Against the SDK's own constant rather than the literal the test above uses:
        // the point here is that this variant *is* `xplm_device_MCDU_3`, not merely a
        // variant that happens to be 24.
        assert_eq!(
            DeviceId::Mcdu3.as_xplm(),
            xplm_sys::xplm_device_MCDU_3 as xplm_sys::XPLMDeviceID,
            "the id is the SDK's constant, not ours to count"
        );
        assert_eq!(
            DeviceId::from_xplm(24),
            Some(DeviceId::Mcdu3),
            "4.3's newest device must survive the round trip like any other"
        );
    }
    #[cfg(not(feature = "xplm430"))]
    {
        assert_eq!(
            DeviceId::from_xplm(24),
            None,
            "a device this build was not compiled to know is not a device"
        );
        assert!(
            DeviceId::ALL.iter().all(|device| device.as_xplm() != 24),
            "`ALL` must not list a device this build cannot name"
        );
    }
}

#[test]
fn a_device_id_outside_the_enumeration_is_none() {
    // 23 is a hole X-Plane itself leaves (the Airbus MCDU 3 is 24, not 20), so an
    // in-range value genuinely can name nothing, and a made-up high value must not
    // wrap into a real device either. The 4.3 device is the test above's business;
    // every value here stays a hole whatever the features.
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

// No input hook is overridden, which is exactly what a delegate that only draws does.
// `a_delegate_that_overrides_no_input_gives_x_plane_its_own_answer` is about this impl.
impl DeviceInput for Recorder {}

/// A delegate whose hooks are all the trait defaults, so the defaults' answers - the
/// rheostat for brightness, nothing at all for drawing - are what a test sees.
#[derive(Default)]
struct BlankCanvas;

impl ScreenDraw for BlankCanvas {}

impl DeviceInput for BlankCanvas {}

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
        call.filled_input_slots(),
        9,
        "a customization answers all nine input callbacks, because its delegate can"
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

    // And neither pass: that is a customization on input alone, which is a real
    // registration rather than a wasted one.
    let input_only = customize_with(
        DeviceId::PrimusMfd1,
        Recorder {
            name: "probe",
            answer: BeforeDraw::default(),
        },
        false,
        false,
    );
    let call = captured_customize();
    assert!(
        call.before.is_none() && call.after.is_none(),
        "neither draw pass was requested"
    );
    assert_eq!(
        call.filled_input_slots(),
        9,
        "no draw pass means an input-only customization, not a null registration"
    );
    drop(input_only);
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

// ---- Input hooks on a customized device ------------------------------

/// A point the way these tests write one: `(12,34)`.
fn at(position: Point<i32>) -> String {
    format!("({},{})", position.x(), position.y())
}

/// A delegate that records every hook X-Plane reaches and answers from a script, so both
/// halves of a callback can be asserted: what it was given, and what it sent back.
///
/// It implements both delegate families - `BuiltinDelegate` and `ScreenDrawDelegate` - so
/// the same recording delegate can be driven on a customized and on a created handle, and
/// its `BuiltinDraw` hooks are the trait defaults.
#[derive(Default)]
struct Listener {
    name: &'static str,
    answer: EventDisposition,
    pointer: Cursor,
    ratio: f32,
}

impl ScreenDraw for Listener {
    fn screen_draw(&mut self) {
        record(&DRAW_EVENTS).push(format!("{}:screen", self.name));
    }

    fn bezel_draw(&mut self, ambient: [f32; 3]) {
        record(&DRAW_EVENTS).push(format!(
            "{}:bezel:{}/{}/{}",
            self.name, ambient[0], ambient[1], ambient[2]
        ));
    }

    fn brightness(&mut self, input: &BrightnessInput) -> f32 {
        record(&DRAW_EVENTS).push(format!(
            "{}:brightness:{}/{}/{}",
            self.name, input.rheo, input.ambient, input.bus_volts_ratio
        ));
        self.ratio
    }
}

impl BuiltinDraw for Listener {}

impl DeviceInput for Listener {
    fn screen_mouse(&mut self, event: MouseEvent) -> EventDisposition {
        record(&INPUT_EVENTS).push(format!(
            "{}:screen_mouse:{:?}@{}",
            self.name,
            event.action(),
            at(event.position())
        ));
        self.answer
    }

    fn screen_right_mouse(&mut self, event: MouseEvent) -> EventDisposition {
        record(&INPUT_EVENTS).push(format!(
            "{}:screen_right_mouse:{:?}@{}",
            self.name,
            event.action(),
            at(event.position())
        ));
        self.answer
    }

    fn bezel_mouse(&mut self, event: MouseEvent) -> EventDisposition {
        record(&INPUT_EVENTS).push(format!(
            "{}:bezel_mouse:{:?}@{}",
            self.name,
            event.action(),
            at(event.position())
        ));
        self.answer
    }

    fn bezel_right_mouse(&mut self, event: MouseEvent) -> EventDisposition {
        record(&INPUT_EVENTS).push(format!(
            "{}:bezel_right_mouse:{:?}@{}",
            self.name,
            event.action(),
            at(event.position())
        ));
        self.answer
    }

    fn screen_scroll(&mut self, event: ScrollEvent) -> EventDisposition {
        record(&INPUT_EVENTS).push(format!(
            "{}:screen_scroll:x={} y={}@{}",
            self.name,
            event.scroll_x(),
            event.scroll_y(),
            at(event.position())
        ));
        self.answer
    }

    fn bezel_scroll(&mut self, event: ScrollEvent) -> EventDisposition {
        record(&INPUT_EVENTS).push(format!(
            "{}:bezel_scroll:x={} y={}@{}",
            self.name,
            event.scroll_x(),
            event.scroll_y(),
            at(event.position())
        ));
        self.answer
    }

    fn screen_cursor(&mut self, position: Point<i32>) -> Cursor {
        record(&INPUT_EVENTS).push(format!("{}:screen_cursor:{}", self.name, at(position)));
        self.pointer
    }

    fn bezel_cursor(&mut self, position: Point<i32>) -> Cursor {
        record(&INPUT_EVENTS).push(format!("{}:bezel_cursor:{}", self.name, at(position)));
        self.pointer
    }

    fn keyboard(&mut self, event: KeyEvent, losing_focus: bool) -> EventDisposition {
        record(&INPUT_EVENTS).push(format!(
            "{}:keyboard:{:?} char={:?} losing={}",
            self.name,
            event.key(),
            event.char(),
            losing_focus
        ));
        self.answer
    }
}

/// Customizes `device` with a `Listener`, with the answers a delegate gives scripted
/// rather than defaulted.
fn listening_with(
    device: DeviceId,
    name: &'static str,
    answer: EventDisposition,
    pointer: Cursor,
) -> Avionics<SimCustomized, OpenGl> {
    *record(&SCRIPT_HANDLE) = Some(fake_handle() as usize);
    Avionics::customize_gl(
        &CustomizeOptions {
            device,
            draw_before: true,
            draw_after: true,
        },
        Listener {
            name,
            answer,
            pointer,
            ..Listener::default()
        },
    )
    .expect("stubbed registration should be accepted")
}

/// The same, with every answer the trait default.
fn listening(device: DeviceId, name: &'static str) -> Avionics<SimCustomized, OpenGl> {
    listening_with(device, name, EventDisposition::default(), Cursor::default())
}

#[test]
fn every_input_slot_gets_its_own_function() {
    let _guard = serialized();
    reset();
    let avionics = customized(DeviceId::Mcdu1, "probe");
    let call = captured_customize();

    // The two draw slots may share one function, because that callback is told which pass
    // X-Plane is calling it for. No input callback is told which slot called it, so these
    // must not: four identical pointers would deliver screen, bezel and both buttons to
    // whichever hook happened to be compiled first.
    assert_eq!(
        call.before.map(|hook| hook as usize),
        call.after.map(|hook| hook as usize),
        "one trampoline serves both draw passes, since the flag says which is meant"
    );
    let mut addresses: Vec<usize> = [
        call.screen_touch
            .map(|hook| hook as usize)
            .expect("screen_mouse registered"),
        call.screen_right_touch
            .map(|hook| hook as usize)
            .expect("screen_right_mouse registered"),
        call.bezel_click
            .map(|hook| hook as usize)
            .expect("bezel_mouse registered"),
        call.bezel_right_click
            .map(|hook| hook as usize)
            .expect("bezel_right_mouse registered"),
        call.screen_scroll
            .map(|hook| hook as usize)
            .expect("screen_scroll registered"),
        call.bezel_scroll
            .map(|hook| hook as usize)
            .expect("bezel_scroll registered"),
        call.screen_cursor
            .map(|hook| hook as usize)
            .expect("screen_cursor registered"),
        call.bezel_cursor
            .map(|hook| hook as usize)
            .expect("bezel_cursor registered"),
        call.keyboard
            .map(|hook| hook as usize)
            .expect("keyboard registered"),
    ]
    .into_iter()
    .collect();
    let registered = addresses.len();
    addresses.sort_unstable();
    addresses.dedup();
    assert_eq!(
        addresses.len(),
        registered,
        "each input slot needs its own function: X-Plane never says which slot it called"
    );
    drop(avionics);
}

#[test]
fn each_mouse_slot_reaches_its_own_hook() {
    let _guard = serialized();
    reset();
    let avionics = listening(DeviceId::Mcdu1, "probe");
    let call = captured_customize();
    let refcon = call.refcon as *mut c_void;

    let slots = [
        (call.screen_touch, "screen_mouse"),
        (call.screen_right_touch, "screen_right_mouse"),
        (call.bezel_click, "bezel_mouse"),
        (call.bezel_right_click, "bezel_right_mouse"),
    ];
    for (slot, hook) in slots {
        record(&INPUT_EVENTS).clear();
        let down = slot.expect("a customization registers all nine input slots");
        let returned = unsafe { down(12, 34, xplm_sys::xplm_MouseDown as _, refcon) };
        assert_eq!(
            *record(&INPUT_EVENTS),
            vec![format!("probe:{hook}:Down@(12,34)")],
            "{hook} must be reached by its own slot and by no other"
        );
        assert_eq!(
            returned, 0,
            "{hook}'s default answer must be X-Plane's false: the event is not ours"
        );
    }

    // The three statuses X-Plane sends become the three actions a delegate can ask about.
    for (status, action) in [
        (xplm_sys::xplm_MouseDown, "Down"),
        (xplm_sys::xplm_MouseDrag, "Drag"),
        (xplm_sys::xplm_MouseUp, "Up"),
    ] {
        record(&INPUT_EVENTS).clear();
        let touch = call
            .screen_touch
            .expect("a customization registers all nine input slots");
        unsafe { touch(1, 2, status as _, refcon) };
        assert_eq!(
            *record(&INPUT_EVENTS),
            vec![format!("probe:screen_mouse:{action}@(1,2)")],
            "the status must reach the hook as the action it names"
        );
    }
    drop(avionics);
}

#[test]
fn an_input_hook_reaches_the_delegate_that_registered_it() {
    let _guard = serialized();
    reset();
    let first = listening(DeviceId::Mcdu1, "first");
    let first_call = captured_customize();
    let second = listening(DeviceId::Gns530_1, "second");
    let second_call = captured_customize();

    // Both registrations installed the same instantiated trampoline, so as for the draw
    // hooks the only thing that can tell these two delegates apart is the refcon.
    let first_touch = first_call
        .screen_touch
        .expect("a customization registers all nine input slots");
    let second_touch = second_call
        .screen_touch
        .expect("a customization registers all nine input slots");

    unsafe {
        first_touch(
            1,
            1,
            xplm_sys::xplm_MouseDown as _,
            first_call.refcon as *mut c_void,
        )
    };
    assert_eq!(
        *record(&INPUT_EVENTS),
        vec!["first:screen_mouse:Down@(1,1)".to_string()],
        "the first registration must reach its own delegate"
    );

    record(&INPUT_EVENTS).clear();
    unsafe {
        second_touch(
            1,
            1,
            xplm_sys::xplm_MouseDown as _,
            second_call.refcon as *mut c_void,
        )
    };
    assert_eq!(
        *record(&INPUT_EVENTS),
        vec!["second:screen_mouse:Down@(1,1)".to_string()],
        "and the second must not reach the first's delegate"
    );
    drop(first);
    drop(second);
}

#[test]
fn a_consumed_event_is_x_planes_true() {
    let _guard = serialized();
    reset();
    let avionics = listening_with(
        DeviceId::Gns530_1,
        "probe",
        EventDisposition::Consume,
        Cursor::default(),
    );
    let call = captured_customize();
    let refcon = call.refcon as *mut c_void;

    // The polarity is the thing most likely to be got backwards here: these callbacks
    // return true to consume, and one wrong answer makes every click double up.
    let touch = call
        .screen_touch
        .expect("a customization registers all nine input slots");
    assert_eq!(
        unsafe { touch(0, 0, xplm_sys::xplm_MouseUp as _, refcon) },
        1,
        "a consumed click must reach X-Plane as its true"
    );

    let scroll = call
        .bezel_scroll
        .expect("a customization registers all nine input slots");
    assert_eq!(
        unsafe { scroll(0, 0, 0, 1, refcon) },
        1,
        "a consumed wheel notch must reach X-Plane as its true"
    );

    let key = call
        .keyboard
        .expect("a customization registers all nine input slots");
    assert_eq!(
        unsafe {
            key(
                b'a' as c_char,
                xplm_sys::xplm_DownFlag as _,
                xplm_sys::XPLM_VK_A as c_char,
                refcon,
                0,
            )
        },
        1,
        "a consumed keystroke must reach X-Plane as its true"
    );
    drop(avionics);
}

#[test]
fn the_scroll_trampoline_maps_the_axis() {
    let _guard = serialized();
    reset();
    let avionics = listening(DeviceId::Cdu739_1, "probe");
    let call = captured_customize();
    let refcon = call.refcon as *mut c_void;

    // X-Plane numbers the axes instead of naming them: 0 is the vertical wheel, 1 the
    // horizontal one. Which field the click count lands in is exactly the mapping a
    // caller would otherwise have to second-guess, so it is pinned per slot.
    for (slot, hook) in [
        (call.screen_scroll, "screen_scroll"),
        (call.bezel_scroll, "bezel_scroll"),
    ] {
        let wheel = slot.expect("a customization registers all nine input slots");
        for (axis, expected) in [(0, "x=0 y=3"), (1, "x=3 y=0")] {
            record(&INPUT_EVENTS).clear();
            let returned = unsafe { wheel(5, 6, axis, 3, refcon) };
            assert_eq!(
                *record(&INPUT_EVENTS),
                vec![format!("probe:{hook}:{expected}@(5,6)")],
                "wheel {axis} must arrive as {expected}: X-Plane says the axis only by number"
            );
            assert_eq!(returned, 0, "{hook}'s default answer is to propagate");
        }
    }
    drop(avionics);
}

#[test]
fn the_cursor_slots_report_the_delegates_cursor() {
    let _guard = serialized();
    reset();
    let avionics = listening_with(
        DeviceId::Cdu739_1,
        "probe",
        EventDisposition::default(),
        Cursor::None,
    );
    let call = captured_customize();
    let refcon = call.refcon as *mut c_void;

    for (slot, hook) in [
        (call.screen_cursor, "screen_cursor"),
        (call.bezel_cursor, "bezel_cursor"),
    ] {
        record(&INPUT_EVENTS).clear();
        let over = slot.expect("a customization registers all nine input slots");
        assert_eq!(
            unsafe { over(7, 8, refcon) },
            xplm_sys::xplm_CursorHidden as xplm_sys::XPLMCursorStatus,
            "the cursor the delegate chose must reach X-Plane as X-Plane's own code"
        );
        assert_eq!(
            *record(&INPUT_EVENTS),
            vec![format!("probe:{hook}:(7,8)")],
            "{hook} must see where the pointer is, since that is all it has to go on"
        );
    }
    drop(avionics);
}

#[test]
fn the_keyboard_trampoline_decodes_the_keystroke_and_the_focus_flag() {
    let _guard = serialized();
    reset();
    let avionics = listening(DeviceId::Mcdu1, "probe");
    let call = captured_customize();
    let key = call
        .keyboard
        .expect("a customization registers all nine input slots");
    let refcon = call.refcon as *mut c_void;

    // The same decoding a plugin window's key callback does - which is what sharing
    // `KeyEvent` is for - plus the flag that says this is the last keystroke before
    // X-Plane takes the keyboard back. A window never sees that one; a device must.
    for (losing_focus, expected) in [(0, false), (1, true)] {
        record(&INPUT_EVENTS).clear();
        let returned = unsafe {
            key(
                b'a' as c_char,
                xplm_sys::xplm_DownFlag as _,
                xplm_sys::XPLM_VK_A as c_char,
                refcon,
                losing_focus,
            )
        };
        assert_eq!(
            *record(&INPUT_EVENTS),
            vec![format!("probe:keyboard:A char=Some('a') losing={expected}")],
            "the keystroke must arrive decoded and {expected} must be what losing_focus said"
        );
        assert_eq!(returned, 0, "the default keyboard answer is to propagate");
    }
    drop(avionics);
}

#[test]
fn a_delegate_that_overrides_no_input_gives_x_plane_its_own_answer() {
    let _guard = serialized();
    reset();
    // `Recorder` implements `DeviceInput` without overriding one hook, which is what every
    // delegate that only draws does. Since a customization registers all nine callbacks
    // anyway, each of these answers must be exactly what X-Plane got before this plugin
    // existed - otherwise drawing over a device would silently take over its input.
    let avionics = customized(DeviceId::Mcdu1, "probe");
    let call = captured_customize();
    let refcon = call.refcon as *mut c_void;

    for (name, slot) in call.input_slots() {
        assert_eq!(
            unsafe { slot.call_like_xplane(refcon) },
            slot.neutral(),
            "{name} must answer for a delegate that has no opinion the way a null slot does"
        );
    }
    assert!(
        record(&DRAW_EVENTS).is_empty(),
        "an input callback must not reach a draw hook, got {:?}",
        record(&DRAW_EVENTS)
    );
    drop(avionics);
}

#[test]
fn an_unusable_input_argument_reaches_no_delegate() {
    let _guard = serialized();
    reset();
    let avionics = listening(DeviceId::Mcdu1, "probe");
    let call = captured_customize();

    // A null `refcon` can only be this crate's own bug, and no slot may dereference it:
    // every one reports it and falls back to X-Plane's own answer.
    for (name, slot) in call.input_slots() {
        assert_eq!(
            unsafe { slot.call_like_xplane(std::ptr::null_mut()) },
            slot.neutral(),
            "a null refcon must not reach a delegate through {name}"
        );
    }
    assert!(
        record(&INPUT_EVENTS).is_empty(),
        "no slot may reach a delegate on a null refcon, got {:?}",
        record(&INPUT_EVENTS)
    );

    // A mouse status outside down/drag/up is not one X-Plane sends, and there is no event
    // to build from it - the click goes to X-Plane rather than being swallowed.
    let touch = call
        .screen_touch
        .expect("a customization registers all nine input slots");
    assert_eq!(
        unsafe { touch(1, 1, 99, call.refcon as *mut c_void) },
        0,
        "an unknown mouse status must propagate rather than consume a click"
    );

    // And a keystroke this crate cannot name: neither up nor down, then an unrecognized
    // virtual key. X-Plane can still do something with either.
    let key = call
        .keyboard
        .expect("a customization registers all nine input slots");
    let refcon = call.refcon as *mut c_void;
    assert_eq!(
        unsafe { key(b'a' as c_char, 0, xplm_sys::XPLM_VK_A as c_char, refcon, 0) },
        0,
        "a keystroke with no direction flag must propagate"
    );
    assert_eq!(
        unsafe { key(b'?' as c_char, xplm_sys::xplm_DownFlag as _, 0, refcon, 0,) },
        0,
        "an unrecognized virtual key must propagate"
    );
    assert!(
        record(&INPUT_EVENTS).is_empty(),
        "neither unusable argument may reach a delegate, got {:?}",
        record(&INPUT_EVENTS)
    );
    drop(avionics);
}

// ---- Creating a device ------------------------------------------------

/// A created device's options, with only the identity interesting: 200x150 in a 240x190
/// bezel, drawn every frame, X-Plane in charge of brightness.
fn create_options(device_id: &str) -> ScreenCreateOptions {
    ScreenCreateOptions {
        geometry: DeviceGeometry {
            screen: Size::from_wh(200, 150),
            bezel: Size::from_wh(240, 190),
            screen_offset: Point::from_xy(20, 20),
        },
        draw_on_demand: false,
        brightness: BrightnessControl::default(),
        device_id: device_id.to_string(),
        device_name: format!("{device_id} panel unit"),
        // The one field that only exists from 4.4 on, named explicitly rather than
        // defaulted so the literal stays honest about what a device is created with.
        #[cfg(feature = "xplm440")]
        window_with_chrome: false,
    }
}

/// Creates a device with the stubs scripted to accept it.
fn created<D: ScreenDrawDelegate>(
    options: ScreenCreateOptions,
    delegate: D,
) -> Avionics<Created, OpenGl> {
    *record(&SCRIPT_HANDLE) = Some(fake_handle() as usize);
    Avionics::create_gl(&options, delegate).expect("stubbed creation should be accepted")
}

/// A created device whose delegate records everything: draws, brightness and input.
fn created_listening(device_id: &str, name: &'static str) -> Avionics<Created, OpenGl> {
    created(
        create_options(device_id),
        Listener {
            name,
            ..Listener::default()
        },
    )
}

/// Takes the creation struct the stub recorded.
fn captured_create() -> CreateCall {
    record(&LAST_CREATE)
        .take()
        .expect("the creation stub should have recorded the struct")
}

#[test]
fn a_created_device_fills_the_creation_struct() {
    let _guard = serialized();
    reset();
    let mut options = create_options("com.example.gauge");
    options.draw_on_demand = true;
    #[cfg(feature = "xplm440")]
    {
        options.window_with_chrome = true;
    }
    let device = created(options, BlankCanvas);

    assert_eq!(
        calls(),
        vec!["XPLMCreateAvionicsEx"],
        "creating a device is exactly one call"
    );
    let call = captured_create();
    assert_eq!(
        call.struct_size,
        mem::size_of::<xplm_sys::XPLMCreateAvionics_t>() as c_int,
        "X-Plane reads the struct size to decide which fields exist"
    );
    assert_eq!(
        call.screen,
        (200, 150),
        "the screen size must reach the two fields it names"
    );
    assert_eq!(
        call.bezel,
        (240, 190),
        "the bezel size must not be mistaken for the screen's"
    );
    assert_eq!(
        call.screen_offset,
        (20, 20),
        "where the screen sits in the bezel is its own pair of fields"
    );
    assert_eq!(
        call.draw_on_demand, 1,
        "on-demand drawing is the SDK's true"
    );
    assert_eq!(
        call.device_id, "com.example.gauge",
        "the id is what an aircraft's OBJ file has to match, so it must arrive verbatim"
    );
    assert_eq!(
        call.device_name, "com.example.gauge panel unit",
        "and so must the name shown to the user"
    );
    assert!(
        call.screen_draw.is_some() && call.bezel_draw.is_some(),
        "a created device's screen and bezel are this plugin's to draw, so neither slot may be null"
    );
    assert_eq!(
        call.filled_input_slots(),
        9,
        "a created device answers the same nine input callbacks a customization does"
    );
    assert_ne!(
        call.refcon, 0,
        "a callback that cannot find its delegate is worse than no callback"
    );
    #[cfg(feature = "xplm440")]
    {
        assert_eq!(
            call.content_type,
            xplm_sys::xplm_WindowContentTypeOpenGL as xplm_sys::XPLMWindowContentType,
            "create_gl is the OpenGL constructor"
        );
        assert_eq!(
            call.window_with_chrome, 1,
            "windowWithChrome is the SDK's true"
        );
    }
    // Whatever handle X-Plane handed back is the one the value carries, and the one every
    // later call - including the destroy - will name.
    let address = unsafe { device.handle() };
    assert!(
        !address.is_null(),
        "a created handle's pointer is X-Plane's, not ours"
    );
    drop(device);

    // The other setting of both flags, so a default is seen to be a choice.
    let every_frame = created(create_options("com.example.every_frame"), BlankCanvas);
    let call = captured_create();
    assert_eq!(
        call.draw_on_demand, 0,
        "a device that is not on demand is redrawn every frame"
    );
    #[cfg(feature = "xplm440")]
    assert_eq!(
        call.window_with_chrome, 0,
        "the default keeps the chrome inside the bezel"
    );
    drop(every_frame);
}

#[test]
fn brightness_is_the_one_slot_where_null_is_not_the_default() {
    let _guard = serialized();
    reset();

    // X-Plane's own brightness model is not something this crate can call, so "the
    // simulator decides" has to be the null callback rather than a callback that answers
    // with something of ours.
    let simulator = created(
        ScreenCreateOptions {
            brightness: BrightnessControl::Simulator,
            ..create_options("com.example.simulator")
        },
        Listener {
            name: "probe",
            ratio: 0.25,
            ..Listener::default()
        },
    );
    let call = captured_create();
    assert!(
        call.brightness.is_none(),
        "with the simulator in charge no brightness callback may be installed"
    );
    drop(simulator);

    let ours = created(
        ScreenCreateOptions {
            brightness: BrightnessControl::Delegate,
            ..create_options("com.example.delegate")
        },
        Listener {
            name: "probe",
            ratio: 0.25,
            ..Listener::default()
        },
    );
    let call = captured_create();
    assert!(
        call.brightness.is_some(),
        "with the delegate in charge the slot must hold the trampoline"
    );
    drop(ours);
}

#[test]
fn the_brightness_hook_hands_over_all_three_readings() {
    let _guard = serialized();
    reset();
    let device = created(
        ScreenCreateOptions {
            brightness: BrightnessControl::Delegate,
            ..create_options("com.example.readings")
        },
        Listener {
            name: "probe",
            ratio: 0.25,
            ..Listener::default()
        },
    );
    let call = captured_create();
    let brightness = call.brightness.expect("the delegate controls brightness");

    // The bus ratio arrives as X-Plane measures it, including the -1 that means "not
    // bound", because a brightness model multiplies these three.
    let answer = unsafe { brightness(0.5, 0.125, -1.0, call.refcon as *mut c_void) };
    assert_eq!(
        *record(&DRAW_EVENTS),
        vec!["probe:brightness:0.5/0.125/-1".to_string()],
        "rheo, ambient and bus ratio must arrive in the order the SDK passes them"
    );
    assert_eq!(
        answer, 0.25,
        "the ratio the delegate answers with is the one X-Plane must display"
    );
    drop(device);

    // A delegate that does not override `brightness` follows the rheostat, which is what a
    // plain instrument does.
    reset();
    let plain = created(
        ScreenCreateOptions {
            brightness: BrightnessControl::Delegate,
            ..create_options("com.example.plain")
        },
        BlankCanvas,
    );
    let call = captured_create();
    let brightness = call.brightness.expect("the delegate controls brightness");
    assert_eq!(
        unsafe { brightness(0.75, 0.5, 1.0, call.refcon as *mut c_void) },
        0.75,
        "the defaulted answer is the rheostat value"
    );
    drop(plain);
}

#[test]
fn the_screen_and_bezel_hooks_reach_the_delegate() {
    let _guard = serialized();
    reset();
    let device = created_listening("com.example.draws", "probe");
    let call = captured_create();
    let refcon = call.refcon as *mut c_void;

    let screen = call
        .screen_draw
        .expect("a created device's screen is drawn by its delegate");
    let bezel = call.bezel_draw.expect("and so is its bezel");

    unsafe { screen(refcon) };
    assert_eq!(
        *record(&DRAW_EVENTS),
        vec!["probe:screen".to_string()],
        "screen_draw must reach the delegate this registration named"
    );

    record(&DRAW_EVENTS).clear();
    unsafe { bezel(0.5, 0.25, 0.125, refcon) };
    assert_eq!(
        *record(&DRAW_EVENTS),
        vec!["probe:bezel:0.5/0.25/0.125".to_string()],
        "the suggested ambient tint must arrive as the three components X-Plane gave"
    );

    // The nine input slots are the same trampolines as a customization's, so a created
    // device answers input through the hooks its delegate already implements.
    record(&DRAW_EVENTS).clear();
    let touch = call
        .screen_touch
        .expect("a created device registers the input slots too");
    assert_eq!(
        unsafe { touch(3, 4, xplm_sys::xplm_MouseDrag as _, refcon) },
        0,
        "the input defaults propagate here exactly as they do on a customization"
    );
    assert_eq!(
        *record(&INPUT_EVENTS),
        vec!["probe:screen_mouse:Drag@(3,4)".to_string()],
        "and they reach the created device's own delegate"
    );
    assert!(
        record(&DRAW_EVENTS).is_empty(),
        "an input callback must not reach a draw hook"
    );
    drop(device);
}

#[test]
fn an_unusable_device_id_is_refused_before_the_call() {
    let _guard = serialized();
    reset();

    // X-Plane accepts any string and says nothing; the consequence is a device no aircraft
    // can show, so every rule the header states is checked here instead.
    let cases = [
        (String::new(), "must not be empty"),
        (
            "a".repeat(MAX_DEVICE_ID_BYTES + 1),
            "must be at most 64 bytes",
        ),
        (
            "com.example my.gauge".to_string(),
            "must not contain whitespace",
        ),
        (
            "com.example\tgauge".to_string(),
            "must not contain whitespace",
        ),
        (
            "com.example\0gauge".to_string(),
            "must not contain a NUL byte",
        ),
    ];
    for (id, reason) in cases {
        let refused = Avionics::create_gl(&create_options(&id), BlankCanvas);
        assert!(
            matches!(&refused, Err(Error::InvalidDeviceId(text)) if *text == reason),
            "an id that {reason} must be refused with that reason, got {refused:?}"
        );
        assert!(
            calls().is_empty(),
            "a refused id must never reach X-Plane, which accepted it as [{id}]"
        );
    }

    // The limit itself is inclusive, and 64 bytes of ASCII is what it counts.
    let at_limit = "a".repeat(MAX_DEVICE_ID_BYTES);
    let device = created(create_options(&at_limit), BlankCanvas);
    assert_eq!(captured_create().device_id, at_limit);
    assert_eq!(device.device_id(), at_limit.as_str());
    drop(device);
}

#[test]
fn a_refused_creation_holds_nothing_to_destroy() {
    let _guard = serialized();
    reset();
    *record(&SCRIPT_HANDLE) = None; // the null refusal

    let refused = Avionics::create_gl(&create_options("com.example.refused"), BlankCanvas);
    assert!(
        matches!(refused, Err(Error::CreateFailed)),
        "a null from the creation call is X-Plane refusing the device"
    );
    assert_eq!(
        calls(),
        vec!["XPLMCreateAvionicsEx"],
        "a device that was never created must not be destroyed, and nothing else is owed"
    );
}

#[test]
fn dropping_a_created_handle_destroys_rather_than_unregisters() {
    let _guard = serialized();
    let device = created_listening("com.example.teardown", "probe");
    let address = unsafe { device.handle() } as usize;
    reset();

    drop(device);

    assert_eq!(
        calls(),
        vec!["XPLMDestroyAvionics"],
        "a created handle releases the device itself - the one provenance that does - \
         and must not merely unregister callbacks"
    );
    assert_eq!(
        last_handle(),
        Some(address),
        "the destroy must name this device, not another of the plugin's"
    );
}

#[test]
fn needs_drawing_names_this_devices_handle() {
    let _guard = serialized();
    let device = created_listening("com.example.ondemand", "probe");
    let address = unsafe { device.handle() } as usize;
    reset();

    device.needs_drawing();

    assert_eq!(calls(), vec!["XPLMAvionicsNeedsDrawing"]);
    assert_eq!(
        last_handle(),
        Some(address),
        "the refresh request must be for this device"
    );
    drop(device);
}

#[test]
fn a_created_device_is_named_by_the_strings_it_was_given() {
    let _guard = serialized();
    reset();
    let device = created(create_options("com.example.named"), BlankCanvas);

    assert_eq!(device.device_id(), "com.example.named");
    assert_eq!(device.device_name(), "com.example.named panel unit");
    // The handle's copy, not the `CString`s the call used: those are gone by now.
    let debug = format!("{device:?}");
    assert!(
        debug.contains("Created") && debug.contains("OpenGl"),
        "Debug must say whose device this is and how its screen is drawn, got {debug}"
    );
    assert!(
        debug.contains("com.example.named"),
        "a created device has no DeviceId, so its Debug must carry what it is called, got {debug}"
    );
    drop(device);
}

// ---- Panel graphics (`xplm440`) -------------------------------------

/// Everything about the 4.4 panel-graphics content lives in one gated module rather than
/// behind a `#[cfg]` on each of a dozen tests: below that feature the marker, both
/// constructors and their `Debug` strings do not exist at all.
#[cfg(feature = "xplm440")]
mod panel_graphics {
    use super::*;

    /// Customizes `device` through the panel-graphics constructor, with the stubs scripted
    /// to accept the registration.
    fn panel_customized(
        device: DeviceId,
        name: &'static str,
    ) -> Avionics<SimCustomized, PanelGraphics> {
        *record(&SCRIPT_HANDLE) = Some(fake_handle() as usize);
        Avionics::customize_panel_graphics(
            &CustomizeOptions {
                device,
                draw_before: true,
                draw_after: true,
            },
            // The same delegate `customize_with` registers, so the only difference left to
            // assert on is the constructor that was called.
            Recorder {
                name,
                answer: BeforeDraw::default(),
            },
        )
        .expect("stubbed panel-graphics registration should be accepted")
    }

    /// Creates a panel-graphics device with `options`, with the stubs scripted to accept
    /// it.
    fn panel_created(
        options: ScreenCreateOptions,
        name: &'static str,
    ) -> Avionics<Created, PanelGraphics> {
        *record(&SCRIPT_HANDLE) = Some(fake_handle() as usize);
        Avionics::create_panel_graphics(
            &options,
            Listener {
                name,
                ..Listener::default()
            },
        )
        .expect("stubbed panel-graphics creation should be accepted")
    }

    /// The pair this unit keeps promising: the two non-browser contents differ in the
    /// `contentType` int and nothing else, so every other field of the same registration
    /// must come out identical.
    #[test]
    fn a_panel_graphics_customization_differs_only_in_the_renderer() {
        let _guard = serialized();
        reset();

        let gl = customize_with(
            DeviceId::Cdu815_1,
            Recorder {
                name: "probe",
                answer: BeforeDraw::default(),
            },
            true,
            true,
        );
        let opengl = captured_customize();
        drop(gl);

        let panel = panel_customized(DeviceId::Cdu815_1, "probe");
        let graphics = captured_customize();

        assert_eq!(
            graphics.content_type,
            xplm_sys::xplm_WindowContentTypePanelGraphics as xplm_sys::XPLMWindowContentType,
            "customize_panel_graphics is the panel-graphics customizer"
        );
        assert_ne!(
            opengl.content_type, graphics.content_type,
            "the two constructors must not be the same call under another name"
        );
        assert_eq!(
            graphics.struct_size, opengl.struct_size,
            "the same struct is sent either way"
        );
        assert_eq!(
            graphics.device_id, opengl.device_id,
            "and it names the same device"
        );
        assert_eq!(
            (graphics.before.is_some(), graphics.after.is_some()),
            (opengl.before.is_some(), opengl.after.is_some()),
            "both passes are requested the same way"
        );
        assert_eq!(
            graphics.filled_input_slots(),
            opengl.filled_input_slots(),
            "the same nine input slots, because the same delegate answers them"
        );
        assert_ne!(
            graphics.refcon, 0,
            "a callback that cannot find its delegate is worse than no callback"
        );
        let debug = format!("{panel:?}");
        assert!(
            debug.contains("SimCustomized") && debug.contains("PanelGraphics"),
            "Debug must say whose device this is and how its screen is drawn, got {debug}"
        );

        // Releasing it unregisters, exactly as the OpenGL customization does: the content
        // marker says how the screen is drawn, the ownership marker says what the drop owes.
        let address = unsafe { panel.handle() } as usize;
        reset();
        drop(panel);
        assert_eq!(calls(), vec!["XPLMUnregisterAvionicsCallbacks"]);
        assert_eq!(last_handle(), Some(address));
    }

    /// A panel-graphics device is created from the same options and gets the same callbacks
    /// as an OpenGL one, so this checks the fields that would silently be wrong if
    /// `create_panel_graphics` grew its own idea of a device.
    #[test]
    fn a_panel_graphics_device_is_created_from_the_shared_options() {
        let _guard = serialized();
        reset();

        let device = panel_created(
            ScreenCreateOptions {
                draw_on_demand: true,
                brightness: BrightnessControl::Delegate,
                window_with_chrome: true,
                ..create_options("com.example.eicas")
            },
            "probe",
        );
        let call = captured_create();

        assert_eq!(
            call.content_type,
            xplm_sys::xplm_WindowContentTypePanelGraphics as xplm_sys::XPLMWindowContentType,
            "the renderer is the only thing that distinguishes this from create_gl"
        );
        assert_eq!(
            call.struct_size,
            mem::size_of::<xplm_sys::XPLMCreateAvionics_t>() as c_int,
            "X-Plane reads the struct size to decide which fields exist"
        );
        assert_eq!(call.screen, (200, 150), "the screen size comes through");
        assert_eq!(call.bezel, (240, 190), "so does the bezel's");
        assert_eq!(call.screen_offset, (20, 20), "and the screen's place in it");
        assert_eq!(
            call.draw_on_demand, 1,
            "the on-demand flag is shared with the OpenGL constructor"
        );
        assert_eq!(
            call.window_with_chrome, 1,
            "and so is 4.4's chrome flag, which is where both constructors read it"
        );
        assert_eq!(call.device_id, "com.example.eicas");
        assert_eq!(call.device_name, "com.example.eicas panel unit");
        assert!(
            call.screen_draw.is_some() && call.bezel_draw.is_some(),
            "a panel-graphics screen is still this plugin's to draw, so neither slot is null"
        );
        assert!(
            call.brightness.is_some(),
            "the brightness choice is not the renderer's business either"
        );
        assert_eq!(
            call.filled_input_slots(),
            9,
            "the same nine input slots as every other non-browser content"
        );

        // The delegate is reached through the same trampolines, which is the whole point of
        // sharing them: the content marker picks the renderer, not the callback plumbing.
        let refcon = call.refcon as *mut c_void;
        let screen = call
            .screen_draw
            .expect("the screen is drawn by the delegate");
        unsafe { screen(refcon) };
        assert_eq!(
            *record(&DRAW_EVENTS),
            vec!["probe:screen".to_string()],
            "screen_draw must reach the delegate this constructor named"
        );

        record(&DRAW_EVENTS).clear();
        let touch = call
            .screen_touch
            .expect("a panel-graphics device answers input too");
        assert_eq!(
            unsafe { touch(3, 4, xplm_sys::xplm_MouseDrag as _, refcon) },
            0,
            "the input defaults propagate here as they do on an OpenGL device"
        );
        assert_eq!(
            *record(&INPUT_EVENTS),
            vec!["probe:screen_mouse:Drag@(3,4)".to_string()],
            "and they reach this device's own delegate"
        );
        drop(device);
    }

    /// The one method whose availability is decided by content rather than by ownership:
    /// `PluginDrawn for PanelGraphics` is what makes a redraw request mean something here.
    #[test]
    fn a_panel_graphics_screen_can_be_asked_to_repaint() {
        let _guard = serialized();
        let device = panel_created(create_options("com.example.ondemand"), "probe");
        let address = unsafe { device.handle() } as usize;
        reset();

        device.needs_drawing();

        assert_eq!(calls(), vec!["XPLMAvionicsNeedsDrawing"]);
        assert_eq!(
            last_handle(),
            Some(address),
            "the refresh request must be for this device"
        );
        assert_eq!(device.device_id(), "com.example.ondemand");
        assert_eq!(device.device_name(), "com.example.ondemand panel unit");
        let debug = format!("{device:?}");
        assert!(
            debug.contains("Created") && debug.contains("PanelGraphics"),
            "Debug must name the content, not assume every created device is OpenGL, got {debug}"
        );
        drop(device);
    }

    /// A panel-graphics device is a created device, so releasing it destroys it - and only
    /// it. Two contents, two handles, two teardowns that must not cross.
    #[test]
    fn dropping_a_panel_graphics_handle_destroys_only_that_device() {
        let _guard = serialized();
        let panel = panel_created(create_options("com.example.panel"), "panel");
        let gl = created(create_options("com.example.opengl"), BlankCanvas);
        let panel_address = unsafe { panel.handle() } as usize;
        let gl_address = unsafe { gl.handle() } as usize;
        reset();

        drop(gl);
        assert_eq!(
            calls(),
            vec!["XPLMDestroyAvionics"],
            "releasing the OpenGL handle must destroy the OpenGL device"
        );
        assert_eq!(
            last_handle(),
            Some(gl_address),
            "and must not guess which device this plugin made"
        );

        reset();
        drop(panel);
        assert_eq!(calls(), vec!["XPLMDestroyAvionics"]);
        assert_eq!(last_handle(), Some(panel_address));
    }

    /// The id rules belong to creation, not to one content's constructor: a bad id must be
    /// refused here too, and before X-Plane sees anything.
    #[test]
    fn a_panel_graphics_device_id_is_checked_like_any_other() {
        let _guard = serialized();
        reset();

        let refused =
            Avionics::create_panel_graphics(&create_options("com.example my.gauge"), BlankCanvas);
        // The reason string is shared with what `check_device_id` promises.
        const WHITESPACE: &str = "must not contain whitespace";
        let refused = refused.expect_err("a whitespace id must be refused");
        assert!(
            matches!(&refused, Error::InvalidDeviceId(text) if *text == WHITESPACE),
            "a panel-graphics constructor must apply the same id rules, got {refused:?}"
        );
        assert!(
            calls().is_empty(),
            "a refused id must never reach X-Plane, got {:?}",
            calls()
        );

        *record(&SCRIPT_HANDLE) = None; // the null refusal
        let refused =
            Avionics::create_panel_graphics(&create_options("com.example.refused"), BlankCanvas);
        assert!(
            matches!(refused, Err(Error::CreateFailed)),
            "a null from the creation call is X-Plane refusing the device"
        );
        assert_eq!(
            calls(),
            vec!["XPLMCreateAvionicsEx"],
            "a device that was never created must not be destroyed"
        );
    }
}

// ---- Web views (`xplm440`) ------------------------------------------

/// The browser content type in all its parts - marker, delegate, options, page methods and
/// the JS closures - none of which exist on a build without `xplm440`.
#[cfg(feature = "xplm440")]
mod browser {
    use super::*;

    /// A delegate that records the page callbacks it is given. A web view's `xplane.*` calls
    /// are closures rather than hooks, so nothing here scripts those.
    #[derive(Default)]
    struct Page;

    impl BrowserLoad for Page {
        fn page_finished(&mut self, url: &str) {
            record(&BROWSER_EVENTS).push(format!("finished:{url}"));
        }

        fn page_failed(&mut self, url: &str, error: Option<&str>) {
            record(&BROWSER_EVENTS).push(format!("failed:{url}:{}", error.unwrap_or("<none>")));
        }
    }

    /// A handler that records the call under `label` and answers with `answer`. The label is
    /// the point: it says which of a device's names ran, which is what a plugin author gets to
    /// decide instead of parsing the payload.
    fn handler(label: &'static str, answer: Option<&'static str>) -> Box<JsHandler> {
        Box::new(move |_avionics, json| {
            record(&BROWSER_EVENTS).push(format!("{label}:{json}"));
            answer.map(str::to_string)
        })
    }

    /// A value whose only job is to say, in the same log the SDK stubs write to, when the
    /// closure holding it is dropped. That is what makes the ordering of a destroy and a
    /// closure's death observable in one list.
    struct Dropped(&'static str);

    impl Drop for Dropped {
        fn drop(&mut self) {
            record(&CALLS).push(self.0);
        }
    }

    /// Options for a 480x320 web view, with only the identity and the page interesting.
    fn browser_options(device_id: &str) -> BrowserCreateOptions {
        BrowserCreateOptions {
            geometry: DeviceGeometry {
                screen: Size::from_wh(480, 320),
                bezel: Size::from_wh(520, 360),
                screen_offset: Point::from_xy(20, 20),
            },
            url: None,
            window_with_chrome: false,
            device_id: device_id.to_string(),
            device_name: format!("{device_id} page"),
        }
    }

    /// Creates a web view with the stubs scripted to accept it.
    fn created_browser(options: BrowserCreateOptions) -> Avionics<Created, Browser> {
        *record(&SCRIPT_HANDLE) = Some(fake_handle() as usize);
        Avionics::create_browser(&options, Page).expect("stubbed creation should be accepted")
    }

    /// The registrations the stub recorded, oldest first.
    fn registrations() -> Vec<RegisteredFunction> {
        record(&BROWSER_FUNCTIONS).clone()
    }

    /// Calls back through one registration, as a page calling `xplane.<name>(json)` would.
    fn call_js(
        device: &Avionics<Created, Browser>,
        registered: &RegisteredFunction,
        json: &str,
    ) -> *const c_char {
        let json = CString::new(json).expect("a test payload with no NUL byte");
        let function = registered
            .function
            .expect("the stub recorded the slot X-Plane was given");
        // `handle()` is an `unsafe fn`, and this block is what says the call is sound: it is a
        // live handle this test owns.
        let answer = unsafe {
            function(
                device.handle(),
                json.as_ptr(),
                registered.refcon as *mut c_void,
            )
        };
        assert!(
            !answer.is_null(),
            "a browser function must answer with a pointer X-Plane accepts"
        );
        answer
    }

    fn text_of(pointer: *const c_char) -> String {
        unsafe { CStr::from_ptr(pointer) }
            .to_string_lossy()
            .into_owned()
    }

    fn events() -> Vec<String> {
        record(&BROWSER_EVENTS).clone()
    }

    fn returned() -> Vec<String> {
        record(&RETURNED_JSON).clone()
    }

    /// The null-slot pattern is the whole design of this content type, so it is asserted as
    /// one thing: X-Plane draws the screen and the web view takes the pointer, so the only
    /// callbacks a web view has are the two page ones.
    #[test]
    fn a_web_view_installs_the_page_callbacks_and_nothing_else() {
        let _guard = serialized();
        reset();
        let device = created_browser(BrowserCreateOptions {
            url: Some("https://example.invalid/checklist.html".to_string()),
            window_with_chrome: true,
            ..browser_options("com.example.checklist")
        });

        assert_eq!(
            calls(),
            vec!["XPLMCreateAvionicsEx", "XPLMAvionicsSetURL"],
            "creating a web view is one creation, plus the url it was given"
        );
        let call = captured_create();
        assert_eq!(
            call.content_type,
            xplm_sys::xplm_WindowContentTypeBrowser as xplm_sys::XPLMWindowContentType,
            "create_browser is the web-view constructor"
        );
        assert_eq!(
            call.struct_size,
            mem::size_of::<xplm_sys::XPLMCreateAvionics_t>() as c_int,
            "X-Plane reads the struct size to decide which fields exist"
        );
        assert_eq!(
            call.screen,
            (480, 320),
            "the page is sampled into a screen this big"
        );
        assert_eq!(call.bezel, (520, 360), "and covers a bezel this big");
        assert_eq!(call.screen_offset, (20, 20), "at this place in it");
        assert_eq!(call.window_with_chrome, 1);
        assert_eq!(call.device_id, "com.example.checklist");
        assert_eq!(call.device_name, "com.example.checklist page");
        assert_eq!(
            *record(&LAST_URL),
            Some("https://example.invalid/checklist.html".to_string()),
            "the url is applied straight after creation, which the SDK says is safe"
        );
        assert_eq!(
            call.draw_on_demand, 0,
            "there is no repainting of ours to defer, so the flag stays at the SDK's default"
        );
        assert!(
            call.screen_draw.is_none() && call.bezel_draw.is_none(),
            "X-Plane draws a web view, so neither draw slot may hold a callback"
        );
        assert!(
            call.brightness.is_none(),
            "and its brightness is not ours to model"
        );
        assert_eq!(
            call.filled_input_slots(),
            0,
            "the web view takes the pointer and keyboard itself, so no input slot is filled"
        );
        assert!(
            call.browser_finished.is_some() && call.browser_error.is_some(),
            "the two page callbacks are the only slots this content installs"
        );
        assert_ne!(
            call.refcon, 0,
            "a callback that cannot find its delegate is worse than no callback"
        );
        drop(device);
    }

    #[test]
    fn a_web_view_created_without_a_url_loads_nothing() {
        let _guard = serialized();
        reset();
        let device = created_browser(browser_options("com.example.empty"));

        assert_eq!(
            calls(),
            vec!["XPLMCreateAvionicsEx"],
            "no url in the options must mean no navigation at all"
        );
        assert_eq!(*record(&LAST_URL), None);
        drop(device);
    }

    #[test]
    fn the_page_callbacks_reach_the_delegate() {
        let _guard = serialized();
        reset();
        let device = created_browser(browser_options("com.example.page"));
        let call = captured_create();
        let refcon = call.refcon as *mut c_void;
        let handle = unsafe { device.handle() };
        let url = CString::new("https://example.invalid/a.html").expect("a test url");

        let finished = call
            .browser_finished
            .expect("the load-finished slot is installed");
        unsafe { finished(handle, url.as_ptr(), refcon) };
        assert_eq!(
            events(),
            vec!["finished:https://example.invalid/a.html".to_string()],
            "page_finished must see the url X-Plane named"
        );

        // Both shapes of the description, because the header says the pointer may be null.
        record(&BROWSER_EVENTS).clear();
        let failed = call
            .browser_error
            .expect("the load-error slot is installed");
        let reason = CString::new("TLS handshake failed").expect("a test message");
        unsafe { failed(handle, url.as_ptr(), reason.as_ptr(), refcon) };
        unsafe { failed(handle, url.as_ptr(), std::ptr::null(), refcon) };
        assert_eq!(
            events(),
            vec![
                "failed:https://example.invalid/a.html:TLS handshake failed".to_string(),
                // `None` rather than an empty string: the null is X-Plane saying it has
                // nothing to report, and a plugin has to be able to tell that apart.
                "failed:https://example.invalid/a.html:<none>".to_string(),
            ]
        );
        drop(device);
    }

    /// The reason a JS function is a closure: X-Plane's callback is not told which name the
    /// page called, so one name, one closure is what lets a device answer them distinctly.
    #[test]
    fn each_name_runs_the_closure_registered_for_it() {
        let _guard = serialized();
        reset();
        let mut device = created_browser(browser_options("com.example.page"));
        device
            .add_js_function("altitude", handler("altitude", Some("4200")))
            .expect("a plain name should be accepted");
        device
            .add_js_function("log", handler("log", None))
            .expect("a second plain name should be accepted");
        let registered = registrations();
        assert_eq!(registered.len(), 2);

        let altitude = call_js(&device, &registered[0], "\"feet\"");
        let log = call_js(&device, &registered[1], "{\"line\":\"flaps set\"}");

        assert_eq!(
            events(),
            vec![
                "altitude:\"feet\"".to_string(),
                "log:{\"line\":\"flaps set\"}".to_string(),
            ],
            "each call must run its own closure, and the payload must arrive as the page sent it"
        );
        assert_eq!(
            text_of(altitude),
            "4200",
            "that closure's answer is what its Promise resolves to"
        );
        assert_eq!(
            text_of(log),
            "null",
            "and a closure with no answer resolves to null"
        );
        // One dispatcher for the whole namespace, one record per name: that is the mechanism
        // the last two assertions depend on.
        let slot = |entry: &RegisteredFunction| entry.function.map(|function| function as usize);
        assert_eq!(
            slot(&registered[0]),
            slot(&registered[1]),
            "both names share one dispatcher"
        );
        assert_ne!(
            registered[0].refcon, registered[1].refcon,
            "and each carries its own record, which is what tells the dispatcher apart"
        );
        drop(device);
    }

    #[test]
    fn the_closure_sees_the_device_x_plane_is_calling_about() {
        let _guard = serialized();
        reset();
        let mut device = created_browser(browser_options("com.example.id"));
        let expected = unsafe { device.handle() } as usize;
        device
            .add_js_function("ask", move |_avionics, _json| {
                // Nothing but the device and the JSON reaches a JS call, so this is as much
                // identity as a plugin can be given - and it is the value `handle()` returns.
                let same = _avionics as usize == expected;
                record(&BROWSER_EVENTS).push(if same {
                    "id:this device".to_string()
                } else {
                    "id:some other device".to_string()
                });
                None
            })
            .expect("a plain name should be accepted");
        let registered = registrations().pop().expect("one registration");

        call_js(&device, &registered, "{}");

        assert_eq!(
            events(),
            vec!["id:this device".to_string()],
            "the device handed to the closure must be the one the handle names"
        );
        drop(device);
    }

    /// The `XPLMReturnString` contract, both halves: what X-Plane is given, and whose pointer
    /// it is given.
    #[test]
    fn a_page_call_answers_from_x_planes_buffer() {
        let _guard = serialized();
        reset();
        let mut device = created_browser(browser_options("com.example.page"));
        device
            .add_js_function(
                "getAltitude",
                handler("getAltitude", Some("{\"alt\":4200}")),
            )
            .expect("a plain name should be accepted");
        let registered = registrations()
            .pop()
            .expect("the registration should have been recorded");
        assert_eq!(
            registered.name, "getAltitude",
            "the name reaches X-Plane verbatim"
        );

        let answer = call_js(&device, &registered, "{\"units\":\"feet\"}");

        assert_eq!(
            text_of(answer),
            "{\"alt\":4200}",
            "the closure's answer is what the page's Promise resolves to"
        );
        assert_eq!(
            answer as usize,
            host_answer(),
            "the pointer must be the one X-Plane gave us, never a buffer of our own"
        );
        assert_eq!(
            returned(),
            vec!["{\"alt\":4200}".to_string()],
            "and the text goes to XPLMReturnString exactly once per call"
        );
        drop(device);
    }

    #[test]
    fn a_closure_that_returns_text_with_a_nul_resolves_to_null_too() {
        let _guard = serialized();
        reset();
        let mut device = created_browser(browser_options("com.example.nul_answer"));
        device
            .add_js_function("ask", handler("ask", Some("bad\0answer")))
            .expect("a plain name should be accepted");
        let registered = registrations().pop().expect("one registration");

        let answer = call_js(&device, &registered, "{}");

        assert_eq!(
            text_of(answer),
            "null",
            "a closure that returns text containing a NUL cannot be handed over, and the page \
             must still get an answer"
        );
        assert_eq!(
            returned(),
            vec!["null".to_string()],
            "the unusable text must never reach X-Plane, which would report it as a plugin bug"
        );
        assert_eq!(
            answer as usize,
            host_answer(),
            "and even then the pointer is X-Plane's"
        );
        drop(device);
    }

    /// The safety argument for this crate owning the closures: the last thing a name can ever
    /// see is the destroy of the device it belongs to, and that happens while the record - and
    /// so the closure - is still alive.
    #[test]
    fn a_closure_outlives_the_destroy_that_retires_it() {
        let _guard = serialized();
        let mut device = created_browser(browser_options("com.example.last_call"));
        let guard = Dropped("closure dropped");
        device
            .add_js_function("ask", move |_avionics, _json| {
                // Captured so it is dropped exactly when this closure is, which is the whole
                // of what this test looks at.
                let _kept_alive = &guard;
                None
            })
            .expect("a plain name should be accepted");
        let address = unsafe { device.handle() } as usize;
        reset();

        drop(device);

        assert_eq!(
            calls(),
            vec!["XPLMDestroyAvionics", "closure dropped"],
            "the destroy must run while the closure is still alive, and X-Plane must never \
             call the name after it"
        );
        assert_eq!(last_handle(), Some(address));
    }

    #[test]
    fn a_name_registered_twice_is_refused_rather_than_dropped() {
        let _guard = serialized();
        reset();
        let mut device = created_browser(browser_options("com.example.dup"));
        device
            .add_js_function("getAltitude", handler("getAltitude", None))
            .expect("the first registration should be accepted");

        let again = device.add_js_function("getAltitude", handler("getAltitude", None));

        assert!(
            matches!(&again, Err(Error::JsFunctionNameTaken(text)) if text == "getAltitude"),
            "X-Plane keeps the first registration and silently drops the second, which is a \
             lost function the plugin believes it has, got {again:?}"
        );
        assert_eq!(
            registrations().len(),
            1,
            "the second name must never reach X-Plane"
        );
        assert_eq!(
            calls()
                .iter()
                .filter(|call| **call == "XPLMAvionicsAddBrowserFunction")
                .count(),
            1,
            "and it must not even be asked for"
        );
        drop(device);
    }

    /// These names cannot be written as `xplane.<name>(arg)`, so they are not functions, and
    /// each must be refused with the rule that caught it.
    #[test]
    fn a_name_that_is_not_a_javascript_identifier_is_refused_before_the_call() {
        let _guard = serialized();
        reset();
        let mut device = created_browser(browser_options("com.example.names"));

        const START: &str = "must start with a letter, `_` or `$`";
        const CHARS: &str = "must contain only characters a JavaScript identifier may hold";
        const PROTO: &str = "must not be `__proto__`, which would redefine the object instead \
                             of a function";
        for (name, reason) in [
            ("", "must not be empty"),
            // Anything a page would have to quote to write is not a function name: a space, a
            // non-breaking space, punctuation.
            ("get altitude", CHARS),
            ("x\u{a0}y", CHARS),
            ("altitude!", CHARS),
            ("get-altitude", CHARS),
            // A name may not begin with a digit or a combining mark, however ordinary both look
            // later on - and U+00B2 is a case the page's own parser refuses too, because it
            // normalises to a digit.
            ("9lives", START),
            ("-altitude", START),
            ("\u{301}levation", START),
            ("\u{b2}", START),
            // Nor may it hold characters like these. They are all legal in a C string, so X-Plane
            // would take them and the page would simply never have the function.
            ("x\u{1f600}", CHARS),
            ("__proto__", PROTO),
        ] {
            let refused = device.add_js_function(name, handler("refused", None));
            assert!(
                matches!(&refused, Err(Error::InvalidJsFunctionName(text)) if *text == reason),
                "[{name}] must be refused with \"{reason}\", got {refused:?}"
            );
        }

        assert!(
            registrations().is_empty(),
            "a name JS could not write must not be registered"
        );
        assert_eq!(
            calls(),
            vec!["XPLMCreateAvionicsEx"],
            "refused names must never reach X-Plane"
        );
        drop(device);
    }

    /// The other side of the same rule, and the part that matters more in practice: names a
    /// plugin would genuinely pick must not be refused - keywords included, because these names
    /// are reached as properties, which ECMAScript legalises. `GOOD` is the input and the
    /// expectation at once, so this cannot drift into asserting a list nobody reads.
    #[test]
    fn every_name_a_page_can_actually_write_is_accepted() {
        const GOOD: &[&str] = &[
            "altitude",
            "getAltitude",
            "get_altitude_2",
            "x2",
            "_private",
            "__x",
            "$el",
            "$",
            "_",
            // Keywords, plain and contextual. `xplane.class(arg)` and `xplane.let(arg)` are both
            // valid property access, and a reserved word is only reserved in a statement.
            "get",
            "set",
            "of",
            "from",
            "as",
            "async",
            "let",
            "const",
            "function",
            "delete",
            "class",
            "true",
            "null",
            "await",
            "yield",
            // Reserved words are case-sensitive, so these were never keywords.
            "Let",
            "Function",
            // A global, not a keyword.
            "undefined",
            // Any alphabet the page can render, and a name typed in decomposed form: the
            // combining mark is an identifier character once it is no longer first.
            "état",
            "cafe\u{301}",
            "π",
            "高度",
            "AlturaÑo",
        ];

        let _guard = serialized();
        reset();
        let mut device = created_browser(browser_options("com.example.good_names"));

        for &name in GOOD {
            let accepted = device.add_js_function(name, handler("accepted", None));
            assert!(
                accepted.is_ok(),
                "[{name}] is a name a page can write and must be accepted, got {accepted:?}"
            );
        }

        let names: Vec<String> = registrations().into_iter().map(|done| done.name).collect();
        assert_eq!(
            names,
            GOOD.iter()
                .map(|name| name.to_string())
                .collect::<Vec<String>>(),
            "every legal name must be registered, in order and unchanged, non-ASCII bytes \
             included"
        );
        drop(device);
    }

    #[test]
    fn the_navigation_methods_name_this_device() {
        let _guard = serialized();
        reset();
        let device = created_browser(browser_options("com.example.nav"));
        let address = unsafe { device.handle() } as usize;
        reset();

        device
            .set_url("https://example.invalid/b.html")
            .expect("a plain url should be accepted");
        assert_eq!(
            *record(&LAST_URL),
            Some("https://example.invalid/b.html".to_string()),
            "the url must arrive as one C string, copied whole"
        );
        device.refresh(true);
        assert_eq!(
            *record(&LAST_IGNORE_CACHE),
            Some(1),
            "the SDK's true is 1, and a shift-reload is the option a plugin asks for by name"
        );
        device.refresh(false);
        assert_eq!(
            *record(&LAST_IGNORE_CACHE),
            Some(0),
            "and the default is a plain reload"
        );
        device
            .inject_script("xplane.ask(\"altitude\")")
            .expect("a plain script should be accepted");
        assert_eq!(
            *record(&LAST_SCRIPT),
            Some("xplane.ask(\"altitude\")".to_string()),
            "a script is text, so it must survive unchanged including its quotes"
        );

        assert_eq!(
            calls(),
            vec![
                "XPLMAvionicsSetURL",
                "XPLMAvionicsRefresh",
                "XPLMAvionicsRefresh",
                "XPLMAvionicsInjectScript",
            ],
            "each method is exactly one call"
        );
        assert_eq!(
            last_handle(),
            Some(address),
            "and every one of them is for this device"
        );
        drop(device);
    }

    #[test]
    fn a_string_x_plane_cannot_take_is_refused_without_a_call() {
        let _guard = serialized();
        reset();
        let device = created_browser(browser_options("com.example.nul"));
        reset();

        assert!(matches!(device.set_url("bad\0url"), Err(Error::Nul(_))));
        assert!(matches!(
            device.inject_script("bad\0script"),
            Err(Error::Nul(_))
        ));
        assert!(
            calls().is_empty(),
            "a string this crate cannot hand over must not be sent at all"
        );
        drop(device);
    }

    #[test]
    fn a_url_this_crate_cannot_hand_over_is_refused_before_the_device_exists() {
        let _guard = serialized();
        reset();

        let refused = Avionics::create_browser(
            &BrowserCreateOptions {
                url: Some("bad\0url".to_string()),
                ..browser_options("com.example.too_late")
            },
            Page,
        );

        assert!(
            matches!(refused, Err(Error::Nul(_))),
            "the url is checked alongside the id and the name, got {refused:?}"
        );
        assert!(
            calls().is_empty(),
            "creating the device first would leave something to destroy over a bad string"
        );
    }

    #[test]
    fn a_web_views_id_and_a_creation_refusal_follow_the_same_rules() {
        let _guard = serialized();
        reset();

        let refused = Avionics::create_browser(&browser_options(""), Page);
        assert!(
            matches!(&refused, Err(Error::InvalidDeviceId(text)) if *text == "must not be empty"),
            "a web view's id is a created device's id, got {refused:?}"
        );
        assert!(calls().is_empty(), "a refused id must never reach X-Plane");

        *record(&SCRIPT_HANDLE) = None; // the null refusal
        let refused = Avionics::create_browser(&browser_options("com.example.refused"), Page);
        assert!(
            matches!(refused, Err(Error::CreateFailed)),
            "a null from the creation call is X-Plane refusing the device"
        );
        assert_eq!(
            calls(),
            vec!["XPLMCreateAvionicsEx"],
            "a device that was never created must not be destroyed"
        );
    }

    #[test]
    fn dropping_a_web_view_destroys_it_and_names_itself() {
        let _guard = serialized();
        let mut device = created_browser(browser_options("com.example.teardown"));
        device
            .add_js_function("ask", handler("ask", None))
            .expect("a plain name");
        let address = unsafe { device.handle() } as usize;
        reset();

        assert_eq!(device.device_id(), "com.example.teardown");
        assert_eq!(device.device_name(), "com.example.teardown page");
        let debug = format!("{device:?}");
        assert!(
            debug.contains("Created") && debug.contains("Browser"),
            "Debug must say whose device this is and that its screen is a web view, got {debug}"
        );

        drop(device);

        assert_eq!(
            calls(),
            vec!["XPLMDestroyAvionics"],
            "a web view is a created device, so releasing it destroys it"
        );
        assert_eq!(last_handle(), Some(address));
    }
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
        "a customized handle releases exactly the callbacks it registered, and must \
         never call XPLMDestroyAvionics - the device belongs to X-Plane"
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

/// Only meaningful in a debug build, where the same-thread guard exists: destroying a
/// created device is the avionics release that deallocates memory X-Plane owns, so this is
/// what pins the guard in front of *that* call and the message naming it.
#[cfg(debug_assertions)]
#[test]
fn dropping_a_created_handle_on_another_thread_panics_before_destroying() {
    let _guard = serialized();
    let device = created_listening("com.example.cross_thread", "probe");
    // The creation is legitimately in the log by now; what must never appear is the
    // destroy the guard is supposed to refuse.
    reset();

    let message = drop_on_another_thread(device);

    assert!(
        message.contains("avionics::Avionics (XPLMDestroyAvionics) must be released"),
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

/// Only meaningful in a debug build, where the same-thread guard exists: releasing a
/// customized handle is the avionics teardown that gives callbacks back, so this pins the
/// guard's wiring and its message for that call.
#[cfg(debug_assertions)]
#[test]
fn dropping_a_customized_handle_on_another_thread_panics_before_unregistering() {
    let _guard = serialized();
    reset();
    let avionics = customized(DeviceId::Mcdu1, "probe");
    // The registration is legitimately in the log by now; what must never appear is the
    // unregistering the guard is supposed to refuse.
    reset();

    let message = drop_on_another_thread(avionics);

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
