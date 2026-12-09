//! A web view as an avionics device: a page X-Plane loads, and two functions the page can call.
//!
//! The interesting part is how little there is. Creating the device, adding the JavaScript
//! functions and popping the whole thing out into a window are the same three calls for any
//! content type - this is `Avionics<Created, Browser>`, and `pop_out` works on it exactly as it
//! does on a device drawn with GL. What a browser device *cannot* do is the other half of the
//! design: there is no draw or input callback to implement, because X-Plane renders the page, so
//! `ScreenDraw` and `DeviceInput` are not here, and the delegate has the page's lifecycle only.
//!
//! A function is registered per name and arrives at your closure as JSON, so `xplane.altitude()`
//! and `xplane.log(message)` below are ordinary Rust closures capturing ordinary Rust state. The
//! page's side of that pairing is in the comment on the delegate: `xplane.log(JSON.stringify({
//! message: "…" }))`, since the SDK does not unpack arguments for you.
extern crate xplm;

use std::cell::Cell;
use std::rc::Rc;

use xplm::avionics::{
    Avionics, Browser, BrowserCreateOptions, BrowserLoad, Created, DeviceGeometry,
};
use xplm::command::{CommandHandler, OwnedCommand};
use xplm::geometry::{Point, Size};
use xplm::plugin::{Plugin, PluginInfo};
use xplm::{debugln, xplane_plugin};

/// The id this device is registered under. A web view is a device like any other, so it has one,
/// and an aircraft's `ATTR_cockpit_device` directive can name it just as it would a device this
/// plugin draws itself.
const DEVICE_ID: &str = "org.samcrow.xplm.example.checklist";

/// The command whose key binding reloads the page.
const COMMAND: &str = "org.samcrow.xplm.example.checklist_reload";

/// The page to show. X-Plane gives this straight to its web view, and does not document how a
/// relative `file://` path is resolved, so an absolute one is the only form this example can
/// promise works. Ship the page inside the plugin folder and change this to point at it.
const PAGE: &str = "file:///X-Plane/plugins/RustXPLM/avionics_browser/checklist.html";

/// What the page has done recently, shared with the command handler below.
///
/// The delegate is the only thing that learns about a load, so a plugin that wants to act on one
/// (retry it, show something else) has to share state out of the delegate the same way it would
/// from a draw callback.
#[derive(Clone, Default)]
struct LastLoad {
    succeeded: Rc<Cell<bool>>,
}

/// The page's lifecycle, which is the whole of what a delegate for a web view gets.
///
/// There is no drawing here and no pointer: X-Plane renders the page over the device's bezel and
/// the web view takes clicks and keystrokes itself. And a page's `xplane.<name>(json)` calls are
/// not here either - they are the closures registered by name in `start`, which is what lets a
/// device answer several names and know which one the page used.
struct Checklist {
    last: LastLoad,
}

impl BrowserLoad for Checklist {
    fn page_finished(&mut self, url: &str) {
        // Deliberately not treated as success: the SDK says a page that rendered an HTTP error -
        // a server's 404 page - finishes loading just the same.
        debugln!("[avionics_browser] {url} finished loading");
    }

    fn page_failed(&mut self, url: &str, error: Option<&str>) {
        self.last.succeeded.set(false);
        // `None` is X-Plane saying it has no description, which is not the same as an empty one.
        debugln!(
            "[avionics_browser] {url} failed: {}",
            error.unwrap_or("no description from X-Plane")
        );
    }
}

/// The command's handler: reload the page, ignoring whatever X-Plane cached.
struct Reload {
    device: Rc<Avionics<Created, Browser>>,
    last: LastLoad,
}

impl CommandHandler for Reload {
    fn command_begin(&mut self) {
        if !self.last.succeeded.get() {
            debugln!("[avionics_browser] last load failed; retrying with the cache ignored");
        }
        // `refresh` takes the shift-reload choice by name, because that is the one option the
        // SDK's call has.
        self.device.refresh(true);
    }
}

struct BrowserPlugin {
    /// The device, shared with the command handler and otherwise held for ownership alone.
    /// Releasing the last reference destroys it, as for any device this plugin created.
    _device: Rc<Avionics<Created, Browser>>,
    _command: Option<OwnedCommand>,
}

impl Plugin for BrowserPlugin {
    type Error = xplm::avionics::Error;

    fn start() -> Result<Self, Self::Error> {
        let last = LastLoad::default();

        // A web view is made, never customized: there is no `customize_browser`, because the SDK
        // allows browser content only for a device created here. The options ask for a screen and
        // a bezel like any other created device - X-Plane renders the page across the bezel and
        // samples the screen rectangle out of it - plus a page to start on and whether the
        // popup's buttons sit outside the bezel.
        let mut device = Avionics::create_browser(
            &BrowserCreateOptions {
                geometry: DeviceGeometry {
                    screen: Size::from_wh(480, 320),
                    bezel: Size::from_wh(520, 360),
                    screen_offset: Point::from_xy(20, 20),
                },
                url: Some(PAGE.to_string()),
                window_with_chrome: true,
                device_id: DEVICE_ID.to_string(),
                device_name: "Rust Example Checklist".to_string(),
            },
            Checklist { last: last.clone() },
        )?;
        debugln!(
            "[avionics_browser] created {} showing {:?}",
            device.device_id(),
            device.device_name()
        );

        // The page's side of the pairing. In the shipped `checklist.html`:
        //
        // ```html
        // <script>
        //   xplane.altitude({}).then((json) => { /* {"alt":3600} */ });
        //   xplane.log({"line": "flaps set"});  // answers null
        // </script>
        // ```
        //
        // Each name runs the closure registered for it, so nothing here has to work out which one
        // the page called; the answer has to be valid JSON, and `None` resolves the page's Promise
        // to `null`. Both are registered before the handle is shared, because registering is the
        // one page operation that needs the handle to itself.
        device.add_js_function("altitude", |_avionics, _json| {
            Some(r#"{"alt":3600}"#.to_string())
        })?;
        device.add_js_function("log", |_avionics, json| {
            debugln!("[avionics_browser] the page said {json}");
            None
        })?;

        let device = Rc::new(device);

        // A browser device has no `needs_drawing`, for the obvious reason: there is no frame of
        // ours to ask for. The command below is the plugin driving the page instead.
        let command = match OwnedCommand::new(
            COMMAND,
            "Reload the Rust example checklist",
            Reload {
                device: Rc::clone(&device),
                last,
            },
        ) {
            Err(e) => {
                debugln!("[avionics_browser] command not registered: {}", e);
                None
            }
            Ok(command) => Some(command),
        };

        Ok(BrowserPlugin {
            _device: device,
            _command: command,
        })
    }

    fn info(&self) -> PluginInfo {
        PluginInfo {
            name: String::from("Rust XPLM Avionics Browser Example"),
            signature: String::from("org.samcrow.xplm.examples.avionics_browser"),
            description: String::from(
                "Creates a web-view device, answers its page's xplane.* calls, and reloads it \
                 from a command",
            ),
        }
    }
}

xplane_plugin!(BrowserPlugin);
