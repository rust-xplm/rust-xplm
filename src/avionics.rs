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
//! Cockpit devices: X-Plane's own avionics, and devices you create (wraps the
//! AVIONICS API of `XPLMDisplay.h`).
//!
//! An avionics handle answers two questions about the device behind it, and this
//! module puts both in the type rather than in a flag: **who owns the device**, so
//! what dropping the handle must do about it, and **how its screen is drawn**, so
//! which operations and which callbacks mean anything at all.
//!
//! ```no_run
//! use xplm::avionics::{Avionics, DeviceId};
//!
//! // Drive a built-in device's popup without intercepting any of its drawing or
//! // input: `for_device` registers nothing, so dropping this handle gives X-Plane
//! // back no callback and destroys nothing - the device is the simulator's.
//! let mcdu = Avionics::for_device(DeviceId::Mcdu1).expect("MCDU handle");
//! mcdu.set_popup_visible(true);
//! mcdu.pop_out();
//! let on_screen = mcdu.geometry_os();
//! ```
//!
//! # Ownership markers
//!
//! [`SimOwned`](crate::avionics::SimOwned),
//! [`SimCustomized`](crate::avionics::SimCustomized) and
//! [`Created`](crate::avionics::Created) are the three answers to "whose device is
//! this", and each marker decides what a `Drop` owes the simulator: a
//! [`SimOwned`](crate::avionics::SimOwned) handle registered nothing, so releasing
//! it calls nothing; [`SimCustomized`](crate::avionics::SimCustomized) releases the
//! callbacks it registered; [`Created`](crate::avionics::Created) destroys the
//! device, which is the only way its screen's memory comes back.
//! `XPLMDestroyAvionics` is documented for created devices only and must never
//! touch a built-in one, so the call simply does not exist for the two simulator
//! markers, and one of ours cannot be leaked undestroyed: `Drop` always runs it.
//!
//! # Content markers
//!
//! [`SimContent`](crate::avionics::SimContent) and
//! [`OpenGl`](crate::avionics::OpenGl) answer "how is the screen drawn", and only
//! the combinations the SDK allows can be written at all - see
//! [`Avionics`](crate::avionics::Avionics) on which methods each combination has.
#![cfg_attr(
    feature = "xplm440",
    doc = "
On an `xplm440` build there is a third answer, \
[`PanelGraphics`](crate::avionics::PanelGraphics): a screen drawn through the 4.4 \
panel-graphics toolkit rather than the OpenGL bridge, and therefore a different pair of \
draw hooks - [`PanelDraw`](crate::avionics::PanelDraw) and \
[`BuiltinPanelDraw`](crate::avionics::BuiltinPanelDraw), which are handed a \
[`GraphicsContext`](crate::panel::GraphicsContext) to paint into."
)]
//!
//! # Drawing and input around a built-in device
//!
//! [`Avionics::customize_gl`](crate::avionics::Avionics::customize_gl) registers
//! [`BuiltinDraw`](crate::avionics::BuiltinDraw) hooks for one of X-Plane's own
//! devices: a hook before X-Plane draws, which becomes the device's background and
//! decides whether X-Plane draws at all, and one after, which draws on top of it. The
//! handle it returns is `Avionics<SimCustomized, OpenGl>`, it can do everything a
//! borrowed handle can, and releasing it unregisters exactly those callbacks.
//!
//! One of those callbacks X-Plane gives back is the pointer's, so a device whose screen
//! is a touchscreen can be driven from it:
//! [`DeviceInput`](crate::avionics::DeviceInput) answers clicks, wheel, cursor and
//! keystrokes on the device's screen and on the bezel around it, each with an
//! [`EventDisposition`](crate::avionics::EventDisposition) that says out loud whether the
//! event was ours - the SDK's word for that is "return true to consume", which is the
//! opposite of what this crate's window delegates return.
//!
//! # Creating a device
//!
//! [`Avionics::create_gl`](crate::avionics::Avionics::create_gl) makes a device that is
//! ours rather than X-Plane's: [`ScreenDraw`](crate::avionics::ScreenDraw) paints its
//! screen and bezel, [`DeviceInput`](crate::avionics::DeviceInput) answers its pointer and
//! keyboard, and releasing the handle destroys the device - the only provenance that does,
//! which is why the call cannot be skipped or double-run. A created device is named by the
//! id string an aircraft's OBJ file references, not by a [`DeviceId`](crate::avionics::DeviceId).
//!
#![cfg_attr(
    feature = "xplm440",
    doc = "
# Web-view devices (`xplm440`)

[`Avionics::create_browser`](crate::avionics::Avionics::create_browser) makes a device whose
screen is a web page. X-Plane renders that page and the web view takes the pointer and the
keyboard, so a browser device has neither
[`ScreenDraw`](crate::avionics::ScreenDraw) nor
[`DeviceInput`](crate::avionics::DeviceInput). [`BrowserLoad`](crate::avionics::BrowserLoad)
gets the page's load-finished and load-failed callbacks instead, and a page reaches the
plugin through `xplane.<name>(json)`, answered by
the closure registered for that name with
[`Avionics::add_js_function`](crate::avionics::Avionics::add_js_function) - one closure per
name, because X-Plane does not tell the callback which name the page used. Navigation is
[`Avionics::set_url`](crate::avionics::Avionics::set_url),
[`Avionics::refresh`](crate::avionics::Avionics::refresh) and
[`Avionics::inject_script`](crate::avionics::Avionics::inject_script).
"
)]
#![cfg_attr(
    feature = "xplm440",
    doc = "
# Where a created device's screen goes (`xplm440`)

Two things 4.4 makes possible, and only for a device this plugin created:
[`Avionics::set_mapped_to_vr`](crate::avionics::Avionics::set_mapped_to_vr) maps the popup to a
VR floating window, mutually exclusive with
[`pop_out`](crate::avionics::Avionics::pop_out) in both directions, and
[`Avionics::bind_to`](crate::avionics::Avionics::bind_to) draws the device's screen on a loaded
[`Object`](crate::scenery::Object), so the device shows up on every
[`Instance`](crate::instance::Instance) drawn from that object. X-Plane refuses both for the
devices it ships, so neither method is there to call on a handle that is not ours. A binding is
a guard, and dropping it is what takes the device back off the object.
"
)]
//! # Call-site and threading
//!
//! Every call here is main-thread-only and meant to be made from a callback: the
//! SDK marks this whole API "NOT thread-safe. Use ONLY from the main thread, in
//! callbacks." `Avionics` is therefore `!Send`, and each handle also records the
//! thread that created it so a debug build refuses to release one from another
//! thread, naming the handle and the SDK call involved (the `internal::SameThread`
//! guard - in a nutshell: X-Plane answers off-main-thread API use by exiting the
//! process with a `threading violation` line, which names nothing).
//!
//! # Feature gates
//!
//! The SDK introduced the whole AVIONICS API in 4.0 and the device callbacks in 4.1,
//! and `xplm-sys` emits those always, so most of this module needs no feature. Two
//! things are newer: one device id - X-Plane's third Airbus MCDU, which needs
//! `xplm430` - and everything 4.4 added to this API, which needs `xplm440`.
#![cfg_attr(
    feature = "xplm440",
    doc = "
From 4.4 on there is also a screen a plugin does not draw at all:
[`Browser`](crate::avionics::Browser), a CEF web view, made by
[`Avionics::create_browser`](crate::avionics::Avionics::create_browser). Below the feature
`PanelGraphics`, `Browser` and every constructor but `for_device`, `customize_gl` and
`create_gl` do not exist at all."
)]

use std::ffi::CString;
use std::fmt;
use std::marker::PhantomData;
use std::mem;
use std::os::raw::{c_char, c_int, c_void};
// Only a touch handler needs the cell: the setter takes `&self`, like every other setter here,
// and what changes is the pointer X-Plane holds.
#[cfg(feature = "xplm440")]
use std::cell::RefCell;
// Only the 4.4 object binding needs these two: it shares the loaded object with the plugin by
// reference count, and the object type it counts is `scenery`'s.
#[cfg(feature = "xplm440")]
use std::rc::Rc;

use crate::geometry::{Point, Rect, Size};
use crate::internal::SameThread;
#[cfg(feature = "xplm440")]
use crate::panel::{touch_event_hook, TouchRegistration};
#[cfg(feature = "xplm440")]
use crate::scenery::Object;
use crate::window::{Cursor, KeyEvent, MouseAction, MouseEvent, ScrollEvent};

// The two 4.4 content types, each in a file of its own because each is a marker, a delegate
// family, an options type, constructors and callbacks - and none of it exists below `xplm440`.
// Private modules: everything a plugin needs is re-exported below, so the paths above stay the
// only paths anyone writes.
#[cfg(feature = "xplm440")]
mod browser;
#[cfg(feature = "xplm440")]
mod panel_graphics;
#[cfg(feature = "xplm440")]
pub use browser::{Browser, BrowserCreateOptions, BrowserDelegate, BrowserLoad};
#[cfg(feature = "xplm440")]
pub use panel_graphics::{
    BuiltinPanelDelegate, BuiltinPanelDraw, PanelDelegate, PanelDraw, PanelGraphics,
};

/// Sealing for the marker traits: the marker sets below are exhaustive, so what a
/// handle does on drop and which methods it has cannot be extended from outside
/// this crate.
mod private {
    pub trait Sealed {}
}

/// The built-in cockpit device to enhance or replace.
///
/// These are X-Plane's own devices; the numbering is the SDK's, and note that it
/// is not contiguous (the Airbus MCDUs were added later). A device may not be
/// present in the loaded aircraft - that is what
/// [`Avionics::is_bound`](crate::avionics::Avionics::is_bound) reports, and a
/// handle for an absent device is still valid for popup manipulation.
///
/// X-Plane adds to this list - the third Airbus MCDU arrived in 4.3 - so match the
/// devices you care about with a `_` arm rather than exhaustively: an exhaustive match is
/// a plugin that stops compiling the next time the SDK enumerates a device.
#[repr(i32)]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum DeviceId {
    /// GNS430, pilot side.
    Gns430_1 = xplm_sys::xplm_device_GNS430_1 as _,
    /// GNS430, copilot side.
    Gns430_2 = xplm_sys::xplm_device_GNS430_2 as _,
    /// GNS530, pilot side.
    Gns530_1 = xplm_sys::xplm_device_GNS530_1 as _,
    /// GNS530, copilot side.
    Gns530_2 = xplm_sys::xplm_device_GNS530_2 as _,
    /// Generic airliner CDU, pilot side.
    Cdu739_1 = xplm_sys::xplm_device_CDU739_1 as _,
    /// Generic airliner CDU, copilot side.
    Cdu739_2 = xplm_sys::xplm_device_CDU739_2 as _,
    /// G1000 Primary Flight Display, pilot side.
    G1000Pfd1 = xplm_sys::xplm_device_G1000_PFD_1 as _,
    /// G1000 Multifunction Display.
    G1000Mfd = xplm_sys::xplm_device_G1000_MFD as _,
    /// G1000 Primary Flight Display, copilot side.
    G1000Pfd2 = xplm_sys::xplm_device_G1000_PFD_2 as _,
    /// Primus CDU, pilot side.
    Cdu815_1 = xplm_sys::xplm_device_CDU815_1 as _,
    /// Primus CDU, copilot side.
    Cdu815_2 = xplm_sys::xplm_device_CDU815_2 as _,
    /// Primus Primary Flight Display, pilot side.
    PrimusPfd1 = xplm_sys::xplm_device_Primus_PFD_1 as _,
    /// Primus Primary Flight Display, copilot side.
    PrimusPfd2 = xplm_sys::xplm_device_Primus_PFD_2 as _,
    /// Primus Multifunction Display, pilot side.
    PrimusMfd1 = xplm_sys::xplm_device_Primus_MFD_1 as _,
    /// Primus Multifunction Display, copilot side.
    PrimusMfd2 = xplm_sys::xplm_device_Primus_MFD_2 as _,
    /// Primus Multifunction Display, central.
    PrimusMfd3 = xplm_sys::xplm_device_Primus_MFD_3 as _,
    /// Primus Radio Management Unit, pilot side.
    PrimusRmu1 = xplm_sys::xplm_device_Primus_RMU_1 as _,
    /// Primus Radio Management Unit, copilot side.
    PrimusRmu2 = xplm_sys::xplm_device_Primus_RMU_2 as _,
    /// Airbus MCDU, pilot side.
    Mcdu1 = xplm_sys::xplm_device_MCDU_1 as _,
    /// Airbus MCDU, copilot side.
    Mcdu2 = xplm_sys::xplm_device_MCDU_2 as _,
    /// Airbus MCDU 3, the third unit of a three-MCDU panel (requires `xplm430`).
    ///
    /// Its id is 24 rather than 20 because X-Plane did not enumerate this device until
    /// 4.3, which is the gap in an otherwise sequential list.
    #[cfg(feature = "xplm430")]
    Mcdu3 = xplm_sys::xplm_device_MCDU_3 as _,
}

