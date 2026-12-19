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
//! Tests for the `window` module: what a window asks X-Plane for at creation, which delegate
//! each of the six callbacks reaches, and what those callbacks answer when there is no delegate
//! to reach at all.
//!
//! The stubs *record* rather than assert, so a test that panics leaves the next one a clean
//! slate, and every test owns the whole recorded sequence through `serialized()`. Assertions on
//! callback slots go through the pointer the stub was handed rather than by calling the Rust
//! function directly, which is the only way to test what X-Plane would actually do.
//!
//! The browser content type's half - the page-lifecycle hooks, `xplane.*` registration, and the
//! four main-thread guards over the browser calls - lives in `tests/browser.rs`, gated by the
//! same `xplm440` condition its subject is.

use super::*;
use crate::avionics::EventDisposition;
use crate::geometry::{Point, Rect};
#[cfg(feature = "xplm440")]
use crate::panel::{GraphicsContext, Unrotated};
use std::os::raw::{c_char, c_int, c_void};
use std::sync::{Mutex, MutexGuard};

#[cfg(feature = "xplm440")]
mod browser;

// Locks are poison-tolerant. A test that panics while holding one must not make every later
// test fail with a lock error instead of its own assertion.
static STUB_LOCK: Mutex<()> = Mutex::new(());
/// Every SDK call the window stubs saw, in order.
static CALLS: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
/// The handle the most recent call named, for asserting a call reached the window it belongs to.
static LAST_HANDLE: Mutex<Option<usize>> = Mutex::new(None);
/// One `XPLMCreateWindow_t`, as the creation stub saw it.
static LAST_CREATE: Mutex<Option<CreateWindowCall>> = Mutex::new(None);
/// What the next `XPLMCreateWindowEx` answers. `None` stands for X-Plane refusing the window.
/// The modern constructors report an error then; the two deprecated ones panic.
static SCRIPT_HANDLE: Mutex<Option<usize>> = Mutex::new(None);
/// Which delegate's hooks ran, as `"<delegate>:<hook>:<what was delivered>"`.
static EVENTS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// One `XPLMCreateWindow_t`, with the slots that matter for the assertions here.
///
/// `refcon` and `answered_with` are `usize` rather than pointers, because this lives in a
/// `Mutex` and a raw pointer is not `Send`. The callback slots stay function pointers, so a
/// test drives a trampoline through the slot X-Plane received rather than calling the Rust
/// function directly.
#[derive(Copy, Clone)]
struct CreateWindowCall {
    struct_size: c_int,
    rect: (c_int, c_int, c_int, c_int),
    visible: c_int,
    layer: xplm_sys::XPLMWindowLayer,
    decorations: xplm_sys::XPLMWindowDecoration,
    refcon: usize,
    draw: xplm_sys::XPLMDrawWindow_f,
    mouse: xplm_sys::XPLMHandleMouseClick_f,
    right_mouse: xplm_sys::XPLMHandleMouseClick_f,
    key: xplm_sys::XPLMHandleKey_f,
    cursor: xplm_sys::XPLMHandleCursor_f,
    wheel: xplm_sys::XPLMHandleMouseWheel_f,
    #[cfg(feature = "xplm440")]
    content_type: xplm_sys::XPLMWindowContentType,
    /// The two page-lifecycle slots. Together with the URL calls these are what a browser
    /// window asks X-Plane for. Driving them checks the dispatch and the `refcon` they carry.
    #[cfg(feature = "xplm440")]
    load_finished: xplm_sys::XPLMBrowserLoadFinished_f,
    #[cfg(feature = "xplm440")]
    load_error: xplm_sys::XPLMBrowserLoadError_f,
    /// The handle the stub answered with: X-Plane passes it as the first argument of every
    /// callback, alongside the `refcon`.
    answered_with: usize,
}

impl CreateWindowCall {
    /// The arguments every window callback gets: this window's handle and this crate's `refcon`.
    fn callback_args(&self) -> (XPLMWindowID, *mut c_void) {
        (
            self.answered_with as XPLMWindowID,
            self.refcon as *mut c_void,
        )
    }

