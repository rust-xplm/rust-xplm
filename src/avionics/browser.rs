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

//! The 4.4 web-view content type: the marker, the delegate the page drives, the options that
//! create one, the page methods and JS-function registrations on the handle, and the
//! callbacks behind them all. Implementation detail of [`crate::avionics`]; everything public
//! here is re-exported from that module, so a plugin author writes
//! `xplm::avionics::Browser` and never this path.
//!
//! Gated by the module declaration in the parent, which is why nothing in here repeats the
//! `xplm440` condition the parent used to spell out on every item.

// The two imports that were gated to `xplm440` in the parent for these items alone.
use std::borrow::Cow;
use std::ffi::CStr;

use super::*;

/// A screen that is a CEF web view, which this plugin neither draws nor drives by hand.
///
/// X-Plane renders the page over the whole bezel and samples the device's screen rectangle
/// out of it, so there is no screen-draw callback to offer - and, unlike every other content
/// type, no pointer or keyboard hooks either, because the web view consumes them. What a
/// plugin gets instead is the page's lifecycle ([`BrowserLoad::page_finished`],
/// [`BrowserLoad::page_failed`]), navigation ([`Avionics::set_url`], [`Avionics::refresh`],
/// [`Avionics::inject_script`]) and the `xplane.*` namespace a page calls back into
/// ([`Avionics::add_js_function`]).
///
/// A web view is a thing a device is created as, never a thing an existing device is
/// customized into; the SDK says so for both registration structs, so this marker pairs with
/// [`Created`] alone.
///
/// ```compile_fail
/// // "Browser content is only valid for devices you create here, not when customising a
/// // built-in device."
/// fn _built_in_as_a_web_view(
///     device: &xplm::avionics::Avionics<
///         xplm::avionics::SimCustomized,
///         xplm::avionics::Browser,
///     >,
/// ) {}
/// ```
///
/// ```compile_fail
/// // And a handle that registers nothing has chosen no screen at all.
/// fn _borrowed_as_a_web_view(
///     device: &xplm::avionics::Avionics<
///         xplm::avionics::SimOwned,
///         xplm::avionics::Browser,
///     >,
/// ) {}
/// ```
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum Browser {}

impl private::Sealed for Browser {}
impl ContentOf<Created> for Browser {
    type Delegate = dyn BrowserDelegate;
}

/// A browser device's page lifecycle.
///
/// The only callbacks a web view gives a delegate: X-Plane draws the screen and the page takes
/// the pointer, so there are no draw or input hooks here to default. Both are defaulted to
/// doing nothing, and - unlike a created device's brightness callback - doing nothing is
/// exactly what a null slot means to X-Plane, because neither answers with a value X-Plane
/// would otherwise have computed. Both are therefore installed for every browser device.
///
/// What the page *calls* is deliberately not part of this trait. A page's `xplane.<name>(json)`
/// runs the closure registered for that name by [`Avionics::add_js_function`], and that is the
/// only way a device can answer several names and know which one the page used: X-Plane's
/// callback is handed the device, the JSON and the `refcon`, and never the name, so no
/// delegate hook of ours could tell them apart.
pub trait BrowserLoad: AvionicsDelegate {
    /// The page's main frame finished loading.
    ///
    /// This is **not** a success guarantee: the header is explicit that a page rendering an
    /// HTTP error response - a server's 404 page, for instance - "finishes" here too.
    /// [`BrowserLoad::page_failed`] is the authoritative signal that a navigation failed. A
    /// page that needs its own HTTP status has to report it from JavaScript, through one of
    /// this device's `xplane.*` functions.
    fn page_finished(&mut self, _url: &str) {}

    /// A navigation failed at the network level: bad URL, host unreachable, TLS failure,
    /// missing file. `error` describes it and may be absent.
    ///
    /// A failure can still be followed by [`BrowserLoad::page_finished`], for a substitute
    /// error page, which is why this rather than that is the signal to act on.
    fn page_failed(&mut self, _url: &str, _error: Option<&str>) {}
}

/// A browser device's delegate: the page's lifecycle, and nothing else. A web view has no
/// draw or input hooks for one to answer, and its `xplane.*` functions are closures rather
/// than delegate methods - see [`Avionics::add_js_function`].
pub trait BrowserDelegate: BrowserLoad {}

