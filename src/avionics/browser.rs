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

use crate::{
    js::{add_js_function_common, JsHandlerEnvironment, JsRegistrations},
    utils::{optional_text, text_or_empty},
};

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
    /// This is **not** a success guarantee: X-Plane is explicit that a page rendering an
    /// HTTP error response - a server's 404 page, for instance - "finishes" here too.
    /// [`BrowserLoad::page_failed`] is the authoritative signal that a navigation failed. A
    /// page that needs its own HTTP status has to report it from JavaScript, through one of
    /// this device's `xplane.*` functions.
    ///
    /// Returning `Some(script)` injects that JavaScript into the page once this callback
    /// returns. A finished navigation is the only moment X-Plane guarantees the page's
    /// `xplane.*` namespace, so the return value is how a plugin drives the page's
    /// initialization: the page defines its own start-up function, and this callback returns
    /// a call to it. A script containing a NUL byte cannot be injected, and the refusal is
    /// reported to Log.txt.
    fn page_finished(&mut self, _url: &str) -> Option<String> {
        None
    }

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
/// on the handle this creates. There is no url either: a new device is created with no page,
/// and pointing it at one is the caller's explicit decision, made with [`Avionics::set_url`]
/// - see [`Avionics::create_browser`] for what has to happen before that call.
#[derive(Debug, Clone, Default)]
pub struct BrowserCreateOptions {
    /// The device's screen and bezel sizes.
    ///
    /// The page covers the whole bezel and X-Plane samples the screen rectangle out of it,
    /// so all three of these still say something about where the device's pixels come from.
    pub geometry: DeviceGeometry,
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
    /// A new device is created with no page: nothing is navigated until the caller points the
    /// device at one with [`Avionics::set_url`], and that call is the point of no return for
    /// custom JavaScript. X-Plane builds the page's `xplane.*` namespace when the page loads
    /// and refuses registrations after that, so a newly created web view must register all
    /// custom functions with [`Avionics::add_js_function`] before calling `set_url` for the
    /// first time.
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
    ///     fn page_finished(&mut self, url: &str) -> Option<String> {
    ///         // Not a success guarantee: an error page finishes too.
    ///         println!("{url} is up");
    ///         // No script to inject. A device whose page needs the `xplane.*` namespace
    ///         // would return a call to the page's own start-up function here - this is
    ///         // the only moment that namespace is guaranteed.
    ///         None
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
    ///         device_id: "com.example.checklist".to_string(),
    ///         device_name: "Checklist".to_string(),
    ///         ..BrowserCreateOptions::default()
    ///     },
    ///     Checklist::default(),
    /// )?;
    /// // The device has no page yet, and pointing it at one is a separate decision. A device
    /// // that needs `xplane.*` functions registers them here, before this first navigation.
    /// checklist.set_url("https://example.invalid/checklist.html")?;
    /// let _ = &checklist;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::InvalidDeviceId`] for an id that breaks X-Plane's rules, [`Error::Nul`] for
    /// a NUL byte in the id or the name, and [`Error::CreateFailed`] if X-Plane refused the
    /// device. The strings are all checked before the call, so a refusal here never leaves a
    /// created device behind.
    pub fn create_browser<D: BrowserDelegate>(
        options: &BrowserCreateOptions,
        delegate: D,
    ) -> Result<Self, Error> {
        check_device_id(&options.device_id)?;
        let device_id = CString::new(options.device_id.as_str())?;
        let device_name = CString::new(options.device_name.as_str())?;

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

        Ok(Avionics {
            handle,
            _delegate: delegate,
            identity: CreatedIdentity {
                device_id: options.device_id.clone(),
                device_name: options.device_name.clone(),
            },
            created_on: SameThread::capture(),
            // Created with no page and nothing navigated, so the registration list is open
            // until the first `set_url` closes it.
            js_functions: JsRegistrations::default(),
            touch: RefCell::new(None),
            _content: PhantomData,
        })
    }

    /// Points this device's page at `url`, replacing whatever it shows or has queued.
    ///
    /// Safe at any moment, including before the web view has finished initialising: X-Plane
    /// queues the load and applies it once the page is ready.
    ///
    /// This is also the point of no return for JS function registrations: X-Plane accepts
    /// [`Avionics::add_js_function`] only before the first URL is loaded, so a device that
    /// needs custom JavaScript has every function added before this call.
    ///
    /// # Errors
    ///
    /// [`Error::Nul`] if `url` contains a NUL byte.
    pub fn set_url<U: AsRef<str>>(&self, url: U) -> Result<(), Error> {
        self.created_on
            .assert_same("avionics::Avionics (XPLMAvionicsSetURL)");
        let url = CString::new(url.as_ref())?;
        unsafe { xplm_sys::XPLMAvionicsSetURL(self.handle, url.as_ptr()) };
        // Marked only once the call is out the door: a url this crate cannot hand over was
        // refused above and navigated to nothing.
        self.js_functions.mark_navigated();
        Ok(())
    }

    /// Reloads the current page.
    ///
    /// `ignore_cache` bypasses the HTTP cache, the equivalent of a shift-reload in a
    /// browser.
    pub fn refresh(&self, ignore_cache: bool) {
        self.created_on
            .assert_same("avionics::Avionics (XPLMAvionicsRefresh)");
        unsafe { xplm_sys::XPLMAvionicsRefresh(self.handle, c_int::from(ignore_cache)) };
    }

