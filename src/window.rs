use std::cell::RefCell;
use std::ffi::CString;
use std::ops::Deref;
use std::os::raw::*;
use std::ptr;
use std::{ffi::NulError, mem};

use xplm_sys::XPLMWindowID;

use crate::avionics::EventDisposition;
use crate::debugln;
#[cfg(feature = "xplm440")]
use crate::js::{add_js_function_common, JsHandlerEnvironment, JsRegistrations};
#[cfg(feature = "xplm440")]
use crate::panel::{GraphicsContext, Unrotated};
#[cfg(feature = "xplm440")]
use crate::utils::{optional_text, text_or_empty};

use super::geometry::{Point, Rect};
use super::internal::SameThread;

/// Cursor states that windows and cockpit devices can apply
#[derive(Debug, Default, Copy, Clone, Hash, Eq, PartialEq)]
pub enum Cursor {
    /// X-Plane draws the default cursor
    #[default]
    Default,
    /// X-Plane draws an arrow cursor (not any other cursor type)
    Arrow,
    /// X-Plane hides the cursor. The plugin should draw its own cursor.
    None,
}

impl Cursor {
    /// Converts this cursor into an XPLMCursorStatus
    pub(crate) fn as_xplm(&self) -> xplm_sys::XPLMCursorStatus {
        match *self {
            Cursor::Default => xplm_sys::xplm_CursorDefault as xplm_sys::XPLMCursorStatus,
            Cursor::Arrow => xplm_sys::xplm_CursorArrow as xplm_sys::XPLMCursorStatus,
            Cursor::None => xplm_sys::xplm_CursorHidden as xplm_sys::XPLMCursorStatus,
        }
    }
}

/// Trait for things that can define the behavior of a window.
///
/// This delegate is used with [`Window::new()`] and [`Window::new_custom()`], both of which
/// assume that drawing is done with the classic OpenGL rendering stack.
pub trait WindowDelegate: 'static {
    /// Draws this window using classic OpenGL API calls.
    fn draw(&mut self, window: &Window);
    /// Handles a keyboard event
    ///
    /// The default implementation does nothing
    fn keyboard_event(&mut self, _window: &Window, _event: KeyEvent) {}
    /// Handles a mouse event
    ///
    /// Return false to consume the event or true to propagate it.
    ///
    /// The default implementation does nothing and allows the event to propagate.
    fn mouse_event(&mut self, _window: &Window, _event: MouseEvent) -> bool {
        true
    }
    /// Handles a right-click event
    ///
    /// Return false to consume the event or true to propagate it.
    ///
    /// The default implementation does nothing and allows the event to propagate.
    fn right_mouse_event(&mut self, _window: &Window, _event: MouseEvent) -> bool {
        true
    }
    /// Handles a scroll event
    ///
    /// Return false to consume the event or true to propagate it.
    ///
    /// The default implementation does nothing and allows the event to propagate.
    fn scroll_event(&mut self, _window: &Window, _event: ScrollEvent) -> bool {
        true
    }
    /// Tells X-Plane what cursor to draw over a section of the window
    ///
    /// The default implementation allows X-Plane to draw the default cursor.
    fn cursor(&mut self, _window: &Window, _position: Point<i32>) -> Cursor {
        Cursor::Default
    }
}

/// Trait for things that can define the drawing of an OpenGL window.
///
/// Used with [`Window::new_opengl()`]. Input and cursor hooks come from [`WindowEvents`], which
/// must be implemented as well.
pub trait OpenGLWindowDelegate: WindowEvents {
    /// Draws this window using classic OpenGL API calls.
    fn draw(&mut self, window: &Window);
}

/// Trait for things that can define the drawing of a panel-graphics window.
///
/// Used with [`Window::new_panel_graphics()`], where drawing uses the panel graphics operations
/// introduced in XPLM 4.4.0. Input and cursor hooks come from [`WindowEvents`], which must be
/// implemented as well.
#[cfg(feature = "xplm440")]
pub trait PanelGraphicsWindowDelegate: WindowEvents {
    /// Draws this window using the modern panel graphics API.
    fn draw(&mut self, _window: &Window, _g: &mut GraphicsContext<'_, Unrotated>);
}

/// Trait for things that can define the behavior of a browser window.
///
/// Used with [`Window::new_browser()`], where X-Plane draws the window with its CEF browser
/// engine, so there is no `draw()` method. Page loading hooks report the page finishing or
/// failing to load.
///
/// <div class="warning">
///
/// Browser windows do not provide input event hooks, because as soon as the page loads,
/// the CEF web view takes over all input handling, including mouse, cursor and keyboard
/// events. If you want to intercept user input, you will need to write your own input hooks
/// using JavaScript to run inside of the browser engine, which then call into custom JS
/// functions which you register via [`Window::add_js_function()`] - and X-Plane accepts those
/// only before the first URL is loaded, so create the window, register the functions, and only
/// then point it at its page with [`Window::set_url()`].
///
/// </div>
#[cfg(feature = "xplm440")]
pub trait BrowserWindowDelegate: 'static {
    /// The page's main frame finished loading.
    ///
    /// This is **not** a success guarantee: X-Plane is explicit that a page rendering an
    /// HTTP error response - a server's 404 page, for instance - "finishes" here too.
    /// [`BrowserWindowDelegate::page_failed`] is the authoritative signal that a navigation
    /// failed. A page that needs its own HTTP status has to report it from JavaScript, through
    /// one of this window's `xplane.*` functions.
    ///
    /// Returning `Some(script)` injects that JavaScript into the page once this callback
    /// returns. A finished navigation is the only moment X-Plane guarantees the page's
    /// `xplane.*` namespace, so the return value is how a plugin drives the page's
    /// initialization: the page defines its own start-up function, and this callback returns
    /// a call to it. A script containing a NUL byte cannot be injected, and the refusal is
    /// reported to Log.txt.
    fn page_finished(&mut self, _window: &Window, _url: &str) -> Option<String> {
        None
    }

    /// A navigation failed at the network level: bad URL, host unreachable, TLS failure,
    /// missing file. `error` describes it and may be absent.
    ///
    /// A failure can still be followed by [`BrowserWindowDelegate::page_finished`], for a
    /// substitute error page, which is why this rather than that is the signal to act on.
    fn page_failed(&mut self, _window: &Window, _url: &str, _error: Option<&str>) {}
}

/// The input and cursor hooks that OpenGL and panel graphics window content types share.
///
/// <div class="warning">
///
/// A browser window cannot intercept input events directly. See `BrowserWindowDelegate` for
/// more details.
///
/// </div>
pub trait WindowEvents: 'static {
    /// Handles a keyboard event
    ///
    /// The default implementation does nothing
    fn keyboard_event(&mut self, _window: &Window, _event: KeyEvent) {}
    /// Handles a mouse event
    ///
    /// The default implementation does nothing and allows the event to propagate.
    fn mouse_event(&mut self, _window: &Window, _event: MouseEvent) -> EventDisposition {
        EventDisposition::Propagate
    }
    /// Handles a right-click event
    ///
    /// The default implementation does nothing and allows the event to propagate.
    fn right_mouse_event(&mut self, _window: &Window, _event: MouseEvent) -> EventDisposition {
        EventDisposition::Propagate
    }
    /// Handles a scroll event
    ///
    /// The default implementation does nothing and allows the event to propagate.
    fn scroll_event(&mut self, _window: &Window, _event: ScrollEvent) -> EventDisposition {
        EventDisposition::Propagate
    }
    /// Tells X-Plane what cursor to draw over a section of the window
    ///
    /// The default implementation allows X-Plane to draw the default cursor.
    fn cursor(&mut self, _window: &Window, _position: Point<i32>) -> Cursor {
        Cursor::Default
    }
}

