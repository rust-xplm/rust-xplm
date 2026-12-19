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

//! The 4.4 panel-graphics renderer as a choice of screen: the marker, the combinations it
//! pairs with, and the two constructors that install it. Implementation detail of
//! [`crate::avionics`]; everything public here is re-exported from that module, so a plugin
//! author writes `xplm::avionics::PanelGraphics` and never this path.
//!
//! Gated by the module declaration in the parent, which is why nothing in here repeats the
//! `xplm440` condition the parent used to spell out on every item.

use super::*;
use crate::panel::{panel_drawing, GraphicsContext, TouchHandler, TouchRegistration, Unrotated};

/// A screen this plugin draws through the 4.4 panel-graphics toolkit.
///
/// The same decision [`OpenGl`] records - this plugin draws this screen, and here are the
/// callbacks that do it - reported to X-Plane as a different renderer.
///
/// The renderer is not a detail of what a hook may call, so it is not a detail of the
/// delegate either: a panel-graphics screen is drawn through [`PanelDraw`] or
/// [`BuiltinPanelDraw`], which are handed a [`GraphicsContext`] to paint into. Making that
/// choice part of the trait means "this device draws with panel graphics" is a fact about
/// the impl a plugin wrote rather than about an argument that could be either.
///
/// Both provenances that draw a screen use it, exactly as [`OpenGl`] does, and `xplm440`
/// is what makes it exist at all.
///
/// ```compile_fail
/// // A handle that registers nothing chooses no renderer, feature or no feature: a
/// // `for_device` handle only drives a device, so there is no drawing of ours to route.
/// fn _borrowed_with_panel_graphics(
///     device: &xplm::avionics::Avionics<
///         xplm::avionics::SimOwned,
///         xplm::avionics::PanelGraphics,
///     >,
/// ) {}
/// ```
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum PanelGraphics {}

impl private::Sealed for PanelGraphics {}
impl ContentOf<SimCustomized> for PanelGraphics {
    type Delegate = dyn BuiltinPanelDelegate;
}
impl ContentOf<Created> for PanelGraphics {
    type Delegate = dyn PanelDelegate;
}

impl PluginDrawn for PanelGraphics {}

/// The screen and bezel of a device this plugin created and draws through the 4.4
/// panel-graphics toolkit, as registered by [`Avionics::create_panel_graphics`].
///
/// The [`ScreenDraw`] pair, for a device whose renderer is panel graphics: the hook is
/// handed the [`GraphicsContext`] to paint into, which is the only way to reach this crate's
/// [`panel`](crate::panel) commands. As with an OpenGL-content device, X-Plane does **not**
/// clear the screen between calls, so a device that does not fully repaint shows the
/// previous frame underneath its own. A delegate implements exactly one of the two pairs.
pub trait PanelDraw: AvionicsDelegate {
    /// Draws the device's screen into `g`.
    fn panel_draw(&mut self, _g: &mut GraphicsContext<'_, Unrotated>) {}

    /// Draws the bezel: the part of the device's 2-D popup around the screen.
    ///
    /// `ambient_rgb` is X-Plane's suggestion for tinting the bezel to the ambient light of
    /// the virtual cockpit, in the order the SDK passes it. Optional to use, as it is for
    /// [`ScreenDraw::bezel_draw`].
    fn panel_bezel_draw(
        &mut self,
        _g: &mut GraphicsContext<'_, Unrotated>,
        _ambient_rgb: [f32; 3],
    ) {
    }

    /// The screen's brightness as a ratio of its maximum, 0.0 to 1.0.
    ///
    /// The same hook as [`ScreenDraw::brightness`], reached the same way - only for a
    /// device created with [`BrightnessControl::Delegate`]. X-Plane's brightness slot does
    /// not care which renderer the screen has.
    fn brightness(&mut self, input: &BrightnessInput) -> f32 {
        input.rheo
    }
}

/// The delegate of a created panel-graphics device: its painting and its input.
///
/// Blanket-implemented, so implement [`PanelDraw`] and [`DeviceInput`] and this comes with
/// them. Like [`ScreenDrawDelegate`]: a `dyn` type may name only one principal trait.
pub trait PanelDelegate: PanelDraw + DeviceInput {}

impl<T: PanelDraw + DeviceInput> PanelDelegate for T {}

/// [`BuiltinDraw`]'s two passes, for a customization whose renderer is panel graphics, as
/// registered by [`Avionics::customize_panel_graphics`]. Same rule about the state: the
/// device's drawing context is current, the coordinates are its 2-D ones, and the rest is
/// whatever X-Plane left it as.
pub trait BuiltinPanelDraw: AvionicsDelegate {
    /// Called where X-Plane would draw the device, instead of it.
    ///
    /// The answer decides what happens next, exactly as in [`BuiltinDraw::before_draw`]:
    /// [`BeforeDraw::LetXPlaneDraw`] makes this drawing the background,
    /// [`BeforeDraw::Suppress`] leaves it as the whole screen for this frame.
    fn panel_before_draw(
        &mut self,
        _device: DeviceId,
        _g: &mut GraphicsContext<'_, Unrotated>,
    ) -> BeforeDraw {
        BeforeDraw::default()
    }