    /// Runs a JavaScript snippet in the page's main frame.
    ///
    /// The snippet sees the same `xplane.*` namespace the page does. If injected before
    /// the page has finished loading, it may run against an empty document.
    ///
    /// # Errors
    ///
    /// [`Error::Nul`] if `script` contains a NUL byte.
    pub fn inject_script<S: AsRef<str>>(&self, script: S) -> Result<(), Error> {
        self.created_on
            .assert_same("avionics::Avionics (XPLMAvionicsInjectScript)");
        let script = CString::new(script.as_ref())?;
        unsafe { xplm_sys::XPLMAvionicsInjectScript(self.handle, script.as_ptr()) };
        Ok(())
    }

    /// Adds a custom function into the JavaScript engine inside the device under the
    /// `xplane.<name>(arg)` name, which invokes `handler` when the function is called.
    ///
    /// One ordering rule: X-Plane accepts registrations only before the device's first URL
    /// is loaded - the page's `xplane.*` namespace is built when the page loads, and a
    /// registration after that is refused. Every device is created with no page, so the
    /// window is open from creation until the first [`Avionics::set_url`]: add every
    /// function before that call.
    ///
    /// `handler` is passed the following arguments when invoked:
    /// - the avionics ID it is being called about (the same value as [`Avionics::handle()`])
    /// - the JSON the page passed in `arg`
    ///
    /// The handler should return the JSON the page's Promise resolves to, or `None` for `null`. If
    /// the returned string is not valid JSON, X-Plane reports it to the plugin's error callback and
    /// to Log.txt, and the Promise resolves to `null` anyway.
    ///
    /// One caveat about what "resolves to" means, because it is not what it looks like: X-Plane
    /// does not hand the page the returned string as a JSON payload - it interprets the C string
    /// as raw JavaScript inside the page's engine, and the Promise resolves to the *value* the
    /// string denotes. Returning `{"alt":3600}` resolves the page's Promise to an object whose
    /// `alt` is 3600; a page that calls `JSON.parse` on what it receives is parsing
    /// `"[object Object]"` and throws a `SyntaxError` that surfaces only on X-Plane's stdout.
    /// The value is JSON from the get-go: the page reads it directly.
    ///
    /// One more thing a page cannot do on its own: rely on the namespace existing when its
    /// scripts run. X-Plane does not register `xplane.*` by the time the page's own scripts
    /// execute - nor by the page's `load` event - and the only 100%-supported initialization
    /// is a handshake: the page defines its own start-up function, and the delegate's
    /// [`BrowserLoad::page_finished`] - which fires when navigation is complete and all
    /// namespaces are created - returns a call to it for the crate to inject. Only inside
    /// that call can the page rely on the namespace; `examples/avionics_browser.rs` and its
    /// `checklist.html` are the pair.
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
    /// [`Error::AddJsError`] with the appropriate subvariant depending on the exact failure
    /// reason. See [`crate::js::Error`] for more details.
    pub fn add_js_function<N, F>(&mut self, name: N, handler: F) -> Result<(), Error>
    where
        N: AsRef<str>,
        F: FnMut(xplm_sys::XPLMAvionicsID, &str) -> Option<String> + 'static,
    {
        self.created_on
            .assert_same("avionics::Avionics (XPLMAvionicsAddBrowserFunction)");
        add_js_function_common::<_, _, Self>(
            self.handle,
            &mut self.js_functions,
            name,
            xplm_sys::XPLMAvionicsAddBrowserFunction,
            handler,
        )?;
        Ok(())
    }
}

impl JsHandlerEnvironment for Avionics<Created, Browser> {
    const NAME: &'static str = "device";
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
/// The handle X-Plane names is this device's, and it is what the script the delegate returns
/// is injected into: the hook has no other way back to the device, and driving the page's
/// initialization is the one thing a finished load needs an answer for.
///
/// # Safety
///
/// Called only by X-Plane, on the main thread, with the `refcon` this module registered.
unsafe extern "C" fn page_finished_hook<D: BrowserLoad>(
    avionics: xplm_sys::XPLMAvionicsID,
    url: *const c_char,
    refcon: *mut c_void,
) {
    let Some(delegate) = (unsafe { delegate_mut::<D>("page_finished", refcon) }) else {
        return;
    };
    let url = unsafe {
        text_or_empty(
            <Avionics<Created, Browser> as JsHandlerEnvironment>::NAME,
            "page_finished",
            url,
        )
    };
    if let Some(script) = delegate.page_finished(&url) {
        // Injected with the delegate call already answered: the script belongs to the page
        // X-Plane just named, and a script with a NUL byte cannot be handed over - the hook
        // has no caller to return an error to, so the refusal is a line in Log.txt.
        match CString::new(script) {
            Ok(script) => unsafe { xplm_sys::XPLMAvionicsInjectScript(avionics, script.as_ptr()) },
            Err(e) => crate::debugln!(
                "[{}] page_finished script could not be injected: {e}",
                <Avionics<Created, Browser> as JsHandlerEnvironment>::NAME
            ),
        }
    }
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
    let url = unsafe {
        text_or_empty(
            <Avionics<Created, Browser> as JsHandlerEnvironment>::NAME,
            "page_failed",
            url,
        )
    };
    // A null here is X-Plane's "no description", not an empty one, so it stays `None`.
    let error = unsafe { optional_text(error) };
    delegate.page_failed(&url, error.as_deref());
}
