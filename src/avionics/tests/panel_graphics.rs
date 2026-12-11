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

//! Tests for the 4.4 panel-graphics renderer: that it is the same registration as the OpenGL
//! bridge with one field different. `avionics::panel_graphics`'s counterpart in `tests.rs`,
//! gated by the same feature.

use super::*;
use crate::panel::{GraphicsContext, Unrotated};

/// The panel-graphics answer of [`Recorder`]: the same two passes and the same scripted
/// `BeforeDraw`, plus what the handed-in surface reported on every event. `line_cap` is a
/// question only a panel-graphics hook can ask, so recording it proves the hook had one.
#[derive(Default)]
struct PanelRecorder {
    name: &'static str,
    answer: BeforeDraw,
}

impl BuiltinPanelDraw for PanelRecorder {
    fn panel_before_draw(
        &mut self,
        device: DeviceId,
        g: &mut GraphicsContext<'_, Unrotated>,
    ) -> BeforeDraw {
        record(&DRAW_EVENTS).push(format!(
            "{}:before:{device:?}:{:?}",
            self.name,
            g.line_cap()
        ));
        self.answer
    }

    fn panel_after_draw(&mut self, device: DeviceId, g: &mut GraphicsContext<'_, Unrotated>) {
        record(&DRAW_EVENTS).push(format!("{}:after:{device:?}:{:?}", self.name, g.line_cap()));
    }
}

impl DeviceInput for PanelRecorder {}

/// The panel-graphics answer of [`Listener`].
#[derive(Default)]
struct PanelListener {
    name: &'static str,
}

impl PanelDraw for PanelListener {
    fn panel_draw(&mut self, g: &mut GraphicsContext<'_, Unrotated>) {
        record(&DRAW_EVENTS).push(format!("{}:panel_screen:{:?}", self.name, g.line_cap()));
    }

    fn panel_bezel_draw(&mut self, g: &mut GraphicsContext<'_, Unrotated>, ambient: [f32; 3]) {
        record(&DRAW_EVENTS).push(format!(
            "{}:panel_bezel:{}/{}/{}:{:?}",
            self.name,
            ambient[0],
            ambient[1],
            ambient[2],
            g.line_cap()
        ));
    }

    fn brightness(&mut self, input: &BrightnessInput) -> f32 {
        record(&DRAW_EVENTS).push(format!(
            "{}:brightness:{}/{}/{}",
            self.name, input.rheo, input.ambient, input.bus_volts_ratio
        ));
        0.75
    }
}

// The shared input hook set: a content marker must not change what the pointer reaches.
impl DeviceInput for PanelListener {
    fn screen_mouse(&mut self, event: MouseEvent) -> EventDisposition {
        record(&INPUT_EVENTS).push(format!(
            "{}:screen_mouse:{:?}@{}",
            self.name,
            event.action(),
            at(event.position())
        ));
        EventDisposition::Propagate
    }
}

/// A panel-graphics delegate that overrides nothing, so the trait defaults are what a test
/// sees.
#[derive(Default)]
struct BlankPanelCanvas;

impl PanelDraw for BlankPanelCanvas {}

impl DeviceInput for BlankPanelCanvas {}

/// Customizes `device` through the panel-graphics constructor, with the stubs scripted
/// to accept the registration.
fn panel_customized(
    device: DeviceId,
    name: &'static str,
) -> Avionics<SimCustomized, PanelGraphics> {
    *record(&SCRIPT_HANDLE) = Some(fake_handle() as usize);
    Avionics::customize_panel_graphics(
        &CustomizeOptions {
            device,
            draw_before: true,
            draw_after: true,
        },
        PanelRecorder {
            name,
            answer: BeforeDraw::default(),
        },
    )
    .expect("stubbed panel-graphics registration should be accepted")
}

/// Creates a panel-graphics device with `options`, with the stubs scripted to accept
/// it. Visible to the sibling touch module, which needs a device to own a handler and has no
/// opinion about how it was drawn.
pub(super) fn panel_created(
    options: ScreenCreateOptions,
    name: &'static str,
) -> Avionics<Created, PanelGraphics> {
    *record(&SCRIPT_HANDLE) = Some(fake_handle() as usize);
    Avionics::create_panel_graphics(&options, PanelListener { name })
        .expect("stubbed panel-graphics creation should be accepted")
}

