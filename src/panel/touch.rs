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

//! Touch zones: the regions of a panel that answer to a click.
//!
//! A zone is a rectangle declared during a draw callback, in the same coordinates the button it
//! covers was drawn in: "draw a button and put a zone on it using the same numbers, under any
//! combination of translates and scales, and the two stay together". X-Plane puts the rectangle
//! through the transform on the way in and runs it back on the way out, so a handler is handed
//! the same numbers the drawing used and neither side has to know the device's geometry.
//!
//! # Once per frame, and cheap
//!
//! A zone is registered for the frame it is declared in, which is why
//! [`accumulate_touch_zone`](crate::panel::GraphicsContext::accumulate_touch_zone) is a method on
//! the surface and not a property of a device: "call this during your avionics drawing callback
//! each frame for every interactive region on your panel ... they are cheap to re-declare and are
//! meant to be re-declared". Zones registered later take priority where they overlap, so the last
//! one declared is the one a press lands on.
//!
//! The call also answers whether the zone is being held right now, which is the only way to draw
//! a pressed state: ask, then paint the button dark. That answer is deliberately not `#[must_use]`
//! - a zone that only fires a command needs nothing back.
//!
//! # Three ways to respond
//!
//! [`TouchZoneKind`] says what a press does: fire a command, deliver events to a handler, or
//! nothing at all. Only the [`Identifier`](TouchZoneKind::Identifier) kind reaches a handler, so a
//! panel usually numbers its zones and lets one handler dispatch on the number, and the two kinds
//! that answer nothing still report whether they are held.
//!
//! The handler itself belongs to the device, not to the zone:
//! [`Avionics::set_touch_handler`](crate::avionics::Avionics::set_touch_handler). Registering it
//! is thread-safe and every call to it is not, which is the split X-Plane draws for these two
//! calls, and this crate keeps the closure alive in the handle that registered it.
//!
//! # Coordinates
//!
//! [`TouchEvent`]'s position and deltas are "in the coordinate system that was in force when you
//! declared the zone ... you do not need the window or device geometry to make sense of them", and
//! that space is latched when the gesture begins: one drag stays in one space even if the zone is
//! moved or rescaled halfway through it. `dx`/`dy` are measured from the point the press started
//! at, so "a translation cannot affect a delta, so only the scale applies".
//!
//! # What a zone cannot be
//!
//! A zone is an axis-aligned rectangle, and that single fact is both of X-Plane's rules about
//! them: it cannot describe rotated graphics, so declaring one while a rotation is in effect "is an
//! error", and it is per-frame interaction rather than drawing, so "a zone cannot be declared
//! inside a XPLMBeginRetainedDrawing recording" - the same reason the method needs a [`Drawing`]
//! surface at all. It is not part of a surface in the [`MaskSetup`](crate::panel::MaskSetup) phase
//! either, which *is* this crate's judgement rather than X-Plane's: a zone is hit-testing for
//! something the user can see, and while a mask is being painted nothing is on screen to press.

use super::context::{Drawing, GraphicsContext, Unrotated};
use crate::command::CommandRef;
use crate::geometry::Rect;
use crate::window::MouseAction;
use std::cell::RefCell;
use std::mem;
use std::os::raw::{c_int, c_void};
use std::rc::Rc;

/// What a zone does when the user presses it.
///
/// X-Plane's spec struct has one payload field per response type - `command` is "only used when
/// type is xplm_TouchZone_Command", `identifier` "only used when type is
/// xplm_TouchZone_Identifier" - so each lives in the variant that can use it. The flat shape the
/// entry point asks for has four ways to be wrong that this split cannot: a command zone with an
/// identifier set, an identifier zone with a command set, and either of them read back later as
/// though the field its type ignores mattered.
#[derive(Debug, Copy, Clone)]
pub enum TouchZoneKind {
    /// "The zone is registered but takes no action when touched."
    ///
    /// It still occupies the frame, still wins its overlaps and still answers whether it is being
    /// held, which is what makes a pressed state for a region that fires nothing possible. X-Plane
    /// gets a null command and a zero identifier, the two values its description of this type
    /// makes irrelevant.
    Nothing,
    /// "The zone fires an XPLMCommandRef when touched (begin on mouse-down, end on mouse-up)."
    ///
    /// The reference itself, as [`CommandRef`](crate::command::CommandRef):
    /// [`Command::id`](crate::command::Command::id) answers one for a command found by name and
    /// [`OwnedCommand::id`](crate::command::OwnedCommand::id) for a command this plugin created, so
    /// either can be a zone's, and a zone can be built in one place and declared in another.
    ///
    /// No borrow and no lifetime, because there is nothing to borrow against: the reference stays
    /// valid when the `Command` that found it is dropped, and when every handler on it is
    /// unregistered - [`CommandRef`](crate::command::CommandRef) says why - so what a zone holds is
    /// a handle the simulator will still recognise when the press lands.
    Command(CommandRef),
    /// "The zone delivers touch events to the callback registered via
    /// XPLMAvionicsSetTouchEventHandler, identified by the zone's identifier field."
    ///
    /// The number is the caller's to invent and X-Plane's to hand back unchanged, so it stays the
    /// `int` it is spelled as: one handler dispatching on it is the shape a panel with more than a
    /// handful of interactive regions is meant to have.
    Identifier(i32),
}

