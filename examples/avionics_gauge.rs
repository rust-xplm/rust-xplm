//! A device this plugin creates on demand, draws itself, and offers two ways to look at it: a
//! popup window, and - on 4.4 - its screen drawn on a scenery object.
//!
//! Three things an example is better at showing than reference docs are. The delegate is a plain
//! `struct` with no pointer back to the handle that owns it, so state a command handler and the
//! delegate both need is shared explicitly (`Rc<Cell<f32>>` here). A device with no window is
//! never asked to draw, which is why the command calls `needs_drawing` as well as toggling the
//! popup. And `screen_click` returning `Consume` is what keeps X-Plane from also treating the
//! click as a panel click.
//!
//! The 4.4 half is the object binding, and it is deliberately the last thing that happens: the
//! object has to have been authored to name this device's id, the two files can only agree by
//! hand, and X-Plane's `XPLMSetObjectAvionics` does report a mismatch - so the example logs the
//! error rather than pretending a black screen is a bug to chase. `bind_to`'s docs say what the
//! object has to be marked with.
extern crate xplm;

use std::cell::Cell;
use std::rc::Rc;

use xplm::avionics::{
    Avionics, Created, DeviceGeometry, DeviceInput, EventDisposition, OpenGl, ScreenCreateOptions,
    ScreenDraw,
};
use xplm::command::{CommandHandler, OwnedCommand};
use xplm::geometry::{Point, Size};
use xplm::graphics::{draw_string, draw_translucent_dark_box, FontID};
use xplm::plugin::{Plugin, PluginInfo};
use xplm::window::{Cursor, MouseAction, MouseEvent};
use xplm::{debugln, xplane_plugin};

#[cfg(feature = "xplm440")]
use xplm::avionics::ObjectBinding;
#[cfg(feature = "xplm440")]
use xplm::scenery::Object;

/// The id this device is registered under, and the name an object's `ATTR_cockpit_device` has to
/// carry for the 4.4 binding below to succeed. Two strings in two files, which is exactly the
/// pairing `bind_to` reports for you when they disagree.
const DEVICE_ID: &str = "org.samcrow.xplm.example.gauge";

/// The command whose key binding toggles this device's popup window.
const COMMAND: &str = "org.samcrow.xplm.example.gauge_popup";

/// A `.obj` whose screen is marked `ATTR_cockpit_device` naming `DEVICE_ID`, which is what the
/// binding matches, plus an `ATTR_manip_device` over the same mesh if clicks are wanted. Ship it
/// inside the plugin folder and fix the path; nothing in this repo provides it.
#[cfg(feature = "xplm440")]
const PANEL_OBJECT: &str = "plugins/RustXPLM/avionics_gauge_panel.obj";

/// The device's own canvas size, in the coordinates `screen_draw` draws in.
const SCREEN: (i32, i32) = (200, 150);

/// The delegate, which is everything X-Plane calls to fill the device and to ask about its
/// pointer.
///
/// Note what a delegate never has: a way to reach the handle that owns it, because the handle
/// owns the delegate. That is why the value drawn here is shared by `Rc` rather than stored in
/// `self` - the command handler below bumps it, and so does a click on the screen.
struct Gauge {
    knots: Rc<Cell<f32>>,
}

impl ScreenDraw for Gauge {
    fn screen_draw(&mut self) {
        // X-Plane leaves the previous frame in the canvas, so a device that is not fully
        // redrawn every time has to clear what it does redraw. `graphics`' helpers are X-Plane's
        // own 2-D box and text, and work in an OpenGL device's callback - they are the ones that
        // do *not* work from a panel-graphics callback, which is a different renderer's
        // coordinate system.
        draw_translucent_dark_box(0, 0, SCREEN.0, SCREEN.1);
        let knots = self.knots.get();
        if let Err(e) = draw_string(
            &[1.0, 0.75, 0.2],
            14,
            SCREEN.1 / 2,
            format!("{knots:04.0} KT"),
            None,
            FontID::Basic,
        ) {
            debugln!("[avionics_gauge] readout not drawn: {}", e);
        }
    }
}

impl DeviceInput for Gauge {
    fn screen_mouse(&mut self, event: MouseEvent) -> EventDisposition {
        if matches!(event.action(), MouseAction::Down) {
            let next = self.knots.get() + 10.0;
            self.knots.set(next);
            debugln!(
                "[avionics_gauge] screen click at {:?}, knots now {}",
                event.position(),
                next
            );
            // Consumed, so X-Plane does not also drive whatever the aircraft put behind this
            // device's screen. Propagating is the default and the right answer for the other
            // two actions here, which this example has no use for.
            return EventDisposition::Consume;
        }
        EventDisposition::Propagate
    }

    fn screen_cursor(&mut self, _position: Point<i32>) -> Cursor {
        // One cursor for the whole device, because the whole device is one button. Returning
        // `Default` here would leave X-Plane's answer in place instead of naming this one.
        Cursor::Arrow
    }
}

/// The command's handler: it toggles the popup, and asks X-Plane to repaint the device.
///
/// It holds the device in an `Rc` for two reasons. `needs_drawing` and `set_popup_visible` are
/// handle methods, so a handler that drives the device needs a handle; and the 4.4 binding below
/// needs the device shared anyway.
struct TogglePopup {
    device: Rc<Avionics<Created, OpenGl>>,
    knots: Rc<Cell<f32>>,
    visible: Rc<Cell<bool>>,
}

