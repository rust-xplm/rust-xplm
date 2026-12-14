// Licensed under either of:
/*
 * Apache License, Version 2.0:
 *
 * Copyright 2026 Sašo Kiselkov
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 * you may not use this file except in compliance with the License.
 * You may obtain a copy of the License at
 *
 *      http://www.apache.org/licenses/LICENSE-2.0
 *
 * Unless required by applicable law or agreed to in writing, software
 * distributed under the License is distributed on an "AS IS" BASIS,
 * WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
 * See the License for the specific language governing permissions and
 * limitations under the License.
 */
/*
 * MIT license:
 *
 * Copyright (c) 2026 Sašo Kiselkov
 *
 * Permission is hereby granted, free of charge, to any person obtaining a
 * copy of this software and associated documentation files (the "Software"),
 * to deal in the Software without restriction, including without limitation
 * the rights to use, copy, modify, merge, publish, distribute, sublicense,
 * and/or sell copies of the Software, and to permit persons to whom the
 * Software is furnished to do so, subject to the following conditions:
 *
 * The above copyright notice and this public notice shall be included in
 * all copies or substantial portions of the Software.
 *
 * THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
 * IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
 * FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
 * AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
 * LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
 * FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
 * DEALINGS IN THE SOFTWARE.
 */

//! Screen geometry across the whole desktop: the bounds of the X-Plane desktop,
//! the monitors on it, and where the mouse is (wraps the screen routines in
//! `XPLMDisplay.h`).
//!
//! X-Plane collects the windows it owns into one virtual "global desktop" and
//! measures that space in boxels. A boxel is a virtual pixel: at 100% UI scaling
//! it is exactly one screen pixel, and at 150% or 200% it is a square of them, so
//! a plugin that works in boxels keeps the same apparent size in every scaling
//! mode. The origin is the lower left corner of the entire desktop, not of the
//! main X-Plane window, so it is not necessarily (0, 0) and coordinates can be
//! negative. The desktop is always a complete rectangle: space left over between
//! monitors of different sizes or heights still counts as part of it, and
//! popped-out windows are not part of it at all. A modern window, one created by
//! [`Window::new_custom`](crate::window::Window::new_custom), uses these queries
//! instead of the older single-window ones. The SDK marks every routine below "NOT
//! thread-safe. Use ONLY from the main thread, in callbacks."

use std::ffi::c_void;

use crate::{
    debugln,
    geometry::{Point, Rect},
};

/// One monitor: the index X-Plane gives it and the rectangle that covers it.
///
/// Both [`monitor_bounds()`] and [`monitor_bounds_os()`] return this type, and the
/// index identifies the same monitor in each. The rectangles do not match,
/// because they are in different coordinate systems: boxels of the X-Plane global
/// desktop for [`monitor_bounds()`], real pixels of the operating system's own
/// desktop for [`monitor_bounds_os()`].
#[derive(Copy, Clone, Debug, Hash, Eq, PartialEq)]
pub struct MonitorBounds {
    /// The monitor's index, as X-Plane numbers it.
    ///
    /// Pass this to
    /// [`Window::set_positioning_mode`](crate::window::Window::set_positioning_mode)
    /// to place a window on this monitor.
    pub index: i32,
    /// The monitor's bounds, in the coordinate system of the query that produced
    /// this value.
    pub rect: Rect<i32>,
}

/// Returns the bounds of the entire X-Plane global desktop, in boxels.
///
/// This is multi-monitor aware. When the user runs X-Plane full-screen on two or
/// more monitors, one full-screen window each, the returned rectangle covers all
/// of those windows. Because the origin is the lower left of the desktop rather
/// than of the main window, the result does not necessarily start at (0, 0): with
/// two side-by-side 1080p displays, X-Plane full-screen on the right one only
/// gives a rectangle from (1920, 0) to (3840, 1080), and it starts at (0, 0) once
/// X-Plane draws on the left display too. The rectangle also includes any unusable
/// space between monitors of different sizes or at offset heights, and it does not
/// include popped-out windows, which live outside X-Plane's desktop.
pub fn global_bounds() -> Rect<i32> {
    let mut left = 0;
    let mut top = 0;
    let mut right = 0;
    let mut bottom = 0;
    unsafe { xplm_sys::XPLMGetScreenBoundsGlobal(&mut left, &mut top, &mut right, &mut bottom) };
    Rect::from_left_top_right_bottom(left, top, right, bottom)
}