/// The pair this unit keeps promising: the two non-browser contents differ in the
/// `contentType` int and nothing else, so every other field of the same registration
/// must come out identical.
#[test]
fn a_panel_graphics_customization_differs_only_in_the_renderer() {
    let _guard = serialized();
    reset();

    let gl = customize_with(
        DeviceId::Cdu815_1,
        Recorder {
            name: "probe",
            answer: BeforeDraw::default(),
        },
        true,
        true,
    );
    let opengl = captured_customize();
    drop(gl);

    let panel = panel_customized(DeviceId::Cdu815_1, "probe");
    let graphics = captured_customize();

    assert_eq!(
        graphics.content_type,
        xplm_sys::xplm_WindowContentTypePanelGraphics as xplm_sys::XPLMWindowContentType,
        "customize_panel_graphics is the panel-graphics customizer"
    );
    assert_ne!(
        opengl.content_type, graphics.content_type,
        "the two constructors must not be the same call under another name"
    );
    assert_eq!(
        graphics.struct_size, opengl.struct_size,
        "the same struct is sent either way"
    );
    assert_eq!(
        graphics.device_id, opengl.device_id,
        "and it names the same device"
    );
    assert_eq!(
        (graphics.before.is_some(), graphics.after.is_some()),
        (opengl.before.is_some(), opengl.after.is_some()),
        "both passes are requested the same way"
    );
    assert_eq!(
        graphics.filled_input_slots(),
        opengl.filled_input_slots(),
        "the same nine input slots, because the same delegate answers them"
    );
    assert_ne!(
        graphics.refcon, 0,
        "a callback that cannot find its delegate is worse than no callback"
    );
    let debug = format!("{panel:?}");
    assert!(
        debug.contains("SimCustomized") && debug.contains("PanelGraphics"),
        "Debug must say whose device this is and how its screen is drawn, got {debug}"
    );

    // Releasing it unregisters, exactly as the OpenGL customization does: the content
    // marker says how the screen is drawn, the ownership marker says what the drop owes.
    let address = unsafe { panel.handle() } as usize;
    reset();
    drop(panel);
    assert_eq!(calls(), vec!["XPLMUnregisterAvionicsCallbacks"]);
    assert_eq!(last_handle(), Some(address));
}

/// A panel-graphics device is created from the same options and gets the same callbacks
/// as an OpenGL one, so this checks the fields that would silently be wrong if
/// `create_panel_graphics` grew its own idea of a device.
#[test]
fn a_panel_graphics_device_is_created_from_the_shared_options() {
    let _guard = serialized();
    reset();

    let device = panel_created(
        ScreenCreateOptions {
            draw_on_demand: true,
            brightness: BrightnessControl::Delegate,
            window_with_chrome: true,
            ..create_options("com.example.eicas")
        },
        "probe",
    );
    let call = captured_create();

    assert_eq!(
        call.content_type,
        xplm_sys::xplm_WindowContentTypePanelGraphics as xplm_sys::XPLMWindowContentType,
        "the renderer is the only thing that distinguishes this from create_gl"
    );
    assert_eq!(
        call.struct_size,
        mem::size_of::<xplm_sys::XPLMCreateAvionics_t>() as c_int,
        "X-Plane reads the struct size to decide which fields exist"
    );
    assert_eq!(call.screen, (200, 150), "the screen size comes through");
    assert_eq!(call.bezel, (240, 190), "so does the bezel's");
    assert_eq!(call.screen_offset, (20, 20), "and the screen's place in it");
    assert_eq!(
        call.draw_on_demand, 1,
        "the on-demand flag is shared with the OpenGL constructor"
    );
    assert_eq!(
        call.window_with_chrome, 1,
        "and so is 4.4's chrome flag, which is where both constructors read it"
    );
    assert_eq!(call.device_id, "com.example.eicas");
    assert_eq!(call.device_name, "com.example.eicas panel unit");
    assert!(
        call.screen_draw.is_some() && call.bezel_draw.is_some(),
        "a panel-graphics screen is still this plugin's to draw, so neither slot is null"
    );
    assert!(
        call.brightness.is_some(),
        "the brightness choice is not the renderer's business either"
    );
    assert_eq!(
        call.filled_input_slots(),
        9,
        "the same nine input slots as every other non-browser content"
    );

    // The delegate is reached through the same trampolines, which is the whole point of
    // sharing them: the content marker picks the renderer, not the callback plumbing.
    let refcon = call.refcon as *mut c_void;
    let screen = call
        .screen_draw
        .expect("the screen is drawn by the delegate");
    unsafe { screen(refcon) };
    assert_eq!(
        *record(&DRAW_EVENTS),
        vec!["probe:panel_screen:Butt".to_string()],
        "the panel hook must reach the delegate this constructor named, with a surface in \
         hand: `Butt` is a question only a `GraphicsContext` can answer"
    );

    record(&DRAW_EVENTS).clear();
    let touch = call
        .screen_touch
        .expect("a panel-graphics device answers input too");
    assert_eq!(
        unsafe { touch(3, 4, xplm_sys::xplm_MouseDrag as _, refcon) },
        0,
        "the input defaults propagate here as they do on an OpenGL device"
    );
    assert_eq!(
        *record(&INPUT_EVENTS),
        vec!["probe:screen_mouse:Drag@(3,4)".to_string()],
        "and they reach this device's own delegate"
    );
    drop(device);
}