impl DeviceId {
    /// Every built-in device X-Plane enumerates, in the order this enumeration
    /// declares them.
    ///
    /// The complete list of what a handle can be for, which the numbering alone does not
    /// tell you: the SDK's ids are not contiguous, so the values cannot simply be
    /// iterated. Being listed here says only that X-Plane knows the device - whether the
    /// loaded aircraft uses it is what [`Avionics::is_bound`] reports.
    ///
    /// It is the list this build's *features* allow, which is not the same as the list
    /// the running simulator has: the third Airbus MCDU is in it only on an `xplm430`
    /// build. Walking the list is therefore shorter on an older feature set, never
    /// wrong.
    ///
    /// ```no_run
    /// use xplm::avionics::{Avionics, DeviceId};
    ///
    /// // Hides every popup on a device the loaded aircraft actually has, without a
    /// // hard-coded device list that would go stale the next time X-Plane adds one.
    /// for device in DeviceId::ALL {
    ///     if let Ok(avionics) = Avionics::for_device(*device) {
    ///         if avionics.is_bound() {
    ///             avionics.set_popup_visible(false);
    ///         }
    ///     }
    /// }
    /// ```
    // A slice rather than an array, so that a device added behind a feature gate later
    // cannot make a fixed length wrong.
    pub const ALL: &[DeviceId] = &[
        DeviceId::Gns430_1,
        DeviceId::Gns430_2,
        DeviceId::Gns530_1,
        DeviceId::Gns530_2,
        DeviceId::Cdu739_1,
        DeviceId::Cdu739_2,
        DeviceId::G1000Pfd1,
        DeviceId::G1000Mfd,
        DeviceId::G1000Pfd2,
        DeviceId::Cdu815_1,
        DeviceId::Cdu815_2,
        DeviceId::PrimusPfd1,
        DeviceId::PrimusPfd2,
        DeviceId::PrimusMfd1,
        DeviceId::PrimusMfd2,
        DeviceId::PrimusMfd3,
        DeviceId::PrimusRmu1,
        DeviceId::PrimusRmu2,
        DeviceId::Mcdu1,
        DeviceId::Mcdu2,
        // Declared after `Mcdu2`, so this stays declaration order even though the id
        // itself is 24 - the numbering and the declaration order have come apart.
        #[cfg(feature = "xplm430")]
        DeviceId::Mcdu3,
    ];

    fn as_xplm(self) -> xplm_sys::XPLMDeviceID {
        self as xplm_sys::XPLMDeviceID
    }

    /// The device an SDK `XPLMDeviceID` names, or `None` for a value outside this
    /// enumeration.
    ///
    /// Callbacks are handed the device as a plain `int`, and the numbering is not
    /// contiguous (X-Plane's `xplm_device_MCDU_3` is 24, not 20), so a value that looks
    /// in range can still name nothing and cannot become a [`DeviceId`]. Neither can a
    /// device newer than this build's features: a 4.3 simulator hands back 24 to a build
    /// with `xplm430` off, and `None` is the honest answer for a variant that was never
    /// compiled in.
    fn from_xplm(value: xplm_sys::XPLMDeviceID) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|device| device.as_xplm() == value)
    }
}

/// Who owns the device behind an [`Avionics`] handle, and therefore what releasing
/// the handle owes the simulator.
///
/// Sealed: [`SimOwned`], [`SimCustomized`] and [`Created`] are the only
/// implementations, which is what makes the release behaviour below exhaustive
/// rather than one branch among unlimited possibilities.
pub trait Ownership: private::Sealed {
    /// What a handle of this provenance is called: the SDK's enumeration for a device
    /// of X-Plane's, or the two strings this plugin chose for a device of ours.
    ///
    /// `Avionics` stores one of these, which is why both naming schemes can coexist in
    /// one type: the field's type follows the marker. Read it through the marker-bounded
    /// methods [`Avionics::device`], [`Avionics::device_id`] and
    /// [`Avionics::device_name`], which say in the type system which provenance has
    /// which. Not part of the public API.
    #[doc(hidden)]
    type Identity: fmt::Debug;

    /// How this provenance's release reads to whoever has to debug it - the handle and
    /// the SDK call it makes, as in `"avionics::Avionics (XPLMDestroyAvionics)"` - or
    /// `None` if releasing it calls nothing.
    ///
    /// `Drop` hands it to the same-thread assertion, so a panic names both the handle
    /// and the call it was about to make. A release that calls nothing has no threading
    /// rule to break, and asserting on it would be a false positive. Not part of the
    /// public API.
    #[doc(hidden)]
    const RELEASE_CALL: Option<&'static str>;

    /// Releases whatever this provenance holds on `handle`.
    ///
    /// Only [`Drop`](crate::avionics::Avionics) calls it, and the trait is sealed,
    /// so nothing outside this crate can add a fourth behaviour.
    ///
    /// # Safety
    ///
    /// `handle` must be one this marker handed out, and this must run on the thread
    /// that created it: `Drop` checks that against the handle's same-thread guard
    /// whenever [`Self::RELEASE_CALL`] says an SDK call follows, but the type system
    /// cannot make `Drop` itself `unsafe`.
    #[doc(hidden)]
    unsafe fn release(handle: xplm_sys::XPLMAvionicsID);
}

/// The device itself belongs to X-Plane: it is one of the built-in cockpit devices,
/// and releasing a handle for it must never destroy it.
///
/// This is a marker *trait*, not a third marker type: it groups the two
/// provenances that share the built-in devices' behaviour, and it is what lets the
/// methods below live in one impl block instead of two. Implementing it from outside
/// this crate takes an [`Ownership`] implementation, which is sealed, so it cannot be
/// added to.
pub trait SimDevice: Ownership {
    /// The built-in device a handle of this provenance names.
    ///
    /// This is how [`Avionics::device`] gets a [`DeviceId`] out of
    /// [`Self::Identity`] without either a runtime branch or a bound the struct does not
    /// have: the two simulator markers say their identity *is* a `DeviceId`, and
    /// [`Created`], which says otherwise, cannot reach that method because it is not a
    /// `SimDevice`. Not part of the public API.
    #[doc(hidden)]
    fn device_of(identity: &Self::Identity) -> DeviceId;
}

/// A built-in device, with no callbacks registered: from
/// [`Avionics::for_device`].
///
/// Releasing this handle calls nothing. `XPLMGetAvionicsHandle` documents the
/// handle as ours to use and valid until the plugin unloads, and it registers
/// nothing to unregister - so there is no batch, callback or allocation here for
/// `Drop` to clean up.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum SimOwned {}

impl private::Sealed for SimOwned {}
impl Ownership for SimOwned {
    #[doc(hidden)]
    type Identity = DeviceId;

    #[doc(hidden)]
    const RELEASE_CALL: Option<&'static str> = None;

    #[doc(hidden)]
    unsafe fn release(_handle: xplm_sys::XPLMAvionicsID) {}
}
impl SimDevice for SimOwned {
    #[doc(hidden)]
    fn device_of(identity: &DeviceId) -> DeviceId {
        *identity
    }
}

/// A built-in device whose drawing we draw on, and/or whose input we intercept.
///
/// Releasing this handle unregisters the callbacks it registered
/// (`XPLMUnregisterAvionicsCallbacks`) and leaves the underlying handle valid, so
/// any [`SimOwned`] handle for the same device keeps working: the SDK hands the
/// same handle to `XPLMGetAvionicsHandle` and to `XPLMRegisterAvionicsCallbacksEx`.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum SimCustomized {}

impl private::Sealed for SimCustomized {}
impl Ownership for SimCustomized {
    #[doc(hidden)]
    type Identity = DeviceId;

    #[doc(hidden)]
    const RELEASE_CALL: Option<&'static str> =
        Some("avionics::Avionics (XPLMUnregisterAvionicsCallbacks)");

    #[doc(hidden)]
    unsafe fn release(handle: xplm_sys::XPLMAvionicsID) {
        unsafe { xplm_sys::XPLMUnregisterAvionicsCallbacks(handle) };
    }
}
impl SimDevice for SimCustomized {
    #[doc(hidden)]
    fn device_of(identity: &DeviceId) -> DeviceId {
        *identity
    }
}

/// A cockpit device this plugin created, and therefore must destroy.
///
/// Releasing this handle calls `XPLMDestroyAvionics`, deallocating the device's
/// screen. This is the one provenance that destroys anything, and the SDK requires
/// it before the plugin is unloaded - which is why the call lives in a `Drop` that
/// no marker but this one can reach.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum Created {}

impl private::Sealed for Created {}
impl Ownership for Created {
    #[doc(hidden)]
    type Identity = CreatedIdentity;

    #[doc(hidden)]
    const RELEASE_CALL: Option<&'static str> = Some("avionics::Avionics (XPLMDestroyAvionics)");

    #[doc(hidden)]
    unsafe fn release(handle: xplm_sys::XPLMAvionicsID) {
        unsafe { xplm_sys::XPLMDestroyAvionics(handle) };
    }
}

/// What a created device is called, as this plugin chose both halves of it.
///
/// A built-in device has a [`DeviceId`]; a device this plugin created has these two
/// strings instead, and X-Plane keeps them as the device's only names: `device_id` is
/// what an aircraft's OBJ file must reference with `ATTR_cockpit_device` to give the
/// device a screen in the 3-D cockpit, and `device_name` is what X-Plane shows the
/// user. Use [`Avionics::device_id`] and [`Avionics::device_name`] to read them back;
/// this type exists because [`Avionics`] stores one identity
/// per provenance, and it is not something to construct directly.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreatedIdentity {
    // Readable here and in the child modules that construct one, and nowhere else: the
    // accessors below are the public face.
    pub(super) device_id: String,
    pub(super) device_name: String,
}

impl CreatedIdentity {
    /// The unique id string, as given to [`Avionics::create_gl`].
    pub fn id(&self) -> &str {
        &self.device_id
    }

    /// The user-readable name, as given to [`Avionics::create_gl`].
    pub fn name(&self) -> &str {
        &self.device_name
    }
}

/// How a device's screen is produced, and therefore which delegate and which
/// methods apply - paired with the ownership markers that may use it.
///
/// The pairing lives in this trait's `O` parameter, and [`Avionics`] requires
/// `C: ContentOf<O>` on the struct itself, so an illegal combination is not a type
/// at all rather than a type with nothing on it. Sealed, like [`Ownership`].
pub trait ContentOf<O: Ownership>: private::Sealed {
    /// The delegate this content requires; the handle stores `Box<dyn Delegate>`.
    type Delegate: ?Sized + AvionicsDelegate;
}

/// The screen of a handle that asked for nothing.
///
/// [`Avionics::for_device`] registers no callbacks and writes no content type, so
/// there is no choice to name - and no drawing or input callback to offer. This
/// marker exists so the second type parameter is always meaningful; it pairs with
/// [`SimOwned`] alone, because content is a thing you decide about a screen you are
/// going to draw, and a handle that intercepts nothing decides nothing.
///
/// ```compile_fail
/// // Even a device this plugin created and therefore draws is not `SimContent`: a
/// // created device always chooses OpenGL or panel graphics or a web view.
/// fn _created_but_unspecified(
///     device: &xplm::avionics::Avionics<
///         xplm::avionics::Created,
///         xplm::avionics::SimContent,
///     >,
/// ) {}
/// ```
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum SimContent {}

impl private::Sealed for SimContent {}
impl ContentOf<SimOwned> for SimContent {
    type Delegate = dyn AvionicsDelegate;
}

/// A screen this plugin draws with OpenGL/`XPLMGraphics` calls.
///
/// Two provenances use it, with a different delegate each. On a built-in device this is
/// what [`Avionics::customize_gl`] gives its screen - X-Plane still renders the device,
/// and our hooks paint beneath or above it - and the delegate is a
/// [`BuiltinDelegate`]: [`BuiltinDraw`] for the two passes, [`DeviceInput`] for input. On
/// a device this plugin created it means the screen is ours outright, and the delegate is
/// a [`ScreenDrawDelegate`]: [`ScreenDraw`] for the screen and bezel, [`DeviceInput`] for
/// input.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum OpenGl {}

impl private::Sealed for OpenGl {}
impl ContentOf<SimCustomized> for OpenGl {
    type Delegate = dyn BuiltinDelegate;
}
impl ContentOf<Created> for OpenGl {
    type Delegate = dyn ScreenDrawDelegate;
}

/// Content whose screen is drawn by this plugin, so asking X-Plane to re-render it
/// means something: [`OpenGl`] always, and `PanelGraphics` too on a build with the
/// `xplm440` feature that adds it. Never [`SimContent`] (X-Plane draws that screen) and
/// never a browser screen (X-Plane's web view draws that one).
///
/// This exists so `Avionics::needs_drawing` - which arrives with the device
/// constructors that need it - has one impl block covering every case where it
/// works, and so that calling it somewhere it does not work reports the concept
/// rather than a missing method.
pub trait PluginDrawn: private::Sealed {}
impl PluginDrawn for OpenGl {}

/// The root of every avionics delegate. It carries no callbacks itself: which
/// callbacks exist is decided by the content marker, so that a browser delegate
/// cannot express a screen-draw callback and an OpenGL delegate cannot express a
/// URL one.
///
/// Blanket-implemented for every `'static` type, so writing this impl is never part of
/// authoring a delegate - implement the capability trait your hooks live in, e.g.
/// [`BuiltinDraw`], and this comes with it. All it says about your type is that the
/// handle can own it, which is why a delegate cannot borrow: X-Plane may call back at
/// any frame until the handle is released.
pub trait AvionicsDelegate: 'static {}

impl<T: 'static> AvionicsDelegate for T {}

/// The delegate of a handle that receives no callbacks at all, i.e.
/// [`Avionics::for_device`].
#[derive(Debug, Copy, Clone, Default)]
pub struct NoDelegate;