impl TouchZoneKind {
    /// The `xplm_TouchZone_*` value for the spec's `type` field.
    ///
    /// A function rather than a `#[repr(i32)]` discriminant, because that representation is
    /// rejected on an enum with data variants.
    fn as_xplm(self) -> c_int {
        match self {
            Self::Nothing => xplm_sys::xplm_TouchZone_Nothing as c_int,
            Self::Command(_) => xplm_sys::xplm_TouchZone_Command as c_int,
            Self::Identifier(_) => xplm_sys::xplm_TouchZone_Identifier as c_int,
        }
    }

    /// The command to fire, which only the [`Command`](Self::Command) variant can name.
    ///
    /// The other two get a null, which is what X-Plane's description of those types makes the
    /// right answer for them - not a leftover from this crate having nothing to put there.
    fn command_ref(self) -> xplm_sys::XPLMCommandRef {
        match self {
            Self::Command(id) => id.as_ptr(),
            Self::Nothing | Self::Identifier(_) => std::ptr::null_mut(),
        }
    }
}

/// One interactive region, declared once per frame.
///
/// A response and the rectangle that catches it vary together, so they are one value: a call site
/// says what the zone is, rather than passing a rectangle and a response as two arguments that
/// happen to be next to each other.
#[derive(Debug, Copy, Clone)]
pub struct TouchZone {
    /// What a press on this zone does.
    pub kind: TouchZoneKind,
    /// The region, in the coordinates being drawn in: "X-Plane applies the transform stack for
    /// you - do not pre-offset this."
    pub rect: Rect<i32>,
}

