//! A device this plugin creates and draws with the 4.4 panel-graphics toolkit: no OpenGL
//! anywhere, and no drawing surface outside the callback that paints it.
//!
//! Six shapes to take away. Every command goes through the `GraphicsContext` the hook was
//! handed; a state change is a scope rather than a pair of calls, so an early `return`
//! cannot leave a clip set for the rest of the panel; a rotation costs the commands that
//! need an axis-aligned rectangle, which is why the clipped instrument is drawn *before*
//! the needle turns; the font and the atlas are built at start-up, so the draw callback only
//! paints - art is decoded once, and the atlas that holds it is baked before the first frame
//! asks for an icon; the caption is a retained recording, made outside any callback and
//! replayed as one call; and a press arrives through a touch zone the same frame declares,
//! whose answer is the only way the button can show itself held.
extern crate xplm;

use std::cell::Cell;
use std::num::NonZeroU32;
use std::rc::Rc;

use xplm::avionics::{
    Avionics, Created, DeviceGeometry, DeviceInput, PanelDraw, PanelGraphics, ScreenCreateOptions,
};
use xplm::command::{Command, CommandHandler, OwnedCommand};
use xplm::geometry::{Point, Rect, Size};
use xplm::panel::{
    CharSet, Color, Error, Font, GraphicsContext, ImageIndex, ImagePlacement, Justification,
    LineCap, PlaceUnrotated, RetainedDrawing, TextDrawParams, TextureAtlas, TextureAtlasBaked,
    TextureSource, TextureVertex, TouchEvent, TouchZone, TouchZoneKind, Unrotated, Vertex,
    VertexColor,
};
use xplm::plugin::{Plugin, PluginInfo};
use xplm::window::MouseAction;
use xplm::{debugln, xplane_plugin};

/// The id this device is registered under.
const DEVICE_ID: &str = "org.samcrow.xplm.example.panel_g1000";

/// The command whose key binding bumps the attitude and asks for a repaint.
const COMMAND: &str = "rust-xplm/example/panel_g1000_nudge";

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

/// The identifier this device's one touch zone is declared with and dispatched on. A panel with
/// more than a handful of zones numbers them and matches in its handler; one zone still does the
/// same, because the number is how X-Plane tells a handler which zone fired.
const NUDGE_ZONE: i32 = 1;

/// The caption above the case. It is trimmed to the case's width once, in the recording below.
const TITLE: &str = "ATTITUDE INDICATOR";

/// The advisory line, long enough to need the wrap and the measurement below it.
const ADVISORY: &str = "ATTITUDE AND HEADING ADVISORY - CROSS CHECK THE STANDBY INSTRUMENTS";

/// X-Plane's own "missing art" tile, used here as the example's one file-loaded image. It is
/// chosen because it is small, in every install, and exactly what a plugin reaches for when the art
/// it wanted is not there.
const PLACEHOLDER: &str = "Resources/bitmaps/missing.png";

/// The radar inset, in the two shapes the two commands want: a `Rect<f32>` for the 9-slice frame
/// and a `Rect<i32>` for the texture source's draw-in, which takes four `int`s.
fn inset() -> (Rect<f32>, Rect<i32>) {
    (
        Rect::from_left_top_right_bottom(24.0, 104.0, 104.0, 24.0),
        Rect::from_left_top_right_bottom(24, 104, 104, 24),
    )
}

/// The nudge button in the bottom margin, in the two shapes this needs: the `Rect<i32>` a touch
/// zone is declared with and the four vertices the box itself is painted from. One pair of numbers
/// for both is the point - the zone rides the transform exactly like the drawing under it.
fn nudge_button() -> (Rect<i32>, [Vertex; 4]) {
    (
        Rect::from_left_top_right_bottom(186, 18, 220, 2),
        [
            Vertex { x: 186.0, y: 2.0 },
            Vertex { x: 220.0, y: 2.0 },
            Vertex { x: 220.0, y: 18.0 },
            Vertex { x: 186.0, y: 18.0 },
        ],
    )
}