    /// Called after X-Plane has drawn the device, to draw on top of it.
    fn panel_after_draw(&mut self, _device: DeviceId, _g: &mut GraphicsContext<'_, Unrotated>) {}
}

/// The delegate of a customized panel-graphics device. Blanket-implemented, like
/// [`PanelDelegate`].
pub trait BuiltinPanelDelegate: BuiltinPanelDraw + DeviceInput {}

impl<T: BuiltinPanelDraw + DeviceInput> BuiltinPanelDelegate for T {}

impl Avionics<SimCustomized, PanelGraphics> {
    /// Customizes how one of X-Plane's built-in devices is drawn, through the 4.4
    /// panel-graphics toolkit instead of the OpenGL bridge.
    ///
    /// Everything else is [`Avionics::customize_gl`]'s: the same two passes, the same nine
    /// [`DeviceInput`] slots, the same one-customization-per-plugin rule and the same
    /// release. The delegate is not: a panel-graphics pass is a [`BuiltinPanelDraw`] hook
    /// handed a [`GraphicsContext`], which is why this is a separate constructor.
    ///
    /// ```no_run
    /// use xplm::avionics::{Avionics, BuiltinPanelDraw, CustomizeOptions, DeviceId,
    ///     DeviceInput, PanelGraphics,
    /// };
    /// use xplm::panel::{Unrotated, Color, GraphicsContext, Vertex};
    ///
    /// /// Draws a caution band over the copilot's MCDU, in panel-graphics coordinates.
    /// #[derive(Default)]
    /// struct CautionBand;
    ///
    /// impl BuiltinPanelDraw for CautionBand {
    ///     fn panel_after_draw(
    ///         &mut self,
    ///         _device: DeviceId,
    ///         g: &mut GraphicsContext<'_, Unrotated>,
    ///     ) {
    ///         // On top of X-Plane's own rendering of the device, so a band across the
    ///         // middle of the screen is one quad strip - and `g` is the only way to say so.
    ///         let band = [
    ///             Vertex { x: 0.0, y: 60.0 },
    ///             Vertex { x: 200.0, y: 60.0 },
    ///             Vertex { x: 0.0, y: 80.0 },
    ///             Vertex { x: 200.0, y: 80.0 },
    ///         ];
    ///         g.quadstrip(Color::rgba(1.0, 0.0, 0.0, 0.35), &band);
    ///     }
    /// }
    ///
    /// impl DeviceInput for CautionBand {}
    ///
    /// # fn start() -> Result<(), xplm::avionics::Error> {
    /// let _mcdu: Avionics<_, PanelGraphics> = Avionics::customize_panel_graphics(
    ///     &CustomizeOptions {
    ///         device: DeviceId::Mcdu2,
    ///         draw_before: false,
    ///         draw_after: true,
    ///     },
    ///     CautionBand,
    /// )?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::AlreadyCustomized`] if this plugin already customizes that device, whether
    /// through this constructor or through [`Avionics::customize_gl`]: the one
    /// registration per plugin per device does not care how the renderer was spelled.
    pub fn customize_panel_graphics<D: BuiltinPanelDelegate>(
        options: &CustomizeOptions,
        delegate: D,
    ) -> Result<Self, Error> {
        let mut boxed = Box::new(delegate);
        // As in `customize_gl`, including the reason the pointer is taken before the box is
        // widened: the delegate's allocation is what the callbacks are given.
        let delegate_ptr: *mut D = &mut *boxed;
        let delegate: Box<dyn BuiltinPanelDelegate> = boxed;
        let refcon = delegate_ptr.cast::<c_void>();

        let mut params = panel_customize_params::<D>(options, refcon);
        let handle = unsafe { xplm_sys::XPLMRegisterAvionicsCallbacksEx(&mut params) };
        if handle.is_null() {
            return Err(Error::AlreadyCustomized(options.device));
        }

        Ok(Avionics {
            handle,
            _delegate: delegate,
            identity: options.device,
            created_on: SameThread::capture(),
            js_functions: JsRegistrations::default(),
            touch: RefCell::new(None),
            _content: PhantomData,
        })
    }
}

impl Avionics<Created, PanelGraphics> {
    /// Creates a cockpit device whose screen this plugin draws through the 4.4
    /// panel-graphics toolkit.
    ///
    /// Built from the same [`ScreenCreateOptions`] with the same [`DeviceInput`] callbacks,
    /// [`BrightnessControl`] choice, [`Avionics::needs_drawing`] and destroy on release as
    /// [`Avionics::create_gl`]. What differs is the renderer, and so the drawing hooks: this
    /// takes a [`PanelDelegate`], whose [`PanelDraw::panel_draw`] is handed a
    /// [`GraphicsContext`].
    ///
    /// ```no_run
    /// use xplm::avionics::{
    ///     Avionics, DeviceInput, PanelDraw, PanelGraphics, ScreenCreateOptions,
    /// };
    /// use xplm::geometry::{Point, Size};
    /// use xplm::panel::{Unrotated, Color, GraphicsContext, Vertex};
    ///
    /// /// A standby engine readout drawn through the panel-graphics toolkit.
    /// #[derive(Default)]
    /// struct EICAS;
    ///
    /// impl PanelDraw for EICAS {
    ///     fn panel_draw(&mut self, g: &mut GraphicsContext<'_, Unrotated>) {
    ///         // The device's canvas, in the panel-graphics coordinate system: X to the
    ///         // right, Y up, and no OpenGL anywhere near it.
    ///         let frame = [
    ///             Vertex { x: 1.0, y: 1.0 },
    ///             Vertex { x: 199.0, y: 1.0 },
    ///             Vertex { x: 199.0, y: 149.0 },
    ///             Vertex { x: 1.0, y: 149.0 },
    ///         ];
    ///         g.line_loop(Color::WHITE, None, &frame);
    ///     }
    /// }
    ///
    /// impl DeviceInput for EICAS {}
    ///
    /// # fn start() -> Result<(), xplm::avionics::Error> {
    /// let _readout: Avionics<_, PanelGraphics> = Avionics::create_panel_graphics(
    ///     &ScreenCreateOptions {
    ///         device_id: "com.example.engine_readout".to_string(),
    ///         device_name: "Engine Readout".to_string(),
    ///         ..ScreenCreateOptions::default()
    ///     },
    ///     EICAS,
    /// )?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// The same two as [`Avionics::create_gl`]: [`Error::InvalidDeviceId`] if
    /// `options.device_id` breaks one of X-Plane's rules for it, checked before anything is
    /// created, and [`Error::CreateFailed`] if X-Plane refused the request.
    pub fn create_panel_graphics<D: PanelDelegate>(
        options: &ScreenCreateOptions,
        delegate: D,
    ) -> Result<Self, Error> {
        check_device_id(&options.device_id)?;
        // X-Plane copies both strings during the call, as `create_gl` documents.
        let device_id = CString::new(options.device_id.as_str())?;
        let device_name = CString::new(options.device_name.as_str())?;

        let mut boxed = Box::new(delegate);
        let delegate_ptr: *mut D = &mut *boxed;
        let delegate: Box<dyn PanelDelegate> = boxed;
        let refcon = delegate_ptr.cast::<c_void>();

        let mut params = panel_create_params::<D>(options, &device_id, &device_name, refcon);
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
            js_functions: JsRegistrations::default(),
            touch: RefCell::new(None),
            _content: PhantomData,
        })
    }
}