impl<'p> GraphicsContext<'p, Unrotated, Drawing> {
    /// Registers `zone` for this frame and answers whether the user is holding it right now.
    ///
    /// Declare it with the same rectangle the thing it covers was drawn with: a zone rides the
    /// transform in force, so the numbers are the drawn ones and not the device's - X-Plane
    /// transforms the rectangle, and pre-offsetting it would apply the transform twice. Declare it
    /// every frame; a zone is per-frame state, and "they are cheap to re-declare". Where zones
    /// overlap, the one registered last wins.
    ///
    /// The answer is the pressed state, and it is worth asking even for a
    /// [`Command`](TouchZoneKind::Command) zone - X-Plane fires the command, and the `true` is for
    /// drawing the button the command belongs to. A zone is one call and nothing is registered
    /// until this returns, so there is nothing to undo: a zone a plugin stops declaring simply
    /// stops existing at the end of the next frame.
    ///
    /// ```rust
    /// # use xplm::command::Command;
    /// # use xplm::geometry::Rect;
    /// # use xplm::panel::{Color, GraphicsContext, TouchZone, TouchZoneKind, Unrotated, Vertex};
    /// # fn frame(g: &mut GraphicsContext<'_, Unrotated>) {
    /// # let button = [Vertex { x: 0.0, y: 0.0 }; 4];
    /// # let autoslide = Command::find("sim/autostart/align_and_power").unwrap();
    /// let zone = TouchZone {
    ///     kind: TouchZoneKind::Command(autoslide.id()),
    ///     rect: Rect::from_left_top_right_bottom(120, 40, 180, 10),
    /// };
    /// let pressed = g.accumulate_touch_zone(zone);
    /// g.polygon(if pressed { Color::BLACK } else { Color::WHITE }, &button);
    /// # }
    /// ```
    ///
    /// A zone declared inside a scale stays in that scale's coordinates, which is the whole point
    /// of the pair:
    ///
    /// ```rust
    /// # use xplm::geometry::Rect;
    /// # use xplm::panel::{GraphicsContext, TouchZone, TouchZoneKind, Unrotated};
    /// # fn frame(g: &mut GraphicsContext<'_, Unrotated>) {
    /// g.transform()
    ///     .scale(2.0, 2.0)
    ///     .expect("finite scale")
    ///     .perform(|scaled| {
    ///         // Declared with the same numbers the button was drawn with, inside the scale:
    ///         // X-Plane transforms it, and hands a handler numbers comparable to these.
    ///         scaled.accumulate_touch_zone(TouchZone {
    ///             kind: TouchZoneKind::Identifier(7),
    ///             rect: Rect::from_left_top_right_bottom(10, 20, 30, 5),
    ///         });
    ///     });
    /// # }
    /// ```
    ///
    /// ```compile_fail
    /// # use xplm::geometry::{Point, Rect};
    /// # use xplm::panel::{GraphicsContext, TouchZone, TouchZoneKind, Unrotated};
    /// # fn frame(g: &mut GraphicsContext<'_, Unrotated>) {
    /// // A rotated scope has no zones: "an axis-aligned rectangle cannot describe a rotated
    /// // graphic, so this is an error", decided by the call and not by the angle.
    /// g.transform()
    ///     .rotate(Point::from_xy(50.0, 50.0), 45.0)
    ///     .expect("finite rotation")
    ///     .perform(|rotated| {
    ///         rotated.accumulate_touch_zone(TouchZone {
    ///             kind: TouchZoneKind::Nothing,
    ///             rect: Rect::from_left_top_right_bottom(0, 100, 100, 0),
    ///         });
    ///     });
    /// # }
    /// ```
    ///
    /// ```compile_fail
    /// # use xplm::geometry::Rect;
    /// # use xplm::panel::{Color, GraphicsContext, TouchZone, TouchZoneKind, Unrotated, Vertex};
    /// # fn frame(g: &mut GraphicsContext<'_, Unrotated>) {
    /// # let quad = [Vertex { x: 0.0, y: 0.0 }; 4];
    /// // Nor while a stencil mask is being painted, where nothing reaches the screen to press.
    /// g.setup_stencil_mask(0b0000_0001, 0b0000_0001, |stencil| {
    ///     stencil.polygon(Color::WHITE, &quad);
    ///     stencil.accumulate_touch_zone(TouchZone {
    ///         kind: TouchZoneKind::Nothing,
    ///         rect: Rect::from_left_top_right_bottom(0, 100, 100, 0),
    ///     });
    /// });
    /// # }
    /// ```
    pub fn accumulate_touch_zone(&mut self, zone: TouchZone) -> bool {
        // The borrow is only so X-Plane can read `structSize` from the address it is given; it
        // writes nothing back, and the value is dead the moment the call returns.
        let mut spec = spec_for(zone);
        unsafe { xplm_sys::XPLMAccumulateTouchZone(&mut spec) != 0 }
    }
}

/// One [`TouchZone`] as the struct X-Plane reads.
///
/// `structSize` "is checked; a size X-Plane does not recognise is an error and is reported", and
/// "the structure may be expanded in future SDKs" - so it is taken from the same type the pointer
/// is aimed at rather than written out, which makes the size and the fields X-Plane fills agree by
/// construction, whatever this crate was built against.
fn spec_for(zone: TouchZone) -> xplm_sys::XPLMTouchZoneSpec_t {
    let (left, top, bottom, right) = zone.rect.into_left_top_bottom_right();
    xplm_sys::XPLMTouchZoneSpec_t {
        structSize: mem::size_of::<xplm_sys::XPLMTouchZoneSpec_t>() as c_int,
        type_: zone.kind.as_xplm(),
        command: zone.kind.command_ref(),
        // The identifier belongs to `Identifier` alone, and X-Plane ignores it for the other two;
        // zero is the answer that cannot be mistaken for one of this plugin's numbers, which a
        // `Default` here would not guarantee.
        identifier: match zone.kind {
            TouchZoneKind::Identifier(id) => id,
            TouchZoneKind::Nothing | TouchZoneKind::Command(_) => 0,
        },
        left,
        top,
        right,
        bottom,
    }
}

/// What the user did to one of this plugin's [`Identifier`](TouchZoneKind::Identifier) zones.
///
/// One value instead of the seven arguments X-Plane's callback spells out, because the arguments
/// describe one gesture and the order is not something a plugin should have to remember. Every
/// field is what X-Plane says it is.
#[derive(Debug, Clone)]
pub struct TouchEvent {
    /// "The identifier from the XPLMTouchZoneSpec_t that was touched", which is how one handler
    /// tells this zone from the nine others on the same device.
    pub identifier: i32,
    /// Down, drag or up: the same three states a window's mouse event reports, which is why no
    /// fourth type is invented here.
    pub action: MouseAction,
    /// "The current mouse position", in the coordinate space the zone was declared in.
    pub x: i32,
    /// "The current mouse position", in the coordinate space the zone was declared in.
    pub y: i32,
    /// "The delta from the initial click point. A translation cannot affect a delta, so only the
    /// scale applies."
    pub dx: i32,
    /// "The delta from the initial click point. A translation cannot affect a delta, so only the
    /// scale applies."
    pub dy: i32,
    /// Which button - the one thing about this callback that a window's mouse event cannot say,
    /// since X-Plane gives a window a separate slot for each.
    pub button: MouseButton,
}

