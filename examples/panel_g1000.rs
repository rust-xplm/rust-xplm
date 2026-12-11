//! A device this plugin creates and draws with the 4.4 panel-graphics toolkit: no OpenGL
//! anywhere, and no drawing surface outside the callback that paints it.
//!
//! Four shapes to take away. Every command goes through the `GraphicsContext` the hook was
//! handed; a state change is a scope rather than a pair of calls, so an early `return`
//! cannot leave a clip set for the rest of the panel; a rotation costs the commands that
//! need an axis-aligned rectangle, which is why the clipped instrument is drawn *before*
//! the needle turns; and the font is built and measured at start-up, so the draw callback
//! only paints.
extern crate xplm;

use std::cell::Cell;
use std::rc::Rc;

use xplm::avionics::{
    Avionics, Created, DeviceGeometry, DeviceInput, PanelDraw, PanelGraphics, ScreenCreateOptions,
};
use xplm::command::{CommandHandler, OwnedCommand};
use xplm::geometry::{Point, Rect, Size};
use xplm::panel::{
    CharSet, Color, Error, Font, GraphicsContext, Justification, LineCap, TextDrawParams,
    Unrotated, Vertex, VertexColor,
};
use xplm::plugin::{Plugin, PluginInfo};
use xplm::{debugln, xplane_plugin};

/// The id this device is registered under.
const DEVICE_ID: &str = "org.samcrow.xplm.example.panel_g1000";

/// The command whose key binding bumps the attitude and asks for a repaint.
const COMMAND: &str = "org.samcrow.xplm.example.panel_g1000_nudge";

/// The faces this font draws with, in the order they are offered. X-Plane searches a font's
/// faces in the order they were added, so this is a fallback chain: the first file holding a
/// glyph wins, and a file that will not load is reported and skipped rather than fatal. A
/// plugin that must have one particular face should ship it inside its own folder.
const FACES: &[&str] = &[
    "Resources/fonts/Roboto-Regular.ttf",
    #[cfg(target_os = "linux")]
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    #[cfg(target_os = "windows")]
    "C:\\Windows\\Fonts\\arial.ttf",
    #[cfg(target_os = "macos")]
    "/System/Library/Fonts/Supplemental/Arial.ttf",
];

/// The advisory line, long enough to need the wrap and the measurement below it.
const ADVISORY: &str = "ATTITUDE AND HEADING ADVISORY - CROSS CHECK THE STANDBY INSTRUMENTS";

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

/// Builds the device's font at start-up: faces read from disk here, because that is where
/// disk I/O belongs and because nothing in `Font` needs a drawing surface to be asked for.
fn load_font() -> Result<Rc<Font>, Error> {
    let mut font = Font::new(CharSet::Unicode)?;
    for face in FACES {
        match font.add_face(face) {
            Ok(()) => debugln!("[panel_g1000] face added: {face}"),
            // X-Plane has already put the reason in the error callback and Log.txt, and
            // leaves the font exactly as it was. A font with no faces draws nothing, which
            // is a blank label rather than a broken device - so the example reports and
            // carries on to the next path.
            Err(error) => debugln!("[panel_g1000] face refused: {face} - {error}"),
        }
    }
    // One `metrics` read and one measurement here, before anything has been drawn. Neither
    // takes a surface, which is the point of this half of the API - and running them at
    // start-up is also this crate's live check that they really answer before the first
    // frame, the probe the design notes carry.
    let metrics = font.metrics(14.0);
    debugln!(
        "[panel_g1000] \"IAS\" measures {:.1} px at 14; line height {:.1} (ascent {:.1}, \
         descent {:.1})",
        font.measure(14.0, "IAS")?,
        metrics.line_height,
        metrics.line_ascent,
        metrics.line_descent
    );

    Ok(Rc::new(font))
}

/// The device's state. A delegate has no way back to the handle that owns it, so what a
/// command handler and a draw hook both need is shared explicitly.
struct Attitude {
    degrees: Rc<Cell<f32>>,
    /// `None` only if `XPLMCreateFont` itself failed. A device with no text on it is the
    /// better answer there, so the start-up code below does not treat it as fatal.
    font: Option<Rc<Font>>,
}