// ---- Touch handlers --------------------------------------------------

// One impl block for both provenances that can draw a panel-graphics screen. The bound is written
// the other way round from the constructors above - `PanelGraphics` fixed, provenance open - so the
// pair is documented once, and `ContentOf` does the narrowing: it has no `SimOwned` combination for
// panel graphics, and no other content type, so the two handles this applies to are exactly the two
// whose draw hooks are handed a surface a zone can be declared on.
impl<O: Ownership> Avionics<O, PanelGraphics>
where
    PanelGraphics: ContentOf<O>,
{
    /// Routes this device's touch events to `handler`, replacing any handler it had.
    ///
    /// Only zones
    /// declared as [`TouchZoneKind::Identifier`](crate::panel::TouchZoneKind::Identifier)
    /// arrive - a [`Command`](crate::panel::TouchZoneKind::Command) zone is fired by X-Plane
    /// itself and a [`Nothing`](crate::panel::TouchZoneKind::Nothing) zone fires nothing - and only
    /// for the frames that declared them, so a handler whose zones have all stopped being declared
    /// simply stops being called.
    ///
    /// X-Plane marks the registration thread-safe and the callback not: every call to `handler` is
    /// on the main thread, so it is free to call anything a callback may normally call. It should
    /// not need to ask where anything is, because [`TouchEvent`](crate::panel::TouchEvent)'s
    /// coordinates are already those of the frame that declared the zone it fired for.
    ///
    /// This crate owns the closure from the call onwards: it lives in the handle, and is released
    /// when a handler replaces it, when [`Avionics::clear_touch_handler`] takes it back, or when the
    /// device is released - in every case after X-Plane has been told to stop calling it. A handler
    /// is therefore a property of the device, like the delegate is, and not something the plugin has
    /// to keep a handle on.
    ///
    /// A handler that needs to reach the device it lives in holds a [`std::rc::Weak`] to it: an
    /// [`std::rc::Rc`] back would keep the handle alive forever. Reaching for the device from inside
    /// an event is allowed, including replacing or clearing the very handler running - the
    /// registration is reference counted, so a closure is alive for the length of its own call
    /// whatever it asks of the handle.
    ///
    /// ```rust
    /// # use xplm::avionics::{Avionics, Created, PanelGraphics};
    /// # use xplm::panel::TouchEvent;
    /// # fn wire_up(device: &Avionics<Created, PanelGraphics>) {
    /// device.set_touch_handler(|event: TouchEvent| {
    ///     // One handler, every zone on this device, told apart by the number each was declared
    ///     // with - and `x`/`y` already in the space the button was drawn in.
    ///     match event.identifier {
    ///         1 => println!("knob dragged to {} by {}", event.x, event.dx),
    ///         2 => println!("page button {:?}", event.action),
    ///         _ => {}
    ///     }
    /// });
    /// # }
    /// ```
    ///
    /// ```compile_fail
    /// // A device whose screen is drawn with OpenGL has no zones to route, so a handle for one has
    /// // nothing to set: X-Plane's window equivalent needs a panel-graphics window, which this
    /// // crate's `window` module does not make yet.
    /// fn _opengl_device_has_no_touch_handler(
    ///     device: &xplm::avionics::Avionics<xplm::avionics::Created, xplm::avionics::OpenGl>,
    /// ) {
    ///     device.set_touch_handler(|_event| {});
    /// }
    /// ```
    pub fn set_touch_handler<H: TouchHandler>(&self, handler: H) {
        let (registration, refcon) = TouchRegistration::boxed(handler);
        self.register_touch(registration, refcon);
    }

    /// Stops routing this device's touch events anywhere, and releases the handler it had.
    ///
    /// The device keeps working: zones of every kind are still declared and still answer whether
    /// they are held, so a plugin that wants only the pressed state can clear the handler and keep
    /// the zones. Nothing is asked of X-Plane when there is no handler to take back, which is what
    /// makes this safe to call without tracking whether one was set - and what `Drop` relies on for
    /// the many devices that never had one.
    pub fn clear_touch_handler(&self) {
        self.unregister_touch();
    }
}

