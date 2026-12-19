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
//!
//! Two things keep the example end-to-end runnable. The page - `examples/assets/checklist.html`,
//! copied into the plugin's folder when the plugin is deployed - is located at runtime from the
//! plugin's own path instead of a hardcoded one, and a Plugins menu item shows the device as a
//! floating window within the simulator, because a created device with no popup open is a device
//! no one can see.
//!
//! The page never touches `xplane.*` on its own: X-Plane does not guarantee the namespace by the
//! time the page's scripts run, so the delegate's `page_finished` returns a call to the page's
//! own `start()` - navigation complete, all namespaces created is the only 100%-supported moment
//! the namespace can be relied upon - and the crate injects it.
extern crate xplm;

use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;

use xplm::avionics::{
    Avionics, Browser, BrowserCreateOptions, BrowserLoad, Created, DeviceGeometry,
};
use xplm::command::{CommandHandler, OwnedCommand};
use xplm::geometry::{Point, Size};
use xplm::menu::{ActionItem, Menu};
use xplm::plugin::management::this_plugin;
use xplm::plugin::{Plugin, PluginInfo};
use xplm::{debugln, xplane_plugin};

/// The id this device is registered under. A web view is a device like any other, so it has one,
/// and an aircraft's `ATTR_cockpit_device` directive can name it just as it would a device this
/// plugin draws itself.
const DEVICE_ID: &str = "org.samcrow.xplm.example.checklist";

/// The command whose key binding reloads the page.
const COMMAND: &str = "rust-xplm/example/checklist_reload";

/// The page's URL, or `None` when the page cannot be found.
///
/// X-Plane gives the URL straight to its web view and does not document how a relative
/// `file://` path is resolved, so the only form this example can promise works is an absolute
/// one - and an absolute one has to be built at runtime, because where the plugin folder lives
/// differs per machine. `Plugin::path()` reports the absolute path of this plugin's binary
/// inside `Resources/plugins/<PLUGIN_NAME>/{win,lin,mac}_x64/`, so the page ships one level
/// above that, in the `<PLUGIN_NAME>` folder: `examples/assets/checklist.html` in this repo,
/// copied into place when the plugin is deployed.
fn page_url() -> Option<String> {
    let html = this_plugin()
        .path()
        .parent() // the {win,lin,mac}_x64 folder
        .and_then(Path::parent) // the <PLUGIN_NAME> folder
        .map(|folder| folder.join("checklist.html"))?;
    if !html.is_file() {
        debugln!(
            "[avionics_browser] no checklist.html at {}; the device will come up with no page",
            html.display()
        );
        return None;
    }
    let url = file_url(&html);
    debugln!("[avionics_browser] will show {url}");
    Some(url)
}

/// Builds a `file://` URL from a filesystem path.
///
/// Backslashes become forward slashes, and everything outside the URL's unreserved set is
/// percent-encoded - spaces above all, since plenty of X-Plane installs live in a folder with
/// one.
fn file_url(path: &Path) -> String {
    let mut url = String::from("file:///");
    let path = path.to_string_lossy().replace('\\', "/");
    // A Windows path starts at a drive letter, so it needs the slash that makes the URL
    // `file:///C:/...`; a Unix path's own leading slash already fills that slot.
    let path = path.strip_prefix('/').unwrap_or(&path);
    for c in path.chars() {
        match c {
            '/' | '-' | '.' | '_' | '~' | 'a'..='z' | 'A'..='Z' | '0'..='9' => url.push(c),
            c => {
                let mut encoded = [0u8; 4];
                for byte in c.encode_utf8(&mut encoded).as_bytes() {
                    url.push_str(&format!("%{byte:02X}"));
                }
            }
        }
    }
    url
}

/// What the page has done recently, shared with the command handler below.
///
/// The delegate is the only thing that learns about a load, so a plugin that wants to act on one
/// (retry it, show something else) has to share state out of the delegate the same way it would
/// from a draw callback.
#[derive(Clone)]
struct LastLoad {
    succeeded: Rc<Cell<bool>>,
}