// X-Plane calls this from inside one of the two monitor-bounds queries, once per
// monitor, on the main thread. The refcon is the `Vec` that query handed over, so
// this only appends. Both queries here pass a real `Vec`, so a NULL refcon means
// the call did not come from this module.
unsafe extern "C" fn get_bounds_cb(
    index: i32,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    refcon: *mut c_void,
) {
    let refcon = refcon as *mut Vec<MonitorBounds>;
    let Some(bounds): Option<&mut Vec<MonitorBounds>> = (unsafe { refcon.as_mut() }) else {
        debugln!("get_bounds_cb callback passed NULL refcon");
        return;
    };
    bounds.push(MonitorBounds {
        index,
        rect: Rect::from_left_top_right_bottom(left, top, right, bottom),
    });
}

/// Returns the bounds, in global desktop boxels, of every monitor that X-Plane
/// covers with a full-screen window.
///
/// A monitor is only reported when a full-screen X-Plane window covers it. A
/// monitor X-Plane is not drawing on is absent, and so is one holding only a
/// windowed X-Plane window. This list is therefore the monitors showing the
/// simulation, which is fewer than the machine has; use [`monitor_bounds_os()`]
/// for all of them.
///
/// When X-Plane is full-screen and the monitors are the same size and arranged
/// contiguously, the union of these rectangles is the same area
/// [`global_bounds()`] reports. It differs when X-Plane is windowed, or when
/// differently sized monitors leave unusable space inside the desktop.
pub fn monitor_bounds() -> Vec<MonitorBounds> {
    let mut bounds = vec![];
    unsafe {
        let bounds: *mut _ = &mut bounds;
        xplm_sys::XPLMGetAllMonitorBoundsGlobal(Some(get_bounds_cb), bounds as *mut _);
    }
    bounds
}

/// Returns the bounds, in operating system pixels, of every monitor the operating
/// system has.
///
/// Unlike [`monitor_bounds()`], this reports the hardware rather than X-Plane's
/// desktop: a monitor with no X-Plane window on it is still included, and an entry
/// here says nothing about whether X-Plane draws on that monitor.
///
/// The [`MonitorBounds::index`] values match those of [`monitor_bounds()`], so the
/// two lists describe the same monitors. The rectangles do not match: these are
/// real pixels in the operating system's desktop, while
/// [`monitor_bounds()`] reports boxels of X-Plane's, and the two desktops can
/// differ in both origin and scale.
pub fn monitor_bounds_os() -> Vec<MonitorBounds> {
    let mut bounds = vec![];
    unsafe {
        let bounds: *mut _ = &mut bounds;
        xplm_sys::XPLMGetAllMonitorBoundsOS(Some(get_bounds_cb), bounds as *mut _);
    }
    bounds
}

/// Returns the current position of the mouse, in global desktop boxels.
///
/// The origin is the lower left of the entire desktop, the same origin
/// [`global_bounds()`] uses, rather than the lower left of the main X-Plane
/// window. The reading follows the mouse onto secondary monitors and onto
/// popped-out windows, which the older main-window-relative query does not. This
/// is the position to compare against the bounds of a modern window, one created
/// by [`Window::new_custom`](crate::window::Window::new_custom).
pub fn mouse_location() -> Point<i32> {
    let mut x = 0;
    let mut y = 0;
    unsafe { xplm_sys::XPLMGetMouseLocationGlobal(&mut x, &mut y) };
    Point::from_xy(x, y)
}
