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
use std::mem;
use std::os::raw::{c_char, c_int, c_void};

use crate::geometry::{Point, Rect};
use crate::internal::SameThread;
use crate::window::{Cursor, KeyEvent, MouseAction, MouseEvent, ScrollEvent};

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
    /// Every built-in device X-Plane enumerates, in the order this enumeration
    /// declares them.
    ///
    /// The complete list of what a handle can be for, which the numbering alone does not
    /// tell you: the SDK's ids are not contiguous, so the values cannot simply be
    /// iterated. Being listed here says only that X-Plane knows the device - whether the
    /// loaded aircraft uses it is what [`Avionics::is_bound`] reports.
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
    ];

    fn as_xplm(self) -> xplm_sys::XPLMDeviceID {
        self as xplm_sys::XPLMDeviceID
    }

    /// The device an SDK `XPLMDeviceID` names, or `None` for a value outside this
    /// enumeration.
    ///
    /// Callbacks are handed the device as a plain `int`, and the numbering is not
    /// contiguous (X-Plane's `xplm_device_MCDU_3` is 24, not 20), so a value that looks
    /// in range can still name nothing and cannot become a [`DeviceId`].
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
    const RELEASE_CALL: Option<&'static str> =
        Some("avionics::Avionics (XPLMUnregisterAvionicsCallbacks)");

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
    const RELEASE_CALL: Option<&'static str> = Some("avionics::Avionics (XPLMDestroyAvionics)");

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
///
/// This is what [`Avionics::customize_gl`] makes a built-in device's screen: X-Plane
/// still renders the device, and our hooks paint beneath or above that. The delegate such
/// a handle needs is [`BuiltinDelegate`]: [`BuiltinDraw`] for the two draw passes and
/// [`DeviceInput`] for the pointer and keyboard.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum OpenGl {}

impl private::Sealed for OpenGl {}
impl ContentOf<SimCustomized> for OpenGl {
    type Delegate = dyn BuiltinDelegate;
}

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

/// The two passes in which a plugin may draw around a *built-in* device's rendering,
/// as registered by [`Avionics::customize_gl`].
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
    /// The delegate, boxed because its address is what X-Plane's callbacks receive as a
    /// `refcon`: that allocation stays put while the `Avionics` value itself is moved.
    ///
    /// Underscored because no Rust code reads it - the callbacks reach the delegate
    /// through the pointer a constructor recorded, so this field's job is ownership, plus
    /// outliving the unregistration in `Drop` (fields drop after the `Drop` body, which
    /// is what keeps the `refcon` valid until X-Plane has the callbacks back).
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
            device: options.device,
            created_on: SameThread::capture(),
            _content: PhantomData,
        })
    }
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
fn customize_params<D: BuiltinDelegate>(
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
        // The OpenGL bridge, i.e. the API the drawing in these hooks goes through:
        // `customize_gl` is the OpenGL customizer.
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
unsafe fn delegate_mut<'a, D: AvionicsDelegate>(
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
        unsafe { O::release(self.handle) };
    }
}

impl<O: Ownership, C: ContentOf<O>> fmt::Debug for Avionics<O, C> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Avionics")
            .field("provenance", &std::any::type_name::<O>())
            .field("content", &std::any::type_name::<C>())
            .field("device", &self.device)
            .field("handle", &self.handle)
            .finish()
    }
}

#[cfg(test)]
mod tests;
