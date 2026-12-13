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
//! The 4.4 content types' half of the window tests: what a web-view window hands X-Plane at
//! creation and what it deliberately does not, what the two page-lifecycle hooks deliver, what
//! the four browser calls do to a window that is not a browser, and the `xplane.*` registration
//! only a window's own entry point can install.
//!
//! The `XPLMReturnString` these tests need is the one already in `avionics::tests::browser`.
//! Both environments return through the same `js::return_json`, and the test binary has room for
//! only one definition of a symbol. For the same reason the assertions here stop at "the answer
//! is a pointer the host handed out": reading what it points at would reach into that module's
//! arena while its own tests may be clearing it. The byte-level contract is pinned there.

use super::*;
use crate::js;
use std::ffi::{CStr, CString};

/// The page every browser window here is created pointing at.
const START_URL: &str = "https://hotstart.test/panel/index.html";
/// A different page, for showing one call reached X-Plane rather than the window's own default.
const OTHER_URL: &str = "https://hotstart.test/panel/fallback.html";

/// The url the `XPLMWindowSetURL` stub last received.
static LAST_URL: Mutex<Option<String>> = Mutex::new(None);
/// The script the `XPLMWindowInjectScript` stub last received.
static LAST_SCRIPT: Mutex<Option<String>> = Mutex::new(None);
/// The ignore-cache flag the refresh stub last received.
static LAST_IGNORE_CACHE: Mutex<Option<c_int>> = Mutex::new(None);
/// Every `xplane.<name>` registration made through the window entry point, in order. Each entry
/// carries the window it names. The `xplane.*` namespace is per window, and registering with the
/// window's own entry point rather than the avionics one is what makes a function callable.
static REGISTRATIONS: Mutex<Vec<RegisteredFunction>> = Mutex::new(Vec::new());

/// One `XPLMWindowAddBrowserFunction`, as the stub saw it. The `refcon` is this crate's
/// registration record, so a test calling back through a slot has to pass the pair.
#[derive(Clone)]
struct RegisteredFunction {
    window: usize,
    name: String,
    function: xplm_sys::XPLMBrowserCallback_f,
    refcon: usize,
}

/// Copies a C string out of a stub argument. They all point into a caller's frame that is gone
/// by the time a test looks at them, so recording the pointer would record rubble.
fn copied(pointer: *const c_char) -> Option<String> {
    (!pointer.is_null()).then(|| {
        unsafe { CStr::from_ptr(pointer) }
            .to_string_lossy()
            .into_owned()
    })
}

pub(super) fn clear_recorded() {
    *record(&LAST_URL) = None;
    *record(&LAST_SCRIPT) = None;
    *record(&LAST_IGNORE_CACHE) = None;
    record(&REGISTRATIONS).clear();
}

#[no_mangle]
pub unsafe extern "C" fn XPLMWindowSetURL(in_window_id: XPLMWindowID, in_url: *const c_char) {
    saw("XPLMWindowSetURL", in_window_id);
    *record(&LAST_URL) = copied(in_url);
}

#[no_mangle]
pub unsafe extern "C" fn XPLMWindowRefresh(in_window_id: XPLMWindowID, in_ignore_cache: c_int) {
    saw("XPLMWindowRefresh", in_window_id);
    *record(&LAST_IGNORE_CACHE) = Some(in_ignore_cache);
}

#[no_mangle]
pub unsafe extern "C" fn XPLMWindowInjectScript(
    in_window_id: XPLMWindowID,
    in_script: *const c_char,
) {
    saw("XPLMWindowInjectScript", in_window_id);
    *record(&LAST_SCRIPT) = copied(in_script);
}

#[no_mangle]
pub unsafe extern "C" fn XPLMWindowAddBrowserFunction(
    in_window_id: XPLMWindowID,
    in_name: *const c_char,
    in_function: xplm_sys::XPLMBrowserCallback_f,
    in_refcon: *mut c_void,
) {
    saw("XPLMWindowAddBrowserFunction", in_window_id);
    record(&REGISTRATIONS).push(RegisteredFunction {
        window: in_window_id as usize,
        name: copied(in_name).unwrap_or_default(),
        function: in_function,
        refcon: in_refcon as usize,
    });
}

fn last_url() -> Option<String> {
    record(&LAST_URL).clone()
}