// ---- Panel-graphics draw callbacks ---------------------------------
//
// The slots that differ from the OpenGL bridge's. Every other slot is an input slot, and
// those are shared: X-Plane's pointer and keyboard callbacks say nothing about the
// renderer.

/// The screen of a device this plugin created, drawn with panel graphics.
///
/// `panel_drawing` is the point of this trampoline: the surface exists for exactly this
/// call and cannot escape the callback.
///
/// # Safety
///
/// Called only by X-Plane, on the main thread, with the `refcon` this module registered.
unsafe extern "C" fn panel_screen_draw_hook<D: PanelDraw>(refcon: *mut c_void) {
    let Some(delegate) = (unsafe { delegate_mut::<D>("panel_draw", refcon) }) else {
        return;
    };
    panel_drawing(|g| delegate.panel_draw(g));
}

/// The bezel of a panel-graphics device, with X-Plane's suggested ambient tint.
///
/// # Safety
///
/// Called only by X-Plane, on the main thread, with the arguments and `refcon` this module
/// registered.
unsafe extern "C" fn panel_bezel_draw_hook<D: PanelDraw>(
    ambient_r: f32,
    ambient_g: f32,
    ambient_b: f32,
    refcon: *mut c_void,
) {
    let Some(delegate) = (unsafe { delegate_mut::<D>("panel_bezel_draw", refcon) }) else {
        return;
    };
    panel_drawing(|g| delegate.panel_bezel_draw(g, [ambient_r, ambient_g, ambient_b]));
}