/// The one method whose availability is decided by content rather than by ownership:
/// `PluginDrawn for PanelGraphics` is what makes a redraw request mean something here.
#[test]
fn a_panel_graphics_screen_can_be_asked_to_repaint() {
    let _guard = serialized();
    let device = panel_created(create_options("com.example.ondemand"), "probe");
    let address = unsafe { device.handle() } as usize;
    reset();

    device.needs_drawing();

    assert_eq!(calls(), vec!["XPLMAvionicsNeedsDrawing"]);
    assert_eq!(
        last_handle(),
        Some(address),
        "the refresh request must be for this device"
    );
    assert_eq!(device.device_id(), "com.example.ondemand");
    assert_eq!(device.device_name(), "com.example.ondemand panel unit");
    let debug = format!("{device:?}");
    assert!(
        debug.contains("Created") && debug.contains("PanelGraphics"),
        "Debug must name the content, not assume every created device is OpenGL, got {debug}"
    );
    drop(device);
}

/// A panel-graphics device is a created device, so releasing it destroys it - and only
/// it. Two contents, two handles, two teardowns that must not cross.
#[test]
fn dropping_a_panel_graphics_handle_destroys_only_that_device() {
    let _guard = serialized();
    let panel = panel_created(create_options("com.example.panel"), "panel");
    let gl = created(create_options("com.example.opengl"), BlankCanvas);
    let panel_address = unsafe { panel.handle() } as usize;
    let gl_address = unsafe { gl.handle() } as usize;
    reset();

    drop(gl);
    assert_eq!(
        calls(),
        vec!["XPLMDestroyAvionics"],
        "releasing the OpenGL handle must destroy the OpenGL device"
    );
    assert_eq!(
        last_handle(),
        Some(gl_address),
        "and must not guess which device this plugin made"
    );

    reset();
    drop(panel);
    assert_eq!(calls(), vec!["XPLMDestroyAvionics"]);
    assert_eq!(last_handle(), Some(panel_address));
}

/// The id rules belong to creation, not to one content's constructor: a bad id must be
/// refused here too, and before X-Plane sees anything.
#[test]
fn a_panel_graphics_device_id_is_checked_like_any_other() {
    let _guard = serialized();
    reset();

    let refused =
        Avionics::create_panel_graphics(&create_options("com.example my.gauge"), BlankPanelCanvas);
    // The reason string is shared with what `check_device_id` promises.
    const WHITESPACE: &str = "must not contain whitespace";
    let refused = refused.expect_err("a whitespace id must be refused");
    assert!(
        matches!(&refused, Error::InvalidDeviceId(text) if *text == WHITESPACE),
        "a panel-graphics constructor must apply the same id rules, got {refused:?}"
    );
    assert!(
        calls().is_empty(),
        "a refused id must never reach X-Plane, got {:?}",
        calls()
    );

    *record(&SCRIPT_HANDLE) = None; // the null refusal
    let refused =
        Avionics::create_panel_graphics(&create_options("com.example.refused"), BlankPanelCanvas);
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