/// A reference to a window
pub struct WindowRef {
    /// The window
    window: Box<Window>,
}

impl Deref for WindowRef {
    type Target = Window;
    fn deref(&self) -> &Self::Target {
        self.window.deref()
    }
}

/// Defines what layer the window should be positioned in.
/// The default is to create a floating window.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash)]
pub enum WindowLayer {
    FlightOverlay = xplm_sys::xplm_WindowLayerFlightOverlay as _,
    #[default]
    FloatingWindows = xplm_sys::xplm_WindowLayerFloatingWindows as _,
    Modal = xplm_sys::xplm_WindowLayerModal as _,
    GrowlNotifications = xplm_sys::xplm_WindowLayerGrowlNotifications as _,
}

/// Defines what decorations should be applied to the window.
/// The default is to use X-Plane's native rounded window title bar.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash)]
pub enum WindowDecorations {
    None = xplm_sys::xplm_WindowDecorationNone as _,
    #[default]
    RoundRectangle = xplm_sys::xplm_WindowDecorationRoundRectangle as _,
    SelfDecorated = xplm_sys::xplm_WindowDecorationSelfDecorated as _,
    SelfDecoratedResizable = xplm_sys::xplm_WindowDecorationSelfDecoratedResizable as _,
}

#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash)]
pub enum WindowPositioningMode {
    #[default]
    Free = xplm_sys::xplm_WindowPositionFree as _,
    CenterOnMonitor = xplm_sys::xplm_WindowCenterOnMonitor as _,
    FullScreenOnMonitor = xplm_sys::xplm_WindowFullScreenOnMonitor as _,
    FullScreenOnAllMonitors = xplm_sys::xplm_WindowFullScreenOnAllMonitors as _,
    PopOut = xplm_sys::xplm_WindowPopOut as _,
    Vr = xplm_sys::xplm_WindowVR as _,
}

/// Defines what type of content and drawing is performed in the window,
/// and holds the associated delegate
enum WindowContentType {
    /// Window content is drawn using OpenGL (the classic X-Plane drawing method)
    OpenGL(Box<dyn OpenGLWindowDelegate>),
    #[cfg(feature = "xplm440")]
    /// Window content is drawn using the panel graphics API (requires the "xplm440" feature)
    PanelGraphics(Box<dyn PanelGraphicsWindowDelegate>),
    #[cfg(feature = "xplm440")]
    /// The window contains a CEF browser session, which does its own drawing (requires the
    /// `xplm440` feature)
    Browser(Box<dyn BrowserWindowDelegate>),
}

#[cfg(feature = "xplm440")]
impl WindowContentType {
    /// The SDK's content-type value for this window.
    fn as_xplm(&self) -> i32 {
        match self {
            WindowContentType::OpenGL(_) => xplm_sys::xplm_WindowContentTypeOpenGL as i32,
            WindowContentType::PanelGraphics(_) => {
                xplm_sys::xplm_WindowContentTypePanelGraphics as i32
            }
            WindowContentType::Browser(_) => xplm_sys::xplm_WindowContentTypeBrowser as i32,
        }
    }
    /// The draw callback to offer X-Plane. A browser window paints nothing, so it gets none.
    fn window_draw_func(&self) -> Option<unsafe extern "C" fn(XPLMWindowID, *mut c_void)> {
        match self {
            WindowContentType::OpenGL(_) | WindowContentType::PanelGraphics(_) => Some(window_draw),
            WindowContentType::Browser(_) => None,
        }
    }
    /// The load-finished callback to offer X-Plane, which only a browser window gets.
    fn page_finished_hook(
        &self,
    ) -> Option<unsafe extern "C" fn(XPLMWindowID, *const c_char, *mut c_void)> {
        match self {
            WindowContentType::OpenGL(_) | WindowContentType::PanelGraphics(_) => None,
            WindowContentType::Browser(_) => Some(page_finished_hook),
        }
    }
    /// The load-error callback to offer X-Plane, which only a browser window gets.
    fn page_failed_hook(
        &self,
    ) -> Option<unsafe extern "C" fn(XPLMWindowID, *const c_char, *const c_char, *mut c_void)> {
        match self {
            WindowContentType::OpenGL(_) | WindowContentType::PanelGraphics(_) => None,
            WindowContentType::Browser(_) => Some(page_failed_hook),
        }
    }
}

#[cfg(not(feature = "xplm440"))]
impl WindowContentType {
    /// The draw callback to offer X-Plane. Without `xplm440` every window draws with OpenGL.
    fn window_draw_func(&self) -> Option<unsafe extern "C" fn(XPLMWindowID, *mut c_void)> {
        Some(window_draw)
    }
}

/// A basic window that may appear on the screen
///
/// A window has a position and size, but no appearance. Plugins must draw in their draw callbacks
/// to make windows appear.
pub struct Window {
    /// The window ID
    id: XPLMWindowID,
    /// The type of content and drawing this window does
    content_type: RefCell<WindowContentType>,
    // Cached discriminator so that accessor methods never touch content_type, which is borrowed
    // mutably while any delegate callback from X-Plane is in flight. Do not refactor away.
    #[cfg(feature = "xplm440")]
    browser: bool,
    #[cfg(feature = "xplm440")]
    js_functions: RefCell<JsRegistrations>,
    // Debug-build guard: this handle's release must run on the thread that
    // created it. See `internal::SameThread`.
    created_on: SameThread,
}

impl Window {
    /// Handles the common call to XPLMCreateWindowEx for all the various window content types
    fn new_for_content_type(
        geometry: Rect<i32>,
        layer: WindowLayer,
        decorations: WindowDecorations,
        window: &mut Window,
    ) -> Result<(), Error> {
        let window_ptr: *mut Window = window;
        // Caution re: `window.content_type.borrow()` do not hoist and do not make any of
        // them borrow_mut().
        let mut window_info = xplm_sys::XPLMCreateWindow_t {
            structSize: mem::size_of::<xplm_sys::XPLMCreateWindow_t>() as _,
            left: geometry.left(),
            top: geometry.top(),
            right: geometry.right(),
            bottom: geometry.bottom(),
            visible: 0,
            drawWindowFunc: window.content_type.borrow().window_draw_func(),
            handleMouseClickFunc: Some(window_mouse),
            handleKeyFunc: Some(window_key),
            handleCursorFunc: Some(window_cursor),
            handleMouseWheelFunc: Some(window_scroll),
            refcon: window_ptr as *mut _,
            decorateAsFloatingWindow: decorations as _,
            layer: layer as _,
            handleRightClickFunc: Some(window_right_mouse),
            #[cfg(feature = "xplm440")]
            contentType: window.content_type.borrow().as_xplm(),
            #[cfg(feature = "xplm440")]
            browserLoadFinishedFunc: window.content_type.borrow().page_finished_hook(),
            #[cfg(feature = "xplm440")]
            browserLoadErrorFunc: window.content_type.borrow().page_failed_hook(),
        };
        let id = unsafe { xplm_sys::XPLMCreateWindowEx(&mut window_info) };
        if id.is_null() {
            return Err(Error::CreateWindowFailed);
        }
        window.id = id;
        Ok(())
    }