fn last_script() -> Option<String> {
    record(&LAST_SCRIPT).clone()
}

fn last_ignore_cache() -> Option<c_int> {
    *record(&LAST_IGNORE_CACHE)
}

fn registrations() -> Vec<RegisteredFunction> {
    record(&REGISTRATIONS).clone()
}

impl CreateWindowCall {
    /// Tells this window its page finished loading, as X-Plane would.
    fn page_finished(&self, url: &str) {
        let url = CString::new(url).expect("a test url without a NUL byte");
        self.page_finished_raw(url.as_ptr());
    }

    /// As [`Self::page_finished`], but with the raw pointer, so a null one can be delivered too.
    fn page_finished_raw(&self, url: *const c_char) {
        let (id, refcon) = self.callback_args();
        let Some(on_finished) = self.load_finished else {
            panic!("a browser window must hand X-Plane a load-finished callback");
        };
        unsafe { on_finished(id, url, refcon) };
    }

    /// Tells this window a navigation failed; `None` error is X-Plane's "no description", which
    /// is a null pointer rather than an empty string.
    fn page_failed(&self, url: &str, error: Option<&str>) {
        let url = CString::new(url).expect("a test url without a NUL byte");
        let described = error.map(|text| CString::new(text).expect("a test error without a NUL"));
        let (id, refcon) = self.callback_args();
        let Some(on_error) = self.load_error else {
            panic!("a browser window must hand X-Plane a load-error callback");
        };
        unsafe {
            on_error(
                id,
                url.as_ptr(),
                described
                    .as_ref()
                    .map(|text| text.as_ptr())
                    .unwrap_or(std::ptr::null()),
                refcon,
            )
        };
    }

    /// As [`Self::page_failed`], but with no `refcon` at all.
    fn page_failed_without_refcon(&self, url: &str) {
        let url = CString::new(url).expect("a test url without a NUL byte");
        let (id, _refcon) = self.callback_args();
        let Some(on_error) = self.load_error else {
            panic!("a browser window must hand X-Plane a load-error callback");
        };
        unsafe { on_error(id, url.as_ptr(), url.as_ptr(), std::ptr::null_mut()) };
    }
}

/// Creates a browser window with the stubs scripted to accept it.
fn browser<D: BrowserWindowDelegate>(delegate: D) -> WindowRef {
    script_creation(true);
    Window::new_browser(
        geometry(),
        WindowLayer::FloatingWindows,
        WindowDecorations::None,
        START_URL,
        delegate,
    )
    .expect("stubbed browser creation should be accepted")
}

/// Creates a panel-graphics window with the stubs scripted to accept it.
fn panel_graphics<D: PanelGraphicsWindowDelegate>(delegate: D) -> WindowRef {
    script_creation(true);
    Window::new_panel_graphics(
        geometry(),
        WindowLayer::FloatingWindows,
        WindowDecorations::None,
        delegate,
    )
    .expect("stubbed panel-graphics creation should be accepted")
}

/// A delegate that does, from inside a page hook, everything the browser methods do. This
/// pattern used to abort the process, because the hook delivering the failure still held the
/// delegate's storage borrowed mutably.
struct Retrier;

impl BrowserWindowDelegate for Retrier {
    fn page_failed(&mut self, window: &Window, url: &str, error: Option<&str>) {
        event(format!(
            "retrier:page_failed:{url}:{}",
            error.unwrap_or("<none>")
        ));
        window
            .refresh(false)
            .expect("reloading from inside a page hook must not be refused");
        window
            .inject_script("window.retryQueued = true;")
            .expect("injecting from inside a page hook must not be refused");
        window
            .add_js_function("retryCount", |_id, _json| Some("1".to_string()))
            .expect("registering from inside a page hook must not be refused");
        window
            .set_url(OTHER_URL)
            .expect("pointing the page somewhere else from inside a page hook must work");
    }
}

