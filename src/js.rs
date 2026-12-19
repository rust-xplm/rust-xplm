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
//! JavaScript engine helper functions and types used by windows and avionics containing webviews.
//!
//! The `xplane.<name>` functions a web page can call, shared by the two things that can host a web
//! view: an avionics device and a plugin window. Registering one takes a name and a closure,
//! refuses a name a page could not write or that this browser already registered, refuses any
//! registration once the browser has started navigating to its first URL, keeps the closure
//! alive for as long as the browser object does, and installs the single callback that dispatches a
//! call to the right closure - X-Plane hands the callback the object and the JSON but never the
//! name, so the registration record is what tells the names apart. `return_json` is the crate's
//! only call to `XPLMReturnString`, the one pointer kind a browser callback may answer with. The
//! machinery is crate-internal; this module is public because [`Error`] reaches plugin code inside
//! `avionics::Error::AddJsError` and `window::Error::AddJsError`. Requires `xplm440`.

use std::cell::Cell;
use std::ffi::{c_char, c_void, CString};

use crate::utils::text_or_empty;

/// One browser's `xplane.<name>` registrations, and whether that browser has already started
/// navigating.
#[derive(Default)]
pub(crate) struct JsRegistrations {
    /// The registered functions, in registration order.
    ///
    /// Each record is boxed on its own because X-Plane keeps that record's address as the
    /// `refcon` of a registration, so growing this list must never move a record - the one
    /// thing `clippy::vec_box` would like to take away, which is why the allow sits on the
    /// field the lint objects to.
    #[allow(clippy::vec_box)]
    functions: Vec<Box<JsFunction>>,
    /// Set once the containing object has navigated to its first URL. X-Plane builds the
    /// page's `xplane.*` namespace when the page loads and refuses registrations after
    /// that, so the list remembers the fact and [`add_js_function_common`] turns a later
    /// attempt into an error instead of handing X-Plane a call it will silently drop.
    navigated: Cell<bool>,
}

impl JsRegistrations {
    /// Marks this browser as having started navigating, which closes the list to further
    /// registrations. The containing object calls this from its `set_url` method when it points
    /// its page at a URL: the constructors that create the web view -
    /// [`crate::avionics::Avionics::create_browser`] and [`crate::window::Window::new_browser`] -
    /// take no url of their own, so `set_url` is the only way the mark gets set.
    pub(crate) fn mark_navigated(&self) {
        self.navigated.set(true);
    }

    /// Whether the browser has already started navigating, and therefore refuses new
    /// registrations.
    fn navigated(&self) -> bool {
        self.navigated.get()
    }
}

/// One browser function's body: the device or window X-Plane is reporting on, which is the same
/// value `Avionics::handle()` or `Window::id()` returns, and the JSON the page passed. It answers
/// with the JSON the page's Promise resolves to, or `None` for `null`.
type JsHandler = dyn FnMut(*mut c_void, &str) -> Option<String>;

/// One `xplane.<name>` function registered on a browser device or window: its name, and the
/// closure that answers a call on it.
///
/// The boxed record is what crosses to X-Plane as the registration's `refcon`, and it is the
/// only way a callback can learn which of the browser's names the page called - X-Plane's
/// callback gets the device, the JSON and the `refcon`, and nothing else. So the name is kept
/// for registering and for refusing a repeat, and the closure is kept because this crate owns it
/// from registration until the device or window is destroyed.
pub(crate) struct JsFunction {
    /// The name as the page sees it, as a C string because that is what the SDK call takes.
    name: CString,
    /// What a call on this name runs, in the plugin's own words.
    handler: Box<JsHandler>,
}

