//! A web page in a plugin window, opened from an item in the Plugins menu.
//!
//! The delegate is empty on purpose. A browser window's delegate has the page's load lifecycle
//! and nothing else. Notably, browser windows do not offer input event interception for the
//! delegate. If you want to intercept input events, you will need to utilize JavaScript inside
//! of the browser engine to call into your custom functions which you can register via
//! [`xplm::window::Window::add_js_function()`].
//!
//! Everything else is one call each. `Window::new_browser` makes the window, `set_url` starts
//! the load, `set_visible` shows it, and dropping the `WindowRef` destroys it. The example keeps
//! the window after the first click, so the page loads once and a second click on the menu item
//! only raises the window that is already there; nothing here can close it before the plugin
//! unloads, because a browser window has no close button of its own.
extern crate xplm;

use std::cell::RefCell;
use std::rc::Rc;

use xplm::geometry::Rect;
use xplm::menu::{ActionItem, Menu};
use xplm::plugin::{Plugin, PluginInfo};
use xplm::window::{BrowserWindowDelegate, Window, WindowDecorations, WindowLayer, WindowRef};
use xplm::{debugln, xplane_plugin};

/// The page to open. X-Plane gives this straight to its web view.
const PAGE: &str = "https://www.google.com";

/// The caption on the window's title bar, which X-Plane draws because this example asks for its
/// standard decorations.
const TITLE: &str = "Rust Example Browser";

/// The window's position and size. Coordinates are screen coordinates with their origin at the
/// bottom left, so the top edge is the larger of the two vertical numbers.
fn geometry() -> Rect<i32> {
    Rect::from_left_top_right_bottom(200, 900, 880, 380)
}

/// What this window reports back to the plugin: nothing at all. A web view draws itself, so there
/// is no frame to paint, and the load hooks below are left at their defaults.
struct Page;

impl BrowserWindowDelegate for Page {}

/// Opens the page, or raises it if it is already open.
fn open_page(window: &mut Option<WindowRef>) -> Result<(), xplm::window::Error> {
    if let Some(window) = window {
        // The load already happened. Without this the window stays behind whatever the user
        // clicked on since.
        window.set_visible(true);
        window.bring_to_front();
        return Ok(());
    }

    let new_window = Window::new_browser(
        geometry(),
        WindowLayer::FloatingWindows,
        WindowDecorations::RoundRectangle,
        Page,
    )?;
    // Every window is created with no page, and pointing it at one is a separate decision.
    // This example needs no `xplane.*` functions, so it navigates straight away; a window
    // that does registers its functions first - X-Plane accepts them only before the first
    // URL is loaded.
    new_window.set_url(PAGE)?;
    // Calling these straight away is safe: X-Plane queues the load, so a browser window is usable
    // from the moment it is created rather than from the moment its page arrives.
    new_window.set_visible(true);
    if let Err(e) = new_window.set_title(TITLE) {
        debugln!("[window_browser] could not set the title: {e}");
    }
    *window = Some(new_window);
    Ok(())
}

struct BrowserWindowPlugin {
    /// The menu, held so it is not dropped and uninstalled again.
    _menu: Menu,
    /// The window, kept alive by the plugin. Dropping this is what closes the page.
    _window: Rc<RefCell<Option<WindowRef>>>,
}

impl Plugin for BrowserWindowPlugin {
    type Error = std::convert::Infallible;

    fn start() -> Result<Self, Self::Error> {
        let window = Rc::new(RefCell::new(None));

        let menu = Menu::new("Browser Window Example").unwrap();
        let shared = Rc::clone(&window);
        menu.add_child(
            ActionItem::new("Open Google", move |_item: &ActionItem| {
                if let Err(e) = open_page(&mut shared.borrow_mut()) {
                    debugln!("[window_browser] could not open the page: {e}");
                }
            })
            .unwrap(),
        );
        menu.add_to_plugins_menu();

        Ok(BrowserWindowPlugin {
            _menu: menu,
            _window: window,
        })
    }

    fn info(&self) -> PluginInfo {
        PluginInfo {
            name: String::from("Rust XPLM Browser Window Example"),
            signature: String::from("com.kiselkov.xplm.examples.window_browser"),
            description: String::from(
                "Opens https://www.google.com in a browser window from the Plugins menu, \
                 leaving its input hooks at their defaults",
            ),
        }
    }
}

xplane_plugin!(BrowserWindowPlugin);
