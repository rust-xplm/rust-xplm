//! A window drawn with the 4.4 panel-graphics toolkit: two images taken into an atlas two different
//! ways, and a font, shown through the calls that place them.
//!
//! Six images in three bands, each labelled with the call that drew it. The top band is one image
//! at two sizes, which is how to tell `draw_image` - native resolution, positioned by one corner -
//! apart from `draw_image_in`, whose rectangle decides the size and so squashes the art to fit it.
//! The middle band is the two ways art reaches an atlas: raw RGBA handed over by this plugin, and a
//! PNG X-Plane decodes itself, each brought to one size by the two different size calls. The
//! bottom band turns an image, two different ways:
//! `draw_image_scaled` turns the *art* about a point inside it, at any scale, while
//! `GraphicsTransform::rotate` turns the *coordinate system* and takes the surface's
//! rectangle-based commands with it, which is why that one is drawn from inside a scope and the
//! other is not. Text is drawn flat and turned, in three colors, and tinting comes free from the
//! argument every image call takes: `Color::WHITE` leaves the pixels alone and anything else
//! multiplies into them.
//!
//! Of the two images, one is `include_bytes!`-ed from `examples/assets/` and never touches a
//! decoder, and the other is X-Plane's own icon, added from
//! `Resources/bitmaps/icons/X-Plane.png` by `TextureAtlas::add_image_file`. Between them that is
//! the whole of how art gets in. Nothing is read at draw time either way: filling and baking the
//! atlas and building the font all happen the first time the window is opened, because that is
//! where disk work belongs and because none of it needs a drawing surface to be asked for. That
//! leaves the callback with nothing but painting.
//!
//! Two things a panel-graphics *window* needs that a panel-graphics *device* does not, both because
//! a window is resizable and its surface is the screen: the frame is wrapped in one `translate` to
//! the window's current bottom-left corner, so the drawing follows it instead of painting in the
//! corner of the desktop, and in one `scissor_set` to the window's current rectangle, so nothing
//! escapes it. The background is sized from the geometry rather than a constant, so it fills the
//! window at any size; the bands stay put and get cut off, which is what a test pattern should do.
extern crate xplm;

use std::cell::RefCell;
use std::num::NonZeroU32;
use std::rc::Rc;

use xplm::geometry::{Point, Rect, Size};
use xplm::menu::{ActionItem, Menu};
use xplm::panel::{
    CharSet, Color, Error, Font, GraphicsContext, ImageIndex, ImagePlacement, Justification,
    TextDrawParams, TextureAtlas, TextureAtlasBaked, Unrotated, Vertex,
};
use xplm::plugin::{Plugin, PluginInfo};
use xplm::window::{
    PanelGraphicsWindowDelegate, Window, WindowDecorations, WindowEvents, WindowLayer, WindowRef,
};
use xplm::{debugln, xplane_plugin};

/// The plane tile, as raw pixels: RGBA, four bytes per pixel, straight alpha, exported
/// **bottom-up** so it appears upright. X-Plane reads a texture's rows against a Y-up canvas, so
/// the row an image's own top edge produced has to come last; a plain top-row-first encode draws
/// the image upside down. `examples/assets/plane.svg` is its source, exported with:
///
/// ```text
/// rsvg-convert -w 128 -h 128 -o plane_128x128.png plane.svg
/// convert plane_128x128.png -flip -depth 8 RGBA:plane_128x128.rgba8
/// ```
///
/// Note that `-flip`, and note also that `add_image` documents its rows as top to bottom: X-Plane's
/// own text is the opposite of what its drawing does here, which is the thing this example is
/// here to pin down.
const PLANE: &[u8] = include_bytes!("assets/plane_128x128.rgba8");
const PLANE_WIDTH: u32 = 128;
const PLANE_HEIGHT: u32 = 128;