/// The two passes in which a plugin may draw around a *built-in* device's rendering, as
/// registered by [`Avionics::customize_gl`] - i.e. these are the **OpenGL-content** hooks.
/// From 4.4 on, a customization registered by `Avionics::customize_panel_graphics` is
/// called through `BuiltinPanelDraw` instead, so which trait a delegate implements says
/// which renderer its screen has.
///
/// Both hooks run with the device's drawing context current and in the device's 2-D
/// drawing coordinates, so the whole screen is yours to paint. The rest of that
/// context's state is whatever X-Plane left it as - the SDK says so explicitly - so
/// set up what you rely on rather than assuming a clean slate.
///
/// A plugin that only wants to *drive* a built-in device - its popup's visibility,
/// geometry, brightness - should use [`Avionics::for_device`] and implement nothing:
/// customizing a device takes the one-per-plugin registration whether or not any hook
/// is asked for.
pub trait BuiltinDraw: AvionicsDelegate {
    /// Called where X-Plane would draw the device, instead of it.
    ///
    /// The answer decides what happens next: [`BeforeDraw::LetXPlaneDraw`] makes this
    /// drawing the background and X-Plane renders the device on top of it, while
    /// [`BeforeDraw::Suppress`] leaves this drawing as the whole screen for this frame.
    fn before_draw(&mut self, _device: DeviceId) -> BeforeDraw {
        BeforeDraw::default()
    }

    /// Called after X-Plane has drawn the device, to draw on top of it.
    ///
    /// The SDK's callback returns an `int` in this pass too, but the header documents
    /// that value as ignored, so this returns nothing rather than implying a choice
    /// X-Plane does not read.
    fn after_draw(&mut self, _device: DeviceId) {}
}

/// What a [`BuiltinDraw::before_draw`] hook tells X-Plane to do about its own rendering
/// of the device.
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, Hash)]
pub enum BeforeDraw {
    /// X-Plane draws the device after us, on top of what we drew. The default, and the
    /// answer that keeps a device recognizable if our drawing goes wrong.
    #[default]
    LetXPlaneDraw,
    /// X-Plane draws nothing for this device this frame, so our drawing is the screen.
    Suppress,
}

impl BeforeDraw {
    /// The SDK's answer: the before-draw callback returns true to let X-Plane draw and
    /// false to suppress it.
    fn as_xplm(self) -> c_int {
        match self {
            BeforeDraw::LetXPlaneDraw => 1,
            BeforeDraw::Suppress => 0,
        }
    }
}

/// Screen, bezel and keyboard input for a device this plugin draws or draws on.
///
/// The nine hooks correspond one-to-one to X-Plane's input callbacks for a device: four
/// for clicks (screen and bezel, left and right button), two for the wheel, two for the
/// cursor, one for the keyboard. Which one X-Plane called is *not* in the callback's
/// arguments, so they are separate hooks rather than one hook and a flag.
///
/// Every hook has a default, and every default is what a null callback means to X-Plane:
/// the event is not ours, or the cursor is X-Plane's to choose. That matters because a
/// customization registers all nine whether or not the delegate overrides any of them -
/// see [`CustomizeOptions`] for why there is no per-input flag - so a delegate that
/// handles no input implements this trait without overriding anything and changes
/// nothing.
///
/// Positions are the device's own, not the global X-Plane window space a
/// [`window`](crate::window) delegate is handed: the screen hooks fire only for the
/// device's screen and the bezel hooks only for its bezel, and each says where in that
/// part of the device the pointer was. Handling code therefore does not move between the
/// two APIs unchanged.
///
/// ```no_run
/// use xplm::avionics::{
///     Avionics, BeforeDraw, BuiltinDraw, CustomizeOptions, DeviceId, DeviceInput,
///     EventDisposition,
/// };
/// use xplm::window::{MouseAction, MouseEvent};
///
/// /// Drives the pilot's GNS430 from clicks on its screen, showing X-Plane's own
/// /// rendering only while nothing is being pressed.
/// #[derive(Default)]
/// struct Touchscreen {
///     pressed: bool,
/// }
///
/// impl BuiltinDraw for Touchscreen {
///     fn before_draw(&mut self, _device: DeviceId) -> BeforeDraw {
///         if self.pressed {
///             BeforeDraw::Suppress
///         } else {
///             BeforeDraw::LetXPlaneDraw
///         }
///     }
/// }
///
/// impl DeviceInput for Touchscreen {
///     fn screen_mouse(&mut self, event: MouseEvent) -> EventDisposition {
///         self.pressed = matches!(event.action(), MouseAction::Down);
///         // X-Plane must not also drive the real unit behind this one.
///         EventDisposition::Consume
///     }
/// }
///
/// # fn start() -> Result<(), xplm::avionics::Error> {
/// let gns = Avionics::customize_gl(
///     &CustomizeOptions {
///         device: DeviceId::Gns430_1,
///         draw_before: true,
///         draw_after: false,
///     },
///     Touchscreen::default(),
/// )?;
/// gns.take_keyboard_focus();
/// # Ok(())
/// # }
/// ```
pub trait DeviceInput: AvionicsDelegate {
    /// A click (or drag, or release) inside the device's screen.
    ///
    /// This is the hook for a device that behaves like a touchscreen.
    fn screen_mouse(&mut self, _event: MouseEvent) -> EventDisposition {
        EventDisposition::default()
    }

    /// The same, for the right mouse button.
    fn screen_right_mouse(&mut self, _event: MouseEvent) -> EventDisposition {
        EventDisposition::default()
    }

    /// A click on the bezel: the frame around the screen in a 2-D popup, where a
    /// built-in device keeps its own buttons and a created device can draw its own.
    fn bezel_mouse(&mut self, _event: MouseEvent) -> EventDisposition {
        EventDisposition::default()
    }

    /// The same, for the right mouse button.
    fn bezel_right_mouse(&mut self, _event: MouseEvent) -> EventDisposition {
        EventDisposition::default()
    }

    /// The wheel turned over the screen; see [`ScrollEvent`] for where the amount lands.
    fn screen_scroll(&mut self, _event: ScrollEvent) -> EventDisposition {
        EventDisposition::default()
    }

    /// The wheel turned over the bezel, e.g. for a bezel knob a popup draws.
    fn bezel_scroll(&mut self, _event: ScrollEvent) -> EventDisposition {
        EventDisposition::default()
    }

    /// Which cursor to show while the pointer is over the screen.
    ///
    /// [`Cursor::Default`] leaves the choice to X-Plane, exactly as if this hook had not
    /// been registered at all.
    fn screen_cursor(&mut self, _position: Point<i32>) -> Cursor {
        Cursor::Default
    }

    /// Which cursor to show while the pointer is over the bezel.
    fn bezel_cursor(&mut self, _position: Point<i32>) -> Cursor {
        Cursor::Default
    }

    /// A keystroke while the device's popup has keyboard focus, which
    /// [`Avionics::take_keyboard_focus`] is how a plugin asks for.
    ///
    /// `losing_focus` marks the *last* event before X-Plane takes the keyboard back -
    /// usually the click elsewhere that did it. The event still has to be answered, and
    /// propagating it is what lets whatever dismissed the focus do its job.
    fn keyboard(&mut self, _event: KeyEvent, _losing_focus: bool) -> EventDisposition {
        EventDisposition::default()
    }
}

/// What a [`DeviceInput`] hook tells X-Plane to do with the event it handed over.
///
/// Both X-Plane APIs this crate wraps spell the answer "return true to consume", but
/// [`WindowDelegate`](crate::window::WindowDelegate)'s methods return a bool with the
/// *opposite* convention - "return false to consume" - so a bool here would be a silent
/// inversion trap for anyone moving input handling between the two.
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, Hash)]
pub enum EventDisposition {
    /// The event was ours and X-Plane must not process it too. Needed whenever X-Plane
    /// would drive the real control behind our drawing as well as our own.
    Consume,
    /// X-Plane may still handle the event, as it would if no callback were registered.
    /// The default, and the safe answer when handling did not happen.
    #[default]
    Propagate,
}

impl EventDisposition {
    /// The SDK's answer: these callbacks return true to consume the event and false to
    /// let X-Plane process it.
    fn as_xplm(self) -> c_int {
        match self {
            EventDisposition::Consume => 1,
            EventDisposition::Propagate => 0,
        }
    }
}

/// The delegate of a customized built-in device: both callback families such a device
/// can be given.
///
/// Blanket-implemented, so there is nothing to write for it - implement [`BuiltinDraw`]
/// and [`DeviceInput`] and this comes with them. It exists because a `dyn` type may name
/// only one principal trait and `Avionics<SimCustomized, OpenGl>` stores one box; it also
/// states what the customization requires, which is why a draw-only delegate still has to
/// implement [`DeviceInput`] - every hook's default is the pass-through answer.
pub trait BuiltinDelegate: BuiltinDraw + DeviceInput {}

impl<T: BuiltinDraw + DeviceInput> BuiltinDelegate for T {}

/// The screen and bezel of a device this plugin created, and therefore draws itself -
/// i.e. these are the **OpenGL-content** hooks, as registered by [`Avionics::create_gl`].
/// From 4.4 on, a device created by `Avionics::create_panel_graphics` is drawn through
/// `PanelDraw` instead, whose hooks are handed a `panel::GraphicsContext` to paint into.
///
/// Both hooks run with the device's drawing context current and in the device's 2-D
/// drawing coordinates. X-Plane does **not** clear the screen between calls: that lets a
/// device which changes little between frames repaint only what moved, and it means a
/// device that does not clear or fully repaint shows the previous frame's drawing
/// underneath its own.
///
/// Whether these run every frame or only when the handle says it must is a creation
/// option ([`ScreenCreateOptions::draw_on_demand`]) rather than a capability, and
/// [`Avionics::needs_drawing`] exists either way.
pub trait ScreenDraw: AvionicsDelegate {
    /// Draws the device's screen.
    fn screen_draw(&mut self) {}

    /// Draws the bezel: the part of the device's 2-D popup around the screen, which a
    /// created device's plugin draws outright.
    ///
    /// `ambient_rgb` is what X-Plane suggests for tinting the bezel to the ambient light
    /// of the virtual cockpit; using it is optional, and the three components are the
    /// order the SDK passes them in.
    fn bezel_draw(&mut self, _ambient_rgb: [f32; 3]) {}

    /// The screen's brightness as a ratio of its maximum, 0.0 to 1.0.
    ///
    /// Reached only for a device created with [`BrightnessControl::Delegate`]. With the
    /// simulator in charge this hook is never called, because X-Plane's own brightness
    /// model is not something this crate can call into - see [`BrightnessControl`].
    fn brightness(&mut self, input: &BrightnessInput) -> f32 {
        input.rheo
    }
}

/// The three readings X-Plane gives a [`ScreenDraw::brightness`] hook.
#[derive(Debug, Copy, Clone, PartialEq)]
pub struct BrightnessInput {
    /// The instrument-brightness rheostat this device is bound to, 0.0 to 1.0. What the
    /// pilot turns; see [`Avionics::brightness_rheo`].
    pub rheo: f32,
    /// What to return so the screen is readable under the current ambient light without
    /// blinding the pilot - the answer for a device that adjusts itself like a photocell.
    pub ambient: f32,
    /// Ratio of nominal voltage on the bus powering the device, with the same odd
    /// readings as [`Avionics::bus_volts_ratio`]: `0.0` is no usable power, `1.0` can mean
    /// wired to no bus at all, and `-1` means the device is not bound to this aircraft.
    /// Kept as the number X-Plane reports, because a brightness model multiplies it.
    pub bus_volts_ratio: f32,
}

/// Whether a created device's screen brightness is this plugin's decision or X-Plane's.
///
/// This is the one callback in the module where a registration option is needed rather
/// than "did the delegate implement the hook?": for every other callback, a null pointer
/// and the trait's default do the same thing, but `brightnessCallback` left null means
/// *X-Plane decides*, using a model this crate cannot call, while a defaulted trait
/// method cannot tell "the delegate has no opinion" from "the delegate wants to answer".
/// So the choice is made here, once, at creation.
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, Hash)]
pub enum BrightnessControl {
    /// Leave the callback null and let X-Plane decide from the rheostat, ambient light
    /// and bus voltage. [`ScreenDraw::brightness`] is never called.
    #[default]
    Simulator,
    /// Install the callback: [`ScreenDraw::brightness`] decides.
    Delegate,
}

/// The delegate of a created, plugin-drawn device: its drawing and its input.
///
/// Blanket-implemented, so there is nothing to write for it - implement [`ScreenDraw`]
/// and [`DeviceInput`] and this comes with them. Like [`BuiltinDelegate`] it exists
/// because a `dyn` type may name only one principal trait, and because it states what a
/// created device's constructor requires.
pub trait ScreenDrawDelegate: ScreenDraw + DeviceInput {}

impl<T: ScreenDraw + DeviceInput> ScreenDrawDelegate for T {}

/// Which built-in device to customize, and which of X-Plane's two draw passes to join.
///
/// Only the passes are asked for, because only they are optional. A customization
/// registers the device's nine input callbacks too: the delegate it takes can answer all
/// nine, and one that overrides nothing gives X-Plane the same answer a null callback
/// would.
#[derive(Debug, Copy, Clone)]
pub struct CustomizeOptions {
    /// The built-in device whose drawing we join.
    pub device: DeviceId,
    /// Receive [`BuiltinDraw::before_draw`], drawing where X-Plane would draw the
    /// device.
    pub draw_before: bool,
    /// Receive [`BuiltinDraw::after_draw`], drawing on top of X-Plane's rendering.
    pub draw_after: bool,
}

