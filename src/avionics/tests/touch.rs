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
 * FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
 * AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
 * LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
 * FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
 * DEALINGS IN THE SOFTWARE.
 */
//! Tests for a device's touch handler: the one place a plugin's closure crosses into X-Plane as a
//! function pointer and back again. That makes each test go in through the registration stub and
//! out through the slot it recorded, so the trampoline is entered the way X-Plane enters it -
//! through the pointer and `refcon` it was given - rather than by naming the Rust function.
//!
//! The two symbols the panel-graphics device needs are the shared ones above; the touch slot is
//! this module's, since nothing else in the module registers one.

use super::panel_graphics::panel_created;
use super::*;
use crate::panel::TouchEvent;

/// The touch slot as X-Plane receives it: `XPLMTouchEvent_f`'s seven arguments and a `refcon`.
type TouchEventFn = unsafe extern "C" fn(
    c_int,
    xplm_sys::XPLMMouseStatus,
    c_int,
    c_int,
    c_int,
    c_int,
    c_int,
    *mut c_void,
);

/// The slot the last registration installed, as a callable pointer, so a test can enter the
/// trampoline through what X-Plane holds rather than through the function this crate wrote.
static LAST_SLOT: Mutex<Option<TouchEventFn>> = Mutex::new(None);
/// The `refcon` that came with it, as an address - `0` for an unregistration, which is the point
/// of recording it rather than skipping the call when it is null.
static LAST_REFCON: Mutex<Option<usize>> = Mutex::new(None);
/// One string per event a handler saw, in delivery order.
static DELIVERED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Clears what these stubs recorded, as part of `super::reset()`.
pub(super) fn clear_recorded() {
    *record(&LAST_SLOT) = None;
    *record(&LAST_REFCON) = None;
    record(&DELIVERED).clear();
}

#[no_mangle]
pub unsafe extern "C" fn XPLMAvionicsSetTouchEventHandler(
    avionic: xplm_sys::XPLMAvionicsID,
    handler: xplm_sys::XPLMTouchEvent_f,
    ref_: *mut c_void,
) {
    saw("XPLMAvionicsSetTouchEventHandler", avionic);
    *record(&LAST_SLOT) = handler;
    *record(&LAST_REFCON) = Some(ref_ as usize);
}

/// A panel-graphics device, made and released by the stubs above: what a handler belongs to, and
/// nothing more - the zones that fire it are `panel`'s own tests.
fn touch_device(device_id: &str) -> Avionics<Created, PanelGraphics> {
    panel_created(create_options(device_id), "probe")
}

/// The `(slot, refcon)` pair the last registration installed, which is exactly the pair X-Plane
/// holds for it.
fn installed() -> (TouchEventFn, *mut c_void) {
    let slot = (*record(&LAST_SLOT)).expect("a handler was registered, so X-Plane has a slot");
    let refcon = record(&LAST_REFCON).unwrap_or(0);
    (slot, refcon as *mut c_void)
}

/// The events delivered so far, in order.
fn delivered() -> Vec<String> {
    record(&DELIVERED).clone()
}