impl<T: BrowserLoad> BrowserDelegate for T {}

/// Everything a browser device needs besides its delegate.
///
/// Compared with [`ScreenCreateOptions`] there is no `draw_on_demand` and no
/// [`BrightnessControl`]: a web page has no draw callback of ours to defer and no
/// brightness hook of ours to answer, and [`Avionics::needs_drawing`] is not even a method
/// on the handle this creates. There is a `url`, because a device whose screen is a page has
/// to start somewhere - see [`Avionics::create_browser`] for exactly when it is applied.
#[derive(Debug, Clone, Default)]
pub struct BrowserCreateOptions {
    /// The device's screen and bezel sizes.
    ///
    /// The page covers the whole bezel and X-Plane samples the screen rectangle out of it,
    /// so all three of these still say something about where the device's pixels come from.
    pub geometry: DeviceGeometry,
    /// The page to load straight after creation, or `None` for a device with no page until
    /// a later [`Avionics::set_url`].
    pub url: Option<String>,
    /// Draw the popup's chrome - its close and pop-out buttons - outside the bezel instead
    /// of letting them take pixels from it.
    pub window_with_chrome: bool,
    /// This device's unique id string, with the same rules as every other created device:
    /// every `create_*` constructor checks it before the call. See
    /// [`ScreenCreateOptions::device_id`].
    pub device_id: String,
    /// A user-readable name for the device, for X-Plane's own dialogs.
    pub device_name: String,
}

impl Avionics<Created, Browser> {
    /// Creates a cockpit device whose screen is a CEF web page.
    ///
    /// This is the only way to get a web view: the SDK allows browser content for created
    /// devices and refuses it for both kinds of built-in handle, so there is no
    /// `customize_browser` to write. X-Plane renders the page over the whole bezel and
    /// samples the device's screen rectangle out of it, which is why the delegate is a
    /// [`BrowserDelegate`] - page callbacks and JS calls - rather than anything with a draw
    /// or input hook, and why the handle this returns has no
    /// [`Avionics::needs_drawing`]: the screen is not ours to repaint.
    ///
    /// `options.url`, if given, is applied immediately after creation. There is no URL field
    /// in the creation struct, and none is needed: the header says `set_url` is safe to call
    /// before the web view has initialised, because X-Plane queues the load. A device
    /// created with no url shows nothing until a later [`Avionics::set_url`].
    ///
    /// ```no_run
    /// use xplm::avionics::{
    ///     Avionics, BrowserCreateOptions, BrowserLoad, Created, DeviceGeometry,
    /// };
    /// use xplm::geometry::{Point, Size};
    ///
    /// /// A checklist page that can ask the plugin for live data.
    /// #[derive(Default)]
    /// struct Checklist {
    ///     last_load_ok: bool,
    /// }
    ///
    /// impl BrowserLoad for Checklist {
    ///     fn page_finished(&mut self, url: &str) {
    ///         // Not a success guarantee: an error page finishes too.
    ///         println!("{url} is up");
    ///     }
    ///
    ///     fn page_failed(&mut self, _url: &str, error: Option<&str>) {
    ///         self.last_load_ok = false;
    ///         println!("navigation failed: {}", error.unwrap_or("no description"));
    ///     }
    /// }
    ///
    /// // A page's `xplane.*` calls are closures, not delegate hooks: see
    /// // [`Avionics::add_js_function`].
    ///
    /// # fn start() -> Result<(), xplm::avionics::Error> {
    /// let checklist: Avionics<_, _> = Avionics::create_browser(
    ///     &BrowserCreateOptions {
    ///         geometry: DeviceGeometry {
    ///             screen: Size::from_wh(480, 320),
    ///             bezel: Size::from_wh(520, 360),
    ///             screen_offset: Point::from_xy(20, 20),
    ///         },
    ///         url: Some("https://example.invalid/checklist.html".to_string()),
    ///         device_id: "com.example.checklist".to_string(),
    ///         device_name: "Checklist".to_string(),
    ///         ..BrowserCreateOptions::default()
    ///     },
    ///     Checklist::default(),
    /// )?;
    /// let _ = &checklist;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::InvalidDeviceId`] for an id that breaks X-Plane's rules, [`Error::Nul`] for
    /// a NUL byte in the id, the name or the url, and [`Error::CreateFailed`] if X-Plane
    /// refused the device. The strings are all checked before the call, so a refusal here
    /// never leaves a created device behind.
    pub fn create_browser<D: BrowserDelegate>(
        options: &BrowserCreateOptions,
        delegate: D,
    ) -> Result<Self, Error> {
        check_device_id(&options.device_id)?;
        let device_id = CString::new(options.device_id.as_str())?;
        let device_name = CString::new(options.device_name.as_str())?;
        // The url is turned into a C string before the device exists, so a url this crate
        // cannot hand over is refused without leaving a device to destroy behind it.
        let url = options.url.as_deref().map(CString::new).transpose()?;

        let mut boxed = Box::new(delegate);
        // The lifecycle callbacks are installed here, where the delegate type is still
        // known, so they use the same thin `refcon` as every other callback in this module.
        let delegate_ptr: *mut D = &mut *boxed;
        let delegate: Box<dyn BrowserDelegate> = boxed;
        let refcon = delegate_ptr.cast::<c_void>();

        let mut params = browser_params::<D>(options, &device_id, &device_name, refcon);
        let handle = unsafe { xplm_sys::XPLMCreateAvionicsEx(&mut params) };
        if handle.is_null() {
            return Err(Error::CreateFailed);
        }
        if let Some(url) = url.as_ref() {
            // Queued by X-Plane if the web view is not ready yet, which is the documented
            // reason there is no url in the creation struct.
            unsafe { xplm_sys::XPLMAvionicsSetURL(handle, url.as_ptr()) };
        }

        Ok(Avionics {
            handle,
            _delegate: delegate,
            identity: CreatedIdentity {
                device_id: options.device_id.clone(),
                device_name: options.device_name.clone(),
            },
            created_on: SameThread::capture(),
            js_functions: Vec::new(),
            touch: RefCell::new(None),
            _content: PhantomData,
        })
    }

