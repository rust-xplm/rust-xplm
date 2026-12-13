#![deny(trivial_casts)]

//! Bindings to the X-Plane plugin SDK
//!
//! ## Feature Flags
//! - `xplm420` -- Enables wrappers for APIs introduced in X-Plane SDK 4.2.0.
//! - `xplm430` -- Enables wrappers for APIs introduced in X-Plane SDK 4.3.0.
//!   Implies `xplm420`.
//! - `xplm440` -- Enables wrappers for APIs introduced in X-Plane SDK 4.4.0.
//!   Implies `xplm430`. Enabled by default. APIs up to SDK 4.1.x are always
//!   available and require no feature.
//! - `flight_config` -- Enables the typed `flight::config` builders for the
//!   flight-initialization JSON format. Requires `xplm430`; adds dependencies
//!   on the [`serde`](https://crates.io/crates/serde) and
//!   [`serde_json`](https://crates.io/crates/serde_json) crates.
//! - `uom_conv` -- Enables the `uom_typed_dataref!` macro and the `uom`-typed
//!   `geometry::GeoPos3` conversions. This adds a dependency on the
//!   [`uom`](https://crates.io/crates/uom) crate.
//! - `number_validation` -- Enables the `NormalFloat` and `Range*` validators in
//!   [`crate::data::validated::validator`]. This adds a dependency on the
//!   [`num`](https://crates.io/crates/num) crate.

extern crate xplm_sys;

use std::ffi::CString;

// A compile-time assertion: the build fails here rather than at a wrong pixel or a read
// past a buffer. Declared before the modules below so they all see it, and allowed to be
// unused because its only callers so far are in `panel`, which needs `xplm440`.
#[allow(unused_macros)]
macro_rules! static_assert {
    ($cond:expr $(,)?) => {
        const _: () = {
            assert!($cond);
        };
    };
}

/// FFI utilities
mod ffi;
/// Path conversion
mod paths;
/// Plugin macro
mod plugin_macro;

/// Utilities that the xplane_plugin macro-generated code uses
///
mod internal;

#[cfg(test)]
pub mod test_stubs;

/// Cockpit devices: X-Plane's own avionics, and devices you create
//
// Held to Rust 2024's `unsafe_op_in_unsafe_fn` rule already (README convention #14):
// every unsafe operation - including a call to another `unsafe fn` - is inside its own
// `unsafe { }` block, even where this edition does not ask for one inside an `unsafe fn`
// body. Denying the lint on the module is what keeps that true as the module grows; it
// costs nothing today, because the blocks contain real unsafe operations and so are not
// reported as redundant, and it means the module needs no edit when the crate's edition
// moves. The rest of the crate still has 54 of these sites, which is a migration of its
// own (see the README's deferred-lint-pass note).
#[deny(unsafe_op_in_unsafe_fn)]
pub mod avionics;
/// Commands
pub mod command;
/// Datarefs
pub mod data;
/// Low-level drawing callbacks
pub mod draw;
/// Error detection
pub mod error;
/// SDK feature management
pub mod feature;
/// Flight initialization and user-aircraft placement
pub mod flight;
/// Flight loop callbacks
// TODO: Flight loop implementation that supports SDK 1.0
pub mod flight_loop;
/// 2D user interface geometry, 3-D vectors, rotations and geographic positions
pub mod geometry;
/// Simple drawing routines and coordinate conversion from XPLMGraphics.h
pub mod graphics;
/// Instanced drawing of scenery objects
pub mod instance;
#[cfg(feature = "xplm440")]
#[deny(unsafe_op_in_unsafe_fn)]
pub mod js;
/// User interface menus
pub mod menu;
/// Panel graphics: 2-D drawing for avionics screens and instrument panels
#[cfg(feature = "xplm440")]
#[deny(unsafe_op_in_unsafe_fn)]
pub mod panel;
/// Plugin creation and management
pub mod plugin;
/// Scenery object loading and library access
pub mod scenery;
/// Screen-global operations (monitor bounds, mouse coordinates)
pub mod screen;
/// In-memory PCM sound playback
pub mod sound;
#[cfg(feature = "xplm440")]
#[deny(unsafe_op_in_unsafe_fn)]
pub(crate) mod utils;
/// X-Plane and XPLM version info
pub mod versions;
/// Reading and writing the simulated weather
pub mod weather;
/// Relatively low-level windows
#[deny(unsafe_op_in_unsafe_fn)]
pub mod window;

/// Writes a message to the developer console and Log.txt file
///
/// No line terminator is added.
#[deprecated(note = "Please use the debug! or debugln! macro instead")]
pub fn debug<S: Into<String>>(message: S) {
    match CString::new(message.into()) {
        Ok(message_c) => unsafe { XPLMDebugString(message_c.as_ptr()) },
        Err(_) => unsafe {
            XPLMDebugString("[xplm] Invalid debug message\n\0".as_ptr() as *const _)
        },
    }
}

/// Re-export the signature of XPLMDebugString as it is needed in the debug macros.
/// By re-exporting we can avoid that users have to import xplm_sys into their plugin.
#[doc(hidden)]
pub use xplm_sys::XPLMDebugString;

/// Writes a message to the developer console and Log.txt file
#[macro_export]
macro_rules! debug {
    ($($arg:tt)*) => ({
        let formatted_string: String = std::fmt::format(std::format_args!($($arg)*));
        #[allow(unused_unsafe)] // Disable unnecessary unsafe block warning when embedded in unsafe function
        match std::ffi::CString::new(formatted_string) {
            Ok(c_str) => unsafe { $crate::XPLMDebugString(c_str.as_ptr()) },
            Err(_) => unsafe { $crate::XPLMDebugString("[xplm] Invalid debug message\n\0".as_ptr() as *const _) }
        }
    });
}

/// Writes a message to the developer console and Log.txt file, with a newline
#[macro_export]
#[allow(unused_unsafe)]
macro_rules! debugln {
    () => ($crate::debug!("\n"));
    ($($arg:tt)*) => ({
        let mut formatted_string: String = std::fmt::format(std::format_args!($($arg)*));
        formatted_string.push_str("\n");
        #[allow(unused_unsafe)] // Disable unnecessary unsafe block warning when embedded in unsafe function
        match std::ffi::CString::new(formatted_string) {
            Ok(c_str) => unsafe { $crate::XPLMDebugString(c_str.as_ptr()) },
            Err(_) => unsafe { $crate::XPLMDebugString("[xplm] Invalid debug message\n\0".as_ptr() as *const _) }
        }
    });
}

/// Attempts to locate a symbol. If it exists, returns a pointer to it
pub fn find_symbol<S: Into<String>>(name: S) -> *mut std::os::raw::c_void {
    use std::ptr;
    match std::ffi::CString::new(name.into()) {
        Ok(name_c) => unsafe { xplm_sys::XPLMFindSymbol(name_c.as_ptr()) },
        Err(_) => ptr::null_mut(),
    }
}

/// Speak the string and/or display it onscreen/in the ATC history window
pub fn speak<S: Into<String>>(msg: S) {
    match std::ffi::CString::new(msg.into()) {
        Ok(msg) => unsafe {
            xplm_sys::XPLMSpeakString(msg.as_ptr());
        },
        Err(_) => unsafe {
            crate::XPLMDebugString("[xplm] Invalid speak message\n\0".as_ptr() as *const _)
        },
    }
}