/// X-Plane's own icon - 256 x 256, twice any other tile here - added to the atlas by X-Plane's
/// PNG loader. The point of the second tile: the pixels never come near this plugin, so nothing
/// here decodes a PNG.
const XP_ICON: &str = "Resources/bitmaps/icons/X-Plane.png";

/// X-Plane's own copy of DejaVu Sans, which every install has. A face that will not load is
/// reported and skipped, so this is a chain rather than a single path.
const FACES: &[&str] = &[
    "Resources/fonts/DejaVuSans.ttf",
    #[cfg(target_os = "linux")]
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
];

/// The layout the bands and captions below are written against, and so the window's starting size.
/// Panel coordinates have their origin at a surface's bottom left corner, with X to the right and
/// Y upward, so a larger Y is higher up. These are not the canvas: the window is resizable and its
/// background follows it, so shrink the window far enough and the demos run out past its edge. What
/// keeps them inside is the scissor in the draw hook, not anything here.
const LAYOUT_WIDTH: f32 = 640.0;
const LAYOUT_HEIGHT: f32 = 650.0;

/// The side every demo tile is drawn at in the middle band, so the two sources read as equals.
const TILE: f32 = 128.0;

/// The window's place on screen, sized to the layout above and centered. Screen coordinates follow
/// the same bottom-left origin.
fn window_rect() -> Rect<i32> {
    let bounds = xplm::screen::global_bounds();
    // shifted down by 20 pixels from the vertical center so that the window's title isn't
    // entirely underneath the X-Plane menubar when the simulator window is at its minimum size
    Rect::from_left_top_right_bottom(
        (bounds.right() + bounds.left() - LAYOUT_WIDTH as i32) / 2,
        (bounds.bottom() + bounds.top() + LAYOUT_HEIGHT as i32) / 2 - 20,
        (bounds.right() + bounds.left() + LAYOUT_WIDTH as i32) / 2,
        (bounds.bottom() + bounds.top() - LAYOUT_HEIGHT as i32) / 2 - 20,
    )
}

/// The top band's two boxes, both holding the memory-resident tile. The first is its own size,
/// because `draw_image` takes a corner and keeps the pixels' proportions; the second is a rectangle
/// deliberately the wrong shape for it, so `draw_image_in` has to squash it.
fn size_band() -> (Rect<f32>, Rect<f32>) {
    (
        Rect::from_left_top_right_bottom(30.0, 630.0, 158.0, 502.0),
        Rect::from_left_top_right_bottom(240.0, 590.0, 368.0, 502.0),
    )
}

/// The middle band's two image centers: X-Plane's PNG icon on the left and the memory-resident tile
/// on the right, both brought to `TILE` by the two different size calls.
fn load_band() -> [f32; 2] {
    [110.0, 400.0]
}

/// The bottom band's two image centers: the scaled turn on the right, and the native-size copy
/// drawn inside a turned coordinate space on the left, where its wider extent leaves room for the
/// label under the other one.
fn scope_band() -> [f32; 2] {
    [420.0, 170.0]
}

/// One baked atlas and the images inside it. The atlas is counted because a draw command needs
/// something that keeps it alive, and an index is what each add answered.
struct Art {
    atlas: Rc<TextureAtlasBaked>,
    plane: ImageIndex,
    /// `None` when X-Plane's loader declined the file, which is one missing demo rather than a
    /// broken window. Its dimensions are carried alongside because the caption says how big it is.
    icon: Option<(ImageIndex, (u32, u32))>,
}