    /// Points this device's page at `url`, replacing whatever it shows or has queued.
    ///
    /// Safe at any moment, including before the web view has finished initialising: X-Plane
    /// queues the load and applies it once the page is ready.
    ///
    /// # Errors
    ///
    /// [`Error::Nul`] if `url` contains a NUL byte.
    pub fn set_url<U: AsRef<str>>(&self, url: U) -> Result<(), Error> {
        let url = CString::new(url.as_ref())?;
        unsafe { xplm_sys::XPLMAvionicsSetURL(self.handle, url.as_ptr()) };
        Ok(())
    }

    /// Reloads the current page.
    ///
    /// `ignore_cache` bypasses the HTTP cache, the equivalent of a shift-reload in a
    /// browser.
    pub fn refresh(&self, ignore_cache: bool) {
        unsafe { xplm_sys::XPLMAvionicsRefresh(self.handle, c_int::from(ignore_cache)) };
    }

    /// Runs a JavaScript snippet in the page's main frame.
    ///
    /// The snippet sees the same `xplane.*` namespace the page does. Injected before the page
    /// has finished loading, it may run against an empty document - X-Plane's behaviour, not
    /// something this wrapper can improve on.
    ///
    /// # Errors
    ///
    /// [`Error::Nul`] if `script` contains a NUL byte.
    pub fn inject_script<S: AsRef<str>>(&self, script: S) -> Result<(), Error> {
        let script = CString::new(script.as_ref())?;
        unsafe { xplm_sys::XPLMAvionicsInjectScript(self.handle, script.as_ptr()) };
        Ok(())
    }

