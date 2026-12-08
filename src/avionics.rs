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
//!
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
//! Nothing in this module needs a feature: the SDK introduced the whole AVIONICS
//! API in 4.0 and the device callbacks in 4.1, and `xplm-sys` emits those always.

use std::fmt;
use std::marker::PhantomData;
use std::os::raw::c_int;

use crate::geometry::{Point, Rect};
use crate::internal::SameThread;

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
}

impl DeviceId {
    fn as_xplm(self) -> xplm_sys::XPLMDeviceID {
        self as xplm_sys::XPLMDeviceID
    }
}

/// Who owns the device behind an [`Avionics`] handle, and therefore what releasing
/// the handle owes the simulator.
///
/// Sealed: [`SimOwned`], [`SimCustomized`] and [`Created`] are the only
/// implementations, which is what makes the release behaviour below exhaustive
/// rather than one branch among unlimited possibilities.
pub trait Ownership: private::Sealed {
    /// The SDK call this provenance makes when a handle is released, or `None` if
    /// releasing it calls nothing.
    ///
    /// `Drop` uses it to name the call in the same-thread assertion: a handle whose
    /// release calls nothing has no threading rule to break, so asserting on it
    /// would be a false positive. Not part of the public API.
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
pub trait SimDevice: Ownership {}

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
    const RELEASE_CALL: Option<&'static str> = None;

    #[doc(hidden)]
    unsafe fn release(_handle: xplm_sys::XPLMAvionicsID) {}
}
impl SimDevice for SimOwned {}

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
    const RELEASE_CALL: Option<&'static str> = Some("XPLMUnregisterAvionicsCallbacks");

    #[doc(hidden)]
    unsafe fn release(handle: xplm_sys::XPLMAvionicsID) {
        unsafe { xplm_sys::XPLMUnregisterAvionicsCallbacks(handle) };
    }
}
impl SimDevice for SimCustomized {}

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
    const RELEASE_CALL: Option<&'static str> = Some("XPLMDestroyAvionics");

    #[doc(hidden)]
    unsafe fn release(handle: xplm_sys::XPLMAvionicsID) {
        unsafe { xplm_sys::XPLMDestroyAvionics(handle) };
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
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum OpenGl {}

impl private::Sealed for OpenGl {}

/// Content whose screen is drawn by this plugin, so asking X-Plane to re-render it
/// means something: [`OpenGl`] always, and the panel-graphics content type once the
/// `xplm440` feature adds it. Never [`SimContent`] (X-Plane draws that screen) and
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
pub trait AvionicsDelegate: 'static {}

/// The delegate of a handle that receives no callbacks at all, i.e.
/// [`Avionics::for_device`].
#[derive(Debug, Copy, Clone, Default)]
pub struct NoDelegate;

impl AvionicsDelegate for NoDelegate {}

/// What can go wrong getting a handle.
#[derive(thiserror::Error, Debug)]
pub enum Error {
    /// X-Plane refused the request and returned a null handle. For
    /// [`Avionics::for_device`] this has no documented cause; the later
    /// constructors have more to say, because a null there can mean the device is
    /// already customized by this plugin.
    #[error("X-Plane refused the device")]
    CreateFailed,
}

/// A cockpit device: one of X-Plane's built-ins, or one you created.
///
/// The first type parameter says who owns the device and what dropping this value
/// does about it ([`SimOwned`], [`SimCustomized`], [`Created`]); the second says how
/// its screen is drawn and which delegate it therefore needs ([`SimContent`],
/// [`OpenGl`]). Only the combinations the SDK allows can be named:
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
/// # Not `Send`
///
/// The SDK's avionics callbacks run on the main thread, and so does every call and
/// every drop. In a debug build a handle also refuses to be released on a thread
/// other than the one that created it.
pub struct Avionics<O: Ownership, C: ContentOf<O>> {
    /// Never null: the constructors reject a null handle.
    handle: xplm_sys::XPLMAvionicsID,
    /// Handed to X-Plane as a raw `refcon`, hence boxed: the allocation's address
    /// stays put while the `Avionics` value itself is moved. Only storage so far -
    /// the callbacks that read it arrive with the customization and creation
    /// constructors, and until then keeping the delegate alive *is* its job.
    _delegate: Box<C::Delegate>,
    /// The built-in device this handle is for. Only the two simulator provenances
    /// can exist today; a created device is named by the id string it was given
    /// instead, and carries that when its constructors land.
    device: DeviceId,
    /// Debug-build guard for the main-thread rule; see `internal::SameThread`.
    created_on: SameThread,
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
    /// anything about the current aircraft's panel.
    pub fn device(&self) -> DeviceId {
        self.device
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
            device,
            created_on: SameThread::capture(),
            _content: PhantomData,
        })
    }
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
        if let Some(call) = O::RELEASE_CALL {
            self.created_on.assert_same(call);
        }
        unsafe { O::release(self.handle) };
    }
}

impl<O: Ownership, C: ContentOf<O>> fmt::Debug for Avionics<O, C> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Avionics")
            .field("provenance", &std::any::type_name::<O>())
            .field("device", &self.device)
            .field("handle", &self.handle)
            .finish()
    }
}

#[cfg(test)]
mod tests;