/// Fills and bakes the atlas at first window open, both images going in the way that suits them:
/// raw bytes handed over, and a PNG path left to X-Plane's loader.
fn load_art() -> Result<Art, Error> {
    let mut atlas = TextureAtlas::new()?;
    let plane = atlas.add_image(
        PLANE,
        NonZeroU32::new(PLANE_WIDTH).expect("a literal, non-zero width"),
        NonZeroU32::new(PLANE_HEIGHT).expect("a literal, non-zero height"),
    )?;
    debugln!(
        "[window_panel_graphics] plane added at index {plane:?}, measuring {:?}",
        atlas
            .image_size(plane)
            .map(|size| (size.width().get(), size.height().get()))
    );
    // The one image X-Plane decodes itself. A relative path is resolved against the simulator
    // folder, the same rule the font paths follow, and a load failure leaves the atlas otherwise
    // usable - X-Plane reports the reason to Log.txt and answers a negative index, which the crate
    // turns into ImageLoadFailed.
    let icon = match atlas.add_image_file(XP_ICON) {
        Ok(index) => {
            let size = atlas
                .image_size(index)
                .map(|s| (s.width().get(), s.height().get()));
            debugln!(
                "[window_panel_graphics] {XP_ICON} added at index {index:?}, measuring {size:?}"
            );
            Some((index, size.unwrap_or((0, 0))))
        }
        Err(error) => {
            debugln!("[window_panel_graphics] no {XP_ICON}: {error}");
            None
        }
    };

    Ok(Art {
        atlas: Rc::new(atlas.bake()),
        plane,
        icon,
    })
}

/// Builds the font at first window open: faces read from disk here, because that is where
/// disk I/O belongs and because nothing in `Font` needs a drawing surface.
fn load_font() -> Result<Rc<Font>, Error> {
    let mut font = Font::new(CharSet::Unicode)?;
    for face in FACES {
        match font.add_face(face) {
            Ok(()) => debugln!("[window_panel_graphics] face added: {face}"),
            // X-Plane has already named the reason in the error callback and in Log.txt, and leaves
            // the font exactly as it was. A font with no faces draws nothing, which is a blank
            // label rather than a broken window.
            Err(error) => debugln!("[window_panel_graphics] face refused: {face} - {error}"),
        }
    }
    let metrics = font.metrics(15.0);
    debugln!(
        "[window_panel_graphics] line height {:.1} at 15 (ascent {:.1}, descent {:.1})",
        metrics.line_height,
        metrics.line_ascent,
        metrics.line_descent
    );
    Ok(Rc::new(font))
}

/// The window's state: what start-up built, where a `None` means that half of the demo is missing
/// rather than that the window is broken.
struct PanelArt {
    font: Option<Rc<Font>>,
    art: Option<Art>,
}

impl PanelGraphicsWindowDelegate for PanelArt {
    fn draw(&mut self, window: &Window, g: &mut GraphicsContext<'_, Unrotated>) {
        // X-Plane hands a panel-graphics window's surface in screen coordinates: its origin is the
        // screen's bottom-left corner, not the window's, so drawing at 0,0 paints in the corner of
        // the desktop. Everything below is written relative to the window, so the whole frame goes
        // through one translate to the window's own bottom-left, and is clipped to the window by
        // one scissor. Reading the geometry per frame is what makes the drawing follow the window
        // when the user drags or resizes it.
        //
        // The scissor comes first, because a clip is placed by the transform in force when it is
        // applied and a later translate does not move it: scissoring inside the translated space
        // would clip a rectangle of the window's size somewhere else on the screen entirely.
        let geometry = window.geometry();
        let moved = g
            .transform()
            .scissor_set(geometry)
            .translate(geometry.left() as f32, geometry.bottom() as f32);
        match moved {
            Ok(scope) => scope.perform(|g| {
                // `draw` answers `()`, so the `?` marks inside `draw_body` have nowhere to go on
                // their own, and a frame is still worth painting after one label failed: report at
                // the boundary and keep the rest.
                let canvas = (
                    (geometry.right() - geometry.left()) as f32,
                    (geometry.top() - geometry.bottom()) as f32,
                );
                if let Err(error) = self.draw_body(g, canvas) {
                    debugln!("[window_panel_graphics] draw failed: {error}");
                }
            }),
            // Only reachable on a non-finite window position, which is X-Plane's problem to solve.
            Err(error) => debugln!("[window_panel_graphics] no transform for this frame: {error}"),
        }
    }
}

impl WindowEvents for PanelArt {}