/// A created device's shape: how big its screen and bezel are, and where the screen
/// sits inside the popup.
///
/// These are the sizes of the *device*, not of its popup window on screen - that is
/// [`Avionics::set_geometry`], which a created device has like any other.
#[derive(Debug, Copy, Clone)]
pub struct DeviceGeometry {
    /// The screen's size, in pixels. X-Plane's framebuffer for the device is this big,
    /// and [`ScreenDraw::screen_draw`] draws into it.
    pub screen: Size<i32>,
    /// The size of the bezel around the screen for a 2-D popup, i.e. the part
    /// [`ScreenDraw::bezel_draw`] paints.
    pub bezel: Size<i32>,
    /// Where the screen sits inside the bezel of a 2-D popup.
    pub screen_offset: Point<i32>,
}

/// A zero-by-zero device with the screen at the origin, i.e. nothing filled in. It is a
/// starting point for a struct literal, not a description of a device - a screen with no
/// pixels is a device nothing can show, though X-Plane does not say so out loud and the
/// constructors here check only the id string. Hand-written rather than derived because
/// neither [`Point`] nor [`Size`] derives `Default`.
impl Default for DeviceGeometry {
    fn default() -> Self {
        DeviceGeometry {
            screen: Size::from_wh(0, 0),
            bezel: Size::from_wh(0, 0),
            screen_offset: Point::from_xy(0, 0),
        }
    }
}

/// Everything a created device needs besides its delegate.
///
/// One struct for both plugin-drawn contents - [`Avionics::create_gl`] and, from 4.4 on,
/// `create_panel_graphics` - because the two differ only in which constructor is called
/// and which drawing calls the delegate makes inside [`ScreenDraw::screen_draw`]: moving a
/// device from the OpenGL bridge to the 4.4 panel-graphics toolkit is a change there and in
/// the drawing code, not a rewrite.
///
/// `Default` is a device with no size and no id, which every `create_*` constructor
/// refuses for want of an id; it is there so a call site can write the fields it cares
/// about and `..ScreenCreateOptions::default()` the rest - including the 4.4-only ones,
/// which is what lets one example compile on every matrix rung.
#[derive(Debug, Clone, Default)]
pub struct ScreenCreateOptions {
    /// The device's screen and bezel sizes.
    pub geometry: DeviceGeometry,
    /// `false`: X-Plane asks for the device's screen-draw hook
    /// ([`ScreenDraw::screen_draw`], or `PanelDraw::panel_draw` from 4.4 on) every frame.
    /// `true`: only after [`Avionics::needs_drawing`], which then becomes the only way this
    /// device's screen ever refreshes.
    pub draw_on_demand: bool,
    /// Whether this plugin or X-Plane decides the screen's brightness. See
    /// [`BrightnessControl`]; there is no third answer.
    pub brightness: BrightnessControl,
    /// This device's unique id string: what an aircraft's OBJ file references with
    /// `ATTR_cockpit_device` to give the device a place in the 3-D cockpit.
    ///
    /// The device is unusable in a virtual cockpit if this does not match, and X-Plane
    /// says nothing when it does not, so every `create_*` constructor checks it before the
    /// call: at most 64 bytes, non-empty, no whitespace, and no two devices of one plugin
    /// sharing it.
    pub device_id: String,
    /// A user-readable name for the device, for X-Plane's own dialogs.
    pub device_name: String,
    /// Draw the popup's chrome - its close and pop-out buttons - outside the bezel
    /// instead of letting them take pixels from it.
    #[cfg(feature = "xplm440")]
    pub window_with_chrome: bool,
}

/// What can go wrong getting a handle.
#[derive(thiserror::Error, Debug)]
pub enum Error {
    /// X-Plane refused the request and returned a null handle. For
    /// [`Avionics::for_device`] this has no documented cause; the later
    /// constructors have more to say, because a null there can mean the device is
    /// already customized by this plugin.
    #[error("X-Plane refused the device")]
    CreateFailed,
    /// X-Plane refused to register callbacks for that built-in device, because this
    /// plugin already customizes it: `XPLMRegisterAvionicsCallbacksEx` allows one
    /// registration per plugin per device.
    ///
    /// That call also returns NULL when the registration struct's size is not what the
    /// host expects. This crate always sends the size of the struct it was compiled
    /// against, so that cause means a plugin built for a newer SDK than the X-Plane it
    /// is running in - not a problem with the call.
    #[error("device {0:?} is already customized by this plugin")]
    AlreadyCustomized(DeviceId),
    /// A created device's id string was refused before the call, for one of the reasons
    /// X-Plane requires but does not enforce: the `{0}` half says which.
    ///
    /// Refusing here is the point: X-Plane accepts any string, and an id that is empty,
    /// over-long or contains whitespace gives the plugin a device no aircraft can find,
    /// which surfaces as a black screen rather than as an error.
    #[error("invalid device id: {0}")]
    InvalidDeviceId(&'static str),
    /// A string X-Plane takes as a C string contained a NUL byte.
    #[error(transparent)]
    Nul(#[from] std::ffi::NulError),
    /// A JS function name was refused before the call, for the reason in `{0}`.
    ///
    /// X-Plane documents no rules for these names and no feedback for a bad one beyond a
    /// line in Log.txt, but a name the page cannot write is not a function: these are reached
    /// as `xplane.<name>(arg)`, so the name has to be a JavaScript identifier.
    #[error("invalid browser function name: {0}")]
    InvalidJsFunctionName(&'static str),
    /// A name was already registered as a JS function on this device, so registering it
    /// again would be silently thrown away: X-Plane keeps the first registration and reports
    /// the second to the plugin's error callback.
    ///
    /// Refusing here turns that into an error a plugin can see. It is per device, because
    /// every device has its own `xplane.*` namespace and the same name on two devices is
    /// perfectly good.
    #[error("browser function {0} is already registered")]
    JsFunctionNameTaken(String),
    /// [`Avionics::bind_to`] found no screen in that object for this device, so X-Plane made no
    /// binding and there is nothing to release.
    ///
    /// The two names have to agree: the object's `ATTR_cockpit_device` directive names this
    /// device's id string, and X-Plane matches them byte for byte. Since it reports the
    /// mismatch by returning 0, this is the rare case where the SDK's failure is worth a type -
    /// the alternative is an object whose device screen stays black with no explanation.
    #[cfg(feature = "xplm440")]
    #[error("object {object} has no cockpit-device screen for device id {device_id}")]
    NoMatchingObjectScreen {
        /// The object's path, as it was loaded.
        object: String,
        /// The id this device is registered under, which is what the object's
        /// `ATTR_cockpit_device` directive must name.
        device_id: String,
    },
}

/// A cockpit device: one of X-Plane's built-ins, or one you created.
///
/// The first type parameter says who owns the device and what dropping this value
/// does about it ([`SimOwned`], [`SimCustomized`], [`Created`]); the second says how
/// its screen is drawn and which delegate it therefore needs ([`SimContent`],
/// [`OpenGl`], and on an `xplm440` build `PanelGraphics`). Only the combinations the SDK
/// allows can be named:
///
/// ```compile_fail
/// // X-Plane draws a built-in device's screen, so a handle for one has no OpenGL
/// // content to ask for - and no screen-draw callback, and no `needs_drawing`.
/// fn _built_in_with_our_screen(device: &xplm::avionics::Avionics<
///     xplm::avionics::SimOwned,
///     xplm::avionics::OpenGl,
/// >) {}
/// ```
///
/// ```compile_fail
/// // A plugin cannot add an ownership marker of its own: which provenances exist,
/// // and therefore what a drop does, is decided here.
/// struct MyOwn;
/// impl xplm::avionics::Ownership for MyOwn {
///     #[doc(hidden)]
///     const RELEASE_CALL: Option<&'static str> = None;
///     #[doc(hidden)]
///     unsafe fn release(_handle: *mut std::ffi::c_void) {}
/// }
/// ```
///
/// # Borrowed and customized handles are the same simulator object
///
/// `for_device` and the customization constructor hand out the *same* handle for a
/// given device, and unregistering leaves it valid, so the two can be live at the
/// same time and dropping either leaves the other usable. That is safe precisely
/// because neither can destroy the device.
///
/// # What each combination has
///
/// * `SimOwned, SimContent` - the shared set: popup visibility and pop-out, keyboard focus,
///   geometry, the brightness rheo, whether the loaded aircraft uses the device, and
///   [`Avionics::device`].
/// * `SimCustomized, OpenGl`, and `SimCustomized, PanelGraphics` from 4.4 on - the shared
///   set, plus [`BuiltinDraw`] and [`DeviceInput`] hooks X-Plane calls.
/// * `Created, OpenGl`, and `Created, PanelGraphics` from 4.4 on - the shared set, plus
///   [`Avionics::device_id`]/[`Avionics::device_name`], [`Avionics::needs_drawing`] and
///   drawing plus input hooks: `ScreenDraw`/`DeviceInput` for an OpenGL-content device,
///   `PanelDraw`/`DeviceInput` for a panel-graphics one, whose draw hooks are handed a
///   `panel::GraphicsContext` instead of an OpenGL context.
/// * `Created, Browser` from 4.4 on - the shared set, plus `device_id`/`device_name` and the
///   page methods (`set_url`, `refresh`, `inject_script`, `add_js_function`), and no drawing
///   and no input: the web view has both.
///
/// The absences are as deliberate as the methods. A created device has no `DeviceId` to
/// report, a device whose screen this plugin does not draw has nothing to ask a repaint of,
/// and a web view has no hook to answer a click with.
///
/// # Not `Send`
///
/// The SDK's avionics callbacks run on the main thread, and so does every call and
/// every drop. In a debug build a handle also refuses to be released on a thread
/// other than the one that created it.
pub struct Avionics<O: Ownership, C: ContentOf<O>> {
    /// Never null: the constructors reject a null handle.
    handle: xplm_sys::XPLMAvionicsID,
    /// The delegate, boxed because its address is what X-Plane's callbacks receive as a
    /// `refcon`: that allocation stays put while the `Avionics` value itself is moved.
    ///
    /// Underscored because no Rust code reads it - the callbacks reach the delegate
    /// through the pointer a constructor recorded, so this field's job is ownership, plus
    /// outliving the unregistration in `Drop` (fields drop after the `Drop` body, which
    /// is what keeps the `refcon` valid until X-Plane has the callbacks back).
    _delegate: Box<C::Delegate>,
    /// Which device this handle is for, named the way this provenance names devices:
    /// a [`DeviceId`] for the two simulator markers, a [`CreatedIdentity`] for ours.
    identity: O::Identity,
    /// Debug-build guard for the main-thread rule; see `internal::SameThread`.
    created_on: SameThread,
    /// One entry per `xplane.<name>` function registered on a browser device, keeping the
    /// record its callback reads its `refcon` from alive as well as the name, so a repeat
    /// registration can be refused. Empty, and never touched, on every other handle.
    ///
    /// A field rather than something inside the delegate box because reaching it from a
    /// `&mut self` method means getting at it through `Box<dyn BrowserDelegate>`, and the
    /// only way to do that is a hidden method on the public combination trait - for the one
    /// content type that has this need.
    // The record type lives with the browser callbacks that read it, and its own docs say why
    // every entry is boxed on its own; all this says is that the handle owns the list.
    #[cfg(feature = "xplm440")]
    js_functions: browser::JsRegistrations,
    /// This device's touch handler, if it has one, at the address the registration names.
    ///
    /// Owned by the handle rather than by the delegate because setting a handler takes `&self`,
    /// like every other setter here: a plugin holds a device in an `Rc`, and `&mut` would ask it
    /// to make the handle unique just to wire up input - and a cell is what `&self` leaves, since
    /// the state that changes is the pointer X-Plane holds. The `Rc` keeps the closure at one
    /// address for as long as X-Plane holds that address, so moving the handle is not a
    /// use-after-free, and it is what keeps a handler alive for the length of its own call.
    ///
    /// Only a panel-graphics screen can accumulate a zone for a handler to fire on, so every other
    /// handle leaves this empty and issues no calls for it.
    #[cfg(feature = "xplm440")]
    touch: RefCell<Option<Rc<TouchRegistration>>>,
    _content: PhantomData<fn() -> C>,
}

impl<O: Ownership, C: ContentOf<O>> Avionics<O, C> {
    /// Whether the current aircraft actually uses this device.
    ///
    /// `false` does not make the handle useless: popup visibility, pop-out,
    /// keyboard focus and geometry all work for a device that is not in the panel,
    /// and a created device not referenced by the loaded aircraft reports `false`
    /// until one is.
    pub fn is_bound(&self) -> bool {
        unsafe { xplm_sys::XPLMIsAvionicsBound(self.handle) != 0 }
    }

    /// The brightness setting for this device's screen, 0.0 to 1.0.
    ///
    /// For a device bound to the current aircraft this is the slot in
    /// `sim/cockpit2/switches/instrument_brightness_ratio[]` the device is wired to;
    /// for an unbound one it is the device's own rheostat value, which X-Plane keeps
    /// track of so brightness still works off-panel.
    pub fn brightness_rheo(&self) -> f32 {
        unsafe { xplm_sys::XPLMGetAvionicsBrightnessRheo(self.handle) }
    }

    /// Sets the brightness setting for this device's screen, 0.0 to 1.0.
    ///
    /// Which rheostat that writes depends on whether the device is bound - see
    /// [`Avionics::brightness_rheo`].
    pub fn set_brightness_rheo(&self, brightness: f32) {
        unsafe { xplm_sys::XPLMSetAvionicsBrightnessRheo(self.handle, brightness) };
    }

    /// The ratio of nominal voltage on the electrical bus powering this device, as
    /// `Some`, or `None` when the device is not bound to the current aircraft.
    ///
    /// The SDK reports "not bound" as `-1`, which is not a voltage ratio, so it does
    /// not survive into Rust. Two readings of `Some` need care, and both are
    /// faithfully what X-Plane measures: `0.0` means the device has no *usable*
    /// power (a bus below the aircraft's low-voltage red line counts as none), and
    /// `1.0` may mean the author assigned the device to no bus at all, which X-Plane
    /// treats as always powered - a full measured ratio reads exactly the same, so
    /// the two cannot be told apart here.
    pub fn bus_volts_ratio(&self) -> Option<f32> {
        let ratio = unsafe { xplm_sys::XPLMGetAvionicsBusVoltsRatio(self.handle) };
        // The SDK's sentinel is -1; any negative value is the same "not bound"
        // answer, and no real ratio is negative.
        if ratio < 0.0 {
            None
        } else {
            Some(ratio)
        }
    }

    /// Where the mouse pointer is over this device's screen, in device coordinates,
    /// or `None` if it is not over the screen at all.
    pub fn cursor_position(&self) -> Option<Point<i32>> {
        let mut x: c_int = 0;
        let mut y: c_int = 0;
        let over = unsafe { xplm_sys::XPLMIsCursorOverAvionics(self.handle, &mut x, &mut y) };
        if over == 0 {
            None
        } else {
            Some(Point::from_xy(x as i32, y as i32))
        }
    }

    /// Shows or hides this device's popup window.
    ///
    /// Visibility is independent of where the popup is drawn - in the X-Plane
    /// window, popped out as an OS window, or mapped to a VR floating window: the
    /// popup stays in whichever target was selected most recently, and this only
    /// shows or hides it.
    pub fn set_popup_visible(&self, visible: bool) {
        unsafe { xplm_sys::XPLMSetAvionicsPopupVisible(self.handle, c_int::from(visible)) };
    }

    /// Whether this device's popup window is visible.
    pub fn popup_visible(&self) -> bool {
        unsafe { xplm_sys::XPLMIsAvionicsPopupVisible(self.handle) != 0 }
    }

    /// Makes this device's popup a first-class OS window, separate from the X-Plane
    /// window.
    ///
    /// Popping out and VR mapping are mutually exclusive: if the device is currently
    /// mapped to VR, this clears that mapping first.
    #[cfg_attr(
        feature = "xplm440",
        doc = "
That mapping is set by [`Avionics::set_mapped_to_vr`], which is where it is read back \
too.
"
    )]
    pub fn pop_out(&self) {
        unsafe { xplm_sys::XPLMPopOutAvionics(self.handle) };
    }

    /// Whether this device's popup is popped out as an OS window.
    ///
    /// True exactly when the last thing asked for was a pop-out, and the popup has
    /// not since been mapped to VR.
    pub fn is_popped_out(&self) -> bool {
        unsafe { xplm_sys::XPLMIsAvionicsPoppedOut(self.handle) != 0 }
    }

    /// Gives keyboard focus to this device's popup, if it is visible.
    ///
    /// A hidden popup does not take focus. To hand the keyboard back to X-Plane,
    /// use [`release_keyboard_focus`] - not this method with some other handle.
    pub fn take_keyboard_focus(&self) {
        unsafe { xplm_sys::XPLMTakeAvionicsKeyboardFocus(self.handle) };
    }

    /// Whether this device's popup has keyboard focus.
    ///
    /// Use [`release_keyboard_focus`] to give it up.
    pub fn has_keyboard_focus(&self) -> bool {
        unsafe { xplm_sys::XPLMHasAvionicsKeyboardFocus(self.handle) != 0 }
    }

    /// The bounds of this device's popup window, in X-Plane window coordinates.
    pub fn geometry(&self) -> Rect<i32> {
        let mut left: c_int = 0;
        let mut top: c_int = 0;
        let mut right: c_int = 0;
        let mut bottom: c_int = 0;
        unsafe {
            xplm_sys::XPLMGetAvionicsGeometry(
                self.handle,
                &mut left,
                &mut top,
                &mut right,
                &mut bottom,
            )
        };
        Rect::from_left_top_right_bottom(left as i32, top as i32, right as i32, bottom as i32)
    }

    /// Sets the size and position of this device's popup window, in X-Plane window
    /// coordinates.
    pub fn set_geometry<R: Into<Rect<i32>>>(&self, geometry: R) {
        let geometry: Rect<i32> = geometry.into();
        let (left, top, bottom, right) = geometry.into_left_top_bottom_right();
        unsafe {
            xplm_sys::XPLMSetAvionicsGeometry(
                self.handle,
                left as c_int,
                top as c_int,
                right as c_int,
                bottom as c_int,
            )
        };
    }

    /// The bounds of this device's popped-out OS window.
    ///
    /// Meaningful only while the popup is popped out - see [`Avionics::is_popped_out`].
    pub fn geometry_os(&self) -> Rect<i32> {
        let mut left: c_int = 0;
        let mut top: c_int = 0;
        let mut right: c_int = 0;
        let mut bottom: c_int = 0;
        unsafe {
            xplm_sys::XPLMGetAvionicsGeometryOS(
                self.handle,
                &mut left,
                &mut top,
                &mut right,
                &mut bottom,
            )
        };
        Rect::from_left_top_right_bottom(left as i32, top as i32, right as i32, bottom as i32)
    }

    /// Sets the size and position of this device's popped-out OS window.
    pub fn set_geometry_os<R: Into<Rect<i32>>>(&self, geometry: R) {
        let geometry: Rect<i32> = geometry.into();
        let (left, top, bottom, right) = geometry.into_left_top_bottom_right();
        unsafe {
            xplm_sys::XPLMSetAvionicsGeometryOS(
                self.handle,
                left as c_int,
                top as c_int,
                right as c_int,
                bottom as c_int,
            )
        };
    }

    /// Registers `registration` as this device's touch handler, and keeps it in the handle's place.
    ///
    /// The handler it replaces is released only after X-Plane has been given the new one, since the
    /// simulator could be entering it - and if it is, the count the hook holds for the length of the
    /// call is what keeps it alive, which is the case of a handler that replaces itself.
    #[cfg(feature = "xplm440")]
    fn register_touch(&self, registration: Rc<TouchRegistration>, refcon: *mut c_void) {
        // The slot is borrowed for the swap alone and never across the SDK call or the callback, so
        // a handler that registers a new one from inside a touch event finds it free.
        let previous = self.touch.borrow_mut().replace(registration);
        unsafe {
            xplm_sys::XPLMAvionicsSetTouchEventHandler(self.handle, Some(touch_event_hook), refcon)
        };
        drop(previous);
    }

    /// Takes this device's touch handler back and tells X-Plane to call nothing, if there was one.
    ///
    /// Nothing is done when there is none, so clearing twice costs no call - and neither does
    /// running this from `Drop` for the many handles that never had a handler. The closure
    /// outlives the unregistration, for the same reason `register_touch` orders its two halves -
    /// and for the same reason the registration is refcounted: this may be the call made from
    /// inside the handler it is taking back.
    #[cfg(feature = "xplm440")]
    fn unregister_touch(&self) {
        let previous = self.touch.borrow_mut().take();
        let Some(previous) = previous else {
            return;
        };
        unsafe {
            xplm_sys::XPLMAvionicsSetTouchEventHandler(self.handle, None, std::ptr::null_mut())
        };
        drop(previous);
    }

    /// The raw SDK handle.
    ///
    /// # Safety
    ///
    /// Invalid once this `Avionics` is dropped, and for a created device dropping
    /// it destroys the device the handle names. Handing it to X-Plane from another
    /// thread violates the main-thread rule the handle itself asserts against.
    pub unsafe fn handle(&self) -> xplm_sys::XPLMAvionicsID {
        self.handle
    }
}

impl<O: SimDevice, C: ContentOf<O>> Avionics<O, C> {
    /// Which built-in device this handle is for.
    ///
    /// This is the id the handle was created from - the SDK's `XPLMDeviceID`, not
    /// anything about the current aircraft's panel. A device this plugin created has no
    /// `DeviceId`; it is named by [`Avionics::device_id`] and [`Avionics::device_name`]
    /// instead.
    ///
    /// ```compile_fail
    /// // A created device is not one of X-Plane's enumeration, so there is no id to
    /// // report - and no way to ask, rather than a method that would have to panic.
    /// fn _no_numeric_id(
    ///     device: &xplm::avionics::Avionics<xplm::avionics::Created, xplm::avionics::OpenGl>,
    /// ) {
    ///     let _ = device.device();
    /// }
    /// ```
    pub fn device(&self) -> DeviceId {
        O::device_of(&self.identity)
    }
}

impl<C: ContentOf<Created>> Avionics<Created, C> {
    /// The id string this created device is registered under.
    ///
    /// This is what an aircraft's OBJ file must mark with `ATTR_cockpit_device` for the device to
    /// appear in that aircraft's 3-D cockpit, and it is unique to this device among this plugin's.
    ///
    #[cfg_attr(
        feature = "xplm440",
        doc = "The same string is also what an object's `ATTR_cockpit_device` directive names for \
[`Avionics::bind_to`] to match it, and what its `ATTR_manip_device` manipulator names to make that \
screen clickable.
"
    )]
    /// ```compile_fail
    /// // The two naming schemes follow the provenance: a built-in device has a
    /// // `DeviceId`, and never a string this plugin chose.
    /// fn _no_strings(
    ///     device: &xplm::avionics::Avionics<xplm::avionics::SimOwned, xplm::avionics::SimContent>,
    /// ) {
    ///     let _ = device.device_id();
    /// }
    /// ```
    pub fn device_id(&self) -> &str {
        self.identity.id()
    }

    /// The user-readable name this created device was given, for X-Plane's own dialogs.
    pub fn device_name(&self) -> &str {
        self.identity.name()
    }
}