    #[deprecated(
        since = "0.5.0",
        note = "use [`Window::new_opengl()`] instead; this panics if creating the window fails"
    )]
    /// Creates a new window with the provided geometry and returns a reference to it.
    /// The window is created in the [`WindowLayer::FloatingWindows`] layer and with
    /// [`WindowDecorations::None`] matching the legacy behavior of this method.
    /// The window is initially not visible.
    ///
    /// # Panics
    ///
    /// If creating the window fails for whatever reason, this function will panic.
    /// Use [`Window::new_opengl()`] for a version that returns an error instead.
    #[allow(clippy::new_ret_no_self)]
    pub fn new<R: Into<Rect<i32>>, D: WindowDelegate>(geometry: R, delegate: D) -> WindowRef {
        let delegate = ClassicDelegateAdapter {
            delegate: Box::new(delegate),
        };
        Self::new_opengl(
            geometry,
            WindowLayer::FloatingWindows,
            WindowDecorations::None,
            delegate,
        )
        .unwrap_or_else(|e| {
            panic!("Error creating window and this method cannot return errors: {e}")
        })
    }

    #[deprecated(
        since = "0.5.0",
        note = "use [`Window::new_opengl()`] instead; this panics if creating the window fails"
    )]
    /// Creates a new window with the provided `geometry`, window `layer` and `decorations`
    /// and returns a reference to it. The window is initially not visible.
    ///
    /// # Panics
    ///
    /// If creating the window fails for whatever reason, this function will panic.
    /// Use [`Window::new_opengl()`] for a version that returns an error instead.
    pub fn new_custom<R: Into<Rect<i32>>, D: WindowDelegate>(
        geometry: R,
        layer: WindowLayer,
        decorations: WindowDecorations,
        delegate: D,
    ) -> WindowRef {
        let delegate = ClassicDelegateAdapter {
            delegate: Box::new(delegate),
        };
        Self::new_opengl(geometry, layer, decorations, delegate).unwrap_or_else(|e| {
            panic!("Error creating window and this method cannot return errors: {e}")
        })
    }

    /// Creates a window whose contents are drawn using the classic X-Plane OpenGL API.
    /// The arguments specify the window's initial `geometry`, window `layer` and `decorations`.
    /// The window is initially not visible.
    ///
    /// # Errors
    ///
    /// [`Error::CreateWindowFailed`] if [`xplm_sys::XPLMCreateWindowEx()`] returned
    /// a NULL window handle.
    pub fn new_opengl<R: Into<Rect<i32>>, D: OpenGLWindowDelegate>(
        geometry: R,
        layer: WindowLayer,
        decorations: WindowDecorations,
        delegate: D,
    ) -> Result<WindowRef, Error> {
        let mut window_box = Box::new(Window {
            id: ptr::null_mut(),
            content_type: RefCell::new(WindowContentType::OpenGL(Box::new(delegate))),
            #[cfg(feature = "xplm440")]
            browser: false,
            #[cfg(feature = "xplm440")]
            js_functions: RefCell::new(JsRegistrations::default()),
            created_on: SameThread::capture(),
        });
        Self::new_for_content_type(geometry.into(), layer, decorations, &mut window_box)?;
        Ok(WindowRef { window: window_box })
    }

    /// Returns the geometry of this window
    pub fn geometry(&self) -> Rect<i32> {
        unsafe {
            let mut left = 0;
            let mut top = 0;
            let mut right = 0;
            let mut bottom = 0;
            xplm_sys::XPLMGetWindowGeometry(self.id, &mut left, &mut top, &mut right, &mut bottom);
            Rect::from_left_top_right_bottom(left, top, right, bottom)
        }
    }
    /// Sets the geometry of this window
    pub fn set_geometry<R: Into<Rect<i32>>>(&self, geometry: R) {
        let geometry = geometry.into();
        unsafe {
            xplm_sys::XPLMSetWindowGeometry(
                self.id,
                geometry.left(),
                geometry.top(),
                geometry.right(),
                geometry.bottom(),
            );
        }
    }

    /// Returns true if this window is visible
    pub fn visible(&self) -> bool {
        1 == unsafe { xplm_sys::XPLMGetWindowIsVisible(self.id) }
    }
    /// Sets the window as visible or invisible
    pub fn set_visible(&self, visible: bool) {
        unsafe {
            xplm_sys::XPLMSetWindowIsVisible(self.id, visible as _);
        }
    }
    /// Sets the window title, which is shown when using the standard X-Plane decorations.
    pub fn set_title<S: AsRef<str>>(&self, title: S) -> Result<(), NulError> {
        let title = CString::new(title.as_ref())?;
        unsafe { xplm_sys::XPLMSetWindowTitle(self.id, title.as_ptr()) };
        Ok(())
    }
    /// Sets the window positioning mode.
    pub fn set_positioning_mode(&self, mode: WindowPositioningMode, monitor_index: i32) {
        unsafe { xplm_sys::XPLMSetWindowPositioningMode(self.id, mode as _, monitor_index) };
    }
    /// Forces the window to take keyboard focus.
    pub fn take_keyboard_focus(&self) {
        unsafe { xplm_sys::XPLMTakeKeyboardFocus(self.id) };
    }
    /// Returns whether the window current has keyboard focus.
    pub fn release_keyboard_focus(&self) {
        if self.has_keyboard_focus() {
            unsafe { xplm_sys::XPLMTakeKeyboardFocus(std::ptr::null_mut()) };
        }
    }
    /// Returns whether the window current has keyboard focus.
    pub fn has_keyboard_focus(&self) -> bool {
        unsafe { xplm_sys::XPLMHasKeyboardFocus(self.id) != 0 }
    }
    /// Brings a floating window to the top of the window stack.
    pub fn bring_to_front(&self) {
        unsafe { xplm_sys::XPLMBringWindowToFront(self.id) };
    }
    /// Returns whether the window is current at the top of the window stack.
    pub fn is_in_front(&self) -> bool {
        unsafe { xplm_sys::XPLMIsWindowInFront(self.id) != 0 }
    }
    /// Sets the
    pub fn set_resizing_limits(&self, min_size: Option<(i32, i32)>, max_size: Option<(i32, i32)>) {
        let min_size = min_size.unwrap_or((0, 0));
        // Can't use i32::MAX here for the maximum, because it makes X-Plane spaz out and
        // resize the window incorrectly. So we'll use some safe backup value like i16::MAX.
        let max_size = max_size.unwrap_or((i16::MAX as i32, i16::MAX as i32));
        unsafe {
            xplm_sys::XPLMSetWindowResizingLimits(
                self.id, min_size.0, min_size.1, max_size.0, max_size.1,
            );
        }
    }

    /// Returns the underlying `XPLMWindowID` from XPLM.
    ///
    /// # Safety
    /// The window will be destroyed when this `Window` struct is dropped, so the caller must take
    /// care not to use the returned `XPLMWindowID` pointer afterwards.
    pub unsafe fn id(&self) -> XPLMWindowID {
        self.id
    }
}

#[cfg(feature = "xplm440")]
impl Window {
    /// Creates a window whose contents are drawn using the X-Plane panel graphics API.
    /// The arguments specify the window's initial `geometry`, window `layer` and `decorations`.
    /// The window is initially not visible.
    ///
    /// <div class="warning">Requires the <tt>xplm440</tt> feature.</div>
    ///
    /// # Errors
    ///
    /// [`Error::CreateWindowFailed`] if [`xplm_sys::XPLMCreateWindowEx()`] returned
    /// a NULL window handle.
    pub fn new_panel_graphics<R: Into<Rect<i32>>, D: PanelGraphicsWindowDelegate>(
        geometry: R,
        layer: WindowLayer,
        decorations: WindowDecorations,
        delegate: D,
    ) -> Result<WindowRef, Error> {
        let mut window_box = Box::new(Window {
            id: ptr::null_mut(),
            content_type: RefCell::new(WindowContentType::PanelGraphics(Box::new(delegate))),
            browser: false,
            js_functions: RefCell::new(JsRegistrations::default()),
            created_on: SameThread::capture(),
        });
        Self::new_for_content_type(geometry.into(), layer, decorations, &mut window_box)?;
        Ok(WindowRef { window: window_box })
    }