impl PanelArt {
    /// One frame, as a single fallible body so the text calls can use `?`. `canvas` is the window's
    /// current size, so the background fills it at any size the user has left it at.
    fn draw_body(
        &self,
        g: &mut GraphicsContext<'_, Unrotated>,
        canvas: (f32, f32),
    ) -> Result<(), Error> {
        let (width, height) = canvas;
        // The canvas first, so the art lands on top of it: a filled rectangle and its edge.
        let frame = [
            Vertex { x: 0.0, y: 0.0 },
            Vertex { x: width, y: 0.0 },
            Vertex {
                x: width,
                y: height,
            },
            Vertex { x: 0.0, y: height },
        ];
        g.polygon(Color::rgba(0.1, 0.11, 0.13, 1.0), &frame);
        g.line_loop(Color::rgba(0.4, 0.45, 0.5, 1.0), Some(2.0), &frame);

        let Some(font) = self.font.as_ref() else {
            return Ok(());
        };
        let caption = TextDrawParams {
            font: Rc::clone(font),
            color: Color::rgba(0.85, 0.9, 1.0, 1.0),
            size: 15.0,
        };
        g.draw_text(
            &TextDrawParams {
                size: 20.0,
                ..caption.clone()
            },
            Point::from_xy(width / 2.0, height - 30.0),
            "PANEL GRAPHICS WINDOW",
            Justification::Center,
        )?;
        // Text turned about its anchor: this rotates the string, not the surface, so it needs no
        // scope and costs the surface none of its commands. Run it at zero it is an ordinary
        // `draw_text`, which is what every other label here is.
        g.draw_text_rotated(
            &TextDrawParams {
                color: Color::rgba(1.0, 0.45, 0.2, 1.0),
                ..caption.clone()
            },
            Point::from_xy(14.0, 348.0),
            "draw_text_rotated()",
            90.0,
            Justification::Center,
        )?;
        g.draw_text(
            &TextDrawParams {
                color: Color::rgba(0.5, 0.6, 0.7, 1.0),
                ..caption.clone()
            },
            Point::from_xy(12.0, 4.0),
            "panel coordinates: origin bottom-left, Y up - art is include_bytes!-ed raw RGBA",
            Justification::Left,
        )?;

        self.draw_sizes(g, &caption)?;
        self.draw_loads(g, &caption)?;
        self.draw_scopes(g, &caption)?;
        Ok(())
    }

    /// The top band: the tile this plugin carries in its own binary, at two sizes.
    fn draw_sizes(
        &self,
        g: &mut GraphicsContext<'_, Unrotated>,
        caption: &TextDrawParams,
    ) -> Result<(), Error> {
        let Some(art) = self.art.as_ref() else {
            return Ok(());
        };
        let (native, stretched) = size_band();

        // Native resolution. `draw_image` is given one corner and nothing else, so the image keeps
        // the size its pixels have. Untinted: `Color::WHITE` is the identity, since a tint is
        // multiplied in.
        g.draw_image(
            &art.atlas,
            art.plane,
            Color::WHITE,
            Point::from_xy(native.left(), native.top()),
        );
        // Stretched to fill a rectangle shorter than the art, so the same pixels are squashed. Its
        // tint is multiplied in too, which makes this one image two demonstrations.
        g.draw_image_in(
            &art.atlas,
            art.plane,
            Color::rgba(1.0, 0.85, 0.45, 1.0),
            stretched,
        );

        self.label(
            g,
            caption,
            486.0,
            &[
                (94.0, "draw_image", "raw RGBA, 128 x 128"),
                (304.0, "draw_image_in", "same tile, into 128 x 88"),
            ],
        )
    }