impl<C: ContentOf<Created> + PluginDrawn> Avionics<Created, C> {
    /// Tells X-Plane this device's screen needs repainting.
    ///
    /// For a device created with [`ScreenCreateOptions::draw_on_demand`] this is what
    /// makes [`ScreenDraw::screen_draw`] run: X-Plane calls it before drawing the next
    /// simulator frame. For a device that is already redrawn every frame it does nothing,
    /// which the SDK documents, so a plugin may call it unconditionally rather than
    /// remembering how its device was created.
    ///
    /// This is the way to repaint *from* a dataref callback or a flight loop: an
    /// on-demand device that is never told is a device whose screen never changes.
    ///
    /// ```compile_fail
    /// // Asking X-Plane to repaint a screen this plugin does not own is not a thing, so
    /// // the method is not there to call - not even on a handle that draws *around* the
    /// // device's own rendering.
    /// fn _no_refresh(
    ///     device: &xplm::avionics::Avionics<
    ///         xplm::avionics::SimCustomized,
    ///         xplm::avionics::OpenGl,
    ///     >,
    /// ) {
    ///     device.needs_drawing();
    /// }
    /// ```
    pub fn needs_drawing(&self) {
        unsafe { xplm_sys::XPLMAvionicsNeedsDrawing(self.handle) };
    }
}

/// What a device this plugin created can do that X-Plane's own devices cannot: go to a VR
/// floating window, and have its screen drawn on a scenery object of the plugin's. Both are
/// 4.4 additions, and both are refused for built-in devices by X-Plane itself - here they are
/// simply absent from a handle that cannot use them.
#[cfg(feature = "xplm440")]
impl<C: ContentOf<Created>> Avionics<Created, C> {
    /// Maps this device's popup to a VR floating window, or brings it back to the X-Plane
    /// window.
    ///
    /// The VR window shows the device's bezel and screen at the sizes it was created with, and
    /// avionics in VR are not user-resizable. Mapping is independent of
    /// [`Avionics::set_popup_visible`]: a hidden popup mapped to VR stays hidden until it is
    /// made visible.
    ///
    /// Mapping to VR and being popped out as an OS window are mutually exclusive, in both
    /// directions: this clears a pop-out, and [`Avionics::pop_out`] clears this. That is the
    /// same relationship `window`'s own pop-out and VR flags have.
    ///
    /// X-Plane ignores this call - with a line in Log.txt - when VR is not running on the
    /// headset, which is why there is nothing to report here: the mapping is not remembered by
    /// this crate either, so read it back with [`Avionics::is_mapped_to_vr`].
    ///
    /// ```compile_fail
    /// // X-Plane refuses to VR-map a device it shipped, so a handle for one has nothing to
    /// // ask: the methods are bounded to the provenance where the call can do something.
    /// fn _built_in_in_vr(
    ///     device: &xplm::avionics::Avionics<
    ///         xplm::avionics::SimCustomized,
    ///         xplm::avionics::OpenGl,
    ///     >,
    /// ) {
    ///     device.set_mapped_to_vr(true);
    /// }
    /// ```
    pub fn set_mapped_to_vr(&self, mapped: bool) {
        unsafe { xplm_sys::XPLMSetAvionicsMappedToVR(self.handle, c_int::from(mapped)) };
    }

    /// Whether this device's popup is mapped to a VR floating window.
    ///
    /// True exactly when the last thing asked for was a VR mapping, and the popup has not since
    /// been unmapped, popped out, or left with VR shutting down beneath it - so this reports
    /// X-Plane's state rather than this plugin's requests, which is what makes it worth asking.
    pub fn is_mapped_to_vr(&self) -> bool {
        unsafe { xplm_sys::XPLMIsAvionicsMappedToVR(self.handle) != 0 }
    }