/// The brightness of a panel-graphics device, as a ratio of the screen's maximum.
///
/// The same decoding as the OpenGL trampoline, including answering with the rheostat when
/// there is no delegate - the one answer that cannot leave a screen dark.
///
/// # Safety
///
/// Called only by X-Plane, on the main thread, with the arguments and `refcon` this module
/// registered.
unsafe extern "C" fn panel_brightness_hook<D: PanelDraw>(
    rheo: f32,
    ambient: f32,
    bus_volts_ratio: f32,
    refcon: *mut c_void,
) -> f32 {
    let Some(delegate) = (unsafe { delegate_mut::<D>("brightness", refcon) }) else {
        return rheo;
    };
    delegate.brightness(&BrightnessInput {
        rheo,
        ambient,
        bus_volts_ratio,
    })
}

/// The before/after draw callback of a customized built-in device whose renderer is panel
/// graphics. One function for both slots, since X-Plane says which pass it is calling for.
///
/// # Safety
///
/// Called only by X-Plane, on the main thread, with the device id and `refcon` this module
/// registered.
unsafe extern "C" fn panel_builtin_draw_hook<D: BuiltinPanelDraw>(
    device: xplm_sys::XPLMDeviceID,
    is_before: c_int,
    refcon: *mut c_void,
) -> c_int {
    let Some(device) = DeviceId::from_xplm(device) else {
        // A device we could not have registered for: no `DeviceId` to hand on, and no
        // delegate of ours this could mean anything to. Let X-Plane draw.
        crate::debugln!("[avionics] draw callback for unrecognized device id {device}");
        return BeforeDraw::LetXPlaneDraw.as_xplm();
    };
    let Some(delegate) = (unsafe { delegate_mut::<D>("draw", refcon) }) else {
        return BeforeDraw::LetXPlaneDraw.as_xplm();
    };

    if is_before != 0 {
        panel_drawing(|g| delegate.panel_before_draw(device, g).as_xplm())
    } else {
        panel_drawing(|g| delegate.panel_after_draw(device, g));
        // X-Plane ignores the value in this pass; report the harmless one anyway.
        BeforeDraw::LetXPlaneDraw.as_xplm()
    }
}

