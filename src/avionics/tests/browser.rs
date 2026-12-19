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

//! Tests for the web-view content type: the creation struct's pattern of nulls, the page
//! callbacks, the `xplane.*` closures, and the SDK stubs and recorded state only they need.
//! `avionics::browser`'s counterpart in `tests.rs`, gated by the same feature.

use crate::js;

use super::*;

/// The url the `XPLMAvionicsSetURL` stub last received.
static LAST_URL: Mutex<Option<String>> = Mutex::new(None);
/// The script the `XPLMAvionicsInjectScript` stub last received.
static LAST_SCRIPT: Mutex<Option<String>> = Mutex::new(None);
/// The ignore-cache flag the refresh stub last received.
static LAST_IGNORE_CACHE: Mutex<Option<c_int>> = Mutex::new(None);
/// Every `xplane.<name>` registration, in the order they were made.
static BROWSER_FUNCTIONS: Mutex<Vec<RegisteredFunction>> = Mutex::new(Vec::new());
/// The text each `XPLMReturnString` call was handed, and the address the stub answered with.
/// Both are needed: the contract is that a browser callback returns the host's pointer
/// rather than a pointer to a buffer of its own, which is only checkable if the host's
/// addresses are recorded. Clearing them invalidates any pointer a test still holds, so
/// dereference one before the next `reset`.
static RETURNED_JSON: Mutex<Vec<String>> = Mutex::new(Vec::new());
static HOST_POINTERS: Mutex<Vec<usize>> = Mutex::new(Vec::new());
/// The host's own memory: every string `XPLMReturnString` was given, kept alive so the
/// pointers handed back stay readable while a test looks at them.
static HOST_ANSWERS: Mutex<Vec<CString>> = Mutex::new(Vec::new());
/// What the page callbacks and JS hook recorded, in the order they arrived.
static BROWSER_EVENTS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// One `XPLMAvionicsAddBrowserFunction`, as the stub saw it. The `refcon` is this crate's
/// registration record, so a test calling back through a slot has to pass the pair.
#[derive(Clone)]
struct RegisteredFunction {
    name: String,
    function: xplm_sys::XPLMAvionicsBrowserCallback_f,
    refcon: usize,
}

/// Copies a C string out of a stub argument. They all point into a caller's frame that is
/// gone by the time a test looks at them, so recording the pointer would record rubble.
fn copied(pointer: *const c_char) -> Option<String> {
    (!pointer.is_null()).then(|| {
        unsafe { CStr::from_ptr(pointer) }
            .to_string_lossy()
            .into_owned()
    })
}

#[no_mangle]
pub unsafe extern "C" fn XPLMAvionicsSetURL(
    in_avionics_id: xplm_sys::XPLMAvionicsID,
    in_url: *const c_char,
) {
    saw("XPLMAvionicsSetURL", in_avionics_id);
    *record(&LAST_URL) = copied(in_url);
}

#[no_mangle]
pub unsafe extern "C" fn XPLMAvionicsRefresh(
    in_avionics_id: xplm_sys::XPLMAvionicsID,
    in_ignore_cache: c_int,
) {
    saw("XPLMAvionicsRefresh", in_avionics_id);
    *record(&LAST_IGNORE_CACHE) = Some(in_ignore_cache);
}

#[no_mangle]
pub unsafe extern "C" fn XPLMAvionicsInjectScript(
    in_avionics_id: xplm_sys::XPLMAvionicsID,
    in_script: *const c_char,
) {
    saw("XPLMAvionicsInjectScript", in_avionics_id);
    *record(&LAST_SCRIPT) = copied(in_script);
}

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
fn host_answer() -> usize {
    *record(&HOST_POINTERS)
        .last()
        .expect("the host stub should have recorded an answer")
}

/// Clears what the browser stubs recorded, as the last part of `super::reset()` - which every
/// test here still calls, because the call log and the creation structs are shared with every
/// other test in the module. Named rather than imported so it cannot shadow `super::reset()`:
/// a name defined in this module wins over the same name arriving through `use super::*`, and
/// a test that silently cleared only half the state would then read back another test's calls.
pub(super) fn clear_recorded() {
    *record(&LAST_URL) = None;
    *record(&LAST_SCRIPT) = None;
    *record(&LAST_IGNORE_CACHE) = None;
    record(&BROWSER_FUNCTIONS).clear();
    record(&RETURNED_JSON).clear();
    record(&HOST_POINTERS).clear();
    record(&HOST_ANSWERS).clear();
    record(&BROWSER_EVENTS).clear();
}

/// A delegate that records the page callbacks it is given. A web view's `xplane.*` calls
/// are closures rather than hooks, so nothing here scripts those.
#[derive(Default)]
struct Page;

impl BrowserLoad for Page {
    fn page_finished(&mut self, url: &str) -> Option<String> {
        record(&BROWSER_EVENTS).push(format!("finished:{url}"));
        None
    }

    fn page_failed(&mut self, url: &str, error: Option<&str>) {
        record(&BROWSER_EVENTS).push(format!("failed:{url}:{}", error.unwrap_or("<none>")));
    }
}