#[test]
fn a_browser_window_hands_xplane_nothing_to_draw_and_two_page_callbacks() {
    let _guard = serialized();
    reset();
    let window = browser(Silent { name: "web" });
    let call = captured_create();

    assert_eq!(
        calls(),
        vec!["XPLMCreateWindowEx", "XPLMWindowSetURL"],
        "creating a browser window is the create plus the one url it is given"
    );
    assert_eq!(
        call.content_type,
        xplm_sys::xplm_WindowContentTypeBrowser as xplm_sys::XPLMWindowContentType,
        "the content type must be the one X-Plane draws itself"
    );
    assert!(
        call.draw.is_none(),
        "X-Plane draws a browser window itself, and a draw callback here makes the host refuse \
         the window"
    );
    assert!(
        call.load_finished.is_some() && call.load_error.is_some(),
        "both page-lifecycle slots must be filled, or the delegate never hears about a load"
    );
    assert_eq!(
        last_url().as_deref(),
        Some(START_URL),
        "the url the constructor was given must be the one the page is pointed at"
    );
    assert_eq!(
        call.refcon,
        std::ptr::from_ref(&*window) as usize,
        "the page hooks find their delegate through the same refcon as every other callback"
    );
}

#[test]
fn a_panel_graphics_window_keeps_its_draw_callback_and_asks_for_no_page_slots() {
    let _guard = serialized();
    reset();
    let _window = panel_graphics(Listener { name: "pg" });
    let call = captured_create();

    assert_eq!(
        call.content_type,
        xplm_sys::xplm_WindowContentTypePanelGraphics as xplm_sys::XPLMWindowContentType,
        "the panel-graphics content type is a different value from both of the others"
    );
    assert!(
        call.draw.is_some(),
        "a panel-graphics window still owns its pixels, so it must still be asked to draw"
    );
    assert!(
        call.load_finished.is_none() && call.load_error.is_none(),
        "a window with no page has no page to report on",
    );
    assert_eq!(
        calls(),
        vec!["XPLMCreateWindowEx"],
        "creating a panel-graphics window is exactly one call"
    );

    // The root surface `panel_drawing` builds asks X-Plane for nothing, so this drives the whole
    // dispatch: the slot, the trampoline's content-type arm, and the borrow it hands the delegate.
    call.ask_to_draw();
    assert_eq!(
        events(),
        vec!["pg:panel_draw"],
        "a panel-graphics draw must reach the panel arm with a surface, not the OpenGL one"
    );
}

#[test]
fn the_page_lifecycle_hooks_deliver_exactly_what_xplane_said() {
    let _guard = serialized();
    reset();
    let _window = browser(Silent { name: "web" });
    let call = captured_create();

    call.page_finished("https://hotstart.test/panel/a.html");
    call.page_failed(
        "https://hotstart.test/panel/b.html",
        Some("net::ERR_NAME_NOT_RESOLVED"),
    );
    call.page_failed("https://hotstart.test/panel/c.html", None);

    assert_eq!(
        events(),
        vec![
            "web:page_finished:https://hotstart.test/panel/a.html",
            "web:page_failed:https://hotstart.test/panel/b.html:net::ERR_NAME_NOT_RESOLVED",
            "web:page_failed:https://hotstart.test/panel/c.html:<none>",
        ],
        "a finished load is not a success guarantee, so both hooks must arrive with their own \
         url. A null description must stay `None` rather than become an empty string."
    );
}

#[test]
fn a_missing_page_url_arrives_empty_rather_than_missing() {
    let _guard = serialized();
    reset();
    let _window = browser(Silent { name: "web" });
    let call = captured_create();

    // X-Plane documents the url as present, so a null is a host bug. The answer to that is a
    // line in the log and a delegate that still runs, rather than a callback thrown away.
    call.page_finished_raw(std::ptr::null());

    assert_eq!(
        events(),
        vec!["web:page_finished:"],
        "a null url must reach the delegate as empty text"
    );
}

#[test]
fn a_page_hook_with_no_refcon_reaches_nothing() {
    let _guard = serialized();
    reset();
    let _window = browser(Silent { name: "web" });
    let call = captured_create();

    call.page_failed_without_refcon(START_URL);

    assert!(
        events().is_empty(),
        "a page hook with no window behind it must reach no delegate, got {:?}",
        events()
    );
}