impl CommandHandler for TogglePopup {
    fn command_begin(&mut self) {
        let visible = !self.visible.get();
        self.visible.set(visible);
        self.device.set_popup_visible(visible);

        self.knots.set(self.knots.get() + 5.0);
        // This device was created with `draw_on_demand`, so a changed value is not a new frame
        // until X-Plane is told. A click in the delegate above changes the same value, and is
        // painted whenever this command - or a dataref callback, or a flight-loop tick - next
        // asks: a delegate cannot ask for itself, because the handle it would call is the one
        // holding the delegate.
        self.device.needs_drawing();
    }
}

struct GaugePlugin {
    /// The device, held for ownership alone - nothing in this example reads it back. `Rc` because
    /// the command handler drives it, and the 4.4 binding below holds a reference of its own; the
    /// device is destroyed when the last of those goes away, which is what `Drop` on a created
    /// handle always does. Underscored like `instance`'s retained object, since nothing reads it.
    _device: Rc<Avionics<Created, OpenGl>>,
    /// Declared after the device so the command handler - and the `Rc` inside it - is released
    /// before the handle's last owner is, though the reference count would have kept the device
    /// alive either way.
    _command: Option<OwnedCommand>,
    /// A binding is a value a plugin stores, not a scope it holds open: it owns its two
    /// references, so this struct needs no lifetime for it.
    #[cfg(feature = "xplm440")]
    _binding: Option<ObjectBinding<OpenGl>>,
}

impl Plugin for GaugePlugin {
    type Error = xplm::avionics::Error;

    fn start() -> Result<Self, Self::Error> {
        let knots = Rc::new(Cell::new(120.0));

        // A device of ours: X-Plane allocates its screen and calls our `screen_draw` to fill it.
        // `draw_on_demand` is what makes `needs_drawing` below mean something; a device created
        // without it is redrawn every frame and does not care.
        let device = Rc::new(Avionics::create_gl(
            &ScreenCreateOptions {
                geometry: DeviceGeometry {
                    screen: Size::from_wh(SCREEN.0, SCREEN.1),
                    bezel: Size::from_wh(SCREEN.0 + 40, SCREEN.1 + 40),
                    screen_offset: Point::from_xy(20, 20),
                },
                draw_on_demand: true,
                device_id: DEVICE_ID.to_string(),
                device_name: "Rust Example Gauge".to_string(),
                ..Default::default()
            },
            Gauge {
                knots: Rc::clone(&knots),
            },
        )?);
        debugln!(
            "[avionics_gauge] created {} as {:?}; popup visible {}",
            device.device_id(),
            device,
            device.popup_visible()
        );

        #[cfg(feature = "xplm440")]
        let binding = {
            // Two things 4.4 adds, and adds only for a device this plugin created. The order is
            // worth noticing: read the mapping back after asking for it, because X-Plane ignores
            // the request - with a line in Log.txt - when no headset is running, and this crate
            // remembers nothing of its own.
            device.set_mapped_to_vr(true);
            debugln!(
                "[avionics_gauge] asked for a VR mapping; X-Plane says {}",
                device.is_mapped_to_vr()
            );

            // And put the same device's screen on a scenery object. A plugin with no panel object
            // to draw on has no binding to make, and `scenery`'s load error is not a device
            // error, so it is logged rather than converted.
            match Object::load(PANEL_OBJECT) {
                Err(e) => {
                    debugln!(
                        "[avionics_gauge] no panel object at {}: {}",
                        PANEL_OBJECT,
                        e
                    );
                    None
                }
                Ok(panel) => match device.bind_to(Rc::new(panel)) {
                    Err(e) => {
                        // Usually `NoMatchingObjectScreen`, which names both sides of the
                        // mismatch: the object's `ATTR_cockpit_device` and this device's id.
                        debugln!("[avionics_gauge] could not bind the device: {}", e);
                        None
                    }
                    Ok(binding) => {
                        debugln!("[avionics_gauge] bound to {}.", binding.object().path());
                        Some(binding)
                    }
                },
            }
        };

        // The command is how X-Plane's key-binding UI reaches a plugin, so there is nothing to
        // poll: the handler runs from a simulator callback, on the main thread, like everything
        // else in this module.
        let command = match OwnedCommand::new(
            COMMAND,
            "Toggle the Rust example gauge",
            TogglePopup {
                device: Rc::clone(&device),
                knots: Rc::clone(&knots),
                visible: Rc::new(Cell::new(device.popup_visible())),
            },
        ) {
            Err(e) => {
                debugln!("[avionics_gauge] command not registered: {}", e);
                None
            }
            Ok(command) => Some(command),
        };

        Ok(GaugePlugin {
            _device: device,
            _command: command,
            #[cfg(feature = "xplm440")]
            _binding: binding,
        })
    }

    fn info(&self) -> PluginInfo {
        PluginInfo {
            name: String::from("Rust XPLM Avionics Gauge Example"),
            signature: String::from("org.samcrow.xplm.examples.avionics_gauge"),
            description: String::from(
                "Creates a cockpit device, draws and clicks on it, and drives its popup from a \
                 command",
            ),
        }
    }
}

xplane_plugin!(GaugePlugin);