/// Checks the rules a JS function's name has to satisfy for a page to be able to call it.
///
/// X-Plane states no rules here and gives no feedback for a bad name beyond a line in Log.txt,
/// but a name the page cannot write is not a function at all: X-Plane exposes these as
/// `xplane.<name>(arg)`, so the name has to be one a JavaScript engine will parse. The two
/// character rules ask the same XID tables that decision is made from. Three choices inside that
/// rule are worth knowing about:
///
/// - **Unicode names are allowed**, so `xplane.état(arg)` and `xplane.高度(arg)` are functions
///   like any other. Refusing them would be this crate's invention: the page can write them,
///   X-Plane passes the bytes through unchanged, and a name that reads naturally in the plugin's
///   own language is a name a plugin will reach for.
/// - **Reserved words are allowed**, so `xplane.class(arg)` and even `xplane.let(arg)` work.
///   These names are used as *property* names, which ECMAScript has legalised since ES5, so
///   refusing them would turn down working code over a style preference.
/// - **`__proto__` is refused.** A legal identifier, and the one name that must not be reached
///   for: a page's `xplane` object is a plain object, and assigning that property changes the
///   object's prototype instead of defining a function - so the plugin would get no function, and
///   no error either.
///
/// `$` and `_` are added by hand: `unicode_ident`'s tables are the Unicode properties alone, and
/// those two are what ECMAScript layers on top of them.
fn check_js_function_name(name: &str) -> Result<(), Error> {
    let mut characters = name.chars();
    let Some(first) = characters.next() else {
        return Err(Error::InvalidJsFunctionName("must not be empty"));
    };
    // ECMAScript's IdentifierStart is ID_Start plus `_` and `$`, and its IdentifierPart is
    // ID_Continue plus those two. XID_Start and XID_Continue are the NFC-stable forms of the same
    // two properties, which is what a page's parser actually works from.
    let starts = |c: char| c == '_' || c == '$' || unicode_ident::is_xid_start(c);
    let continues = |c: char| c == '_' || c == '$' || unicode_ident::is_xid_continue(c);
    if !starts(first) {
        return Err(Error::InvalidJsFunctionName(
            "must start with a letter, `_` or `$`",
        ));
    }
    if !characters.all(continues) {
        return Err(Error::InvalidJsFunctionName(
            "must contain only characters a JavaScript identifier may hold",
        ));
    }
    if name == "__proto__" {
        return Err(Error::InvalidJsFunctionName(
            "must not be `__proto__`, which would redefine the object instead of a function",
        ));
    }
    Ok(())
}

/// One `xplane.<name>` call, as X-Plane delivers it: the browser object, the page's JSON, and the
/// `refcon` this module registered for the name.
pub(crate) type JsHookFunc = unsafe extern "C" fn(
    object: *mut c_void,
    json: *const c_char,
    refcon: *mut c_void,
) -> *const c_char;

/// The SDK call that installs a hook: `XPLMAvionicsAddBrowserFunction` for a device,
/// `XPLMWindowAddBrowserFunction` for a window. They take the same arguments, and using the
/// wrong one registers nothing the page can call.
pub(crate) type JsRegistratorFunc = unsafe extern "C" fn(
    object: *mut c_void,
    name: *const c_char,
    hook: Option<JsHookFunc>,
    refcon: *mut c_void,
);

/// Which kind of browser object a registration belongs to, so its log lines say so.
pub(crate) trait JsHandlerEnvironment {
    /// The tag in `[...]` on this environment's log lines: `device` or `window`.
    const NAME: &'static str;
}

/// Handles common registration of custom JavaScript function handlers. Returns an error
/// if any of the registration requirements were not met and therefore the handler was
/// not registered with X-Plane.
pub(crate) fn add_js_function_common<N, F, E>(
    object: *mut c_void,
    js_functions: &mut JsRegistrations,
    name: N,
    registrator: JsRegistratorFunc,
    handler: F,
) -> Result<(), Error>
where
    N: AsRef<str>,
    F: FnMut(*mut c_void, &str) -> Option<String> + 'static,
    E: JsHandlerEnvironment,
{
    let text = name.as_ref();
    // The browser's state comes before the name's: X-Plane builds the page's `xplane.*`
    // namespace when the page starts loading and refuses registrations after that, so once
    // the browser has navigated there is nothing to register into, and handing X-Plane the
    // call would only earn a line in Log.txt and a plugin holding a function it believes it
    // added. Refuse here instead, where the caller can see why.
    if js_functions.navigated() {
        return Err(Error::JsFunctionAfterNavigation(text.to_string()));
    }
    check_js_function_name(text)?;
    // The above call should never let a Nul through, but in case it ever gets refactored or
    // removed, we'd rather return an error than panic.
    let name = CString::new(text)
        .map_err(|_| Error::InvalidJsFunctionName("must not contain NUL characters"))?;
    // A name registered twice is what this list exists to catch: X-Plane keeps the first
    // registration, reports the second to the plugin's error callback and drops it, which
    // leaves the plugin holding a function it believes it added.
    if js_functions.functions.iter().any(|done| done.name == name) {
        return Err(Error::JsFunctionNameTaken(text.to_string()));
    }
    // Mutable because this registration's `refcon` is the record's address as a `*mut`,
    // which is what a callback needs. The handle's list owns the record from here on, so
    // the closure lives exactly as long as the device or window it belongs to.
    let mut function = Box::new(JsFunction {
        name,
        handler: Box::new(handler),
    });
    let refcon = std::ptr::from_mut(&mut *function).cast::<c_void>();
    unsafe {
        registrator(
            object,
            function.name.as_ptr(),
            Some(js_function_hook::<E>),
            refcon,
        )
    };
    js_functions.functions.push(function);
    Ok(())
}