/// A handler that records the call under `label` and answers with `answer`. The label is
/// the point: it says which of a device's names ran, which is what a plugin author gets to
/// decide instead of parsing the payload. Returned rather than boxed: `add_js_function` takes
/// the closure by value, and this crate's own record type is not the test's business.
fn handler(
    label: &'static str,
    answer: Option<&'static str>,
) -> impl FnMut(xplm_sys::XPLMAvionicsID, &str) -> Option<String> + 'static {
    move |_avionics, json| {
        record(&BROWSER_EVENTS).push(format!("{label}:{json}"));
        answer.map(str::to_string)
    }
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

/// Options for a 480x320 web view, with only the identity interesting: a new web view has no
/// page, and pointing one at a page is a `set_url` decision no creation option can make.
fn browser_options(device_id: &str) -> BrowserCreateOptions {
    BrowserCreateOptions {
        geometry: DeviceGeometry {
            screen: Size::from_wh(480, 320),
            bezel: Size::from_wh(520, 360),
            screen_offset: Point::from_xy(20, 20),
        },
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
        window_with_chrome: true,
        ..browser_options("com.example.checklist")
    });

    assert_eq!(
        calls(),
        vec!["XPLMCreateAvionicsEx"],
        "creating a web view is exactly one call - a new device is created with no page, and \
         navigation is a separate set_url decision"
    );
    assert_eq!(
        *record(&LAST_URL),
        None,
        "creation navigates nothing, which is what keeps the registration list open"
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

    // Both shapes of the description, because X-Plane says the pointer may be null.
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

/// A delegate that answers every finished navigation with a script - the shape the checklist
/// example uses to call the page's own start-up function.
struct Inserter;

impl BrowserLoad for Inserter {
    fn page_finished(&mut self, _url: &str) -> Option<String> {
        Some("window.injected = true;".to_string())
    }
}

/// The script a finished navigation returns is injected into the device X-Plane named: this
/// is how a plugin drives the page's initialization, the one moment the page's `xplane.*`
/// namespace is guaranteed.
#[test]
fn a_page_finished_script_is_injected_into_the_device() {
    let _guard = serialized();
    reset();
    *record(&SCRIPT_HANDLE) = Some(fake_handle() as usize);
    let device = Avionics::create_browser(&browser_options("com.example.inject"), Inserter)
        .expect("stubbed creation should be accepted");
    let call = captured_create();
    let refcon = call.refcon as *mut c_void;
    let handle = unsafe { device.handle() };
    let url = CString::new("https://example.invalid/a.html").expect("a test url");

    let finished = call
        .browser_finished
        .expect("the load-finished slot is installed");
    unsafe { finished(handle, url.as_ptr(), refcon) };

    assert_eq!(
        *record(&LAST_SCRIPT),
        Some("window.injected = true;".to_string()),
        "the script the delegate returned must arrive at the injection call"
    );
    assert_eq!(
        last_handle(),
        Some(handle as usize),
        "and it must be injected into the device X-Plane named"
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
        matches!(
            &again,
            Err(Error::AddJsError(js::Error::JsFunctionNameTaken(text))) if text == "getAltitude",
        ),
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

/// X-Plane builds the page's `xplane.*` namespace when the page starts loading, and the first
/// `set_url` is the device's first navigation. A registration after that is what this crate
/// refuses, where X-Plane's own answer would be a line in Log.txt and a function the plugin
/// believes it added.
///
/// The order this pins is the one a device that needs custom JavaScript has to use: every
/// registration is accepted while the device is pageless, and the list closes at the first
/// navigation.
#[test]
fn a_device_that_has_navigated_refuses_js_functions() {
    let _guard = serialized();
    reset();
    let mut device = created_browser(browser_options("com.example.navigated"));

    device
        .add_js_function("altitude", handler("altitude", None))
        .expect("a pageless device accepts registrations");
    device
        .set_url("https://example.invalid/b.html")
        .expect("a plain url should be accepted");

    let refused = device.add_js_function("log", handler("log", None));

    assert!(
        matches!(
            &refused,
            Err(Error::AddJsError(js::Error::JsFunctionAfterNavigation(name))) if name == "log"
        ),
        "pointing the device at its page navigates for the first time and closes the list, \
         got {refused:?}"
    );
    drop(device);
}

/// The hook's guard against a call that names no object: not a call to answer, but still a
/// Promise that has to settle. The hook is shared with the window side, and this is where a
/// registration can still be made to reach it.
#[test]
fn a_call_naming_no_object_never_reaches_the_closure() {
    let _guard = serialized();
    reset();
    let mut device = created_browser(browser_options("com.example.no_object"));
    device
        .add_js_function("altitude", handler("altitude", Some("4200")))
        .expect("a plain name should be accepted");
    let registered = registrations().pop().expect("one registration");
    record(&BROWSER_EVENTS).clear();

    let answer = unsafe {
        registered
            .function
            .expect("a registration always carries its callback")(
            std::ptr::null_mut(),
            std::ptr::null(),
            registered.refcon as *mut c_void,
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
            matches!(
                &refused,
                Err(Error::AddJsError(js::Error::InvalidJsFunctionName(text))) if *text == reason
            ),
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