#[test]
fn browser_calls_refuse_a_window_that_is_not_a_browser() {
    let _guard = serialized();
    reset();
    let window = opengl(Silent { name: "gl" });
    let created = calls();

    assert!(
        matches!(window.set_url(OTHER_URL), Err(Error::NotABrowser)),
        "pointing an OpenGL window at a url is a caller bug, not something to hand X-Plane"
    );
    assert!(
        matches!(window.refresh(false), Err(Error::NotABrowser)),
        "and so is reloading one"
    );
    assert!(
        matches!(window.inject_script("1 + 1"), Err(Error::NotABrowser)),
        "and so is running script in one"
    );
    assert!(
        matches!(
            window.add_js_function("altitude", |_id, _json| None),
            Err(Error::NotABrowser)
        ),
        "and so is registering a function on one"
    );
    assert_eq!(
        calls(),
        created,
        "a refusal must not reach X-Plane at all, in either direction"
    );
}

#[test]
fn the_browser_calls_reach_xplane_with_this_window_s_handle() {
    let _guard = serialized();
    reset();
    let window = browser(Silent { name: "web" });
    let id = captured_create().answered_with;
    record(&CALLS).clear();

    window
        .set_url(OTHER_URL)
        .expect("a browser window takes a url");
    assert_eq!(
        last_url().as_deref(),
        Some(OTHER_URL),
        "the url must arrive verbatim"
    );
    assert_eq!(
        last_handle(),
        Some(id),
        "the call must name this window, not whichever handle the stub last saw"
    );

    window
        .inject_script("xplane.setHeading(270);")
        .expect("a browser window takes script");
    assert_eq!(
        last_script().as_deref(),
        Some("xplane.setHeading(270);"),
        "the script must arrive verbatim, semicolons and all"
    );

    window.refresh(true).expect("a browser window reloads");
    assert_eq!(
        last_ignore_cache(),
        Some(1),
        "`ignore_cache` is X-Plane's `int`, and true means bypass the cache"
    );
    window.refresh(false).expect("a browser window reloads");
    assert_eq!(last_ignore_cache(), Some(0), "and false means do not");

    assert_eq!(
        calls(),
        vec![
            "XPLMWindowSetURL",
            "XPLMWindowInjectScript",
            "XPLMWindowRefresh",
            "XPLMWindowRefresh"
        ],
        "four calls, four effects: none of these wrappers makes extra trips into X-Plane"
    );
}

#[test]
fn a_string_xplane_takes_as_a_c_string_is_refused_before_the_call() {
    let _guard = serialized();
    reset();
    let window = browser(Silent { name: "web" });
    let created = calls();

    let refused = window.set_url("https://hotstart.test/\0page.html");
    assert!(
        matches!(refused, Err(Error::Nul(_))),
        "an interior NUL cannot reach X-Plane, and stopping it is the only honest answer, got \
         {refused:?}"
    );
    let refused = window.inject_script("let x = 1;\0let y = 2;");
    assert!(
        matches!(refused, Err(Error::Nul(_))),
        "the same for a script, got {refused:?}"
    );
    assert_eq!(
        calls(),
        created,
        "a refused string must not leave a half-applied page behind"
    );
}

#[test]
fn a_js_function_is_registered_on_the_window_s_own_entry_point() {
    let _guard = serialized();
    reset();
    let window = browser(Silent { name: "web" });
    let id = captured_create().answered_with;
    record(&CALLS).clear();

    window
        .add_js_function("altitude", |_id, _json| Some("4200".to_string()))
        .expect("a browser window takes a function");

    let registered = registrations();
    assert_eq!(
        registered.len(),
        1,
        "one name registered is one registration the host saw"
    );
    assert_eq!(
        registered[0].name, "altitude",
        "under the name the page will write"
    );
    assert_eq!(
        registered[0].window, id,
        "on this window. The avionics entry point takes the same `void *` and would register \
         nothing that this page can ever call."
    );
    assert!(
        registered[0].function.is_some(),
        "with a callback to run, which is the only thing the page can invoke"
    );
    assert_eq!(
        calls(),
        vec!["XPLMWindowAddBrowserFunction"],
        "registering is exactly one call, and only ever the window's own"
    );
}