    /// Asks this window to draw, as X-Plane would.
    fn ask_to_draw(&self) {
        let (id, refcon) = self.callback_args();
        let Some(draw) = self.draw else {
            panic!("a window that owns its pixels must hand X-Plane a draw callback");
        };
        unsafe { draw(id, refcon) };
    }

    /// Delivers a left click and answers what the trampoline answered X-Plane.
    fn click(&self, x: c_int, y: c_int, status: xplm_sys::XPLMMouseStatus) -> c_int {
        let (id, refcon) = self.callback_args();
        let Some(mouse) = self.mouse else {
            panic!("the mouse slot should have been filled");
        };
        unsafe { mouse(id, x, y, status, refcon) }
    }

    /// Delivers a right click, as [`Self::click`] does for the left one.
    fn right_click(&self, x: c_int, y: c_int, status: xplm_sys::XPLMMouseStatus) -> c_int {
        let (id, refcon) = self.callback_args();
        let Some(right_mouse) = self.right_mouse else {
            panic!("the right-click slot should have been filled");
        };
        unsafe { right_mouse(id, x, y, status, refcon) }
    }

    /// Delivers a keystroke. `losing_focus` of 1 is X-Plane taking focus away rather than a key.
    fn keystroke(
        &self,
        key: c_char,
        flags: xplm_sys::XPLMKeyFlags,
        virtual_key: c_char,
        losing_focus: c_int,
    ) {
        let (id, refcon) = self.callback_args();
        let Some(on_key) = self.key else {
            panic!("the keyboard slot should have been filled");
        };
        unsafe { on_key(id, key, flags, virtual_key, refcon, losing_focus) };
    }

    /// Moves the cursor over the window and answers what the trampoline answered X-Plane.
    fn move_cursor(&self, x: c_int, y: c_int) -> xplm_sys::XPLMCursorStatus {
        let (id, refcon) = self.callback_args();
        let Some(cursor) = self.cursor else {
            panic!("the cursor slot should have been filled");
        };
        unsafe { cursor(id, x, y, refcon) }
    }

    /// Delivers a wheel turn and answers what the trampoline answered X-Plane.
    fn wheel(&self, x: c_int, y: c_int, wheel: c_int, clicks: c_int) -> c_int {
        let (id, refcon) = self.callback_args();
        let Some(on_wheel) = self.wheel else {
            panic!("the wheel slot should have been filled");
        };
        unsafe { on_wheel(id, x, y, wheel, clicks, refcon) }
    }