    /// Creates a window whose contents are a CEF web view. The arguments specify the window's
    /// initial `geometry`, `layer` and `decorations`. The window is initially not visible, and
    /// has no page: nothing is navigated until the caller points it at one with
    /// [`Window::set_url`], so the first-navigation decision is explicitly the caller's.
    ///
    /// X-Plane builds a page's `xplane.*` namespace when the page loads and refuses JS function
    /// registrations after that, so a newly created web view must register all custom functions
    /// with [`Window::add_js_function`] before calling `set_url` for the first time.
    ///
    /// <div class="warning">Requires the <tt>xplm440</tt> feature.</div>
    ///
    /// # Errors
    ///
    /// - [`Error::CreateWindowFailed`] if [`xplm_sys::XPLMCreateWindowEx()`] returned
    ///   a NULL window handle.
    pub fn new_browser<R: Into<Rect<i32>>, D: BrowserWindowDelegate>(
        geometry: R,
        layer: WindowLayer,
        decorations: WindowDecorations,
        delegate: D,
    ) -> Result<WindowRef, Error> {
        let mut window_box = Box::new(Window {
            id: ptr::null_mut(),
            content_type: RefCell::new(WindowContentType::Browser(Box::new(delegate))),
            browser: true,
            // Created with no page and nothing navigated, so the registration list is open
            // until the first `set_url` closes it.
            js_functions: RefCell::new(JsRegistrations::default()),
            created_on: SameThread::capture(),
        });
        Self::new_for_content_type(geometry.into(), layer, decorations, &mut window_box)?;
        Ok(WindowRef { window: window_box })
    }

    /// Points this browser window's page at `url`, replacing whatever it shows or has queued.
    /// The window must have been created using [`Window::new_browser()`].
    ///
    /// Safe at any moment, including before the web view has finished initialising: X-Plane
    /// queues the load and applies it once the page is ready.
    ///
    /// This is also the point of no return for JS function registrations: X-Plane accepts
    /// [`Window::add_js_function`] only before the first URL is loaded, so a window that
    /// needs custom JavaScript is pointed at its page only once every function is added.
    ///
    /// <div class="warning">Requires the <tt>xplm440</tt> feature.</div>
    ///
    /// # Errors
    ///
    /// - [`Error::Nul`] if `url` contains a NUL byte.
    /// - [`Error::NotABrowser`] if the window isn't a browser
    pub fn set_url<U: AsRef<str>>(&self, url: U) -> Result<(), Error> {
        self.created_on
            .assert_same("window::Window (XPLMWindowSetURL)");
        if !self.browser {
            return Err(Error::NotABrowser);
        }
        let url = CString::new(url.as_ref())?;
        unsafe { xplm_sys::XPLMWindowSetURL(self.id, url.as_ptr()) };
        // Marked only once the call is out the door: a url this crate cannot hand over was
        // refused above and navigated to nothing.
        self.js_functions.borrow().mark_navigated();
        Ok(())
    }

    /// Reloads this browser window's current page. The window must have been created using
    /// [`Window::new_browser()`].
    ///
    /// `ignore_cache` bypasses the HTTP cache, the equivalent of a shift-reload in a browser.
    ///
    /// <div class="warning">Requires the <tt>xplm440</tt> feature.</div>
    ///
    /// # Errors
    ///
    /// [`Error::NotABrowser`] if the window isn't a browser
    pub fn refresh(&self, ignore_cache: bool) -> Result<(), Error> {
        self.created_on
            .assert_same("window::Window (XPLMWindowRefresh)");
        if !self.browser {
            return Err(Error::NotABrowser);
        }
        unsafe { xplm_sys::XPLMWindowRefresh(self.id, ignore_cache.into()) };
        Ok(())
    }

    /// Runs a JavaScript snippet in a browser window's main frame.
    /// The window must have been created using [`Window::new_browser()`].
    ///
    /// <div class="warning">Requires the <tt>xplm440</tt> feature.</div>
    ///
    /// The snippet sees the same `xplane.*` namespace the page does. If injected before
    /// the page has finished loading, it may run against an empty document.
    ///
    /// # Errors
    ///
    /// - [`Error::NotABrowser`] if the window isn't a browser
    /// - [`Error::Nul`] if `script` contains a NUL byte.
    pub fn inject_script<S: AsRef<str>>(&self, script: S) -> Result<(), Error> {
        self.created_on
            .assert_same("window::Window (XPLMWindowInjectScript)");
        if !self.browser {
            return Err(Error::NotABrowser);
        }
        let script = CString::new(script.as_ref())?;
        unsafe { xplm_sys::XPLMWindowInjectScript(self.id, script.as_ptr()) };
        Ok(())
    }

    /// Adds a custom function to the JavaScript engine inside this window, callable from the page
    /// as `xplane.<name>(arg)`. `handler` runs when the page calls that name. The window must have
    /// been created using [`Window::new_browser()`].
    ///
    /// One ordering rule: X-Plane accepts registrations only before the window's first URL is
    /// loaded - the page's `xplane.*` namespace is built when the page loads, and a registration
    /// after that is refused. Every window is created with no page, so the window is open from
    /// creation until the first [`Window::set_url`]: add every function before that call.
    ///
    /// <div class="warning">Requires the <tt>xplm440</tt> feature.</div>
    ///
    /// `handler` is passed the following arguments when invoked:
    /// - the window ID it is being called about (the same value as [`Window::id()`])
    /// - the JSON the page passed in `arg`
    ///
    /// The handler should return the JSON the page's Promise resolves to, or `None` for `null`. If
    /// the returned string is not valid JSON, X-Plane reports it to the plugin's error callback and
    /// to Log.txt, and the Promise resolves to `null` anyway.
    ///
    /// One caveat about what "resolves to" means, because it is not what it looks like: X-Plane
    /// does not hand the page the returned string as a JSON payload - it interprets the C string
    /// as raw JavaScript inside the page's engine, and the Promise resolves to the *value* the
    /// string denotes. Returning `{"alt":3600}` resolves the page's Promise to an object whose
    /// `alt` is 3600; a page that calls `JSON.parse` on what it receives is parsing
    /// `"[object Object]"` and throws a `SyntaxError` that surfaces only on X-Plane's stdout.
    /// The value is JSON from the get-go: the page reads it directly.
    ///
    /// One more thing a page cannot do on its own: rely on the namespace existing when its
    /// scripts run. X-Plane does not register `xplane.*` by the time the page's own scripts
    /// execute - nor by the page's `load` event - and the only 100%-supported initialization
    /// is a handshake: the page defines its own start-up function, and the delegate's
    /// [`BrowserWindowDelegate::page_finished`] - which fires when navigation is complete and
    /// all namespaces are created - returns a call to it for the crate to inject. Only inside
    /// that call can the page rely on the namespace.
    ///
    /// ```no_run
    /// use xplm::window::Window;
    ///
    /// # fn start(window: &Window) -> Result<(), xplm::window::Error> {
    /// // The page calls `xplane.altitude()` and gets whatever the plugin is holding.
    /// window.add_js_function("altitude", |_window_id, _json| Some("4200".to_string()))?;
    /// // A second name, a second closure: nothing has to parse the payload to know which ran.
    /// window.add_js_function("log", |_window, json| {
    ///     println!("the page said {json}");
    ///     None
    /// })?;
    /// // Registering one name twice is refused: X-Plane would keep the first registration,
    /// // report the second to the plugin's error callback and drop it.
    /// assert!(window.add_js_function("altitude", |_window, _json| None).is_err());
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// This crate owns the closure from the call onwards: it lives in the handle and is dropped
    /// when the window is destroyed. That is sound because X-Plane keys these registrations on the
    /// window, so nothing is called for a window that is gone.
    ///
    /// # Errors
    ///
    /// - [`Error::NotABrowser`] if the window isn't a browser
    /// - [`Error::AddJsError`] if the window is a browser, but registration couldn't be performed
    ///   for a JavaScript-specific reason. See [`crate::js::Error`] for more details.
    pub fn add_js_function<N, F>(&self, name: N, handler: F) -> Result<(), Error>
    where
        N: AsRef<str>,
        F: FnMut(XPLMWindowID, &str) -> Option<String> + 'static,
    {
        self.created_on
            .assert_same("window::Window (XPLMWindowAddBrowserFunction)");
        if !self.browser {
            return Err(Error::NotABrowser);
        }
        add_js_function_common::<_, _, Self>(
            self.id,
            &mut self.js_functions.borrow_mut(),
            name,
            xplm_sys::XPLMWindowAddBrowserFunction,
            handler,
        )?;
        Ok(())
    }
}