    /// The middle band: the two ways art reaches an atlas, shown at the same size so the only
    /// difference between them is where the bytes came from.
    fn draw_loads(
        &self,
        g: &mut GraphicsContext<'_, Unrotated>,
        caption: &TextDrawParams,
    ) -> Result<(), Error> {
        let Some(art) = self.art.as_ref() else {
            return Ok(());
        };
        let [icon_x, plane_x] = load_band();
        const MIDDLE: f32 = 350.0;

        // Left: X-Plane's own PNG, decoded by X-Plane's loader from disk at start-up. That file is
        // twice the size of anything else in this window, so it goes in through the rectangle form,
        // whose size is stated in panel units rather than derived from the pixels. The source
        // dimensions come from the atlas, so the caption and the draw both follow whatever the file
        // turns out to be.
        if let Some((icon, (width, height))) = art.icon {
            g.draw_image_in(
                &art.atlas,
                icon,
                Color::WHITE,
                Rect::from_left_top_right_bottom(
                    icon_x - TILE / 2.0,
                    MIDDLE + TILE / 2.0,
                    icon_x + TILE / 2.0,
                    MIDDLE - TILE / 2.0,
                ),
            );
            g.draw_text(
                caption,
                Point::from_xy(icon_x, 270.0),
                "draw_image_in",
                Justification::Center,
            )?;
            g.draw_text(
                caption,
                Point::from_xy(icon_x, 252.0),
                &format!("PNG from disk, {width} x {height}"),
                Justification::Center,
            )?;
        }
        // Right: the tile from the band above, scaled to the same side length by the placement
        // form, which states a factor instead of a box.
        g.draw_image_scaled(
            &art.atlas,
            art.plane,
            Color::WHITE,
            ImagePlacement {
                at_panel: Point::from_xy(plane_x, MIDDLE),
                pivot_in_image: Point::from_xy(PLANE_WIDTH as f32 / 2.0, PLANE_HEIGHT as f32 / 2.0),
                scale: Size::from_wh(TILE / PLANE_WIDTH as f32, TILE / PLANE_HEIGHT as f32),
                rotate_cw_deg: 0.0,
            },
        );

        self.label(
            g,
            caption,
            270.0,
            &[(plane_x, "draw_image_scaled", "include_bytes! raw RGBA")],
        )
    }

    /// The bottom band: a bigger turn on the right, and the same result reached by turning the
    /// space instead on the left.
    fn draw_scopes(
        &self,
        g: &mut GraphicsContext<'_, Unrotated>,
        caption: &TextDrawParams,
    ) -> Result<(), Error> {
        let Some(art) = self.art.as_ref() else {
            return Ok(());
        };
        let [scaled, scoped] = scope_band();
        const MIDDLE: f32 = 142.0;
        let centre = Point::from_xy(PLANE_WIDTH as f32 / 2.0, PLANE_HEIGHT as f32 / 2.0);

        // Scaled and turned at once, which is the same call: scale and turn apply about the pivot
        // together, so a bigger image does not drift off its point. A negative angle turns the
        // other way.
        g.draw_image_scaled(
            &art.atlas,
            art.plane,
            Color::WHITE,
            ImagePlacement {
                at_panel: Point::from_xy(scaled, MIDDLE),
                pivot_in_image: centre,
                scale: Size::from_wh(0.625, 0.625),
                rotate_cw_deg: -30.0,
            },
        );
        // The other way to turn something: the coordinate system itself, inside a scope. The
        // surface handed to the closure is a `Rotated` one, which is the type's way of saying that
        // commands needing an axis-aligned rectangle - scissors, touch zones, draw-call batches -
        // are unavailable while a turn is in force. The image is drawn at its native size and at an
        // ordinary corner; only the space it is drawn in has moved.
        if let Ok(scope) = g.transform().rotate(Point::from_xy(scoped, MIDDLE), 20.0) {
            scope.perform(|rotated| {
                rotated.draw_image(
                    &art.atlas,
                    art.plane,
                    Color::WHITE,
                    Point::from_xy(
                        scoped - PLANE_WIDTH as f32 / 2.0,
                        MIDDLE + PLANE_HEIGHT as f32 / 2.0,
                    ),
                );
            });
        }

        self.label(
            g,
            caption,
            50.0,
            &[
                (420.0, "draw_image_scaled", "0.625x, back 30 deg"),
                (170.0, "transform().rotate()", "turned space"),
            ],
        )
    }