    /// How many of the six callback slots were filled. A slot left null is one X-Plane will
    /// never call for this content type.
    fn filled_slots(&self) -> usize {
        [
            self.draw.is_some(),
            self.mouse.is_some(),
            self.right_mouse.is_some(),
            self.key.is_some(),
            self.cursor.is_some(),
            self.wheel.is_some(),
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
fn saw(name: &'static str, handle: XPLMWindowID) {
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

/// Notes that a delegate's hook ran, with what it was given.
fn event(text: impl Into<String>) {
    record(&EVENTS).push(text.into());
}

/// What ran, in order.
fn events() -> Vec<String> {
    record(&EVENTS).clone()
}

fn reset() {
    record(&CALLS).clear();
    *record(&LAST_HANDLE) = None;
    *record(&LAST_CREATE) = None;
    *record(&SCRIPT_HANDLE) = None;
    record(&EVENTS).clear();
    #[cfg(feature = "xplm440")]
    browser::clear_recorded();
}

/// Scripts whether the next `XPLMCreateWindowEx` succeeds. X-Plane can refuse a window, so both
/// answers need testing.
fn script_creation(accepted: bool) {
    *record(&SCRIPT_HANDLE) = accepted.then(|| fake_handle() as usize);
}

/// A window rectangle X-Plane would accept: 200 by 100, top-left of the desktop.
fn geometry() -> Rect<i32> {
    Rect::from_left_top_right_bottom(0, 100, 200, 0)
}

/// The creation struct the stub recorded, taken so a second create in one test cannot be
/// mistaken for the first.
fn captured_create() -> CreateWindowCall {
    record(&LAST_CREATE)
        .take()
        .expect("the creation stub should have recorded the struct")
}

#[no_mangle]
pub unsafe extern "C" fn XPLMCreateWindowEx(
    in_params: *mut xplm_sys::XPLMCreateWindow_t,
) -> XPLMWindowID {
    record(&CALLS).push("XPLMCreateWindowEx");
    let params = unsafe { &*in_params };
    let scripted = *record(&SCRIPT_HANDLE);
    let id = scripted
        .map(|address| address as XPLMWindowID)
        .unwrap_or(std::ptr::null_mut());
    *record(&LAST_CREATE) = Some(CreateWindowCall {
        struct_size: params.structSize,
        rect: (params.left, params.top, params.right, params.bottom),
        visible: params.visible,
        layer: params.layer,
        decorations: params.decorateAsFloatingWindow,
        refcon: params.refcon as usize,
        draw: params.drawWindowFunc,
        mouse: params.handleMouseClickFunc,
        right_mouse: params.handleRightClickFunc,
        key: params.handleKeyFunc,
        cursor: params.handleCursorFunc,
        wheel: params.handleMouseWheelFunc,
        #[cfg(feature = "xplm440")]
        content_type: params.contentType,
        #[cfg(feature = "xplm440")]
        load_finished: params.browserLoadFinishedFunc,
        #[cfg(feature = "xplm440")]
        load_error: params.browserLoadErrorFunc,
        answered_with: id as usize,
    });
    id
}

#[no_mangle]
pub unsafe extern "C" fn XPLMDestroyWindow(in_window_id: XPLMWindowID) {
    saw("XPLMDestroyWindow", in_window_id);
}

/// A plain press of `A`. The flags make it decodable, so a test can rely on delivery.
fn press_a() -> (c_char, xplm_sys::XPLMKeyFlags, c_char) {
    (
        b'a' as c_char,
        xplm_sys::xplm_DownFlag as xplm_sys::XPLMKeyFlags,
        b'a' as c_char,
    )
}

/// A delegate using the legacy `bool` API, kept for the tests of the adapter that wraps it.
/// The three event answers are settable, so one type covers propagate and consume. `true` means
/// propagate here, which is the opposite of what X-Plane's return value means.
struct Legacy {
    name: &'static str,
    propagate: bool,
}

impl Legacy {
    fn new(name: &'static str) -> Self {
        Self {
            name,
            propagate: true,
        }
    }

    /// The same delegate, asked to consume everything it is handed.
    fn consuming(name: &'static str) -> Self {
        Self {
            name,
            propagate: false,
        }
    }
}

impl WindowDelegate for Legacy {
    fn draw(&mut self, _window: &Window) {
        event(format!("{}:draw", self.name));
    }
    fn keyboard_event(&mut self, _window: &Window, key: KeyEvent) {
        event(format!(
            "{}:key:{}:{:?}",
            self.name,
            key.char().unwrap_or('?'),
            key.action()
        ));
    }
    fn mouse_event(&mut self, _window: &Window, mouse: MouseEvent) -> bool {
        let position = mouse.position();
        event(format!(
            "{}:mouse:{:?}@{},{}",
            self.name,
            mouse.action(),
            position.x(),
            position.y()
        ));
        self.propagate
    }
    fn right_mouse_event(&mut self, _window: &Window, mouse: MouseEvent) -> bool {
        event(format!("{}:right_mouse:{:?}", self.name, mouse.action()));
        self.propagate
    }
    fn scroll_event(&mut self, _window: &Window, scroll: ScrollEvent) -> bool {
        event(format!(
            "{}:scroll:{}x{}",
            self.name,
            scroll.scroll_x(),
            scroll.scroll_y()
        ));
        self.propagate
    }
    fn cursor(&mut self, _window: &Window, _position: Point<i32>) -> Cursor {
        Cursor::Arrow
    }
}

/// A delegate that overrides nothing but the draw each content type demands, so driving its
/// hooks shows exactly what `WindowEvents` hands out when a delegate asks for nothing.
struct Silent {
    name: &'static str,
}

// The trait the three content types share, implemented here with nothing overridden at all:
// every assertion that uses `Silent` is therefore an assertion about the defaults.
impl WindowEvents for Silent {}

impl OpenGLWindowDelegate for Silent {
    fn draw(&mut self, _window: &Window) {
        event(format!("{}:draw", self.name));
    }
}

#[cfg(feature = "xplm440")]
impl PanelGraphicsWindowDelegate for Silent {
    fn draw(&mut self, _window: &Window, _g: &mut GraphicsContext<'_, Unrotated>) {
        event(format!("{}:draw", self.name));
    }
}

#[cfg(feature = "xplm440")]
impl BrowserWindowDelegate for Silent {
    fn page_finished(&mut self, _window: &Window, url: &str) -> Option<String> {
        event(format!("{}:page_finished:{url}", self.name));
        None
    }
    fn page_failed(&mut self, _window: &Window, url: &str, error: Option<&str>) {
        event(format!(
            "{}:page_failed:{url}:{}",
            self.name,
            error.unwrap_or("<none>")
        ));
    }
}

/// A delegate that answers every event hook, so the routing of each callback - and the answer
/// that goes back to X-Plane - is attributable to it rather than to a trait default.
struct Listener {
    name: &'static str,
}

impl OpenGLWindowDelegate for Listener {
    fn draw(&mut self, _window: &Window) {
        event(format!("{}:draw", self.name));
    }
}

impl WindowEvents for Listener {
    fn keyboard_event(&mut self, _window: &Window, key: KeyEvent) {
        event(format!("{}:key:{}", self.name, key.char().unwrap_or('?')));
    }
    fn mouse_event(&mut self, _window: &Window, mouse: MouseEvent) -> EventDisposition {
        event(format!("{}:mouse:{:?}", self.name, mouse.action()));
        EventDisposition::Consume
    }
    fn right_mouse_event(&mut self, _window: &Window, mouse: MouseEvent) -> EventDisposition {
        event(format!("{}:right_mouse:{:?}", self.name, mouse.action()));
        EventDisposition::Consume
    }
    fn scroll_event(&mut self, _window: &Window, scroll: ScrollEvent) -> EventDisposition {
        event(format!(
            "{}:scroll:{}x{}",
            self.name,
            scroll.scroll_x(),
            scroll.scroll_y()
        ));
        EventDisposition::Propagate
    }
    fn cursor(&mut self, _window: &Window, _position: Point<i32>) -> Cursor {
        Cursor::None
    }
}

#[cfg(feature = "xplm440")]
impl PanelGraphicsWindowDelegate for Listener {
    fn draw(&mut self, _window: &Window, _g: &mut GraphicsContext<'_, Unrotated>) {
        event(format!("{}:panel_draw", self.name));
    }
}

/// Creates an OpenGL window with the stubs scripted to accept it.
fn opengl<D: OpenGLWindowDelegate>(delegate: D) -> WindowRef {
    script_creation(true);
    Window::new_opengl(
        geometry(),
        WindowLayer::FloatingWindows,
        WindowDecorations::None,
        delegate,
    )
    .expect("stubbed creation should be accepted")
}

#[test]
fn an_opengl_window_fills_the_creation_struct() {
    let _guard = serialized();
    reset();
    let window = opengl(Silent { name: "gl" });
    let call = captured_create();

    assert_eq!(
        calls(),
        vec!["XPLMCreateWindowEx"],
        "creating a window is exactly one call"
    );
    assert_eq!(
        call.struct_size,
        std::mem::size_of::<xplm_sys::XPLMCreateWindow_t>() as c_int,
        "X-Plane reads the struct size to decide which fields exist"
    );
    assert_eq!(
        call.rect,
        (0, 100, 200, 0),
        "the rectangle's four bounds must reach the four fields they name"
    );
    assert_eq!(
        call.visible, 0,
        "a window starts invisible, as every constructor here documents"
    );
    assert_eq!(
        call.layer,
        WindowLayer::FloatingWindows as xplm_sys::XPLMWindowLayer,
        "the layer must reach X-Plane as the value the enum names"
    );
    assert_eq!(
        call.decorations,
        WindowDecorations::None as xplm_sys::XPLMWindowDecoration,
        "the decoration choice must reach X-Plane as the value the enum names"
    );
    assert_eq!(
        call.refcon,
        std::ptr::from_ref(&*window) as usize,
        "the refcon must name this window; a callback has nothing else to find the delegate with"
    );
    assert_eq!(
        call.filled_slots(),
        6,
        "an OpenGL window owns its pixels, so every slot is filled: draw, left and right \
         click, keyboard, cursor and wheel"
    );
}

#[test]
fn a_window_draws_through_the_slot_it_handed_over() {
    let _guard = serialized();
    reset();
    let _window = opengl(Listener { name: "gl" });
    let call = captured_create();

    call.ask_to_draw();

    assert_eq!(
        events(),
        vec!["gl:draw"],
        "the draw slot must reach the delegate the content type holds"
    );
}

#[test]
fn the_event_defaults_propagate_and_leave_the_cursor_to_xplane() {
    let _guard = serialized();
    reset();
    let _window = opengl(Silent { name: "defaults" });
    let call = captured_create();

    assert_eq!(
        call.click(1, 2, xplm_sys::xplm_MouseDown as _),
        0,
        "a delegate that says nothing about a click lets X-Plane have it"
    );
    assert_eq!(
        call.right_click(1, 2, xplm_sys::xplm_MouseDown as _),
        0,
        "the right button defaults the same way"
    );
    assert_eq!(call.wheel(1, 2, 0, 3), 0, "and so does the wheel");
    assert_eq!(
        call.move_cursor(1, 2),
        xplm_sys::xplm_CursorDefault as xplm_sys::XPLMCursorStatus,
        "the default cursor answer is X-Plane's, not one of ours"
    );
    assert!(
        events().is_empty(),
        "no default hook records anything, got {:?}",
        events()
    );
}

#[test]
fn every_input_callback_reaches_the_delegate_that_answers_it() {
    let _guard = serialized();
    reset();
    let _window = opengl(Listener { name: "gl" });
    let call = captured_create();
    let (key, flags, virtual_key) = press_a();

    call.keystroke(key, flags, virtual_key, 0);
    assert_eq!(
        call.click(3, 4, xplm_sys::xplm_MouseDown as _),
        1,
        "a consumed left click answers X-Plane with 1"
    );
    assert_eq!(
        call.right_click(3, 4, xplm_sys::xplm_MouseUp as _),
        1,
        "a consumed right click answers the same way"
    );
    assert_eq!(
        call.wheel(3, 4, 0, -1),
        0,
        "this delegate propagates the wheel, which answers 0"
    );
    assert_eq!(
        call.wheel(3, 4, 1, 2),
        0,
        "and the same for the horizontal wheel"
    );
    assert_eq!(
        call.move_cursor(3, 4),
        xplm_sys::xplm_CursorHidden as xplm_sys::XPLMCursorStatus,
        "the cursor a delegate names is the cursor X-Plane is told about"
    );

    assert_eq!(
        events(),
        vec![
            "gl:key:a",
            "gl:mouse:Down",
            "gl:right_mouse:Up",
            "gl:scroll:0x-1",
            "gl:scroll:2x0",
        ],
        "each callback must reach the one hook it names, once, with its own payload decoded"
    );
}

#[test]
fn the_legacy_bool_answer_keeps_its_polarity_through_the_adapter() {
    let _guard = serialized();
    reset();
    script_creation(true);
    #[allow(deprecated)]
    let _propagating = Window::new(geometry(), Legacy::new("legacy"));
    let propagating = captured_create();
    #[allow(deprecated)]
    let _consuming = Window::new(geometry(), Legacy::consuming("legacy-no"));
    let consuming = captured_create();

    // The legacy API's `true` means propagate. X-Plane's `1` means the event was consumed. The
    // adapter is the only place that translation happens, so both directions are asserted here.
    assert_eq!(
        propagating.click(1, 1, xplm_sys::xplm_MouseDown as _),
        0,
        "a legacy `true` must become X-Plane's 0"
    );
    assert_eq!(
        consuming.click(1, 1, xplm_sys::xplm_MouseDown as _),
        1,
        "a legacy `false` must become X-Plane's 1"
    );
    assert_eq!(
        propagating.wheel(1, 1, 0, 1),
        0,
        "the wheel carries the same translation"
    );
    assert_eq!(consuming.wheel(1, 1, 0, 1), 1, "and its opposite");
    assert_eq!(
        propagating.right_click(1, 1, xplm_sys::xplm_MouseDown as _),
        0,
        "and so does the right button"
    );
    assert_eq!(
        consuming.right_click(1, 1, xplm_sys::xplm_MouseDown as _),
        1,
        "in both directions"
    );
    assert_eq!(
        events(),
        vec![
            "legacy:mouse:Down@1,1",
            "legacy-no:mouse:Down@1,1",
            "legacy:scroll:0x1",
            "legacy-no:scroll:0x1",
            "legacy:right_mouse:Down",
            "legacy-no:right_mouse:Down",
        ],
        "the adapter must forward every event to the delegate it wraps, and only once"
    );
}

#[test]
fn a_legacy_delegates_cursor_and_keystroke_reach_the_plugin() {
    let _guard = serialized();
    reset();
    script_creation(true);
    #[allow(deprecated)]
    let _window = Window::new(geometry(), Legacy::new("legacy"));
    let call = captured_create();
    let (key, flags, virtual_key) = press_a();

    call.keystroke(key, flags, virtual_key, 0);
    assert_eq!(
        call.move_cursor(5, 6),
        xplm_sys::xplm_CursorArrow as xplm_sys::XPLMCursorStatus,
        "`Cursor::Arrow` from a legacy delegate must reach X-Plane as the arrow"
    );

    assert_eq!(
        events(),
        vec!["legacy:key:a:Press"],
        "a keystroke must arrive decoded, with its action"
    );
}

#[test]
fn a_key_event_that_loses_focus_reaches_no_delegate() {
    let _guard = serialized();
    reset();
    let _window = opengl(Listener { name: "gl" });
    let call = captured_create();
    let (key, flags, virtual_key) = press_a();

    call.keystroke(key, flags, virtual_key, 1);

    assert!(
        events().is_empty(),
        "focus being taken away is not a keystroke, got {:?}",
        events()
    );
}

#[test]
fn an_undecodable_keystroke_is_reported_rather_than_delivered() {
    let _guard = serialized();
    reset();
    let _window = opengl(Listener { name: "gl" });
    let call = captured_create();

    // Flags with neither the down bit nor the up bit are unreadable. The hook has no event to
    // hand over, and inventing one would deliver a keystroke the user never pressed.
    call.keystroke(
        b'a' as c_char,
        0 as xplm_sys::XPLMKeyFlags,
        b'a' as c_char,
        0,
    );

    assert!(
        events().is_empty(),
        "an undecodable keystroke must not reach the delegate, got {:?}",
        events()
    );
}

#[test]
fn an_unknown_mouse_status_is_answered_without_reaching_anything() {
    let _guard = serialized();
    reset();
    let _window = opengl(Listener { name: "gl" });
    let call = captured_create();

    assert_eq!(
        call.click(1, 2, 99 as xplm_sys::XPLMMouseStatus),
        0,
        "a status we cannot name must propagate rather than guess an action"
    );
    assert_eq!(
        call.right_click(1, 2, 99 as xplm_sys::XPLMMouseStatus),
        0,
        "the same for the right button"
    );
    assert!(
        events().is_empty(),
        "no action, no event, got {:?}",
        events()
    );
}

#[test]
fn a_callback_with_a_null_refcon_answers_and_reaches_nothing() {
    let _guard = serialized();
    reset();
    let _window = opengl(Listener { name: "gl" });
    let call = captured_create();
    let (key, flags, virtual_key) = press_a();
    // What X-Plane would pass if the refcon had gone missing: its own handle, and nothing else.
    let id = call.answered_with as XPLMWindowID;

    unsafe {
        if let Some(draw) = call.draw {
            draw(id, std::ptr::null_mut());
        }
        if let Some(on_key) = call.key {
            on_key(id, key, flags, virtual_key, std::ptr::null_mut(), 0);
        }
        let mouse = call.mouse.expect("the mouse slot should have been filled");
        assert_eq!(
            mouse(
                id,
                1,
                2,
                xplm_sys::xplm_MouseDown as _,
                std::ptr::null_mut()
            ),
            0,
            "with no window to ask, a click propagates"
        );
        let right_mouse = call
            .right_mouse
            .expect("the right-click slot should have been filled");
        assert_eq!(
            right_mouse(
                id,
                1,
                2,
                xplm_sys::xplm_MouseDown as _,
                std::ptr::null_mut()
            ),
            0,
            "and so does a right click"
        );
        let wheel = call.wheel.expect("the wheel slot should have been filled");
        assert_eq!(
            wheel(id, 1, 2, 0, 1, std::ptr::null_mut()),
            0,
            "and the wheel"
        );
        let cursor = call
            .cursor
            .expect("the cursor slot should have been filled");
        assert_eq!(
            cursor(id, 1, 2, std::ptr::null_mut()),
            xplm_sys::xplm_CursorDefault as xplm_sys::XPLMCursorStatus,
            "and the cursor answer is X-Plane's own default"
        );
    }

    assert!(
        events().is_empty(),
        "a null refcon must reach no delegate, got {:?}",
        events()
    );
}

#[test]
fn dropping_a_window_releases_the_handle_xplane_gave_us() {
    let _guard = serialized();
    reset();
    let window = opengl(Silent { name: "gl" });
    let id = captured_create().answered_with;

    drop(window);

    assert_eq!(
        calls(),
        vec!["XPLMCreateWindowEx", "XPLMDestroyWindow"],
        "the handle is released exactly once, when the last owner lets go"
    );
    assert_eq!(
        last_handle(),
        Some(id),
        "the destroy must name the handle X-Plane handed out, not some other window"
    );
}

#[test]
fn a_window_xplane_refused_is_reported_and_never_destroyed() {
    let _guard = serialized();
    reset();
    script_creation(false);

    let refused = Window::new_opengl(
        geometry(),
        WindowLayer::FloatingWindows,
        WindowDecorations::None,
        Silent { name: "gl" },
    );

    assert!(
        matches!(refused.as_ref(), Err(Error::CreateWindowFailed)),
        "a refused window is an error the caller can act on, got {:?}",
        refused.as_ref().err()
    );
    assert_eq!(
        calls(),
        vec!["XPLMCreateWindowEx"],
        "there is no handle to destroy, so the handle's Drop must not invent one"
    );
}

#[test]
#[allow(deprecated)]
fn the_legacy_constructor_keeps_the_layer_and_decorations_it_always_used() {
    let _guard = serialized();
    reset();
    script_creation(true);

    let window = Window::new(geometry(), Legacy::new("legacy"));
    let call = captured_create();

    assert_eq!(
        call.layer,
        WindowLayer::FloatingWindows as xplm_sys::XPLMWindowLayer,
        "`new()` always asked for the floating-windows layer, and still does"
    );
    assert_eq!(
        call.decorations,
        WindowDecorations::None as xplm_sys::XPLMWindowDecoration,
        "`new()` always asked for no decorations, and still does"
    );
    assert!(
        call.draw.is_some(),
        "a legacy window is drawn with OpenGL, so it must still be asked to draw itself"
    );

    call.ask_to_draw();
    assert_eq!(
        events(),
        vec!["legacy:draw"],
        "the adapter must hand the draw to the delegate it wraps"
    );
    assert_eq!(
        call.refcon,
        std::ptr::from_ref(&*window) as usize,
        "and the wrapped delegate is still found through the same refcon"
    );
}

#[test]
#[allow(deprecated)]
#[should_panic(expected = "Error creating window and this method cannot return errors")]
fn the_legacy_constructor_panics_when_xplane_refuses_the_window() {
    let _guard = serialized();
    reset();
    script_creation(false);

    // This is the only behavior change 0.5.0 makes for an existing caller. 0.4.x returned a
    // handle to a window that did not exist; this aborts. Both constructors document it, and
    // their deprecation notes say so.
    let _ = Window::new(geometry(), Legacy::new("legacy"));
}

#[test]
#[allow(deprecated)]
fn the_legacy_custom_constructor_passes_the_layer_it_is_given() {
    let _guard = serialized();
    reset();
    script_creation(true);

    let _window = Window::new_custom(
        geometry(),
        WindowLayer::Modal,
        WindowDecorations::RoundRectangle,
        Legacy::new("legacy"),
    );
    let call = captured_create();

    assert_eq!(
        call.layer,
        WindowLayer::Modal as xplm_sys::XPLMWindowLayer,
        "`new_custom()` exists to choose the layer, so the choice must reach X-Plane"
    );
    assert_eq!(
        call.decorations,
        WindowDecorations::RoundRectangle as xplm_sys::XPLMWindowDecoration,
        "and so must the decoration choice"
    );
}