/// A leaning band, for the one mesh below: the right-hand pair of vertices sits 6 pixels lower
/// than the left, so the image is mapped onto a parallelogram rather than a rectangle. The texture
/// coordinates stay inside 0.0..=1.0, because outside them the sample comes from whatever image
/// shares the atlas sheet.
const BAND: [TextureVertex; 4] = [
    TextureVertex {
        x: 148.0,
        y: 30.0,
        s: 0.0,
        t: 0.0,
    },
    TextureVertex {
        x: 148.0,
        y: 46.0,
        s: 0.0,
        t: 1.0,
    },
    TextureVertex {
        x: 204.0,
        y: 24.0,
        s: 1.0,
        t: 0.0,
    },
    TextureVertex {
        x: 204.0,
        y: 40.0,
        s: 1.0,
        t: 1.0,
    },
];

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

/// The same box in the coordinates the atlas draw-ins take.
fn case_f32() -> Rect<f32> {
    Rect::from_left_top_right_bottom(20.0, 220.0, 220.0, 20.0)
}

/// The stencil bit the dial's round face is recorded into. One bit is one mask, and the buffer
/// has eight of them; this panel needs the one.
const FACE_BIT: u8 = 0b0000_0001;

/// The dial's round face, as the octagon a stencil mask is recorded from: a scissor clips to a
/// rectangle and this instrument's shape is not one. The eight vertices are a 96-pixel radius at
/// 45 degree steps, with `FRAC_1_SQRT_2` the cos and sin of that step - no trigonometry needed at
/// the call.
fn face() -> [Vertex; 8] {
    const RADIUS: f32 = 96.0;
    const DIAGONAL: f32 = std::f32::consts::FRAC_1_SQRT_2;
    [
        Vertex {
            x: 120.0 + RADIUS,
            y: 120.0,
        },
        Vertex {
            x: 120.0 + RADIUS * DIAGONAL,
            y: 120.0 + RADIUS * DIAGONAL,
        },
        Vertex {
            x: 120.0,
            y: 120.0 + RADIUS,
        },
        Vertex {
            x: 120.0 - RADIUS * DIAGONAL,
            y: 120.0 + RADIUS * DIAGONAL,
        },
        Vertex {
            x: 120.0 - RADIUS,
            y: 120.0,
        },
        Vertex {
            x: 120.0 - RADIUS * DIAGONAL,
            y: 120.0 - RADIUS * DIAGONAL,
        },
        Vertex {
            x: 120.0,
            y: 120.0 - RADIUS,
        },
        Vertex {
            x: 120.0 + RADIUS * DIAGONAL,
            y: 120.0 - RADIUS * DIAGONAL,
        },
    ]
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

/// One image's raw pixels and the dimensions they are added at.
struct Pixels {
    rgba: Vec<u8>,
    width: NonZeroU32,
    height: NonZeroU32,
}

/// Builds one image row by row from its top edge, with `paint` answering the four RGBA bytes of
/// each pixel. Dimensions and buffer come out of the same call, so they cannot disagree: an atlas
/// add refuses a buffer that is a byte off its `width * height * 4`, because X-Plane is handed a
/// pointer and the dimensions and reads exactly that many bytes.
fn image(width: u32, height: u32, paint: impl Fn(u32, u32) -> [u8; 4]) -> Pixels {
    let mut rgba =
        Vec::with_capacity(width as usize * height as usize * std::mem::size_of::<[u8; 4]>());
    for y in 0..height {
        for x in 0..width {
            rgba.extend_from_slice(&paint(x, y));
        }
    }
    Pixels {
        rgba,
        width: NonZeroU32::new(width).expect("a literal, non-zero width"),
        height: NonZeroU32::new(height).expect("a literal, non-zero height"),
    }
}

/// The plate: a dark face with a lighter rim, stretched into the case. `Color::to_rgba_bytes` is
/// the spelling that keeps the buffer in the order X-Plane reads it - the same four bytes as the
/// packed word a draw command takes, in `R, G, B, A` order.
fn plate() -> Pixels {
    let rim = Color::rgba(0.28, 0.3, 0.34, 1.0).to_rgba_bytes();
    let face = Color::rgba(0.05, 0.05, 0.07, 1.0).to_rgba_bytes();
    image(200, 200, |x, y| {
        if x < 3 || y < 3 || x > 196 || y > 196 {
            rim
        } else {
            face
        }
    })
}

/// The deviation bar: amber in the middle, clear at both ends so the instrument shows through
/// where the bar does not reach.
fn bar() -> Pixels {
    let amber = Color::rgba(1.0, 0.75, 0.0, 1.0).to_rgba_bytes();
    let clear = Color::TRANSPARENT.to_rgba_bytes();
    image(
        64,
        8,
        |x, _| {
            if (12..52).contains(&x) {
                amber
            } else {
                clear
            }
        },
    )
}

/// The caution lamp: a round amber dot, which is the reason it is not two nested loops of one
/// color.
fn lamp() -> Pixels {
    let lit = Color::rgba(1.0, 0.45, 0.2, 1.0).to_rgba_bytes();
    let off = Color::TRANSPARENT.to_rgba_bytes();
    image(16, 16, |x, y| {
        if (x as f32 - 7.5).hypot(y as f32 - 7.5) < 6.0 {
            lit
        } else {
            off
        }
    })
}

/// One baked atlas and the images inside it. The atlas is counted because that is what the draw
/// commands ask for; the indices are what the adds answered, and every draw takes one of them.
struct Art {
    atlas: Rc<TextureAtlasBaked>,
    plate: ImageIndex,
    bar: ImageIndex,
    lamp: ImageIndex,
    /// `None` when the file could not be read, which is a missing tile rather than a broken
    /// instrument.
    placeholder: Option<ImageIndex>,
}

/// Builds the device's art at start-up: images added to an atlas and the atlas baked, none of
/// which needs a drawing surface, so the callback below is left with nothing to do but paint.
///
/// Of these calls, `bake` is the one that touches the GPU. Running it here is this crate's live
/// check that X-Plane is ready for a bake before the first frame - the adds themselves are CPU
/// work and need nothing live.
fn load_atlas() -> Result<Art, Error> {
    let mut atlas = TextureAtlas::new()?;

    let plate = plate();
    let plate = atlas.add_image(&plate.rgba, plate.width, plate.height)?;
    let bar = bar();
    let bar = atlas.add_image(&bar.rgba, bar.width, bar.height)?;
    let lamp = lamp();
    let lamp = atlas.add_image(&lamp.rgba, lamp.width, lamp.height)?;

    // The one image read from disk, with the same "report and carry on" shape as a font face that
    // will not load.
    let placeholder = match atlas.add_image_file(PLACEHOLDER) {
        Ok(index) => Some(index),
        Err(error) => {
            debugln!("[panel_g1000] no placeholder tile: {error}");
            None
        }
    };

    // Measured before the bake, because that is when a layout wants the number and packing does
    // not change it. One of these two images is art this file made and the other is art X-Plane
    // ships, so the line reads both getters back on an unbaked atlas - which is the point of them.
    let measured = |index: ImageIndex| {
        atlas
            .image_size(index)
            .map(|size| (size.width().get(), size.height().get()))
    };
    debugln!(
        "[panel_g1000] plate {:?}, placeholder {:?}",
        measured(plate),
        placeholder.map(measured)
    );

    Ok(Art {
        atlas: Rc::new(atlas.bake()),
        plate,
        bar,
        lamp,
        placeholder,
    })
}

/// The caption, recorded once at start-up and replayed every frame after that.
///
/// X-Plane allows recording from anywhere, including outside a draw callback, and start-up is where
/// this plugin has the font. `fit_forward` runs inside the recording body, so the measurement that
/// trims the string to the case's width also happens once: a frame spends one call on the caption
/// instead of a measurement and a draw.
///
/// `try_record` is used rather than `try_record_rotatable` because the caption is replayed at the
/// top level of a frame that has all of its clip commands. The recording holds the font, so the
/// readout and the advisory line can keep drawing with the same font independently of it.
///
/// Returns `None` only if recording itself failed, in which case the caption is missing. That
/// matches how a font that could not be created is handled: an instrument with no caption is still
/// an instrument.
fn record_title(font: &Rc<Font>) -> Option<Rc<RetainedDrawing<PlaceUnrotated>>> {
    let caption = TextDrawParams {
        font: Rc::clone(font),
        color: Color::rgba(0.85, 0.9, 1.0, 1.0),
        size: 14.0,
    };
    match RetainedDrawing::try_record(|g| {
        // `fit_forward` answers a `usize`, so the answer indexes the very string it measured.
        let keep = font.fit_forward(caption.size, TITLE, 200.0)?;
        g.draw_text(
            &caption,
            Point::from_xy(28.0, 226.0),
            &TITLE[..keep],
            Justification::Left,
        )
    }) {
        Ok(drawing) => Some(Rc::new(drawing)),
        Err(error) => {
            debugln!("[panel_g1000] no caption recording: {error}");
            None
        }
    }
}

/// The device's state. A delegate has no way back to the handle that owns it, so what a
/// command handler and a draw hook both need is shared explicitly.
struct Attitude {
    degrees: Rc<Cell<f32>>,
    /// `None` only if `XPLMCreateFont` itself failed. A device with no text on it is the
    /// better answer there, so the start-up code below does not treat it as fatal.
    font: Option<Rc<Font>>,
    /// Likewise for the art: with no atlas the case is filled with a polygon and the readout has
    /// no lamp beside it, which is still an instrument.
    art: Option<Art>,
    /// The caption as a recording, replayed by one call per frame. See `record_title`.
    title: Option<Rc<RetainedDrawing<PlaceUnrotated>>>,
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
        // The plate first, so everything else lands on top of it: one atlas image stretched to
        // the case exactly, untinted - `Color::WHITE` is the identity, since the tint is
        // multiplied in. Without the atlas the same box is a polygon instead.
        match self.art.as_ref() {
            Some(art) => g.draw_image_in(&art.atlas, art.plate, Color::WHITE, case_f32()),
            None => g.polygon(Color::rgba(0.05, 0.05, 0.07, 1.0), &frame),
        }
        g.line_loop(Color::rgba(0.5, 0.55, 0.6, 1.0), Some(2.0), &frame);

        // The face recorded into that bit first, on the unrotated surface, because the dial does
        // not turn with the needle. The color is irrelevant here - color writing is off while a
        // mask is being painted - and the shape is what marks the bit. Once per frame, because
        // X-Plane promises a window's masks are cleared at the end of a callback and says nothing
        // a panel could rely on across frames, and one octagon is cheaper than that assumption.
        g.setup_stencil_mask(FACE_BIT, FACE_BIT, |stencil| {
            stencil.polygon(Color::WHITE, &face());
        });

        // Clipped instrument: everything the closure draws is cut to the case, and the clip
        // is gone when the scope ends. Two clips, because they cut different things: the
        // scissor is the case's rectangle and the mask is the round face inside it.
        g.transform().scissor_intersect(case()).perform(|clipped| {
            clipped.use_stencil_mask(FACE_BIT, FACE_BIT);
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
                // The same face, selected from inside the rotation. A rotated surface has no clip
                // verbs - a rotated rectangle is meaningless - but a recorded mask clips just
                // fine, and X-Plane's list of calls a rotation forbids does not name the stencil.
                // Nothing here is cut, since the needle is well inside the dial: it is the same
                // rule for everything painted on it.
                rotated.use_stencil_mask(FACE_BIT, FACE_BIT);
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

        // The deviation bar, turned about its own centre by `draw_image_scaled`. This rotates the
        // *art* rather than the coordinate system, so it needs no scope and costs the surface none
        // of its clip commands - the difference worth knowing between this and the rotated scope
        // the needle above is drawn in. The pivot is the bar's own middle, in pixels from its
        // bottom-left corner.
        if let Some(art) = self.art.as_ref() {
            g.draw_image_scaled(
                &art.atlas,
                art.bar,
                Color::WHITE,
                ImagePlacement {
                    at_panel: Point::from_xy(120.0, 132.0),
                    pivot_in_image: Point::from_xy(32.0, 4.0),
                    rotate_cw_deg: pitch,
                    ..Default::default()
                },
            );
            // The caution lamp at its native size, which is the one draw command that asks for
            // nothing but a corner to put the image at.
            g.draw_image(
                &art.atlas,
                art.lamp,
                Color::WHITE,
                Point::from_xy(196.0, 200.0),
            );
            // The same lamp mapped onto a leaning band, which is what per-vertex texture
            // coordinates are for.
            g.draw_image_mesh(&art.atlas, art.lamp, Color::rgba(0.2, 1.0, 0.4, 1.0), &BAND);
        }

        // The radar inset: a 9-slice frame from the placeholder tile, then the simulator's own
        // texture inside it. There is no handle for a texture source and nothing to load, and on
        // an aircraft with no radar the draw is silently skipped - which is why the frame is drawn
        // first and stays visible.
        if let Some(art) = self.art.as_ref() {
            let (inset_frame, inset_box) = inset();
            if let Some(tile) = art.placeholder {
                g.draw_image_stretched(
                    &art.atlas,
                    tile,
                    Color::rgba(0.7, 0.75, 0.8, 1.0),
                    inset_frame,
                );
            }
            g.draw_texture_in(TextureSource::WeatherRadar1, Color::WHITE, inset_box);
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

        // The interactive half, last so nothing painted after it can cover the button. Asking the
        // zone whether it is held is the only way a panel learns about a press, and the answer
        // decides which of two colors the box gets. The rectangle is the one the box is painted
        // from, untransformed: X-Plane puts it through whatever transform is in force, so
        // offsetting it here would move the target away from the thing it covers.
        let (rect, button) = nudge_button();
        let held = g.accumulate_touch_zone(TouchZone {
            kind: TouchZoneKind::Identifier(NUDGE_ZONE),
            rect,
        });
        g.polygon(
            if held {
                Color::rgba(1.0, 0.75, 0.0, 1.0)
            } else {
                Color::rgba(0.28, 0.22, 0.05, 1.0)
            },
            &button,
        );
        g.line_loop(Color::rgba(0.5, 0.55, 0.6, 1.0), Some(1.0), &button);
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

        // The caption, replayed. The recording was made at start-up, so this frame does not
        // measure the string again.
        if let Some(title) = self.title.as_ref() {
            g.draw_retained(title);
        }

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
        let art = match load_atlas() {
            Ok(art) => Some(art),
            Err(error) => {
                debugln!("[panel_g1000] no art at all: {error}");
                None
            }
        };
        // Recorded here, outside any draw callback, because the caption is the one part of this
        // frame that never changes.
        let title = font.as_ref().and_then(record_title);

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
                art,
                title,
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

        // One handler for the device, matching on the number its zone was declared with. It fires
        // the plugin's own command rather than reaching for the device: the handler *lives* in the
        // handle, so a reference back to it there would keep the device alive forever, and the
        // command's handler is where asking for a repaint already happens.
        match Command::find(COMMAND) {
            Err(error) => debugln!("[panel_g1000] no command to fire from the button: {error}"),
            Ok(mut nudge) => device.set_touch_handler(move |event: TouchEvent| {
                // X-Plane reports Down, Drag and Up for one gesture, in the coordinates the zone
                // was declared in. A nudge is a click, so only the first of them moves anything.
                if event.identifier == NUDGE_ZONE {
                    if matches!(event.action, MouseAction::Down) {
                        nudge.trigger();
                    }
                } else {
                    debugln!("[panel_g1000] touch event for zone {}", event.identifier);
                }
            }),
        }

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
                 rotated, gradient-filled, labelled, textured and pressable, with its font and \
                 atlas built at start-up - without touching OpenGL",
            ),
        }
    }
}

xplane_plugin!(PanelPlugin);
