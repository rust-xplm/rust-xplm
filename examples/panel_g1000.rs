//! A device this plugin creates and draws with the 4.4 panel-graphics toolkit: no OpenGL
//! anywhere, and no drawing surface outside the callback that paints it.
//!
//! Three shapes: every command goes through the `GraphicsContext` the hook was handed; a
//! state change is a scope rather than a pair of calls, so an early `return` cannot leave a
//! clip set for the rest of the panel; and a rotation costs the commands that need an
//! axis-aligned rectangle, which is why the clipped instrument is drawn *before* the needle
//! turns.
extern crate xplm;

use std::cell::Cell;
use std::rc::Rc;

use xplm::avionics::{
    Avionics, Created, DeviceGeometry, DeviceInput, PanelDraw, PanelGraphics, ScreenCreateOptions,
};
use xplm::command::{CommandHandler, OwnedCommand};
use xplm::geometry::{Point, Rect, Size};
use xplm::panel::{Color, GraphicsContext, LineCap, Unrotated, Vertex, VertexColor};
use xplm::plugin::{Plugin, PluginInfo};
use xplm::{debugln, xplane_plugin};

/// The id this device is registered under.
const DEVICE_ID: &str = "org.samcrow.xplm.example.panel_g1000";

/// The command whose key binding bumps the attitude and asks for a repaint.
const COMMAND: &str = "org.samcrow.xplm.example.panel_g1000_nudge";

/// The device's canvas, in the panel coordinates every drawing call below is written in:
/// X to the right, Y up, origin at the bottom-left of the screen.
fn screen() -> Size<i32> {
    Size::from_wh(240, 240)
}

/// The instrument's own box, which is both what the needle is drawn about and what the
/// clip is set to.
fn case() -> Rect<i32> {
    Rect::from_left_top_right_bottom(20, 220, 220, 20)
}

/// The device's state. A delegate has no way back to the handle that owns it, so what a
/// command handler and a draw hook both need is shared explicitly.
struct Attitude {
    degrees: Rc<Cell<f32>>,
}

impl PanelDraw for Attitude {
    fn panel_draw(&mut self, g: &mut GraphicsContext<'_, Unrotated>) {
        let pitch = self.degrees.get();

        // The case: one convex hull, then its outline.
        let frame = [
            Vertex { x: 20.0, y: 20.0 },
            Vertex { x: 220.0, y: 20.0 },
            Vertex { x: 220.0, y: 220.0 },
            Vertex { x: 20.0, y: 220.0 },
        ];
        g.polygon(Color::rgba(0.05, 0.05, 0.07, 1.0), &frame);
        g.line_loop(Color::rgba(0.5, 0.55, 0.6, 1.0), Some(2.0), &frame);

        // Clipped instrument: everything the closure draws is cut to the case, and the clip
        // is gone when the scope ends.
        g.transform().scissor_intersect(case()).perform(|clipped| {
            // Half sky, half ground: two quads, and the horizon between them.
            let sky = [
                Vertex { x: 20.0, y: 120.0 },
                Vertex { x: 220.0, y: 120.0 },
                Vertex { x: 220.0, y: 220.0 },
                Vertex { x: 20.0, y: 220.0 },
            ];
            let ground = [
                Vertex { x: 20.0, y: 20.0 },
                Vertex { x: 220.0, y: 20.0 },
                Vertex { x: 220.0, y: 120.0 },
                Vertex { x: 20.0, y: 120.0 },
            ];
            clipped.polygon(Color::rgba(0.2, 0.45, 0.8, 1.0), &sky);
            clipped.polygon(Color::rgba(0.35, 0.25, 0.12, 1.0), &ground);
            clipped.lines(
                Color::WHITE,
                Some(1.0),
                &[Vertex { x: 20.0, y: 120.0 }, Vertex { x: 220.0, y: 120.0 }],
            );
        });

        // The needle, rotated about the instrument's centre. Inside this scope the clip
        // verbs are gone from the type, which is why the clipped drawing came first.
        let centre = Point::from_xy(120.0, 120.0);
        if let Ok(scope) = g.transform().rotate(centre, pitch) {
            scope.perform(|rotated| {
                // Round caps: a butt cap on a stubby needle reads as a broken instrument.
                rotated.set_line_cap(LineCap::Round);
                let needle = [
                    Vertex { x: 60.0, y: 120.0 },
                    Vertex { x: 120.0, y: 120.0 },
                    Vertex { x: 120.0, y: 120.0 },
                    Vertex { x: 180.0, y: 120.0 },
                ];
                rotated.lines(Color::rgba(1.0, 0.75, 0.0, 1.0), Some(4.0), &needle);
                rotated.line_loop(
                    Color::rgba(1.0, 0.75, 0.0, 1.0),
                    Some(2.0),
                    &[
                        Vertex { x: 112.0, y: 112.0 },
                        Vertex { x: 128.0, y: 112.0 },
                        Vertex { x: 128.0, y: 128.0 },
                        Vertex { x: 112.0, y: 128.0 },
                    ],
                );
            });
        }

        // The per-vertex-color form: a gradient scale down one edge.
        let scale = [
            VertexColor {
                x: 6.0,
                y: 24.0,
                color: Color::rgba(0.0, 0.8, 0.0, 1.0),
            },
            VertexColor {
                x: 6.0,
                y: 216.0,
                color: Color::rgba(0.8, 0.0, 0.0, 1.0),
            },
        ];
        g.lines_gradient(Some(3.0), &scale);

        // Text would be next, and it belongs to the fonts half of this module.
    }
}