    /// One line of labels per demo, centered under it, at `first_baseline` and the line below.
    fn label(
        &self,
        g: &mut GraphicsContext<'_, Unrotated>,
        caption: &TextDrawParams,
        first_baseline: f32,
        labels: &[(f32, &str, &str)],
    ) -> Result<(), Error> {
        for (x, first, second) in labels {
            g.draw_text(
                caption,
                Point::from_xy(*x, first_baseline),
                first,
                Justification::Center,
            )?;
            g.draw_text(
                caption,
                Point::from_xy(*x, first_baseline - 18.0),
                second,
                Justification::Center,
            )?;
        }
        Ok(())
    }
}

/// Opens the plugin window. If the window doesn't already exist, it gets created and its
/// art assets are loaded at this time.
fn open_window(shared: &RefCell<Option<WindowRef>>) {
    if let Some(window) = shared.borrow().as_ref() {
        // Both calls, because `bring_to_front` only re-stacks a window that is already
        // shown: after the user has closed it, only the visibility call brings it back.
        window.set_visible(true);
        window.bring_to_front();
        return;
    }
    debugln!("[window_panel_graphics] loading art assets and creating window");
    // Art and font before the window, so the delegate is handed something finished and its
    // callback never touches a disk or a decoder.
    let font = match load_font() {
        Ok(font) => Some(font),
        Err(error) => {
            debugln!("[window_panel_graphics] no font: {error}");
            None
        }
    };
    let art = match load_art() {
        Ok(art) => Some(art),
        Err(error) => {
            debugln!("[window_panel_graphics] no atlas: {error}");
            None
        }
    };
    let window = match Window::new_panel_graphics(
        window_rect(),
        WindowLayer::FloatingWindows,
        WindowDecorations::RoundRectangle,
        PanelArt { font, art },
    ) {
        Ok(window) => window,
        Err(error) => {
            debugln!("[window_panel_graphics] failed to create window {error}");
            return;
        }
    };
    if let Err(error) = window.set_title("Rust Example Panel Graphics") {
        debugln!("[window_panel_graphics] could not set the title: {error}");
    }
    window.set_visible(true);
    *shared.borrow_mut() = Some(window);
}

struct PanelWindowPlugin {
    /// The menu, held so it is not dropped and uninstalled again.
    _menu: Menu,
    /// The window, kept alive by the plugin. Dropping this is what closes it.
    _window: Rc<RefCell<Option<WindowRef>>>,
}

impl Plugin for PanelWindowPlugin {
    type Error = xplm::window::Error;

    fn start() -> Result<Self, Self::Error> {
        // Create the shared window Rc on which the menu callback will operate. Our plugin
        // will hold the main reference to the window. When we get unloaded, the menu and
        // our plugin get dropped, so that's the latest the window and its art gets released.
        let window: Rc<RefCell<Option<WindowRef>>> = Default::default();
        let menu = Menu::new("Panel Graphics Window Example").unwrap();
        let shared = Rc::clone(&window);
        menu.add_child(
            ActionItem::new("Show Test Window", move |_item: &ActionItem| {
                open_window(&shared);
            })
            .unwrap(),
        );
        menu.add_to_plugins_menu();

        Ok(PanelWindowPlugin {
            _menu: menu,
            _window: window,
        })
    }

    fn info(&self) -> PluginInfo {
        PluginInfo {
            name: String::from("Rust XPLM Panel Graphics Window Example"),
            signature: String::from("com.kiselkov.xplm.examples.window_panel_graphics"),
            description: String::from(
                "Draws a window with the 4.4 panel-graphics toolkit: two atlas images, from \
                 embedded bytes and from a PNG on disk, at several sizes and turns, plus text",
            ),
        }
    }
}

xplane_plugin!(PanelWindowPlugin);
