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

/// A screen this plugin draws through the 4.4 panel-graphics toolkit.
///
/// The same decision [`OpenGl`] records - this plugin draws this screen, and here are the
/// callbacks that do it - reported to X-Plane as a different renderer. What that changes
/// is how the device is composited into the panel and how panel-side input reaches it;
/// what it does not change is the delegate. The drawing happens inside
/// [`ScreenDraw::screen_draw`], or inside the two passes of [`BuiltinDraw`] on a built-in
/// device, and which of this crate's modules those calls go through is a plugin's own
/// business rather than something the type can enforce.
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
    type Delegate = dyn BuiltinDelegate;
}
impl ContentOf<Created> for PanelGraphics {
    type Delegate = dyn ScreenDrawDelegate;
}

impl PluginDrawn for PanelGraphics {}

impl Avionics<SimCustomized, PanelGraphics> {
    /// Customizes how one of X-Plane's built-in devices is drawn, through the 4.4
    /// panel-graphics toolkit instead of the OpenGL bridge.
    ///
    /// Everything else is [`Avionics::customize_gl`]'s: the same two [`BuiltinDraw`]
    /// passes, the same nine [`DeviceInput`] slots, the same [`BuiltinDelegate`], the same
    /// one-customization-per-plugin rule and the same release. The difference is the one
    /// int in the registration struct, and it changes X-Plane's side of the arrangement -
    /// how the device is composited into the panel, and how panel-side input reaches the
    /// hooks. Which drawing calls a hook makes is the plugin's own choice of module, as it
    /// always is.
    ///
    /// ```no_run
    /// use xplm::avionics::{
    ///     Avionics, BuiltinDraw, CustomizeOptions, DeviceId, DeviceInput, PanelGraphics,
    /// };
    ///
    /// /// Draws a caution band over the copilot's MCDU, in panel-graphics coordinates.
    /// #[derive(Default)]
    /// struct CautionBand;
    ///
    /// impl BuiltinDraw for CautionBand {
    ///     fn after_draw(&mut self, _device: DeviceId) {
    ///         // On top of X-Plane's own rendering of the device.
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
    pub fn customize_panel_graphics<D: BuiltinDelegate>(
        options: &CustomizeOptions,
        delegate: D,
    ) -> Result<Self, Error> {
        let mut boxed = Box::new(delegate);
        // As in `customize_gl`, including the reason the pointer is taken before the box is
        // widened: the delegate's allocation is what the callbacks are given.
        let delegate_ptr: *mut D = &mut *boxed;
        let delegate: Box<dyn BuiltinDelegate> = boxed;
        let refcon = delegate_ptr.cast::<c_void>();

        let mut params = customize_params::<D>(options, refcon);
        // The one field that separates the two constructors, which is why the builder is
        // shared and this is written here rather than passed in as an argument the rungs
        // below 4.4 would have to invent a value for.
        params.contentType = xplm_sys::xplm_WindowContentTypePanelGraphics as _;
        let handle = unsafe { xplm_sys::XPLMRegisterAvionicsCallbacksEx(&mut params) };
        if handle.is_null() {
            return Err(Error::AlreadyCustomized(options.device));
        }

        Ok(Avionics {
            handle,
            _delegate: delegate,
            identity: options.device,
            created_on: SameThread::capture(),
            js_functions: Vec::new(),
            _content: PhantomData,
        })
    }
}

impl Avionics<Created, PanelGraphics> {
    /// Creates a cockpit device whose screen this plugin draws through the 4.4
    /// panel-graphics toolkit.
    ///
    /// The device is built from the same [`ScreenCreateOptions`] and gets the same
    /// callbacks as [`Avionics::create_gl`]: [`ScreenDraw`] for the screen and bezel,
    /// [`DeviceInput`] for its pointer and keyboard, the same [`BrightnessControl`] choice,
    /// [`Avionics::needs_drawing`] because a panel-graphics screen is just as much this
    /// plugin's to repaint, and the same destroy on release. Only the renderer differs, so
    /// moving a device from the OpenGL bridge to panel graphics means a different
    /// constructor call and different drawing calls inside
    /// [`ScreenDraw::screen_draw`] - the id, the geometry and every handle method stay as
    /// they were.
    ///
    /// ```no_run
    /// use xplm::avionics::{
    ///     Avionics, DeviceInput, PanelGraphics, ScreenCreateOptions, ScreenDraw,
    /// };
    /// use xplm::geometry::{Point, Size};
    ///
    /// /// A standby engine readout drawn through the panel-graphics toolkit.
    /// #[derive(Default)]
    /// struct EICAS;
    ///
    /// impl ScreenDraw for EICAS {
    ///     fn screen_draw(&mut self) {
    ///         // The device's canvas, in the panel-graphics coordinate system.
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
    pub fn create_panel_graphics<D: ScreenDrawDelegate>(
        options: &ScreenCreateOptions,
        delegate: D,
    ) -> Result<Self, Error> {
        check_device_id(&options.device_id)?;
        // X-Plane copies both strings during the call, as `create_gl` documents.
        let device_id = CString::new(options.device_id.as_str())?;
        let device_name = CString::new(options.device_name.as_str())?;

        let mut boxed = Box::new(delegate);
        let delegate_ptr: *mut D = &mut *boxed;
        let delegate: Box<dyn ScreenDrawDelegate> = boxed;
        let refcon = delegate_ptr.cast::<c_void>();

        let mut params = create_params::<D>(options, &device_id, &device_name, refcon);
        // Panel graphics rather than the OpenGL bridge; every other field of the struct is
        // the same, which is what sharing `ScreenCreateOptions` is for.
        params.contentType = xplm_sys::xplm_WindowContentTypePanelGraphics as _;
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
            js_functions: Vec::new(),
            _content: PhantomData,
        })
    }
}