    /// Draws this device's screen on `object`, for as long as the returned guard is alive.
    ///
    /// This is how a device's screen gets onto an object rather than into a window: load a `.obj`,
    /// bind it to the device with this method, and every [`Instance`](crate::instance::Instance)
    /// drawn from that object shows the device - the binding is a property of the object, not of
    /// one drawing of it.
    ///
    /// The object has to be marked for it: its screen carries an `ATTR_cockpit_device` naming this
    /// device's [`device_id`](Avionics::device_id), and X-Plane matches the two byte for byte. That
    /// is a pairing nobody can check for you - the object is modelled in a 3-D tool, the id is in
    /// your Rust source - so a mismatch comes as [`Error::NoMatchingObjectScreen`], which X-Plane
    /// does report, rather than as a black screen.
    ///
    /// Brightness on the object follows the device's own [`BrightnessControl`] rather than the
    /// aircraft's electrical system, and clicks on the screen need an `ATTR_manip_device`
    /// manipulator over the same mesh.
    ///
    /// The guard owns a reference to each side of the pair it names, which is what makes it
    /// usable wherever a plugin keeps its state: it can be stored beside the handle, outlive the
    /// plugin's own handle, and still release correctly, because both things its release names
    /// are alive when it runs. The price is the flip side of that - a device with a binding on it
    /// is not destroyed until the binding is gone as well - and needing the handle in an
    /// [`Rc`], which is the same sharing this crate already asks for when it hands
    /// out objects to `instance`. On a plain `Avionics` there is no `bind_to` to find at all, and
    /// the fix is the one-line `Rc::new(handle)`.
    ///
    /// One guard per object and device. Dropping either of two guards made for the same pair
    /// clears that pair's binding, because that is what X-Plane's call does.
    ///
    /// ```no_run
    /// use std::rc::Rc;
    ///
    /// use xplm::avionics::{Avionics, Created, OpenGl};
    /// use xplm::scenery::Object;
    ///
    /// # fn start(device: &Rc<Avionics<Created, OpenGl>>)
    /// # -> Result<(), xplm::avionics::Error> {
    /// // Loading is `scenery`'s business and its own error type, so it is not converted on the
    /// // way in here: a plugin that has no panel to draw on has no binding to make, and that
    /// // is not a device error.
    /// let Ok(panel) = Object::load("plugins/rust-xplm/gauge_panel.obj") else {
    ///     return Ok(());
    /// };
    /// // Held for as long as the gauge should be visible on that object.
    /// let _binding = device.bind_to(Rc::new(panel))?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::NoMatchingObjectScreen`] if X-Plane found no screen in `object` for this device,
    /// which means the two id strings do not match.
    #[must_use = "the binding lasts only as long as the guard; dropping it clears the device's \
                  screen from the object"]
    /// ```compile_fail
    /// // And only a device created here can be drawn on an object, so a handle for one of
    /// // X-Plane's has no binding to ask for. The argument is beside the point, which is why
    /// // this takes an object rather than loading one.
    /// fn _bind_a_built_in(
    ///     device: &std::rc::Rc<
    ///         xplm::avionics::Avionics<xplm::avionics::SimOwned, xplm::avionics::SimContent>,
    ///     >,
    ///     object: std::rc::Rc<xplm::scenery::Object>,
    /// ) {
    ///     let _ = device.bind_to(object);
    /// }
    /// ```
    pub fn bind_to(self: &Rc<Self>, object: Rc<Object>) -> Result<ObjectBinding<C>, Error> {
        // X-Plane matches the object's screen to the device by id string, and says so: 0 is a
        // binding that never happened, so there is nothing for a guard to undo.
        let bound = unsafe { xplm_sys::XPLMSetObjectAvionics(object.as_raw(), self.handle) };
        if bound == 0 {
            return Err(Error::NoMatchingObjectScreen {
                object: object.path().to_string(),
                device_id: self.identity.id().to_string(),
            });
        }
        Ok(ObjectBinding {
            device: Rc::clone(self),
            object,
        })
    }
}

/// A created device bound to a scenery object, made by [`Avionics::bind_to`].
///
/// The device's screen is drawn on the object - on every instance drawn from it - and dropping
/// this guard is what ends that: X-Plane restores the object's device screen to black and
/// detaches its click handler. There is no unbind method, because there is no second answer to
/// give: a binding either has a guard or is not there.
///
/// It owns a reference to the device and one to the object, so it is sound to drop from
/// anywhere - including after the plugin has released its own handle, which is the case a
/// guard-only release path has to get right. Dropping the last reference to the device is what
/// destroys it, so a bound device waits for its bindings.
///
/// `!Send`, holding an [`Rc`] on each side, so a guard cannot be carried to another thread to
/// drop: that is how the main-thread rule this API carries is enforced rather than merely
/// stated.
///
/// ```compile_fail
/// // Not that a plugin could try: neither reference the guard holds is `Send`. Written out
/// // rather than inferred, so the failure is the bound and not the spelling.
/// fn _assert_send<T: Send>() {}
///
/// fn _take_it() {
///     _assert_send::<xplm::avionics::ObjectBinding<xplm::avionics::OpenGl>>();
/// }
/// ```
#[cfg(feature = "xplm440")]
#[derive(Debug)]
pub struct ObjectBinding<C: ContentOf<Created>> {
    /// The device, counted rather than borrowed: `XPLMClearObjectAvionics` names it, and the
    /// destroy that would have cleared the binding on its own cannot have run yet, because this
    /// reference is what the device is kept alive by.
    device: Rc<Avionics<Created, C>>,
    /// The object, counted for the same reason in the other direction - X-Plane has no "unbind
    /// everything this object had", so an object that unloaded first would leave a clear naming
    /// a freed handle.
    object: Rc<Object>,
}

#[cfg(feature = "xplm440")]
impl<C: ContentOf<Created>> Drop for ObjectBinding<C> {
    fn drop(&mut self) {
        unsafe {
            xplm_sys::XPLMClearObjectAvionics(self.object.as_raw(), self.device.handle);
        }
    }
}

#[cfg(feature = "xplm440")]
impl<C: ContentOf<Created>> ObjectBinding<C> {
    /// The object this device is drawn on.
    ///
    /// A new reference to the same loaded object, so this is what to hand to
    /// [`Instance::new`](crate::instance::Instance::new) when the plugin wants to draw the
    /// object it just bound a device to.
    pub fn object(&self) -> Rc<Object> {
        Rc::clone(&self.object)
    }

    /// The device this binding keeps on that object.
    ///
    /// Counted, like the guard's own reference, so asking for it cannot leave a device with
    /// nobody holding it.
    pub fn device(&self) -> Rc<Avionics<Created, C>> {
        Rc::clone(&self.device)
    }
}

impl Avionics<SimOwned, SimContent> {
    /// A handle for a built-in device, registering no callbacks.
    ///
    /// Use this to drive a device's popup programmatically - visibility, pop-out,
    /// keyboard focus, geometry, brightness - without intercepting its drawing,
    /// clicks or touchscreen input. It is the SDK's `XPLMGetAvionicsHandle`, which
    /// is documented as equivalent to registering with every callback null, and it
    /// does *not* count as customizing the device: customizing it later still works
    /// and returns the same handle.
    ///
    /// Every plugin gets its own handle for a device, gets the same one each time,
    /// and keeps it until the plugin is unloaded. Releasing this value calls nothing
    /// on the simulator's side, so dropping it never affects another handle - and
    /// never destroys the device, which is X-Plane's.
    ///
    /// ```no_run
    /// use xplm::avionics::{Avionics, DeviceId};
    ///
    /// let g1000 = Avionics::for_device(DeviceId::G1000Mfd)?;
    /// if g1000.is_bound() {
    ///     g1000.set_popup_visible(!g1000.popup_visible());
    /// }
    /// # Ok::<(), xplm::avionics::Error>(())
    /// ```
    pub fn for_device(device: DeviceId) -> Result<Self, Error> {
        let handle = unsafe { xplm_sys::XPLMGetAvionicsHandle(device.as_xplm()) };
        if handle.is_null() {
            return Err(Error::CreateFailed);
        }
        Ok(Avionics {
            handle,
            _delegate: Box::new(NoDelegate),
            identity: device,
            created_on: SameThread::capture(),
            #[cfg(feature = "xplm440")]
            js_functions: Vec::new(),
            #[cfg(feature = "xplm440")]
            touch: RefCell::new(None),
            _content: PhantomData,
        })
    }
}

impl Avionics<SimCustomized, OpenGl> {
    /// Customizes how one of X-Plane's built-in devices is drawn, without taking it
    /// over.
    ///
    /// The handle this returns drives the device's popup exactly as a borrowed one
    /// does, and in addition its [`BuiltinDraw`] hooks run while X-Plane renders the
    /// device: [`BuiltinDraw::before_draw`] in the pass where X-Plane would draw it,
    /// [`BuiltinDraw::after_draw`] once X-Plane has. It is still X-Plane's device and
    /// X-Plane's rendering, which is why releasing this handle calls
    /// `XPLMUnregisterAvionicsCallbacks` and nothing else - the device, and every other
    /// handle for it, are left exactly as they were.
    ///
    /// Each plugin customizes a device once and gets its own handle; other plugins may
    /// customize the same device and X-Plane calls each plugin's hooks. A
    /// [`Avionics::for_device`] handle for the same device stays valid, and so does
    /// this one if that is dropped first.
    ///
    /// Customizing a device also takes its input: the delegate's [`DeviceInput`] hooks
    /// answer clicks, the wheel, the cursor and keystrokes on the device's screen and on
    /// its bezel. All nine are registered, because this delegate can answer every one and
    /// each hook's default is the same answer a null callback would have given - so a
    /// delegate that only draws leaves X-Plane's own handling of the device alone.
    ///
    /// Neither pass asked for is still a useful registration: that is input without
    /// drawing. A handle that intercepts nothing at all is what [`Avionics::for_device`]
    /// is for.
    ///
    /// ```no_run
    /// use xplm::avionics::{
    ///     Avionics, BuiltinDraw, CustomizeOptions, DeviceId, DeviceInput,
    /// };
    ///
    /// /// Draws a highlight over what X-Plane put on the pilot's MCDU.
    /// #[derive(Default)]
    /// struct Highlight;
    ///
    /// impl BuiltinDraw for Highlight {
    ///     fn after_draw(&mut self, _device: DeviceId) {
    ///         // 2-D drawing in device coordinates, on top of X-Plane's rendering.
    ///     }
    /// }
    ///
    /// // The customization answers X-Plane's input callbacks as well, so the delegate
    /// // has to implement that family too. Overriding nothing means every event is
    /// // propagated: the same answer X-Plane had before this plugin existed.
    /// impl DeviceInput for Highlight {}
    ///
    /// let mcdu = Avionics::customize_gl(
    ///     &CustomizeOptions {
    ///         device: DeviceId::Mcdu1,
    ///         draw_before: false,
    ///         draw_after: true,
    ///     },
    ///     Highlight,
    /// )?;
    /// mcdu.set_popup_visible(true);
    /// # Ok::<(), xplm::avionics::Error>(())
    /// ```
    ///
    #[cfg_attr(
        feature = "xplm440",
        doc = "X-Plane can be told the drawing goes through the 4.4 panel-graphics toolkit \
instead: that is [`Avionics::customize_panel_graphics`], and it is the same registration \
in every other respect.\n"
    )]
    /// # Errors
    ///
    /// [`Error::AlreadyCustomized`] if this plugin already has a customization for that
    /// device, since X-Plane allows one per plugin: draw both passes from the one
    /// delegate, or release the existing handle first.
    ///
    /// ```compile_fail
    /// // The delegate has to implement the hooks this constructor registers, so a type
    /// // that could never be called back is refused at the call, not at the first frame.
    /// struct NotADelegate;
    ///
    /// let _ = xplm::avionics::Avionics::customize_gl(
    ///     &xplm::avionics::CustomizeOptions {
    ///         device: xplm::avionics::DeviceId::Mcdu1,
    ///         draw_before: true,
    ///         draw_after: false,
    ///     },
    ///     NotADelegate,
    /// );
    /// ```
    pub fn customize_gl<D: BuiltinDelegate>(
        options: &CustomizeOptions,
        delegate: D,
    ) -> Result<Self, Error> {
        let mut boxed = Box::new(delegate);
        // The `refcon` outlives this call and must survive the handle being moved, so it
        // names the delegate's own allocation, whose address the box keeps fixed, rather
        // than anything inside `Avionics`. Coercing the box to `Box<dyn BuiltinDelegate>`
        // widens its pointer with a vtable; it does not move the delegate, so the address
        // taken here is the one the callbacks get.
        let delegate_ptr: *mut D = &mut *boxed;
        let delegate: Box<dyn BuiltinDelegate> = boxed;
        let refcon = delegate_ptr.cast::<c_void>();

        let mut params = customize_params::<D>(options, refcon);
        let handle = unsafe { xplm_sys::XPLMRegisterAvionicsCallbacksEx(&mut params) };
        if handle.is_null() {
            // X-Plane took no callback, and the delegate is dropped here, so nothing is
            // left registered against memory that is about to go away.
            return Err(Error::AlreadyCustomized(options.device));
        }

        Ok(Avionics {
            handle,
            _delegate: delegate,
            identity: options.device,
            created_on: SameThread::capture(),
            #[cfg(feature = "xplm440")]
            js_functions: Vec::new(),
            #[cfg(feature = "xplm440")]
            touch: RefCell::new(None),
            _content: PhantomData,
        })
    }
}