/// Fills the SDK's creation struct for one panel-graphics device.
///
/// [`create_params`] with the three draw slots and `contentType` the renderer decides
/// swapped: a panel-graphics device cannot be registered with an OpenGL draw callback, so
/// the two cannot share one filling of the struct.
pub(super) fn panel_create_params<D: PanelDelegate>(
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
        // The panel-graphics trio. Both draw slots are always filled: a null would leave
        // that part of the popup undrawn.
        drawCallback: Some(panel_screen_draw_hook::<D>),
        bezelDrawCallback: Some(panel_bezel_draw_hook::<D>),
        bezelClickCallback: Some(bezel_mouse_hook::<D>),
        bezelRightClickCallback: Some(bezel_right_mouse_hook::<D>),
        bezelScrollCallback: Some(bezel_scroll_hook::<D>),
        bezelCursorCallback: Some(bezel_cursor_hook::<D>),
        screenTouchCallback: Some(screen_mouse_hook::<D>),
        screenRightTouchCallback: Some(screen_right_mouse_hook::<D>),
        screenScrollCallback: Some(screen_scroll_hook::<D>),
        screenCursorCallback: Some(screen_cursor_hook::<D>),
        keyboardCallback: Some(keyboard_hook::<D>),
        brightnessCallback: match options.brightness {
            BrightnessControl::Simulator => None,
            BrightnessControl::Delegate => Some(panel_brightness_hook::<D>),
        },
        deviceID: device_id.as_ptr(),
        deviceName: device_name.as_ptr(),
        refcon,
        contentType: xplm_sys::xplm_WindowContentTypePanelGraphics as _,
        windowWithChrome: c_int::from(options.window_with_chrome),
        // Browser slots: X-Plane ignores these for a screen this plugin draws.
        browserLoadFinishedFunc: None,
        browserLoadErrorFunc: None,
    }
}

/// Fills the SDK's registration struct for one panel-graphics customization.
///
/// [`customize_params`] with the draw slot and `contentType` swapped.
pub(super) fn panel_customize_params<D: BuiltinPanelDelegate>(
    options: &CustomizeOptions,
    refcon: *mut c_void,
) -> xplm_sys::XPLMCustomizeAvionics_t {
    let draw_hook: BuiltinDrawHook = panel_builtin_draw_hook::<D>;
    xplm_sys::XPLMCustomizeAvionics_t {
        structSize: mem::size_of::<xplm_sys::XPLMCustomizeAvionics_t>() as c_int,
        deviceId: options.device.as_xplm(),
        drawCallbackBefore: options.draw_before.then_some(draw_hook),
        drawCallbackAfter: options.draw_after.then_some(draw_hook),
        // The same nine input slots the OpenGL customization fills, for the same reason.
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
        contentType: xplm_sys::xplm_WindowContentTypePanelGraphics as _,
    }
}