#[test]
fn each_registered_name_runs_its_own_handler_with_the_window_it_belongs_to() {
    let _guard = serialized();
    reset();
    let window = browser(Silent { name: "web" });
    let id = captured_create().answered_with;

    window
        .add_js_function("altitude", move |reported, json| {
            event(format!("js:altitude:{}:{json}", reported as usize));
            Some("4200".to_string())
        })
        .expect("the first name should register");
    window
        .add_js_function("log", move |reported, json| {
            event(format!("js:log:{}:{json}", reported as usize));
            None
        })
        .expect("the second name should register");
    let registered = registrations();
    record(&EVENTS).clear();

    for (entry, name) in [(&registered[0], "altitude"), (&registered[1], "log")] {
        let json = CString::new("{\"want\":1}").expect("a test payload without a NUL byte");
        let answer = unsafe {
            entry
                .function
                .expect("a registration always carries its callback")(
                id as XPLMWindowID,
                json.as_ptr(),
                entry.refcon as *mut c_void,
            )
        };
        assert!(
            !answer.is_null(),
            "`{name}` must answer X-Plane with a pointer, never with NULL"
        );
    }

    assert_eq!(
        events(),
        vec![
            format!("js:altitude:{id}:{{\"want\":1}}"),
            format!("js:log:{id}:{{\"want\":1}}"),
        ],
        "X-Plane's callback cannot say which name the page called, so one closure per name is \
         the only way to tell - and what it reports about the window must be this window's handle"
    );
}

#[test]
fn a_handler_is_not_run_when_the_host_has_nothing_to_report() {
    let _guard = serialized();
    reset();
    let window = browser(Silent { name: "web" });
    let _id = captured_create().answered_with;

    window
        .add_js_function("altitude", |_id, _json| {
            event("js:altitude:ran");
            Some("4200".to_string())
        })
        .expect("the name should register");
    let registered = registrations();
    record(&EVENTS).clear();

    let answer = unsafe {
        registered[0]
            .function
            .expect("a registration always carries its callback")(
            std::ptr::null_mut(),
            std::ptr::null(),
            registered[0].refcon as *mut c_void,
        )
    };

    assert!(
        !answer.is_null(),
        "even with nothing to report, the page's Promise must be allowed to settle"
    );
    assert!(
        events().is_empty(),
        "a call naming no object is not a call to answer, got {:?}",
        events()
    );
}

#[test]
fn a_name_registered_twice_on_one_window_is_refused() {
    let _guard = serialized();
    reset();
    let window = browser(Silent { name: "web" });
    let _id = captured_create().answered_with;

    window
        .add_js_function("altitude", |_id, _json| Some("1".to_string()))
        .expect("the first registration should be accepted");
    let again = window.add_js_function("altitude", |_id, _json| Some("2".to_string()));

    assert!(
        matches!(
            &again,
            Err(Error::AddJsError(js::Error::JsFunctionNameTaken(text))) if text == "altitude"
        ),
        "X-Plane keeps the first registration and drops the second silently, leaving the plugin \
         holding a function it believes it added, got {again:?}",
    );
    assert_eq!(
        registrations().len(),
        1,
        "the refusal must mean nothing reached X-Plane the second time"
    );
}

#[test]
fn two_windows_keep_their_own_xplane_namespace() {
    let _guard = serialized();
    reset();
    let first = browser(Silent { name: "web-a" });
    let first_id = captured_create().answered_with;
    let second = browser(Silent { name: "web-b" });
    let second_id = captured_create().answered_with;

    first
        .add_js_function("altitude", |_id, _json| Some("1".to_string()))
        .expect("the first window takes the name");
    second
        .add_js_function("altitude", |_id, _json| Some("2".to_string()))
        .expect("the second window takes the same name");

    let registered = registrations();
    assert_eq!(
        registered.len(),
        2,
        "the namespace is per window, so the same name on two windows is perfectly good"
    );
    assert_eq!(
        (registered[0].window, registered[1].window),
        (first_id, second_id),
        "and each registration must name the window it was made on"
    );
}

#[test]
fn a_name_the_page_cannot_write_is_refused_before_the_call() {
    let _guard = serialized();
    reset();
    let window = browser(Silent { name: "web" });
    let created = calls();

    for (name, reason) in [
        ("", "must not be empty"),
        ("1bad", "must start with a letter, `_` or `$`"),
        (
            "spaced name",
            "must contain only characters a JavaScript identifier may hold",
        ),
        (
            "__proto__",
            "must not be `__proto__`, which would redefine the object instead of a function",
        ),
        (
            "nul\0inside",
            "must contain only characters a JavaScript identifier may hold",
        ),
    ] {
        let refused = window.add_js_function(name, |_id, _json| None);
        assert!(
            matches!(
                &refused,
                Err(Error::AddJsError(js::Error::InvalidJsFunctionName(text))) if *text == reason
            ),
            "[{name}] must be refused with \"{reason}\", got {refused:?}",
        );
    }
    assert_eq!(
        calls(),
        created,
        "every refusal happens here, so X-Plane is never asked to install a name no page can \
         call."
    );
}