impl Avionics<Created, OpenGl> {
    /// Creates a cockpit device whose screen this plugin draws with OpenGL.
    ///
    /// This device is ours rather than X-Plane's: the simulator allocates its screen and
    /// calls [`ScreenDraw::screen_draw`] to fill it. No aircraft can use it until that
    /// aircraft's OBJ file references [`ScreenCreateOptions::device_id`] with
    /// `ATTR_cockpit_device`, and the SDK says order does not matter - a device created
    /// before such an aircraft is loaded gets mapped into it retroactively.
    ///
    /// It is also the one provenance that destroys something. Releasing this handle calls
    /// `XPLMDestroyAvionics`, which deallocates the screen and clears the device's object
    /// bindings, and there is no way to keep a created device alive past its handle. The
    /// SDK requires destruction before the plugin is unloaded, so `Drop` always does it.
    ///
    /// ```no_run
    /// use xplm::avionics::{
    ///     BrightnessControl, DeviceGeometry, DeviceInput, ScreenCreateOptions, ScreenDraw,
    /// };
    /// use xplm::avionics::Avionics;
    /// use xplm::geometry::{Point, Size};
    ///
    /// /// A standby attitude indicator, drawn in the device's own 200x150 canvas.
    /// #[derive(Default)]
    /// struct Gauge;
    ///
    /// impl ScreenDraw for Gauge {
    ///     fn screen_draw(&mut self) {
    ///         // The context is current and in panel coordinates. X-Plane leaves the
    ///         // previous frame here, so clear it when the whole readout changes.
    ///     }
    /// }
    ///
    /// impl DeviceInput for Gauge {}
    ///
    /// # fn start() -> Result<(), xplm::avionics::Error> {
    /// let adi = Avionics::create_gl(
    ///     &ScreenCreateOptions {
    ///         geometry: DeviceGeometry {
    ///             screen: Size::from_wh(200, 150),
    ///             bezel: Size::from_wh(240, 190),
    ///             screen_offset: Point::from_xy(20, 20),
    ///         },
    ///         // Repaint only when the attitude changes, not every frame.
    ///         draw_on_demand: true,
    ///         brightness: BrightnessControl::Delegate,
    ///         device_id: "com.example.standby_adi".to_string(),
    ///         device_name: "Standby ADI".to_string(),
    ///         ..ScreenCreateOptions::default()
    ///     },
    ///     Gauge,
    /// )?;
    /// adi.set_popup_visible(true);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// ```compile_fail
    /// // A delegate that draws *around* one of X-Plane's devices cannot draw a device of
    /// // this plugin's own: different callback families, and the constructor says so at
    /// // the call rather than showing a blank screen on the first frame.
    /// #[derive(Default)]
    /// struct BuiltInOnly;
    ///
    /// impl xplm::avionics::BuiltinDraw for BuiltInOnly {}
    /// impl xplm::avionics::DeviceInput for BuiltInOnly {}
    ///
    /// let _ = xplm::avionics::Avionics::create_gl(
    ///     &xplm::avionics::ScreenCreateOptions {
    ///         device_id: "com.example.gauge".to_string(),
    ///         ..Default::default()
    ///     },
    ///     BuiltInOnly,
    /// );
    /// ```
    ///
    #[cfg_attr(
        feature = "xplm440",
        doc = "The same device through the 4.4 panel-graphics toolkit is \
[`Avionics::create_panel_graphics`]: one other int in the creation struct, and the options \
and the callbacks are unchanged.\n"
    )]
    /// # Errors
    ///
    /// [`Error::InvalidDeviceId`] if `options.device_id` breaks one of X-Plane's rules for
    /// it, before anything is created. [`Error::CreateFailed`] if X-Plane refused the
    /// request, which the SDK does not explain further; a bad `structSize` from a plugin
    /// built for a newer SDK than the host is the only other documented cause, and this
    /// crate always sends the size it was compiled against.
    pub fn create_gl<D: ScreenDrawDelegate>(
        options: &ScreenCreateOptions,
        delegate: D,
    ) -> Result<Self, Error> {
        check_device_id(&options.device_id)?;
        // X-Plane copies both strings during the call, so they live in this frame - the
        // struct holds pointers, not text.
        let device_id = CString::new(options.device_id.as_str())?;
        let device_name = CString::new(options.device_name.as_str())?;

        let mut boxed = Box::new(delegate);
        // As in `customize_gl`: the `refcon` is the delegate's own allocation, which the
        // box keeps fixed while the `Avionics` value moves, and `Box<dyn ...>` widens the
        // pointer without moving what it points at.
        let delegate_ptr: *mut D = &mut *boxed;
        let delegate: Box<dyn ScreenDrawDelegate> = boxed;
        let refcon = delegate_ptr.cast::<c_void>();

        let mut params = create_params::<D>(options, &device_id, &device_name, refcon);
        let handle = unsafe { xplm_sys::XPLMCreateAvionicsEx(&mut params) };
        if handle.is_null() {
            // Nothing was created, and the delegate is dropped here.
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
            #[cfg(feature = "xplm440")]
            js_functions: Vec::new(),
            #[cfg(feature = "xplm440")]
            touch: RefCell::new(None),
            _content: PhantomData,
        })
    }
}

/// The longest device id X-Plane documents.
const MAX_DEVICE_ID_BYTES: usize = 64;

/// Checks a created device's id string against what X-Plane requires of it.
///
/// The header states the rules and enforces none: it copies whatever it is given, and an
/// id that cannot match an object's `ATTR_cockpit_device` leaves the plugin holding a
/// device no cockpit can show - a black screen rather than an error. So the rules are
/// checked here instead, and the reason says which one failed.
pub(super) fn check_device_id(id: &str) -> Result<(), Error> {
    if id.is_empty() {
        return Err(Error::InvalidDeviceId("must not be empty"));
    }
    // Bytes rather than characters, because bytes are what the C string X-Plane copies is
    // measured in, and an `ATTR_cockpit_device` match is byte-for-byte anyway.
    if id.len() > MAX_DEVICE_ID_BYTES {
        return Err(Error::InvalidDeviceId("must be at most 64 bytes"));
    }
    if id.chars().any(char::is_whitespace) {
        return Err(Error::InvalidDeviceId("must not contain whitespace"));
    }
    if id.contains('\0') {
        // Reported here rather than by the `CString` conversion further down, so that a
        // NUL says "bad device id" like every other rule does.
        return Err(Error::InvalidDeviceId("must not contain a NUL byte"));
    }
    Ok(())
}

/// Fills the SDK's creation struct for one plugin-drawn device.
///
/// Like [`customize_params`]: generic in the delegate type, because that is the only way
/// the callbacks it installs can find the delegate, and split out so the struct - sizes,
/// which slots are filled, what the identity strings point at - is testable without a
/// simulator. The two strings are passed as `CString`s the caller keeps alive across the
/// SDK call.
pub(super) fn create_params<D: ScreenDrawDelegate>(
    options: &ScreenCreateOptions,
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
        drawOnDemand: c_int::from(options.draw_on_demand),
        // The screen and bezel of a created device are ours outright, so both draw slots
        // are always filled: a null here would leave that part of the popup undrawn,
        // which is not a default X-Plane has.
        drawCallback: Some(screen_draw_hook::<D>),
        bezelDrawCallback: Some(bezel_draw_hook::<D>),
        // The same nine input callbacks as a customization, and for the same reason: the
        // delegate can answer them all, and each hook's default is the null slot's answer.
        bezelClickCallback: Some(bezel_mouse_hook::<D>),
        bezelRightClickCallback: Some(bezel_right_mouse_hook::<D>),
        bezelScrollCallback: Some(bezel_scroll_hook::<D>),
        bezelCursorCallback: Some(bezel_cursor_hook::<D>),
        screenTouchCallback: Some(screen_mouse_hook::<D>),
        screenRightTouchCallback: Some(screen_right_mouse_hook::<D>),
        screenScrollCallback: Some(screen_scroll_hook::<D>),
        screenCursorCallback: Some(screen_cursor_hook::<D>),
        keyboardCallback: Some(keyboard_hook::<D>),
        // The one slot where a null is not the same as doing nothing: it means "X-Plane's
        // own brightness model", which this crate cannot call. Hence the option.
        brightnessCallback: match options.brightness {
            BrightnessControl::Simulator => None,
            BrightnessControl::Delegate => Some(brightness_hook::<D>),
        },
        deviceID: device_id.as_ptr(),
        deviceName: device_name.as_ptr(),
        refcon,
        // The OpenGL bridge, i.e. `create_gl`'s renderer; `panel_create_params` fills its
        // own.
        #[cfg(feature = "xplm440")]
        contentType: xplm_sys::xplm_WindowContentTypeOpenGL as _,
        #[cfg(feature = "xplm440")]
        windowWithChrome: c_int::from(options.window_with_chrome),
        // Browser callbacks: a browser device is a different constructor (step 6), and
        // X-Plane ignores these for OpenGL content.
        #[cfg(feature = "xplm440")]
        browserLoadFinishedFunc: None,
        #[cfg(feature = "xplm440")]
        browserLoadErrorFunc: None,
    }
}

/// The screen of a device this plugin created.
///
/// # Safety
///
/// Called only by X-Plane, on the main thread, with the `refcon` this module registered.
unsafe extern "C" fn screen_draw_hook<D: ScreenDraw>(refcon: *mut c_void) {
    let Some(delegate) = (unsafe { delegate_mut::<D>("screen_draw", refcon) }) else {
        return;
    };
    delegate.screen_draw();
}

/// The bezel of a device this plugin created, with X-Plane's suggested ambient tint.
///
/// # Safety
///
/// Called only by X-Plane, on the main thread, with the arguments and `refcon` this
/// module registered.
unsafe extern "C" fn bezel_draw_hook<D: ScreenDraw>(
    ambient_r: f32,
    ambient_g: f32,
    ambient_b: f32,
    refcon: *mut c_void,
) {
    let Some(delegate) = (unsafe { delegate_mut::<D>("bezel_draw", refcon) }) else {
        return;
    };
    delegate.bezel_draw([ambient_r, ambient_g, ambient_b]);
}

/// The brightness of a device this plugin created, as a ratio of the screen's maximum.
///
/// # Safety
///
/// Called only by X-Plane, on the main thread, with the arguments and `refcon` this
/// module registered.
unsafe extern "C" fn brightness_hook<D: ScreenDraw>(
    rheo: f32,
    ambient: f32,
    bus_volts_ratio: f32,
    refcon: *mut c_void,
) -> f32 {
    let Some(delegate) = (unsafe { delegate_mut::<D>("brightness", refcon) }) else {
        // No delegate to ask, and the one answer that cannot leave a screen dark is what
        // the simulator would have used for the rheostat on its own.
        return rheo;
    };
    delegate.brightness(&BrightnessInput {
        rheo,
        ambient,
        bus_volts_ratio,
    })
}

/// The SDK's before/after avionics draw callback, i.e. what one of its registration
/// slots holds. Named so a `let` can bind the trampoline as a function *pointer*: an
/// `Option` of it is the slot's type, and `then_some` would otherwise take the function
/// item, which no coercion path reaches from a generic argument.
type BuiltinDrawHook = unsafe extern "C" fn(xplm_sys::XPLMDeviceID, c_int, *mut c_void) -> c_int;

/// Fills the SDK's registration struct for one customization of a built-in device.
///
/// Generic in the delegate type instead of taking function pointers as arguments,
/// because that is the only way to hand X-Plane a callback that can still find the
/// delegate: see [`builtin_draw_hook`]. Split out from [`Avionics::customize_gl`] so
/// the callback slots are testable without a simulator.
pub(super) fn customize_params<D: BuiltinDelegate>(
    options: &CustomizeOptions,
    refcon: *mut c_void,
) -> xplm_sys::XPLMCustomizeAvionics_t {
    // One trampoline for both draw slots - the callback is told which pass it is in. A
    // slot is filled only for a pass the caller asked for, because a non-null slot is a
    // promise that X-Plane may call it on every frame.
    let draw_hook: BuiltinDrawHook = builtin_draw_hook::<D>;
    xplm_sys::XPLMCustomizeAvionics_t {
        structSize: mem::size_of::<xplm_sys::XPLMCustomizeAvionics_t>() as c_int,
        deviceId: options.device.as_xplm(),
        drawCallbackBefore: options.draw_before.then_some(draw_hook),
        drawCallbackAfter: options.draw_after.then_some(draw_hook),
        // The nine input slots, by contrast, are filled unconditionally: the delegate
        // this constructor takes can answer every one of them, so there is nothing for
        // the caller to choose, and a delegate that overrides no hook gives X-Plane the
        // same answer a null slot would have. Each slot needs its own function because
        // these callbacks are not told which one X-Plane called.
        bezelClickCallback: Some(bezel_mouse_hook::<D>),
        bezelRightClickCallback: Some(bezel_right_mouse_hook::<D>),
        bezelScrollCallback: Some(bezel_scroll_hook::<D>),
        bezelCursorCallback: Some(bezel_cursor_hook::<D>),
        screenTouchCallback: Some(screen_mouse_hook::<D>),
        screenRightTouchCallback: Some(screen_right_mouse_hook::<D>),
        screenScrollCallback: Some(screen_scroll_hook::<D>),
        screenCursorCallback: Some(screen_cursor_hook::<D>),
        keyboardCallback: Some(keyboard_hook::<D>),
        refcon,
        // The OpenGL bridge, i.e. `customize_gl`'s renderer.
        #[cfg(feature = "xplm440")]
        contentType: xplm_sys::xplm_WindowContentTypeOpenGL as _,
    }
}