#[cfg(feature = "xplm440")]
impl JsHandlerEnvironment for Window {
    const NAME: &'static str = "window";
}

impl Drop for Window {
    fn drop(&mut self) {
        self.created_on
            .assert_same("window::Window (XPLMDestroyWindow)");
        if !self.id.is_null() {
            unsafe { xplm_sys::XPLMDestroyWindow(self.id) };
        }
    }
}

struct ClassicDelegateAdapter {
    delegate: Box<dyn WindowDelegate>,
}

impl OpenGLWindowDelegate for ClassicDelegateAdapter {
    fn draw(&mut self, window: &Window) {
        self.delegate.draw(window);
    }
}

impl WindowEvents for ClassicDelegateAdapter {
    fn keyboard_event(&mut self, window: &Window, event: KeyEvent) {
        self.delegate.keyboard_event(window, event);
    }
    fn mouse_event(&mut self, window: &Window, event: MouseEvent) -> EventDisposition {
        if self.delegate.mouse_event(window, event) {
            EventDisposition::Propagate
        } else {
            EventDisposition::Consume
        }
    }
    fn right_mouse_event(&mut self, window: &Window, event: MouseEvent) -> EventDisposition {
        if self.delegate.right_mouse_event(window, event) {
            EventDisposition::Propagate
        } else {
            EventDisposition::Consume
        }
    }
    fn scroll_event(&mut self, window: &Window, event: ScrollEvent) -> EventDisposition {
        if self.delegate.scroll_event(window, event) {
            EventDisposition::Propagate
        } else {
            EventDisposition::Consume
        }
    }
    fn cursor(&mut self, window: &Window, position: Point<i32>) -> Cursor {
        self.delegate.cursor(window, position)
    }
}