#[test]
fn every_browser_method_still_works_from_inside_a_page_hook() {
    let _guard = serialized();
    reset();
    let _window = browser(Retrier);
    let call = captured_create();

    // A regression here aborts the process rather than failing the test, because the panic
    // would start inside an `extern "C"` trampoline. That is the same failure a plugin would
    // take to the simulator. This hook is exactly where a plugin reaches for a fallback page.
    call.page_failed(START_URL, Some("net::ERR_CONNECTION_REFUSED"));

    assert_eq!(
        events(),
        vec![format!(
            "retrier:page_failed:{START_URL}:net::ERR_CONNECTION_REFUSED"
        )],
        "the hook ran, and reached the point where it could complain about any of this"
    );
    assert_eq!(
        last_ignore_cache(),
        Some(0),
        "the refresh made it through from inside the hook"
    );
    assert_eq!(
        last_script().as_deref(),
        Some("window.retryQueued = true;"),
        "and so did the injection"
    );
    assert_eq!(
        registrations().len(),
        1,
        "and so did registering a function on the very window whose hook is running"
    );
    assert_eq!(
        last_url().as_deref(),
        Some(OTHER_URL),
        "and so did the fallback url that is the whole reason the hook exists"
    );
}

/// Which browser method to attempt, for the guard test below.
#[cfg(debug_assertions)]
#[derive(Copy, Clone)]
enum BrowserCall {
    SetUrl,
    Refresh,
    InjectScript,
    AddJsFunction,
}

#[cfg(debug_assertions)]
/// Attempts one browser call on another thread and returns the panic message the guard produced.
///
/// `#[should_panic]` inspects the test thread and would pass silently on a panic elsewhere, so
/// the capture is explicit. The `Send` wrapper stands in for the mistake the guard exists for: a
/// `!Send` handle stashed behind `unsafe` and used from a flight loop. That is where a "reload
/// when the avionics bus changes" bug actually comes from.
fn guard_message(window: &Window, which: BrowserCall) -> String {
    struct SendPtr<T>(*mut T);
    // SAFETY: a test-only stand-in for that pattern; the reference made from it is used only on
    // the spawned thread, and this window outlives the join.
    unsafe impl<T> Send for SendPtr<T> {}
    // Taken through a method, not `raw.0`: a field path in the closure body would capture the
    // `!Send` raw pointer itself instead of the wrapper.
    impl<T> SendPtr<T> {
        fn pointer(&self) -> *mut T {
            self.0
        }
    }

    let raw = SendPtr(std::ptr::from_ref(window).cast_mut());
    std::thread::spawn(move || {
        let window = unsafe { &*raw.pointer() };
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match which {
            BrowserCall::SetUrl => window.set_url(OTHER_URL).map(|_| ()),
            BrowserCall::Refresh => window.refresh(false),
            BrowserCall::InjectScript => window.inject_script("1 + 1"),
            BrowserCall::AddJsFunction => window
                .add_js_function("elsewhere", |_id, _json| None)
                .map(|_| ()),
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

#[cfg(debug_assertions)]
#[test]
fn the_main_thread_guard_catches_every_browser_call_and_names_it() {
    let _guard = serialized();
    reset();
    let window = browser(Silent { name: "web" });
    let _id = captured_create();

    for (which, expected) in [
        (BrowserCall::SetUrl, "XPLMWindowSetURL"),
        (BrowserCall::Refresh, "XPLMWindowRefresh"),
        (BrowserCall::InjectScript, "XPLMWindowInjectScript"),
        (BrowserCall::AddJsFunction, "XPLMWindowAddBrowserFunction"),
    ] {
        let message = guard_message(&window, which);
        assert!(
            message.contains(expected),
            "the guard fires for all four browser calls; a message naming the wrong one sends \
             the reader to the wrong place: {message}"
        );
        assert!(
            message.contains("window::Window"),
            "and it must name the handle type it is guarding, not another module's: {message}"
        );
    }
    assert!(
        events().is_empty(),
        "a guarded call must not have reached the delegate either, got {:?}",
        events()
    );
}