impl DeviceInput for Attitude {}

/// The command's handler: moves the needle and asks for a repaint.
struct Nudge {
    device: Rc<Avionics<Created, PanelGraphics>>,
    degrees: Rc<Cell<f32>>,
}

impl CommandHandler for Nudge {
    fn command_begin(&mut self) {
        let next = (self.degrees.get() + 15.0) % 360.0;
        self.degrees.set(next);
        // A `draw_on_demand` device is not a new frame until X-Plane is told, and a
        // delegate cannot do the telling: the handle it would call holds the delegate.
        self.device.needs_drawing();
    }
}

struct PanelPlugin {
    /// Held for ownership: dropping it destroys the device.
    _device: Rc<Avionics<Created, PanelGraphics>>,
    _command: Option<OwnedCommand>,
}

impl Plugin for PanelPlugin {
    type Error = xplm::avionics::Error;

    fn start() -> Result<Self, Self::Error> {
        let degrees = Rc::new(Cell::new(0.0));

        let device = Rc::new(Avionics::create_panel_graphics(
            &ScreenCreateOptions {
                geometry: DeviceGeometry {
                    screen: screen(),
                    bezel: Size::from_wh(280, 280),
                    screen_offset: Point::from_xy(20, 20),
                },
                draw_on_demand: true,
                device_id: DEVICE_ID.to_string(),
                device_name: "Rust Panel Graphics Example".to_string(),
                ..Default::default()
            },
            Attitude {
                degrees: Rc::clone(&degrees),
            },
        )?);
        debugln!(
            "[panel_g1000] created {} as {:?}; popup visible {}",
            device.device_id(),
            device,
            device.popup_visible()
        );

        let command = match OwnedCommand::new(
            COMMAND,
            "Nudge the Rust panel-graphics example",
            Nudge {
                device: Rc::clone(&device),
                degrees,
            },
        ) {
            Err(e) => {
                debugln!("[panel_g1000] command not registered: {}", e);
                None
            }
            Ok(command) => Some(command),
        };

        Ok(PanelPlugin {
            _device: device,
            _command: command,
        })
    }

    fn info(&self) -> PluginInfo {
        PluginInfo {
            name: String::from("Rust XPLM Panel Graphics Example"),
            signature: String::from("org.samcrow.xplm.examples.panel_g1000"),
            description: String::from(
                "Draws a cockpit device with the 4.4 panel-graphics toolkit - clipped, \
                 rotated, and gradient-filled - without touching OpenGL",
            ),
        }
    }
}

xplane_plugin!(PanelPlugin);