impl PanelDraw for Attitude {
    fn panel_draw(&mut self, g: &mut GraphicsContext<'_, Unrotated>) {
        // The hook's own decision point. `panel_draw` answers `()`, so the `?` marks inside
        // `draw_body` have nowhere to go on their own, and a frame is still worth painting
        // after one label failed: report at the boundary, keep the rest of the panel.
        if let Err(error) = self.draw_body(g) {
            debugln!("[panel_g1000] draw failed: {error}");
        }
    }
}

impl Attitude {
    /// The frame, written as one fallible body so the text calls can use `?`.
    fn draw_body(&self, g: &mut GraphicsContext<'_, Unrotated>) -> Result<(), Error> {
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

        self.draw_labels(g)?;
        Ok(())
    }

    /// The text half: one `TextDrawParams` per styled section, hoisted once, and then short
    /// calls. A clone is one refcount bump, which is what makes the variant-per-readout
    /// shape below cost nothing to write.
    fn draw_labels(&self, g: &mut GraphicsContext<'_, Unrotated>) -> Result<(), Error> {
        let Some(font) = self.font.as_ref() else {
            return Ok(());
        };

        let caption = TextDrawParams {
            font: Rc::clone(font),
            color: Color::rgba(0.85, 0.9, 1.0, 1.0),
            size: 14.0,
        };
        let mut readout = caption.clone();
        readout.size = 30.0;
        readout.color = Color::rgba(1.0, 0.75, 0.0, 1.0);

        // A caption trimmed to the width of the case. `fit_forward` answers a `usize`, so
        // the answer indexes the very string it was measured from.
        let title = "ATTITUDE INDICATOR";
        let keep = font.fit_forward(caption.size, title, 200.0)?;
        g.draw_text(
            &caption,
            Point::from_xy(28.0, 226.0),
            &title[..keep],
            Justification::Left,
        )?;

        // The value: fixed spacing, so the digits cannot shift as they change, and measured
        // first so it sits against the right edge of the case instead of past it.
        let value = format!("{:+04.0}", self.degrees.get());
        let width = font.measure(readout.size, &value)?;
        g.draw_text_fixed(
            &readout,
            Point::from_xy(216.0 - width, 152.0),
            &value,
            18,
            Justification::Left,
        )?;

        // Advisory text, word-wrapped, with `metrics` saying where the section under it
        // starts: lines stack downward from the anchor, spaced by the font's line height.
        let mut advisory = caption.clone();
        advisory.color = Color::rgba(1.0, 0.45, 0.2, 1.0);
        let lines = font.line_count(advisory.size, ADVISORY, 190.0)?;
        g.draw_text_wrapped(
            &advisory,
            Point::from_xy(28.0, 76.0),
            ADVISORY,
            190,
            Justification::Left,
        )?;
        let line_height = font.metrics(advisory.size).line_height;
        let below = 76.0 - lines as f32 * line_height;
        g.draw_text(
            &caption,
            Point::from_xy(28.0, below),
            "X-PLANE 12 - RUST",
            Justification::Left,
        )?;

        // Text turned about its anchor. This is the *string* rotating, not the coordinate
        // system, so it is available from a surface that has lost none of its clip commands
        // - unlike the rotated scope the needle above is drawn in.
        g.draw_text_rotated(
            &caption,
            Point::from_xy(120.0, 120.0),
            "REF",
            -30.0,
            Justification::Center,
        )?;

        Ok(())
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

        // The font is the one resource here built before any drawing, and its failure is
        // not fatal: an instrument with no labels is still an instrument.
        let font = match load_font() {
            Ok(font) => Some(font),
            Err(error) => {
                debugln!("[panel_g1000] no font at all: {error}");
                None
            }
        };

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
                font,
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
                 rotated, gradient-filled and labelled, with its font built at start-up - \
                 without touching OpenGL",
            ),
        }
    }
}

xplane_plugin!(PanelPlugin);