/// A handler that reports everything it was given, tagged with `name` so two of them can be told
/// apart in one test.
fn reporter(name: &'static str) -> impl FnMut(TouchEvent) + 'static {
    move |event: TouchEvent| {
        record(&DELIVERED).push(format!(
            "{}:{}:{:?}@{},{} by {},{} {:?}",
            name,
            event.identifier,
            event.action,
            event.x,
            event.y,
            event.dx,
            event.dy,
            event.button
        ));
    }
}

/// Says so in the call log when the handler it built is released, which is the only way to see
/// that a replacement lets go of the closure it replaces *after* X-Plane has been handed the new
/// one, and that a device being released unregisters before its fields go away.
fn handler_releasing(marker: &'static str) -> impl FnMut(TouchEvent) + 'static {
    let token = Releaser(marker);
    move |_: TouchEvent| {
        let _ = &token;
    }
}

struct Releaser(&'static str);

impl Drop for Releaser {
    fn drop(&mut self) {
        record(&CALLS).push(self.0);
    }
}

/// Hands the trampoline an event the way X-Plane would: through the recorded slot and `refcon`,
/// with the identifier, position and delta every test here uses so the assertions can name them.
fn deliver(status: xplm_sys::XPLMMouseStatus, button: c_int) {
    let (slot, refcon) = installed();
    unsafe { slot(3, status, 120, 40, 7, -2, button, refcon) };
}

/// Registering a handler fills X-Plane's slot with this crate's trampoline and a `refcon` of ours,
/// for the handle the call was made on.
#[test]
fn registering_a_handler_installs_a_trampoline_and_a_refcon_of_ours() {
    let _guard = serialized();
    let device = touch_device("com.example.touch");
    reset();

    device.set_touch_handler(reporter("probe"));

    assert_eq!(calls(), vec!["XPLMAvionicsSetTouchEventHandler"]);
    assert_eq!(
        last_handle(),
        Some(device.handle as usize),
        "the handler belongs to the device the call was made on, and X-Plane keys it on \
         nothing else"
    );
    let (_, refcon) = installed();
    assert!(
        !refcon.is_null(),
        "the closure lives in a box whose address X-Plane was given, so it outlives this call"
    );
}

/// The whole reason the trampoline exists: seven positional arguments in, one named value out.
#[test]
fn an_event_arrives_at_the_handler_with_everything_x_plane_named() {
    let _guard = serialized();
    let device = touch_device("com.example.touch");
    reset();
    device.set_touch_handler(reporter("probe"));

    deliver(xplm_sys::xplm_MouseDrag as xplm_sys::XPLMMouseStatus, 1);

    assert_eq!(
        delivered(),
        vec!["probe:3:Drag@120,40 by 7,-2 Right"],
        "identifier, action, position, delta and button, each in the field it documents"
    );
}

/// Each of the three states arrives as itself, which is what makes a drag handler able to tell a
/// first press from a move off it.
#[test]
fn each_mouse_state_reaches_the_handler_as_its_own_variant() {
    let _guard = serialized();
    let device = touch_device("com.example.touch");
    reset();
    device.set_touch_handler(reporter("probe"));

    for status in [
        xplm_sys::xplm_MouseDown,
        xplm_sys::xplm_MouseDrag,
        xplm_sys::xplm_MouseUp,
    ] {
        deliver(status as xplm_sys::XPLMMouseStatus, 0);
    }

    assert_eq!(
        delivered()
            .iter()
            .map(|event| event.split(':').nth(2).unwrap().to_string())
            .collect::<Vec<_>>(),
        vec![
            "Down@120,40 by 7,-2 Left",
            "Drag@120,40 by 7,-2 Left",
            "Up@120,40 by 7,-2 Left",
        ]
    );
}

/// A status outside X-Plane's three is not turned into the nearest one: no event, rather than an
/// invented one, which is the rule every other callback in this module follows.
#[test]
fn a_mouse_status_x_plane_does_not_name_reaches_no_handler() {
    let _guard = serialized();
    let device = touch_device("com.example.touch");
    reset();
    device.set_touch_handler(reporter("probe"));

    deliver(99, 0);

    assert!(delivered().is_empty(), "no variant means no event");
}

/// The same for a button number outside the two X-Plane documents, which is the argument a window
/// never has to look at because X-Plane gives a window one slot per button.
#[test]
fn a_mouse_button_x_plane_does_not_name_reaches_no_handler() {
    let _guard = serialized();
    let device = touch_device("com.example.touch");
    reset();
    device.set_touch_handler(reporter("probe"));

    deliver(xplm_sys::xplm_MouseDown as xplm_sys::XPLMMouseStatus, 4);

    assert!(
        delivered().is_empty(),
        "an unnamed button is not silently read as the left one"
    );
}

/// A `refcon` is only ever as good as the allocation behind it, so the order of a replacement is
/// the whole safety argument: X-Plane has the new pointer before the old closure is freed.
#[test]
fn a_replacement_releases_the_handler_it_replaces_after_x_plane_has_the_new_one() {
    let _guard = serialized();
    let device = touch_device("com.example.touch");
    reset();

    device.set_touch_handler(handler_releasing("first handler released"));
    device.set_touch_handler(handler_releasing("second handler released"));

    assert_eq!(
        calls(),
        vec![
            "XPLMAvionicsSetTouchEventHandler",
            "XPLMAvionicsSetTouchEventHandler",
            "first handler released",
        ],
        "X-Plane is handed the new pointer before the old closure goes, so there is never a \
         moment in which it holds a pointer to a handler that is already gone - and it could \
         be entering one on this very thread"
    );
}

/// The other half of the same ordering, at the end of a device's life: the registration is taken
/// back, and the closure with it, before the device itself is destroyed.
#[test]
fn a_handler_is_taken_back_before_the_device_it_belongs_to_is_released() {
    let _guard = serialized();
    let device = touch_device("com.example.touch");
    reset();
    device.set_touch_handler(handler_releasing("handler released"));

    drop(device);

    assert_eq!(
        calls(),
        vec![
            "XPLMAvionicsSetTouchEventHandler",
            "XPLMAvionicsSetTouchEventHandler",
            "handler released",
            "XPLMDestroyAvionics",
        ],
        "the registration is taken back and the closure released before the device is \
         destroyed, so no slot X-Plane could still hold is ever aimed at freed memory"
    );
    assert!(
        record(&LAST_SLOT).is_none(),
        "the slot X-Plane is left with is null, not a dangling trampoline"
    );
}

/// Every handle this `Drop` runs for takes a handler back, and almost none ever had one - so the
/// common case has to cost nothing.
#[test]
fn a_device_that_never_had_a_handler_issues_no_unregistration() {
    let _guard = serialized();
    let device = touch_device("com.example.touch");
    reset();

    drop(device);

    assert_eq!(
        calls(),
        vec!["XPLMDestroyAvionics"],
        "clearing nothing is not an SDK call"
    );
}

/// Clearing is safe to call without tracking whether a handler is set, and twice in a row is the
/// same one call as once.
#[test]
fn clearing_a_handler_gives_x_plane_a_null_slot_once() {
    let _guard = serialized();
    let device = touch_device("com.example.touch");
    reset();
    device.set_touch_handler(reporter("probe"));

    device.clear_touch_handler();
    device.clear_touch_handler();

    assert_eq!(
        calls(),
        vec![
            "XPLMAvionicsSetTouchEventHandler",
            "XPLMAvionicsSetTouchEventHandler"
        ],
        "the second clear has nothing left to take back"
    );
    assert!(
        record(&LAST_SLOT).is_none(),
        "the slot X-Plane is left with is none at all, not a dangling trampoline"
    );
    assert_eq!(
        *record(&LAST_REFCON),
        Some(0),
        "and so is the `refcon`, which is X-Plane's spelling of no closure"
    );
}

/// Two devices on one panel, each with its own handler: the `refcon` is what keeps them apart, so
/// an event that arrives on one device's pair must not reach the other's closure.
#[test]
fn an_event_reaches_the_handler_of_the_device_that_registered_it() {
    let _guard = serialized();
    let first = touch_device("com.example.touch.a");
    let second = touch_device("com.example.touch.b");
    reset();

    first.set_touch_handler(reporter("first"));
    let (first_slot, first_refcon) = installed();
    second.set_touch_handler(reporter("second"));

    unsafe {
        first_slot(
            1,
            xplm_sys::xplm_MouseDown as _,
            0,
            0,
            0,
            0,
            0,
            first_refcon,
        )
    };
    deliver(xplm_sys::xplm_MouseDown as xplm_sys::XPLMMouseStatus, 0);

    assert_eq!(
        delivered(),
        vec![
            "first:1:Down@0,0 by 0,0 Left",
            "second:3:Down@120,40 by 7,-2 Left"
        ],
        "each pair of pointer and `refcon` reaches its own device's handler and only that one"
    );
}

/// A handler is allowed to take its own registration back from inside an event - it can reach the
/// device through a `Weak`, which is safe Rust - and the closure must not be freed while the
/// simulator is running it. That is what the refcounted registration is for: with the closure owned
/// outright by the handle's slot, the `clear` below is the call that frees the code on the stack.
#[test]
fn a_handler_may_clear_its_own_registration_from_inside_an_event() {
    let _guard = serialized();
    let device = Rc::new(touch_device("com.example.touch"));
    reset();
    let weak = Rc::downgrade(&device);
    device.set_touch_handler(move |_: TouchEvent| {
        if let Some(device) = weak.upgrade() {
            device.clear_touch_handler();
        }
    });

    deliver(xplm_sys::xplm_MouseDown as xplm_sys::XPLMMouseStatus, 0);

    assert!(
        record(&LAST_SLOT).is_none(),
        "the handler took itself back, so X-Plane has no slot left to call"
    );
    drop(device);
    assert_eq!(
        calls(),
        vec![
            "XPLMAvionicsSetTouchEventHandler",
            "XPLMAvionicsSetTouchEventHandler",
            "XPLMDestroyAvionics",
        ],
        "one registration and the handler's own unregistration - and when the device goes, only the \
         destroy follows, because there was no registration left to take back"
    );
}

/// The same reach, used to swap the handler out rather than remove it: the event in flight runs on
/// the closure it started with, and the next one arrives at the replacement.
#[test]
fn a_handler_may_replace_itself_and_the_next_event_reaches_the_replacement() {
    let _guard = serialized();
    let device = Rc::new(touch_device("com.example.touch"));
    reset();
    let weak = Rc::downgrade(&device);
    device.set_touch_handler(move |_: TouchEvent| {
        if let Some(device) = weak.upgrade() {
            device.set_touch_handler(reporter("replacement"));
        }
    });

    deliver(xplm_sys::xplm_MouseDown as xplm_sys::XPLMMouseStatus, 0);
    deliver(xplm_sys::xplm_MouseDown as xplm_sys::XPLMMouseStatus, 0);

    assert_eq!(
        delivered(),
        vec!["replacement:3:Down@120,40 by 7,-2 Left"],
        "the first event swapped the handler out and the second reached the one it swapped in"
    );
}