impl Default for LastLoad {
    fn default() -> Self {
        // Deliberately not derived: `false` would make the very first reload report a failure
        // that never happened. "No failure known" is the honest starting state - a load that
        // fails marks it through the delegate, and every reload attempt resets it.
        Self {
            succeeded: Rc::new(Cell::new(true)),
        }
    }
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
    fn page_finished(&mut self, url: &str) -> Option<String> {
        // Deliberately not treated as success: the SDK says a page that rendered an HTTP error -
        // a server's 404 page - finishes loading just the same.
        debugln!("[avionics_browser] {url} finished loading");

        // Navigation is complete, and per X-Plane's developers this is the moment the page's
        // `xplane` namespace is guaranteed to exist - all namespaces are created by now, and no
        // page-side event, `load` included, can promise that. So the script the delegate
        // returns drives the page's initialization: a call to the page's own `start()`, which
        // the crate injects. The `typeof` guard keeps a finished navigation on a page without
        // a `start` - a link clicked inside the web view, say - from throwing in the VM.
        Some("if (typeof start === 'function') start();".to_string())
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
        // The attempt starts over: if this load fails, the delegate marks it again, and a load
        // that succeeds simply leaves the flag true.
        self.last.succeeded.set(true);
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
    /// The menu, held so it is not dropped and uninstalled again. Its item's handler holds a
    /// reference of its own to the device it shows.
    _menu: Menu,
}

impl Plugin for BrowserPlugin {
    type Error = xplm::avionics::Error;

    fn start() -> Result<Self, Self::Error> {
        let last = LastLoad::default();

        // A web view is made, never customized: there is no `customize_browser`, because the SDK
        // allows browser content only for a device created here. The options ask for a screen and
        // a bezel like any other created device - X-Plane renders the page across the bezel and
        // samples the screen rectangle out of it - plus whether the popup's buttons sit outside
        // the bezel.
        //
        // There is no page to give them: every web view is created pageless, and X-Plane rejects
        // an `add_js_function` registration once the device has started navigating. The device is
        // navigated below, once the names the page will call are all registered.
        let mut device = Avionics::create_browser(
            &BrowserCreateOptions {
                geometry: DeviceGeometry {
                    screen: Size::from_wh(480, 320),
                    bezel: Size::from_wh(520, 360),
                    screen_offset: Point::from_xy(20, 20),
                },
                window_with_chrome: true,
                device_id: DEVICE_ID.to_string(),
                device_name: "Rust Example Checklist".to_string(),
            },
            Checklist { last: last.clone() },
        )?;
        debugln!(
            "[avionics_browser] created {} named {:?}",
            device.device_id(),
            device.device_name()
        );

        // The page's side of the pairing. In `examples/assets/checklist.html`:
        //
        // ```js
        // xplane.altitude({}).then((json) => { /* json IS {"alt":3600}, not a string */ });
        // xplane.log(JSON.stringify({ line: "checklist: 2 of 4" }));  // answers null
        // ```
        //
        // Each name runs the closure registered for it, so nothing here has to work out which one
        // the page called; the answer has to be valid JSON, and `None` resolves the page's Promise
        // to `null`. Both are registered before the handle is shared, because registering is the
        // one page operation that needs the handle to itself.
        device.add_js_function("altitude", |_avionics, json| {
            debugln!("[avionics_browser] altitude coming in: {json}");
            Some(r#"{"alt":3600}"#.to_string())
        })?;
        device.add_js_function("log", |_avionics, json| {
            debugln!("[avionics_browser] the page said {json}");
            None
        })?;

        let device = Rc::new(device);

        // Every name the page will call now exists, so the page itself can be queued. `set_url`
        // navigates exactly as the url option would have, and is safe this early: X-Plane queues
        // the load and applies it once the web view is ready. When that load finishes, the
        // delegate's `page_finished` returns a call to the page's `start()`, which the crate
        // injects - the only moment the page's `xplane.*` calls are guaranteed to have a
        // namespace to land in.
        if let Some(url) = page_url() {
            device.set_url(url)?;
        }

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

        // A created device with no popup open is a device no one can see, so the Plugins menu
        // gets an item that shows this one as a floating window within the simulator. `pop_out`
        // would take it the other way - out of X-Plane entirely, as a top-level OS window -
        // which is not what this example is after.
        let menu = Menu::new("Avionics Browser Example").unwrap();
        let device_for_menu = Rc::clone(&device);
        menu.add_child(
            ActionItem::new("Show Checklist", move |_item: &ActionItem| {
                device_for_menu.set_popup_visible(true);
            })
            .unwrap(),
        );
        menu.add_to_plugins_menu();

        Ok(BrowserPlugin {
            _device: device,
            _command: command,
            _menu: menu,
        })
    }

    fn info(&self) -> PluginInfo {
        PluginInfo {
            name: String::from("Rust XPLM Avionics Browser Example"),
            signature: String::from("org.samcrow.xplm.examples.avionics_browser"),
            description: String::from(
                "Creates a web-view device, answers its page's xplane.* calls, shows it as a \
                 floating window from a Plugins menu item, and reloads it from a command",
            ),
        }
    }
}

xplane_plugin!(BrowserPlugin);