/// Errors that certain window operations can return
#[derive(thiserror::Error, Debug)]
pub enum Error {
    /// XPLMCreateWindowEx() failed and returned a NULL window pointer
    #[error("XPLMCreateWindowEx() failed and returned a NULL window pointer")]
    CreateWindowFailed,
    /// A string X-Plane takes as a C string contained a NUL byte.
    #[cfg(feature = "xplm440")]
    #[error(transparent)]
    Nul(#[from] std::ffi::NulError),
    /// Attempted to set the URL or refresh a non-browser window
    #[cfg(feature = "xplm440")]
    #[error("window content is not a browser")]
    NotABrowser,
    /// Adding a JavaScript function failed for some underlying reason.
    #[cfg(feature = "xplm440")]
    #[error(transparent)]
    AddJsError(#[from] crate::js::Error),
}

/// Callback in which windows are drawn
unsafe extern "C" fn window_draw(_window: XPLMWindowID, refcon: *mut c_void) {
    let window = refcon as *mut Window;
    let Some(window) = (unsafe { window.as_ref() }) else {
        debugln!("window_draw() called with NULL refcon");
        return;
    };
    match &mut *window.content_type.borrow_mut() {
        WindowContentType::OpenGL(delegate) => delegate.draw(window),
        #[cfg(feature = "xplm440")]
        WindowContentType::PanelGraphics(delegate) => {
            crate::panel::panel_drawing(|context| delegate.draw(window, context));
        }
        #[cfg(feature = "xplm440")]
        WindowContentType::Browser(_) => {
            debugln!("window_draw() called for browser window, which shouldn't have one");
        }
    }
}

/// Keyboard callback
unsafe extern "C" fn window_key(
    _window: XPLMWindowID,
    key: c_char,
    flags: xplm_sys::XPLMKeyFlags,
    virtual_key: c_char,
    refcon: *mut c_void,
    losing_focus: c_int,
) {
    let window = refcon as *mut Window;
    let Some(window) = (unsafe { window.as_ref() }) else {
        debugln!("window_key() called with NULL refcon");
        return;
    };
    if losing_focus == 0 {
        match KeyEvent::from_xplm(key, flags, virtual_key) {
            Ok(event) => match &mut *window.content_type.borrow_mut() {
                WindowContentType::OpenGL(delegate) => delegate.keyboard_event(window, event),
                #[cfg(feature = "xplm440")]
                WindowContentType::PanelGraphics(delegate) => {
                    delegate.keyboard_event(window, event)
                }
                #[cfg(feature = "xplm440")]
                // Browser windows cannot intercept input events
                WindowContentType::Browser(_) => (),
            },
            Err(e) => super::debugln!("Invalid key event received: {:?}", e),
        }
    }
}

/// Mouse callback
unsafe extern "C" fn window_mouse(
    _window: XPLMWindowID,
    x: c_int,
    y: c_int,
    status: xplm_sys::XPLMMouseStatus,
    refcon: *mut c_void,
) -> c_int {
    let window = refcon as *mut Window;
    let Some(window) = (unsafe { window.as_ref() }) else {
        debugln!("window_mouse() called with NULL refcon");
        return EventDisposition::Propagate.as_xplm();
    };
    let Some(action) = MouseAction::from_xplm(status) else {
        debugln!("window_mouse() called with unknown mouse status");
        return EventDisposition::Propagate.as_xplm();
    };
    let position = Point::from((x, y));
    let event = MouseEvent::new(position, action);
    let disposition = match &mut *window.content_type.borrow_mut() {
        WindowContentType::OpenGL(delegate) => delegate.mouse_event(window, event),
        #[cfg(feature = "xplm440")]
        WindowContentType::PanelGraphics(delegate) => delegate.mouse_event(window, event),
        #[cfg(feature = "xplm440")]
        // Browser windows cannot intercept input events
        WindowContentType::Browser(_) => EventDisposition::Propagate,
    };
    disposition.as_xplm()
}

/// Right-mouse callback
unsafe extern "C" fn window_right_mouse(
    _window: XPLMWindowID,
    x: c_int,
    y: c_int,
    status: xplm_sys::XPLMMouseStatus,
    refcon: *mut c_void,
) -> c_int {
    let window = refcon as *mut Window;
    let Some(window) = (unsafe { window.as_ref() }) else {
        debugln!("window_right_mouse() called with NULL refcon");
        return EventDisposition::Propagate.as_xplm();
    };
    let Some(action) = MouseAction::from_xplm(status) else {
        debugln!("window_right_mouse() called with unknown mouse status");
        return EventDisposition::Propagate.as_xplm();
    };
    let position = Point::from((x, y));
    let event = MouseEvent::new(position, action);
    let disposition = match &mut *window.content_type.borrow_mut() {
        WindowContentType::OpenGL(delegate) => delegate.right_mouse_event(window, event),
        #[cfg(feature = "xplm440")]
        WindowContentType::PanelGraphics(delegate) => delegate.right_mouse_event(window, event),
        #[cfg(feature = "xplm440")]
        // Browser windows cannot intercept input events
        WindowContentType::Browser(_) => EventDisposition::Propagate,
    };
    disposition.as_xplm()
}

/// Cursor callback
unsafe extern "C" fn window_cursor(
    _window: XPLMWindowID,
    x: c_int,
    y: c_int,
    refcon: *mut c_void,
) -> xplm_sys::XPLMCursorStatus {
    let window = refcon as *mut Window;
    let point = Point::from((x, y));
    let Some(window) = (unsafe { window.as_ref() }) else {
        debugln!("window_cursor() called with NULL refcon");
        return Cursor::default().as_xplm();
    };
    let cursor = match &mut *window.content_type.borrow_mut() {
        WindowContentType::OpenGL(delegate) => delegate.cursor(window, point),
        #[cfg(feature = "xplm440")]
        WindowContentType::PanelGraphics(delegate) => delegate.cursor(window, point),
        #[cfg(feature = "xplm440")]
        // Browser windows cannot intercept input events
        WindowContentType::Browser(_) => Cursor::Default,
    };
    cursor.as_xplm()
}

/// Scroll callback
unsafe extern "C" fn window_scroll(
    _window: XPLMWindowID,
    x: c_int,
    y: c_int,
    wheel: c_int,
    clicks: c_int,
    refcon: *mut c_void,
) -> c_int {
    let window = refcon as *mut Window;

    let position = Point::from((x, y));
    let (dx, dy) = if wheel == 1 {
        // Horizontal
        (clicks, 0)
    } else {
        // Vertical
        (0, clicks)
    };
    let event = ScrollEvent::new(position, dx, dy);
    let Some(window) = (unsafe { window.as_ref() }) else {
        debugln!("window_scroll() called with NULL refcon");
        return EventDisposition::Propagate.as_xplm();
    };
    let disposition = match &mut *window.content_type.borrow_mut() {
        WindowContentType::OpenGL(delegate) => delegate.scroll_event(window, event),
        #[cfg(feature = "xplm440")]
        WindowContentType::PanelGraphics(delegate) => delegate.scroll_event(window, event),
        #[cfg(feature = "xplm440")]
        // Browser windows cannot intercept input events
        WindowContentType::Browser(_) => EventDisposition::Propagate,
    };
    disposition.as_xplm()
}

/// A browser window's main frame finished loading.
///
/// The window handle X-Plane names is this window's, and it is what the script the delegate
/// returns is injected into: the hook has no other way back to the window, and driving the
/// page's initialization is the one thing a finished load needs an answer for.
///
/// # Safety
///
/// Called only by X-Plane, on the main thread, with the `refcon` this module registered.
#[cfg(feature = "xplm440")]
unsafe extern "C" fn page_finished_hook(
    window_id: XPLMWindowID,
    url: *const c_char,
    refcon: *mut c_void,
) {
    let window = refcon as *mut Window;
    let Some(window) = (unsafe { window.as_ref() }) else {
        debugln!("page_finished_hook() called with NULL refcon");
        return;
    };
    let url =
        unsafe { text_or_empty(<Window as JsHandlerEnvironment>::NAME, "page_finished", url) };
    let script =
        if let WindowContentType::Browser(delegate) = &mut *window.content_type.borrow_mut() {
            delegate.page_finished(window, &url)
        } else {
            debugln!("Reached page_finished_hook() through non-browser window");
            None
        };
    // Injected with the delegate's borrow already released: the script belongs to the page
    // X-Plane just named, and one with a NUL byte cannot be handed over - the hook has no
    // caller to return an error to, so the refusal is a line in Log.txt.
    if let Some(script) = script {
        match CString::new(script) {
            Ok(script) => unsafe { xplm_sys::XPLMWindowInjectScript(window_id, script.as_ptr()) },
            Err(e) => debugln!("page_finished script could not be injected: {e}"),
        }
    }
}

#[cfg(feature = "xplm440")]
/// A browser window's navigation failed at the network level.
///
/// # Safety
///
/// Called only by X-Plane, on the main thread, with the `refcon` this module registered.
unsafe extern "C" fn page_failed_hook(
    _window: XPLMWindowID,
    url: *const c_char,
    error: *const c_char,
    refcon: *mut c_void,
) {
    let window = refcon as *mut Window;
    let Some(window) = (unsafe { window.as_ref() }) else {
        debugln!("page_failed_hook() called with NULL refcon");
        return;
    };
    let url = unsafe { text_or_empty(<Window as JsHandlerEnvironment>::NAME, "page_failed", url) };
    let error = unsafe { optional_text(error) };
    if let WindowContentType::Browser(delegate) = &mut *window.content_type.borrow_mut() {
        delegate.page_failed(window, &url, error.as_deref());
    } else {
        debugln!("Reached page_failed_hook() through non-browser window");
    }
}

/// Key actions
#[derive(Debug, Clone)]
pub enum KeyAction {
    /// The key was pressed down
    Press,
    /// The key was released
    Release,
}

/// Keys that may be pressed
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Key {
    Back,
    Tab,
    Clear,
    Return,
    Escape,
    Space,
    Prior,
    Next,
    End,
    Home,
    Left,
    Up,
    Right,
    Down,
    Select,
    Print,
    Execute,
    Snapshot,
    Insert,
    Delete,
    Help,
    /// The 0 key at the top of a keyboard
    Key0,
    /// The 1 key at the top of a keyboard
    Key1,
    /// The 2 key at the top of a keyboard
    Key2,
    /// The 3 key at the top of a keyboard
    Key3,
    /// The 4 key at the top of a keyboard
    Key4,
    /// The 5 key at the top of a keyboard
    Key5,
    /// The 6 key at the top of a keyboard
    Key6,
    /// The 7 key at the top of a keyboard
    Key7,
    /// The 8 key at the top of a keyboard
    Key8,
    /// The 9 key at the top of a keyboard
    Key9,
    A,
    B,
    C,
    D,
    E,
    F,
    G,
    H,
    I,
    J,
    K,
    L,
    M,
    N,
    O,
    P,
    Q,
    R,
    S,
    T,
    U,
    V,
    W,
    X,
    Y,
    Z,
    /// The 0 key on the numerical keypad
    Numpad0,
    /// The 1 key on the numerical keypad
    Numpad1,
    /// The 2 key on the numerical keypad
    Numpad2,
    /// The 3 key on the numerical keypad
    Numpad3,
    /// The 4 key on the numerical keypad
    Numpad4,
    /// The 5 key on the numerical keypad
    Numpad5,
    /// The 6 key on the numerical keypad
    Numpad6,
    /// The 7 key on the numerical keypad
    Numpad7,
    /// The 8 key on the numerical keypad
    Numpad8,
    /// The 9 key on the numerical keypad
    Numpad9,
    Multiply,
    Add,
    Separator,
    Subtract,
    Decimal,
    Divide,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
    F13,
    F14,
    F15,
    F16,
    F17,
    F18,
    F19,
    F20,
    F21,
    F22,
    F23,
    F24,
    Equal,
    Minus,
    ClosingBrace,
    OpeningBrace,
    Quote,
    Semicolon,
    Backslash,
    Comma,
    Slash,
    Period,
    Backquote,
    /// Enter, also known as return in Mac OS
    Enter,
    NumpadEnter,
    NumpadEqual,
}

impl Key {
    /// Converts an XPLM virtual key code into a Key
    fn from_xplm(xplm_key: c_char) -> Option<Self> {
        match xplm_key as u32 {
            xplm_sys::XPLM_VK_BACK => Some(Key::Back),
            xplm_sys::XPLM_VK_TAB => Some(Key::Tab),
            xplm_sys::XPLM_VK_CLEAR => Some(Key::Clear),
            xplm_sys::XPLM_VK_RETURN => Some(Key::Return),
            xplm_sys::XPLM_VK_ESCAPE => Some(Key::Escape),
            xplm_sys::XPLM_VK_SPACE => Some(Key::Space),
            xplm_sys::XPLM_VK_PRIOR => Some(Key::Prior),
            xplm_sys::XPLM_VK_NEXT => Some(Key::Next),
            xplm_sys::XPLM_VK_END => Some(Key::End),
            xplm_sys::XPLM_VK_HOME => Some(Key::Home),
            xplm_sys::XPLM_VK_LEFT => Some(Key::Left),
            xplm_sys::XPLM_VK_UP => Some(Key::Up),
            xplm_sys::XPLM_VK_RIGHT => Some(Key::Right),
            xplm_sys::XPLM_VK_DOWN => Some(Key::Down),
            xplm_sys::XPLM_VK_SELECT => Some(Key::Select),
            xplm_sys::XPLM_VK_PRINT => Some(Key::Print),
            xplm_sys::XPLM_VK_EXECUTE => Some(Key::Execute),
            xplm_sys::XPLM_VK_SNAPSHOT => Some(Key::Snapshot),
            xplm_sys::XPLM_VK_INSERT => Some(Key::Insert),
            xplm_sys::XPLM_VK_DELETE => Some(Key::Delete),
            xplm_sys::XPLM_VK_HELP => Some(Key::Help),
            xplm_sys::XPLM_VK_0 => Some(Key::Key0),
            xplm_sys::XPLM_VK_1 => Some(Key::Key1),
            xplm_sys::XPLM_VK_2 => Some(Key::Key2),
            xplm_sys::XPLM_VK_3 => Some(Key::Key3),
            xplm_sys::XPLM_VK_4 => Some(Key::Key4),
            xplm_sys::XPLM_VK_5 => Some(Key::Key5),
            xplm_sys::XPLM_VK_6 => Some(Key::Key6),
            xplm_sys::XPLM_VK_7 => Some(Key::Key7),
            xplm_sys::XPLM_VK_8 => Some(Key::Key8),
            xplm_sys::XPLM_VK_9 => Some(Key::Key9),
            xplm_sys::XPLM_VK_A => Some(Key::A),
            xplm_sys::XPLM_VK_B => Some(Key::B),
            xplm_sys::XPLM_VK_C => Some(Key::C),
            xplm_sys::XPLM_VK_D => Some(Key::D),
            xplm_sys::XPLM_VK_E => Some(Key::E),
            xplm_sys::XPLM_VK_F => Some(Key::F),
            xplm_sys::XPLM_VK_G => Some(Key::G),
            xplm_sys::XPLM_VK_H => Some(Key::H),
            xplm_sys::XPLM_VK_I => Some(Key::I),
            xplm_sys::XPLM_VK_J => Some(Key::J),
            xplm_sys::XPLM_VK_K => Some(Key::K),
            xplm_sys::XPLM_VK_L => Some(Key::L),
            xplm_sys::XPLM_VK_M => Some(Key::M),
            xplm_sys::XPLM_VK_N => Some(Key::N),
            xplm_sys::XPLM_VK_O => Some(Key::O),
            xplm_sys::XPLM_VK_P => Some(Key::P),
            xplm_sys::XPLM_VK_Q => Some(Key::Q),
            xplm_sys::XPLM_VK_R => Some(Key::R),
            xplm_sys::XPLM_VK_S => Some(Key::S),
            xplm_sys::XPLM_VK_T => Some(Key::T),
            xplm_sys::XPLM_VK_U => Some(Key::U),
            xplm_sys::XPLM_VK_V => Some(Key::V),
            xplm_sys::XPLM_VK_W => Some(Key::W),
            xplm_sys::XPLM_VK_X => Some(Key::X),
            xplm_sys::XPLM_VK_Y => Some(Key::Y),
            xplm_sys::XPLM_VK_Z => Some(Key::Z),
            xplm_sys::XPLM_VK_NUMPAD0 => Some(Key::Numpad0),
            xplm_sys::XPLM_VK_NUMPAD1 => Some(Key::Numpad1),
            xplm_sys::XPLM_VK_NUMPAD2 => Some(Key::Numpad2),
            xplm_sys::XPLM_VK_NUMPAD3 => Some(Key::Numpad3),
            xplm_sys::XPLM_VK_NUMPAD4 => Some(Key::Numpad4),
            xplm_sys::XPLM_VK_NUMPAD5 => Some(Key::Numpad5),
            xplm_sys::XPLM_VK_NUMPAD6 => Some(Key::Numpad6),
            xplm_sys::XPLM_VK_NUMPAD7 => Some(Key::Numpad7),
            xplm_sys::XPLM_VK_NUMPAD8 => Some(Key::Numpad8),
            xplm_sys::XPLM_VK_NUMPAD9 => Some(Key::Numpad9),
            xplm_sys::XPLM_VK_MULTIPLY => Some(Key::Multiply),
            xplm_sys::XPLM_VK_ADD => Some(Key::Add),
            xplm_sys::XPLM_VK_SEPARATOR => Some(Key::Separator),
            xplm_sys::XPLM_VK_SUBTRACT => Some(Key::Subtract),
            xplm_sys::XPLM_VK_DECIMAL => Some(Key::Decimal),
            xplm_sys::XPLM_VK_DIVIDE => Some(Key::Divide),
            xplm_sys::XPLM_VK_F1 => Some(Key::F1),
            xplm_sys::XPLM_VK_F2 => Some(Key::F2),
            xplm_sys::XPLM_VK_F3 => Some(Key::F3),
            xplm_sys::XPLM_VK_F4 => Some(Key::F4),
            xplm_sys::XPLM_VK_F5 => Some(Key::F5),
            xplm_sys::XPLM_VK_F6 => Some(Key::F6),
            xplm_sys::XPLM_VK_F7 => Some(Key::F7),
            xplm_sys::XPLM_VK_F8 => Some(Key::F8),
            xplm_sys::XPLM_VK_F9 => Some(Key::F9),
            xplm_sys::XPLM_VK_F10 => Some(Key::F10),
            xplm_sys::XPLM_VK_F11 => Some(Key::F11),
            xplm_sys::XPLM_VK_F12 => Some(Key::F12),
            xplm_sys::XPLM_VK_F13 => Some(Key::F13),
            xplm_sys::XPLM_VK_F14 => Some(Key::F14),
            xplm_sys::XPLM_VK_F15 => Some(Key::F15),
            xplm_sys::XPLM_VK_F16 => Some(Key::F16),
            xplm_sys::XPLM_VK_F17 => Some(Key::F17),
            xplm_sys::XPLM_VK_F18 => Some(Key::F18),
            xplm_sys::XPLM_VK_F19 => Some(Key::F19),
            xplm_sys::XPLM_VK_F20 => Some(Key::F20),
            xplm_sys::XPLM_VK_F21 => Some(Key::F21),
            xplm_sys::XPLM_VK_F22 => Some(Key::F22),
            xplm_sys::XPLM_VK_F23 => Some(Key::F23),
            xplm_sys::XPLM_VK_F24 => Some(Key::F24),
            xplm_sys::XPLM_VK_EQUAL => Some(Key::Equal),
            xplm_sys::XPLM_VK_MINUS => Some(Key::Minus),
            xplm_sys::XPLM_VK_RBRACE => Some(Key::ClosingBrace),
            xplm_sys::XPLM_VK_LBRACE => Some(Key::OpeningBrace),
            xplm_sys::XPLM_VK_QUOTE => Some(Key::Quote),
            xplm_sys::XPLM_VK_SEMICOLON => Some(Key::Semicolon),
            xplm_sys::XPLM_VK_BACKSLASH => Some(Key::Backslash),
            xplm_sys::XPLM_VK_COMMA => Some(Key::Comma),
            xplm_sys::XPLM_VK_SLASH => Some(Key::Slash),
            xplm_sys::XPLM_VK_PERIOD => Some(Key::Period),
            xplm_sys::XPLM_VK_BACKQUOTE => Some(Key::Backquote),
            xplm_sys::XPLM_VK_ENTER => Some(Key::Enter),
            xplm_sys::XPLM_VK_NUMPAD_ENT => Some(Key::NumpadEnter),
            xplm_sys::XPLM_VK_NUMPAD_EQ => Some(Key::NumpadEqual),
            _ => None,
        }
    }
}

/// An event associated with a key press
#[derive(Debug)]
pub struct KeyEvent {
    /// A character representing the key
    basic_char: Option<char>,
    /// The key
    key: Key,
    /// The action
    action: KeyAction,
    /// If the control key was pressed
    control_pressed: bool,
    /// If the option/alt key was pressed
    option_pressed: bool,
    /// If the shift key was pressed
    shift_pressed: bool,
}

impl KeyEvent {
    /// Creates a key event from XPLM key information
    ///
    /// Crate-internal: `window` and `avionics` both receive these arguments and decode
    /// them the same way, and only the callback around them differs.
    pub(crate) fn from_xplm(
        key: c_char,
        flags: xplm_sys::XPLMKeyFlags,
        virtual_key: c_char,
    ) -> Result<Self, KeyEventError> {
        let basic_char = match key as u8 {
            // Accept printable characters, including spaces and tabs
            b'\t' | b' '..=b'~' => Some(key as u8 as char),
            _ => None,
        };
        let action = if flags & xplm_sys::xplm_DownFlag as ::xplm_sys::XPLMKeyFlags != 0 {
            KeyAction::Press
        } else if flags & xplm_sys::xplm_UpFlag as ::xplm_sys::XPLMKeyFlags != 0 {
            KeyAction::Release
        } else {
            return Err(KeyEventError::InvalidFlags(flags));
        };
        let control_pressed = flags & xplm_sys::xplm_ControlFlag as ::xplm_sys::XPLMKeyFlags != 0;
        let shift_pressed = flags & xplm_sys::xplm_ShiftFlag as ::xplm_sys::XPLMKeyFlags != 0;
        let option_pressed = flags & xplm_sys::xplm_OptionAltFlag as ::xplm_sys::XPLMKeyFlags != 0;
        let key = match Key::from_xplm(virtual_key) {
            Some(key) => key,
            None => return Err(KeyEventError::InvalidKey(virtual_key)),
        };

        Ok(KeyEvent {
            basic_char,
            key,
            action,
            control_pressed,
            option_pressed,
            shift_pressed,
        })
    }
    /// Returns the character corresponding to the key associated with this event, if one exists
    ///
    /// Some key combinations, including combinations with non-Shift modifiers, may not have
    /// corresponding characters.
    pub fn char(&self) -> Option<char> {
        self.basic_char
    }
    /// Returns the key associated with this event
    pub fn key(&self) -> Key {
        self.key.clone()
    }
    /// Returns true if the control key was held down when the action occurred
    pub fn control_pressed(&self) -> bool {
        self.control_pressed
    }
    /// Returns true if the option/alt key was held down when the action occurred
    pub fn option_pressed(&self) -> bool {
        self.option_pressed
    }
    /// Returns true if a shift key was held down when the action occurred
    pub fn shift_pressed(&self) -> bool {
        self.shift_pressed
    }
    /// Returns the key action that occurred
    pub fn action(&self) -> KeyAction {
        self.action.clone()
    }
}

/// Key event creation error
///
/// Crate-internal because [`KeyEvent::from_xplm`] is: it says what made a keystroke
/// undecodable, whichever callback family was trying to decode it.
#[derive(thiserror::Error, Debug)]
pub(crate) enum KeyEventError {
    #[error("Unexpected key flags {0:b}")]
    InvalidFlags(xplm_sys::XPLMKeyFlags),

    #[error("Invalid or unsupported key with code: 0x{0:x}")]
    InvalidKey(c_char),
}

/// Actions that the mouse/cursor can perform
#[derive(Debug, Clone)]
pub enum MouseAction {
    /// The user pressed the mouse button down
    Down,
    /// The user moved the mouse with the mouse button down
    Drag,
    /// The user released the mouse button
    Up,
}

impl MouseAction {
    pub(crate) fn from_xplm(status: xplm_sys::XPLMMouseStatus) -> Option<MouseAction> {
        if status == xplm_sys::xplm_MouseDown as xplm_sys::XPLMMouseStatus {
            Some(MouseAction::Down)
        } else if status == xplm_sys::xplm_MouseDrag as xplm_sys::XPLMMouseStatus {
            Some(MouseAction::Drag)
        } else if status == xplm_sys::xplm_MouseUp as xplm_sys::XPLMMouseStatus {
            Some(MouseAction::Up)
        } else {
            None
        }
    }
}

/// A mouse event
///
/// Which coordinate space [`MouseEvent::position`] is in depends on the API that
/// delivered it: a plugin window's delegate gets the global X-Plane main-window space,
/// a cockpit device's [`DeviceInput`](crate::avionics::DeviceInput) hook gets that
/// device's own space. The event itself cannot tell the two apart, so the hook that
/// received it is what says.
#[derive(Debug)]
pub struct MouseEvent {
    /// The position of the mouse, in the coordinate space of whoever delivered the event
    position: Point<i32>,
    /// The action of the mouse
    action: MouseAction,
}

impl MouseEvent {
    /// Creates a new event
    pub(crate) fn new(position: Point<i32>, action: MouseAction) -> Self {
        MouseEvent { position, action }
    }
    /// Returns the position of the mouse, in the coordinate space of the callback this
    /// event came from - the global X-Plane main-window space for a plugin window, the
    /// device's own space for a cockpit device
    pub fn position(&self) -> Point<i32> {
        self.position
    }
    /// Returns the action that the user performed with the mouse
    pub fn action(&self) -> MouseAction {
        self.action.clone()
    }
}

/// A scroll event
///
/// [`ScrollEvent::position`] is in the coordinate space of the callback that delivered
/// it, as for [`MouseEvent`].
#[derive(Debug, Clone)]
pub struct ScrollEvent {
    /// The position of the mouse, in the coordinate space of whoever delivered the event
    position: Point<i32>,
    /// The amount of scroll in the X direction
    scroll_x: i32,
    /// The amount of scroll in the Y direction
    scroll_y: i32,
}

impl ScrollEvent {
    /// Creates a new event
    pub(crate) fn new(position: Point<i32>, scroll_x: i32, scroll_y: i32) -> Self {
        ScrollEvent {
            position,
            scroll_x,
            scroll_y,
        }
    }
    /// Returns the position of the mouse, in the coordinate space of the callback this
    /// event came from - see [`MouseEvent::position`]
    pub fn position(&self) -> Point<i32> {
        self.position
    }
    /// Returns the amount of scroll in the X direction
    pub fn scroll_x(&self) -> i32 {
        self.scroll_x
    }
    /// Returns the amount of scroll in the Y direction
    pub fn scroll_y(&self) -> i32 {
        self.scroll_y
    }
}

#[cfg(test)]
mod tests;