unsafe extern "C" fn js_function_hook<E: JsHandlerEnvironment>(
    object: *mut c_void,
    json: *const c_char,
    refcon: *mut c_void,
) -> *const c_char {
    if object.is_null() {
        crate::debugln!(
            "[{}] browser function callback arrived with a null object",
            E::NAME
        );
        return return_json::<E>(None);
    }
    if refcon.is_null() {
        crate::debugln!(
            "[{}] browser function callback arrived with a null refcon",
            E::NAME
        );
        return return_json::<E>(None);
    }
    // SAFETY: the record `add_js_function` boxed for this very registration. The handle owns
    // it, and `Drop` destroys the owner struct before its fields are dropped, so the record is
    // alive for every call X-Plane can make - and X-Plane keys these registrations on the
    // device or window, so destroying it is the last thing this name will ever see.
    let function = unsafe { &mut *refcon.cast::<JsFunction>() };
    let json = unsafe { text_or_empty(E::NAME, "browser function", json) };
    let answer = (function.handler)(object, &json);
    return_json::<E>(answer.as_deref())
}

/// Hands a browser function's answer to X-Plane, which is the only way to return one.
///
/// X-Plane is explicit: a browser callback must return what `XPLMReturnString` gave it,
/// and any other pointer - a literal, a static buffer, a string of ours still in our own
/// memory - is reported to the plugin's error callback and to Log.txt, dropped, and resolved
/// to `null`. X-Plane copies the bytes here, so `answer` may be a local. This is the crate's
/// only call to `XPLMReturnString`, and it stays private: outside a callback whose return
/// value is a string, X-Plane says calling it is fatal.
///
/// And the bytes are not a string payload: X-Plane interprets them as raw JavaScript inside
/// the page's engine, so the page's Promise resolves to the value the text denotes - a
/// `{"alt":3600}` answer arrives as an object, not as a string a page would have to parse.
/// Both `add_js_function`s document the page side of that contract.
fn return_json<E: JsHandlerEnvironment>(answer: Option<&str>) -> *const c_char {
    // `None` is a page that gets `null`, and so is anything that cannot be a C string at
    // all: an unsendable answer is a plugin bug, and the one thing not to do with a plugin
    // bug is hand X-Plane a pointer it will reject.
    let text = answer.unwrap_or("null");
    let owned = match CString::new(text) {
        Ok(text) => text,
        Err(_) => {
            crate::debugln!(
                "[{}] browser function returned text with a NUL byte",
                E::NAME
            );
            CString::new("null").expect("a literal that contains no NUL byte")
        }
    };
    // SAFETY: reached only from `js_function_hook`, i.e. from inside a callback whose return
    // slot X-Plane expects to be filled from here.
    unsafe { xplm_sys::XPLMReturnString(owned.as_ptr()) }
}

/// Errors generated during JavaScript function registration. If a registration returns an
/// error, nothing was registered with X-Plane and the handler will never be called.
#[derive(thiserror::Error, Debug)]
pub enum Error {
    /// A string X-Plane takes as a C string contained a NUL byte. Currently unreachable: JS
    /// function names are checked for structure first, and that check rejects NUL bytes. Kept as
    /// a safeguard in case the name check is ever relaxed.
    #[error(transparent)]
    Nul(#[from] std::ffi::NulError),
    /// A JS function name was refused before the call, for the reason in `{0}`.
    ///
    /// X-Plane documents no rules for these names and no feedback for a bad one beyond a
    /// line in Log.txt, but a name the page cannot write is not a function: these are reached
    /// as `xplane.<name>(arg)`, so the name has to be a JavaScript identifier.
    #[error("invalid browser function name: {0}")]
    InvalidJsFunctionName(&'static str),
    /// A name was already registered as a JS function on this device or window, so registering it
    /// again would be silently thrown away: X-Plane keeps the first registration and reports the
    /// second to the plugin's error callback.
    ///
    /// Refusing here turns that into an error a plugin can see. It is per browser object, because
    /// every device and every window has its own `xplane.*` namespace, so the same name on two of
    /// them is fine.
    #[error("browser function {0} is already registered")]
    JsFunctionNameTaken(String),
    /// A JS function was registered after the browser had already started navigating to its
    /// first URL. X-Plane builds the page's `xplane.*` namespace when the page loads and
    /// refuses registrations after that, so every function has to be added before the first
    /// URL is loaded: both [`crate::avionics::Avionics::create_browser`] and
    /// [`crate::window::Window::new_browser`] create their web view with no page, so the
    /// functions are added to a fresh device or window and the first
    /// [`crate::avionics::Avionics::set_url`] or [`crate::window::Window::set_url`] comes
    /// after them.
    #[error(
        "cannot register browser function {0}: the browser has already started navigating; \
         all JavaScript functions must be added before the first URL is loaded"
    )]
    JsFunctionAfterNavigation(String),
}