    /// Makes `xplane.<name>(arg)` callable from this device's page, answered by `handler`.
    ///
    /// One closure per name, which is the only way a device can know which name the page
    /// used: X-Plane's callback is handed the device, the JSON and the `refcon`, and never the
    /// name. `handler` is called with the device it is being called about - the same value
    /// [`Avionics::handle`] returns - and the JSON the page passed, and answers with the JSON
    /// the page's Promise resolves to, or `None` for `null`. Anything that is not valid JSON
    /// is a plugin error, reported to the plugin's error callback and to Log.txt, and the
    /// Promise resolves to `null` anyway.
    ///
    /// ```no_run
    /// use xplm::avionics::{Avionics, Browser, Created};
    ///
    /// # fn start(device: &mut Avionics<Created, Browser>) -> Result<(), xplm::avionics::Error> {
    /// // The page calls `xplane.altitude()` and gets whatever the plugin is holding.
    /// device.add_js_function("altitude", |_avionics, _json| Some("4200".to_string()))?;
    /// // A second name, a second closure: nothing has to parse the payload to know which ran.
    /// device.add_js_function("log", |_avionics, json| {
    ///     println!("the page said {json}");
    ///     None
    /// })?;
    /// // Registering one name twice is refused: X-Plane would keep the first registration,
    /// // report the second to the plugin's error callback and drop it.
    /// assert!(device.add_js_function("altitude", |_avionics, _json| None).is_err());
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// This crate owns the closure from the call onwards: it lives in the handle and is
    /// dropped when the device is destroyed. That is sound because X-Plane keys these
    /// registrations on the device, so nothing is called for a device that is gone.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidJsFunctionName`] for a name that is not a JavaScript identifier - so a
    /// page could not call it - before anything is registered, [`Error::JsFunctionNameTaken`]
    /// for a name this handle already registered, and [`Error::Nul`] for a NUL byte.
    pub fn add_js_function<N, F>(&mut self, name: N, handler: F) -> Result<(), Error>
    where
        N: AsRef<str>,
        F: FnMut(xplm_sys::XPLMAvionicsID, &str) -> Option<String> + 'static,
    {
        let text = name.as_ref();
        check_js_function_name(text)?;
        let name = CString::new(text)?;
        // A name registered twice is what this list exists to catch: X-Plane keeps the first
        // registration, reports the second to the plugin's error callback and drops it, which
        // leaves the plugin holding a function it believes it added.
        if self.js_functions.iter().any(|done| done.name == name) {
            return Err(Error::JsFunctionNameTaken(text.to_string()));
        }
        // Mutable because this registration's `refcon` is the record's address as a `*mut`,
        // which is what a callback needs. The handle's list owns the record from here on, so
        // the closure lives exactly as long as the device it belongs to.
        let mut function = Box::new(JsFunction {
            name,
            handler: Box::new(handler),
        });
        let refcon = std::ptr::from_mut(&mut *function).cast::<c_void>();
        unsafe {
            xplm_sys::XPLMAvionicsAddBrowserFunction(
                self.handle,
                function.name.as_ptr(),
                Some(js_function_hook),
                refcon,
            )
        };
        self.js_functions.push(function);
        Ok(())
    }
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

/// One browser device's `xplane.<name>` registrations.
///
/// Each record is boxed on its own because X-Plane keeps that record's address as the
/// `refcon` of a registration, so growing this list must never move a record - the one thing
/// `clippy::box_collection` would like to take away, which is why the alias carries the
/// explanation the lint will not accept on the field.
///
/// Visible to the parent because the handle owns the list: that is what keeps a closure alive
/// for every call X-Plane can make about it, and ownership is the safety argument rather than
/// something this module could hold privately.
pub(super) type JsRegistrations = Vec<Box<JsFunction>>;

/// One browser function's body: the device X-Plane is reporting on - the same value
/// [`Avionics::handle`] returns - and the JSON the page passed, answered with the JSON the
/// page's Promise resolves to, or `None` for `null`.
type JsHandler = dyn FnMut(xplm_sys::XPLMAvionicsID, &str) -> Option<String>;

/// One `xplane.<name>` function registered on a browser device: its name, and the closure
/// that answers a call on it.
///
/// The boxed record is what crosses to X-Plane as the registration's `refcon`, and it is the
/// only way a callback can learn which of a device's names the page called - X-Plane's
/// callback gets the device, the JSON and the `refcon`, and nothing else. So the name is kept
/// for registering and for refusing a repeat, and the closure is kept because this crate owns
/// it from registration until the device is destroyed.
///
/// `pub(super)` for the same reason as [`JsRegistrations`], and no further: only the handle
/// that owns the list ever names the record.
pub(super) struct JsFunction {
    /// The name as the page sees it, as a C string because that is what the SDK call takes.
    name: CString,
    /// What a call on this name runs, in the plugin's own words.
    handler: Box<JsHandler>,
}

/// Text from a string X-Plane documents as present, or empty text with a line to the log if
/// it is not.
///
/// Lossy rather than an error, because the alternative is throwing away a callback whose
/// payload this crate cannot name: the plugin's own URL or JSON is worth more mangled than
/// missing.
///
/// # Safety
///
/// `pointer` must be null or a valid NUL-terminated C string that outlives the returned
/// borrow, which is how every X-Plane string argument works.
unsafe fn text_or_empty<'a>(hook: &str, pointer: *const c_char) -> Cow<'a, str> {
    if pointer.is_null() {
        crate::debugln!("[avionics] {hook} callback arrived with a null string");
        return Cow::Borrowed("");
    }
    unsafe { CStr::from_ptr(pointer) }.to_string_lossy()
}

/// An optional string: for these callbacks a null pointer is X-Plane's way of saying there
/// is no value, which becomes `None` rather than an empty string.
///
/// # Safety
///
/// As [`text_or_empty`].
unsafe fn optional_text<'a>(pointer: *const c_char) -> Option<Cow<'a, str>> {
    if pointer.is_null() {
        return None;
    }
    Some(unsafe { CStr::from_ptr(pointer) }.to_string_lossy())
}

/// Hands a browser function's answer to X-Plane, which is the only way to return one.
///
/// The header is explicit: a browser callback must return what `XPLMReturnString` gave it,
/// and any other pointer - a literal, a static buffer, a string of ours still in our own
/// memory - is reported to the plugin's error callback and to Log.txt, dropped, and resolved
/// to `null`. X-Plane copies the bytes here, so `answer` may be a local. This is the crate's
/// only call to `XPLMReturnString`, and it stays private: outside a callback whose return
/// value is a string, the header says calling it is fatal.
fn return_json(answer: Option<&str>) -> *const c_char {
    // `None` is a page that gets `null`, and so is anything that cannot be a C string at
    // all: an unsendable answer is a plugin bug, and the one thing not to do with a plugin
    // bug is hand X-Plane a pointer it will reject.
    let text = answer.unwrap_or("null");
    let owned = match CString::new(text) {
        Ok(text) => text,
        Err(_) => {
            crate::debugln!("[avionics] browser function returned text with a NUL byte");
            CString::new("null").expect("a literal that contains no NUL byte")
        }
    };
    // SAFETY: reached only from `js_function_hook`, i.e. from inside a callback whose return
    // slot X-Plane expects to be filled from here.
    unsafe { xplm_sys::XPLMReturnString(owned.as_ptr()) }
}

/// Fills the SDK's creation struct for one browser device.
///
/// The pattern of nulls here is the whole design of the content type, so it is worth reading
/// as a statement rather than as unfilled fields: no draw slot, no brightness slot and no
/// input slot is filled, because a web view is drawn by X-Plane and takes its own pointer and
/// keyboard, and a [`BrowserDelegate`] could not express such a hook even if filling one made
/// sense. The two page callbacks are the only slots this content installs, and both are
/// installed unconditionally - a defaulted hook answers exactly as a null slot would, since
/// neither returns anything X-Plane would otherwise have computed.
fn browser_params<D: BrowserLoad>(
    options: &BrowserCreateOptions,
    device_id: &CString,
    device_name: &CString,
    refcon: *mut c_void,
) -> xplm_sys::XPLMCreateAvionics_t {
    let (screen_width, screen_height) = options.geometry.screen.into_wh();
    let (bezel_width, bezel_height) = options.geometry.bezel.into_wh();
    xplm_sys::XPLMCreateAvionics_t {
        structSize: mem::size_of::<xplm_sys::XPLMCreateAvionics_t>() as c_int,
        screenWidth: screen_width,
        screenHeight: screen_height,
        bezelWidth: bezel_width,
        bezelHeight: bezel_height,
        screenOffsetX: options.geometry.screen_offset.x(),
        screenOffsetY: options.geometry.screen_offset.y(),
        // Neither the on-demand flag nor the brightness choice is X-Plane's business for a
        // web view, so both stay at the SDK's own default rather than implying a screen this
        // plugin repaints or dims.
        drawOnDemand: 0,
        drawCallback: None,
        bezelDrawCallback: None,
        bezelClickCallback: None,
        bezelRightClickCallback: None,
        bezelScrollCallback: None,
        bezelCursorCallback: None,
        screenTouchCallback: None,
        screenRightTouchCallback: None,
        screenScrollCallback: None,
        screenCursorCallback: None,
        keyboardCallback: None,
        brightnessCallback: None,
        deviceID: device_id.as_ptr(),
        deviceName: device_name.as_ptr(),
        refcon,
        contentType: xplm_sys::xplm_WindowContentTypeBrowser as _,
        windowWithChrome: c_int::from(options.window_with_chrome),
        browserLoadFinishedFunc: Some(page_finished_hook::<D>),
        browserLoadErrorFunc: Some(page_failed_hook::<D>),
    }
}

/// A browser device's main frame finished loading.
///
/// The handle X-Plane names is this device's and the only handle we could have registered
/// for, so it is not used: `refcon` already identifies the delegate, which is all a callback
/// with no answer to give needs.
///
/// # Safety
///
/// Called only by X-Plane, on the main thread, with the `refcon` this module registered.
unsafe extern "C" fn page_finished_hook<D: BrowserLoad>(
    _avionics: xplm_sys::XPLMAvionicsID,
    url: *const c_char,
    refcon: *mut c_void,
) {
    let Some(delegate) = (unsafe { delegate_mut::<D>("page_finished", refcon) }) else {
        return;
    };
    let url = unsafe { text_or_empty("page_finished", url) };
    delegate.page_finished(&url);
}

/// A browser device's navigation failed at the network level.
///
/// # Safety
///
/// Called only by X-Plane, on the main thread, with the `refcon` this module registered.
unsafe extern "C" fn page_failed_hook<D: BrowserLoad>(
    _avionics: xplm_sys::XPLMAvionicsID,
    url: *const c_char,
    error: *const c_char,
    refcon: *mut c_void,
) {
    let Some(delegate) = (unsafe { delegate_mut::<D>("page_failed", refcon) }) else {
        return;
    };
    let url = unsafe { text_or_empty("page_failed", url) };
    // A null here is X-Plane's "no description", not an empty one, so it stays `None`.
    let error = unsafe { optional_text(error) };
    delegate.page_failed(&url, error.as_deref());
}

/// A page calling `xplane.<name>(json)`.
///
/// The one callback every `xplane.*` registration on every browser device shares.
///
/// `refcon` is the record `add_js_function` boxed for the name the page called, and the record
/// holds that name's closure - which is what makes a device able to answer several names
/// distinctly when X-Plane's own callback cannot say which one was used. The device is passed
/// to the closure exactly as X-Plane reports it, for the plugin that shares one closure
/// between devices.
///
/// Whatever the closure answers goes through `return_json`, so the pointer X-Plane is given is
/// always its own. A null `refcon` can only be a bug in this crate, and the answer to such a
/// bug is the `null` this returns for a handler that has no answer: the page's Promise
/// settles, and nothing is handed back that X-Plane would reject.
///
/// # Safety
///
/// Called only by X-Plane, on the main thread, with the `refcon` this module registered for
/// one of this device's names.
unsafe extern "C" fn js_function_hook(
    avionics: xplm_sys::XPLMAvionicsID,
    json: *const c_char,
    refcon: *mut c_void,
) -> *const c_char {
    if refcon.is_null() {
        crate::debugln!("[avionics] browser function callback arrived with a null refcon");
        return return_json(None);
    }
    // SAFETY: the record `add_js_function` boxed for this very registration. The handle owns
    // it, and `Drop` destroys the device before its fields are dropped, so the record is
    // alive for every call X-Plane can make - and X-Plane keys these registrations on the
    // device, so destroying it is the last thing this name will ever see.
    let function = unsafe { &mut *refcon.cast::<JsFunction>() };
    let json = unsafe { text_or_empty("browser function", json) };
    let answer = (function.handler)(avionics, &json);
    return_json(answer.as_deref())
}