/// Which mouse button a touch event came from.
///
/// Justified by X-Plane's own description of the callback rather than invented: the argument is
/// there, and "0 for left, 1 for right" is all it says about it.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum MouseButton {
    /// The left button - and, on a touchscreen, the only one a gesture can come from.
    Left,
    /// The right button.
    Right,
}

impl MouseButton {
    /// The button X-Plane named, or `None` for a number outside its two.
    fn from_xplm(button: c_int) -> Option<Self> {
        match button {
            0 => Some(Self::Left),
            1 => Some(Self::Right),
            _ => None,
        }
    }
}

/// What a device's touch handler is: a closure that takes the event and answers nothing.
///
/// Blanket-implemented, so `set_touch_handler(|event| ..)` works and the trait exists to name the
/// bound rather than to be implemented by hand.
pub trait TouchHandler: FnMut(TouchEvent) + 'static {}

impl<T: FnMut(TouchEvent) + 'static> TouchHandler for T {}

/// A plugin's boxed touch handler, at the address X-Plane holds.
///
/// Reference counted, and counted for the length of every call: a handler is allowed to clear or
/// replace its own device's handler from inside an event - it can reach the device through a
/// `Weak`, which is safe Rust - and the closure must not be freed while the simulator is running
/// it; a plain `Box` owned by the handle's slot is exactly that failure, because clearing the
/// registration would then free the code the simulator is in the middle of running.
pub(crate) struct TouchRegistration {
    /// The closure, behind a cell so the hook can call it through a shared reference. One
    /// allocation behind the record, so the record stays `Sized` and its address stays a thin
    /// pointer - the only thing a `void*` refcon can carry back in.
    callback: RefCell<Box<dyn FnMut(TouchEvent)>>,
}

impl TouchRegistration {
    /// Wraps `handler` and answers with it and the `refcon` that names it, as one step, so the
    /// pair cannot be taken apart: the address is of the allocation the `Rc` keeps alive, stable
    /// across every clone of it and every move of the handle that owns it.
    pub(crate) fn boxed<H: TouchHandler>(handler: H) -> (Rc<Self>, *mut c_void) {
        let registration = Rc::new(TouchRegistration {
            callback: RefCell::new(Box::new(handler)),
        });
        let refcon = Rc::as_ptr(&registration).cast_mut().cast();
        (registration, refcon)
    }
}

/// X-Plane's touch-event callback for a handler registered through this crate.
///
/// Decoding is here rather than in the module that registers, because this is where
/// [`TouchEvent`]'s promises about the fields are either kept or broken. An unnamed `status` or
/// `button` means no event is delivered: this crate does not pick the nearest variant and hand it
/// to a plugin, which is the same rule [`crate::avionics`] applies to a device id or mouse status
/// it cannot name.
///
/// # Safety
///
/// Called only by X-Plane, on the main thread, with the `refcon` this crate registered - the
/// address of a live [`TouchRegistration`] whose `Rc` is still held by a handle.
pub(crate) unsafe extern "C" fn touch_event_hook(
    identifier: c_int,
    status: xplm_sys::XPLMMouseStatus,
    x: c_int,
    y: c_int,
    dx: c_int,
    dy: c_int,
    button: c_int,
    refcon: *mut c_void,
) {
    let Some(action) = MouseAction::from_xplm(status) else {
        crate::debugln!(
            "[panel] touch event with a mouse status X-Plane does not document \
                         ({status}): not delivered"
        );
        return;
    };
    let Some(button) = MouseButton::from_xplm(button) else {
        crate::debugln!(
            "[panel] touch event from a mouse button X-Plane does not document \
                        ({button}): not delivered"
        );
        return;
    };
    // The count is taken for the length of the call and then let go without disturbing the one
    // the handle holds, which is what makes this safe to enter even when the closure about to run
    // is the kind that clears its own registration: the allocation outlives the call either way.
    let registration =
        unsafe { std::mem::ManuallyDrop::new(Rc::from_raw(refcon as *const TouchRegistration)) };
    let mut callback = registration.callback.borrow_mut();
    (*callback)(TouchEvent {
        identifier,
        action,
        x,
        y,
        dx,
        dy,
        button,
    });
}