/// The delegate a callback's `refcon` names, or `None` - with a line to the log - if the
/// pointer is null.
///
/// Every registration this module makes names a live box, so a null `refcon` can only be
/// a bug in this crate rather than something a plugin can cause; reporting it beats
/// dereferencing it. Each caller then answers the way a null slot would have, which is
/// the one answer that cannot make the simulator's behaviour depend on our confusion.
///
/// # Safety
///
/// `refcon` must be the pointer this module registered for a `D` whose delegate is still
/// alive. `Drop` runs the unregistering before the box is dropped, which is what keeps
/// that true until X-Plane has the callbacks back.
pub(super) unsafe fn delegate_mut<'a, D: AvionicsDelegate>(
    hook: &str,
    refcon: *mut c_void,
) -> Option<&'a mut D> {
    if refcon.is_null() {
        crate::debugln!("[avionics] {hook} callback arrived with a null refcon");
        return None;
    }
    Some(unsafe { &mut *(refcon.cast::<D>()) })
}

/// The before/after draw callback of a customized built-in device.
///
/// One function for both slots, since X-Plane says which pass it is calling for. It is
/// instantiated once per delegate type, and that is what makes `refcon` usable as a
/// plain `*mut D`: a `dyn` pointer's vtable has nowhere to go through C, but the type
/// is baked into the function pointer X-Plane was given.
///
/// # Safety
///
/// Called only by X-Plane, on the main thread, with the device id and `refcon` this
/// module registered.
unsafe extern "C" fn builtin_draw_hook<D: BuiltinDraw>(
    device: xplm_sys::XPLMDeviceID,
    is_before: c_int,
    refcon: *mut c_void,
) -> c_int {
    let Some(device) = DeviceId::from_xplm(device) else {
        // A device we could not have registered for: there is no `DeviceId` to hand on
        // and no delegate of ours this could mean anything to. Say so, and let X-Plane
        // draw, because that is the one answer here that cannot make the screen wrong.
        crate::debugln!("[avionics] draw callback for unrecognized device id {device}");
        return BeforeDraw::LetXPlaneDraw.as_xplm();
    };
    let Some(delegate) = (unsafe { delegate_mut::<D>("draw", refcon) }) else {
        return BeforeDraw::LetXPlaneDraw.as_xplm();
    };

    if is_before != 0 {
        delegate.before_draw(device).as_xplm()
    } else {
        delegate.after_draw(device);
        // X-Plane ignores the value in this pass; report the harmless one anyway, so the
        // return means something if the contract ever changes.
        BeforeDraw::LetXPlaneDraw.as_xplm()
    }
}

// ---- Input callbacks -------------------------------------------------
//
// X-Plane offers a device nine input slots in four argument shapes: four that take a
// mouse status (screen and bezel, left and right button), two that take a wheel number
// and a click count, two that take a position, and one that takes a raw keystroke. None
// of them is told *which* slot X-Plane called - the slot is the only thing that says
// whether a click was the screen's or the bezel's - so there is one trampoline per slot
// and one dispatcher per shape.
//
// Each one is instantiated per delegate type, exactly like `builtin_draw_hook`, which is
// what makes `refcon` a usable `*mut D`. Their safety contract is that hook's too: X-Plane
// calls them on the main thread, with the arguments and `refcon` this module registered.

/// The body of the four mouse trampolines: rebuild the click X-Plane's arguments
/// describe, hand it to the hook `hook` names, and turn the answer into the SDK's `int`.
///
/// # Safety
///
/// `refcon` must be this module's pointer for a live `D`, as in [`delegate_mut`].
unsafe fn dispatch_mouse<D: DeviceInput, F>(
    hook: &str,
    x: c_int,
    y: c_int,
    status: xplm_sys::XPLMMouseStatus,
    refcon: *mut c_void,
    call: F,
) -> c_int
where
    F: FnOnce(&mut D, MouseEvent) -> EventDisposition,
{
    let Some(delegate) = (unsafe { delegate_mut::<D>(hook, refcon) }) else {
        return EventDisposition::Propagate.as_xplm();
    };
    let Some(action) = MouseAction::from_xplm(status) else {
        // A status outside down/drag/up is not one X-Plane sends, and there is no event
        // to build from it. Propagating is the answer that cannot lose a click.
        crate::debugln!(
            "[avionics] {hook} called with a mouse status X-Plane never sends ({status})"
        );
        return EventDisposition::Propagate.as_xplm();
    };
    let event = MouseEvent::new(Point::from_xy(x, y), action);
    call(delegate, event).as_xplm()
}

/// The body of the two wheel trampolines.
///
/// X-Plane numbers the axes instead of naming them - 0 is the vertical wheel, 1 the
/// horizontal one, and only some mouse/OS combinations have the second - while this
/// crate's [`ScrollEvent`] carries an amount per axis, so the number decides which field
/// the click count lands in.
///
/// # Safety
///
/// `refcon` must be this module's pointer for a live `D`, as in [`delegate_mut`].
unsafe fn dispatch_scroll<D: DeviceInput, F>(
    hook: &str,
    x: c_int,
    y: c_int,
    wheel: c_int,
    clicks: c_int,
    refcon: *mut c_void,
    call: F,
) -> c_int
where
    F: FnOnce(&mut D, ScrollEvent) -> EventDisposition,
{
    let Some(delegate) = (unsafe { delegate_mut::<D>(hook, refcon) }) else {
        return EventDisposition::Propagate.as_xplm();
    };
    let (scroll_x, scroll_y) = if wheel == 0 { (0, clicks) } else { (clicks, 0) };
    let event = ScrollEvent::new(Point::from_xy(x, y), scroll_x, scroll_y);
    call(delegate, event).as_xplm()
}

/// The body of the two cursor trampolines: the delegate picks a cursor and X-Plane gets
/// its status code.
///
/// # Safety
///
/// `refcon` must be this module's pointer for a live `D`, as in [`delegate_mut`].
unsafe fn dispatch_cursor<D: DeviceInput, F>(
    hook: &str,
    x: c_int,
    y: c_int,
    refcon: *mut c_void,
    call: F,
) -> xplm_sys::XPLMCursorStatus
where
    F: FnOnce(&mut D, Point<i32>) -> Cursor,
{
    let Some(delegate) = (unsafe { delegate_mut::<D>(hook, refcon) }) else {
        return Cursor::Default.as_xplm();
    };
    call(delegate, Point::from_xy(x, y)).as_xplm()
}

/// `screenTouchCallback`: a click inside the device's screen, answered by
/// [`DeviceInput::screen_mouse`].
unsafe extern "C" fn screen_mouse_hook<D: DeviceInput>(
    x: c_int,
    y: c_int,
    status: xplm_sys::XPLMMouseStatus,
    refcon: *mut c_void,
) -> c_int {
    unsafe { dispatch_mouse("screen_mouse", x, y, status, refcon, D::screen_mouse) }
}

/// `screenRightTouchCallback`: the right button in the screen, answered by
/// [`DeviceInput::screen_right_mouse`].
unsafe extern "C" fn screen_right_mouse_hook<D: DeviceInput>(
    x: c_int,
    y: c_int,
    status: xplm_sys::XPLMMouseStatus,
    refcon: *mut c_void,
) -> c_int {
    unsafe {
        dispatch_mouse(
            "screen_right_mouse",
            x,
            y,
            status,
            refcon,
            D::screen_right_mouse,
        )
    }
}

/// `bezelClickCallback`: a click on the bezel, answered by [`DeviceInput::bezel_mouse`].
unsafe extern "C" fn bezel_mouse_hook<D: DeviceInput>(
    x: c_int,
    y: c_int,
    status: xplm_sys::XPLMMouseStatus,
    refcon: *mut c_void,
) -> c_int {
    unsafe { dispatch_mouse("bezel_mouse", x, y, status, refcon, D::bezel_mouse) }
}

/// `bezelRightClickCallback`: the right button on the bezel, answered by
/// [`DeviceInput::bezel_right_mouse`].
unsafe extern "C" fn bezel_right_mouse_hook<D: DeviceInput>(
    x: c_int,
    y: c_int,
    status: xplm_sys::XPLMMouseStatus,
    refcon: *mut c_void,
) -> c_int {
    unsafe {
        dispatch_mouse(
            "bezel_right_mouse",
            x,
            y,
            status,
            refcon,
            D::bezel_right_mouse,
        )
    }
}

/// `screenScrollCallback`: the wheel over the screen, answered by
/// [`DeviceInput::screen_scroll`].
unsafe extern "C" fn screen_scroll_hook<D: DeviceInput>(
    x: c_int,
    y: c_int,
    wheel: c_int,
    clicks: c_int,
    refcon: *mut c_void,
) -> c_int {
    unsafe {
        dispatch_scroll(
            "screen_scroll",
            x,
            y,
            wheel,
            clicks,
            refcon,
            D::screen_scroll,
        )
    }
}

/// `bezelScrollCallback`: the wheel over the bezel, answered by
/// [`DeviceInput::bezel_scroll`].
unsafe extern "C" fn bezel_scroll_hook<D: DeviceInput>(
    x: c_int,
    y: c_int,
    wheel: c_int,
    clicks: c_int,
    refcon: *mut c_void,
) -> c_int {
    unsafe { dispatch_scroll("bezel_scroll", x, y, wheel, clicks, refcon, D::bezel_scroll) }
}

/// `screenCursorCallback`: which cursor to show over the screen, answered by
/// [`DeviceInput::screen_cursor`].
unsafe extern "C" fn screen_cursor_hook<D: DeviceInput>(
    x: c_int,
    y: c_int,
    refcon: *mut c_void,
) -> xplm_sys::XPLMCursorStatus {
    unsafe { dispatch_cursor("screen_cursor", x, y, refcon, D::screen_cursor) }
}

/// `bezelCursorCallback`: which cursor to show over the bezel, answered by
/// [`DeviceInput::bezel_cursor`].
unsafe extern "C" fn bezel_cursor_hook<D: DeviceInput>(
    x: c_int,
    y: c_int,
    refcon: *mut c_void,
) -> xplm_sys::XPLMCursorStatus {
    unsafe { dispatch_cursor("bezel_cursor", x, y, refcon, D::bezel_cursor) }
}

/// `keyboardCallback`: a keystroke while the device's popup has keyboard focus, answered
/// by [`DeviceInput::keyboard`].
///
/// The one slot without a twin, so this trampoline decodes its own arguments - the same
/// decoding a plugin window's key callback does, and one more thing a shared type is worth
/// for.
unsafe extern "C" fn keyboard_hook<D: DeviceInput>(
    key: c_char,
    flags: xplm_sys::XPLMKeyFlags,
    virtual_key: c_char,
    refcon: *mut c_void,
    losing_focus: c_int,
) -> c_int {
    let Some(delegate) = (unsafe { delegate_mut::<D>("keyboard", refcon) }) else {
        return EventDisposition::Propagate.as_xplm();
    };
    let event = match KeyEvent::from_xplm(key, flags, virtual_key) {
        Ok(event) => event,
        // A keystroke this crate cannot name. X-Plane can still do something with it, so
        // report it and let the simulator have it rather than swallowing it.
        Err(error) => {
            crate::debugln!("[avionics] keyboard callback received an unusable keystroke: {error}");
            return EventDisposition::Propagate.as_xplm();
        }
    };
    // Unlike a plugin window, which is never given the keystroke that takes focus away,
    // a device does get that one and decides what to do with it - hence the flag rather
    // than a skipped call.
    delegate.keyboard(event, losing_focus != 0).as_xplm()
}

/// Takes keyboard focus away from whichever cockpit device has it, so keystrokes go
/// to X-Plane again.
///
/// This is a free function rather than a method because it is not a property of any
/// one device: the SDK's way of expressing it is a null handle. Note it is *not*
/// the same as releasing focus from a plugin window - `XPLMTakeKeyboardFocus`
/// controls plugin windows only and cannot release a cockpit device.
pub fn release_keyboard_focus() {
    unsafe { xplm_sys::XPLMTakeAvionicsKeyboardFocus(std::ptr::null_mut()) };
}

impl<O: Ownership, C: ContentOf<O>> Drop for Avionics<O, C> {
    fn drop(&mut self) {
        // Which release runs is decided by the marker, not by a field: `SimOwned`
        // calls nothing, `SimCustomized` unregisters, `Created` destroys. Because
        // `Ownership` is sealed, that is the complete list.
        // This body runs before the delegate fields are dropped, so the delegate a
        // `refcon` points at is still alive as X-Plane takes its callbacks back - the
        // one ordering guarantee `Drop` can make here, and the one that matters.
        if let Some(call) = O::RELEASE_CALL {
            self.created_on.assert_same(call);
        }
        // A touch handler is a function pointer X-Plane holds with no part of the SDK's own
        // ownership in it, so the registration is taken back first: the handle's reference would
        // otherwise go while the device still named it.
        #[cfg(feature = "xplm440")]
        self.unregister_touch();
        unsafe { O::release(self.handle) };
    }
}

impl<O: Ownership, C: ContentOf<O>> fmt::Debug for Avionics<O, C> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Avionics")
            .field("provenance", &std::any::type_name::<O>())
            .field("content", &std::any::type_name::<C>())
            .field("identity", &self.identity)
            .field("handle", &self.handle)
            .finish()
    }
}

#[cfg(test)]
mod tests;
