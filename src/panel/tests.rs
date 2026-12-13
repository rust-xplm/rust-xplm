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

//! Tests for the `panel` module: the value types' packing and layout, the line-cap stack,
//! the transform's push/pop discipline and the primitives' argument marshaling. The stubs
//! below are process-wide, so every stub-touching test holds `serialized()`.

use super::*;
use crate::command::Command;
use crate::geometry::{GeoPos2, Point, Rect, Size};
use std::cell::Cell;
use std::ffi::{c_char, c_void, CStr, CString};
use std::num::NonZeroU32;
use std::os::raw::{c_int, c_uint};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};

// The map-display and synthetic-vision families' tests, with the stubs they drive. The other
// families stay above for now; each moves out the same way when its own turn comes.
mod imgui;
mod map_display;
mod svt;

// ---- FFI stubs -------------------------------------------------------
// The panel-graphics symbols, so the test binary links. They record rather than assert: a
// panic inside an `extern "C"` function aborts the whole binary.

static STUB_LOCK: Mutex<()> = Mutex::new(());
/// Each panel SDK call the stubs saw, in call order.
static CALLS: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
/// The line cap `XPLMSetLineCap` was last given, as the `int` X-Plane sees it.
static LAST_CAP: Mutex<Option<i32>> = Mutex::new(None);
/// The last primitive drawn, with its vertices copied out.
static LAST_PRIMITIVE: Mutex<Option<SeenPrimitive>> = Mutex::new(None);
/// The last transform or scissor verb's arguments.
static LAST_ARGS: Mutex<Option<Vec<f64>>> = Mutex::new(None);

/// One primitive call, as the stub received it.
///
/// Vertices are copied: the pointer is into the caller's slice. `colors` is empty for the
/// plain forms, which is how the gradient forms are told apart from them.
#[derive(Debug, Clone, PartialEq)]
struct SeenPrimitive {
    name: &'static str,
    color: u32,
    width: Option<f32>,
    dash: Option<f32>,
    vertices: Vec<(f32, f32)>,
    colors: Vec<u32>,
}

fn serialized() -> MutexGuard<'static, ()> {
    STUB_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn record<T>(mutex: &'static Mutex<T>) -> MutexGuard<'static, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn calls() -> Vec<&'static str> {
    record(&CALLS).clone()
}

fn last_primitive() -> SeenPrimitive {
    record(&LAST_PRIMITIVE)
        .clone()
        .expect("a primitive was drawn")
}

fn last_args() -> Vec<f64> {
    record(&LAST_ARGS).clone().expect("a verb was applied")
}

fn reset() {
    record(&CALLS).clear();
    *record(&LAST_CAP) = None;
    *record(&LAST_PRIMITIVE) = None;
    *record(&LAST_ARGS) = None;
    *record(&FONTS) = FontStubs::empty();
    *record(&ATLASES) = AtlasStubs::empty();
    *record(&STENCIL) = StencilStubs::empty();
    *record(&TOUCH) = TouchStubs::empty();
    *record(&RETAINED) = RetainedStubs::empty();
    svt::clear();
    map_display::clear();
    imgui::clear();
}

/// Records that a symbol was called, by name.
fn saw(name: &'static str) {
    record(&CALLS).push(name);
}

/// Records a primitive whose vertices are plain positions.
///
/// # Safety
///
/// `vertices` must be `count` long.
unsafe fn saw_plain(
    name: &'static str,
    color: u32,
    width: Option<f32>,
    dash: Option<f32>,
    vertices: *const xplm_sys::XPLMVertex_t,
    count: c_int,
) {
    saw(name);
    let copied = if count > 0 {
        unsafe { std::slice::from_raw_parts(vertices, count as usize) }
            .iter()
            .map(|v| (v.x, v.y))
            .collect()
    } else {
        Vec::new()
    };
    *record(&LAST_PRIMITIVE) = Some(SeenPrimitive {
        name,
        color,
        width,
        dash,
        vertices: copied,
        colors: Vec::new(),
    });
}

/// Records a primitive whose vertices carry their own color.
///
/// # Safety
///
/// As [`saw_plain`].
unsafe fn saw_colored(
    name: &'static str,
    width: Option<f32>,
    vertices: *const xplm_sys::XPLMVertexColor_t,
    count: c_int,
) {
    saw(name);
    let (copied, colors): (Vec<(f32, f32)>, Vec<u32>) = if count > 0 {
        unsafe { std::slice::from_raw_parts(vertices, count as usize) }
            .iter()
            .map(|v| ((v.x, v.y), v.color))
            .unzip()
    } else {
        (Vec::new(), Vec::new())
    };
    *record(&LAST_PRIMITIVE) = Some(SeenPrimitive {
        name,
        color: 0,
        width,
        dash: None,
        vertices: copied,
        colors,
    });
}

fn saw_args(values: &[f64]) {
    *record(&LAST_ARGS) = Some(values.to_vec());
}

// ---- The two value crossings -----------------------------------------

#[no_mangle]
pub extern "C" fn XPLMMakeColor(red: f32, green: f32, blue: f32, alpha: f32) -> u32 {
    saw("XPLMMakeColor");
    // X-Plane's own packing and clamping: "ABGR byte order (alpha in the high byte, red
    // in the low byte)". The named constants are written from that sentence, so a constant
    // that drifts from it fails.
    let byte = |component: f32| (component.clamp(0.0, 1.0) * 255.0).round() as u32;
    (byte(alpha) << 24) | (byte(blue) << 16) | (byte(green) << 8) | byte(red)
}

#[no_mangle]
pub unsafe extern "C" fn XPLMSetLineCap(line_cap: xplm_sys::XPLMLineCap_t) {
    saw("XPLMSetLineCap");
    *record(&LAST_CAP) = Some(line_cap);
}

// ---- The transform and scissor stacks --------------------------------

#[no_mangle]
pub unsafe extern "C" fn XPLMTransformPush() {
    saw("XPLMTransformPush");
}

#[no_mangle]
pub unsafe extern "C" fn XPLMTransformPop() {
    saw("XPLMTransformPop");
}

#[no_mangle]
pub unsafe extern "C" fn XPLMTransformTranslate(dx: f32, dy: f32) {
    saw("XPLMTransformTranslate");
    saw_args(&[dx as f64, dy as f64]);
}

#[no_mangle]
pub unsafe extern "C" fn XPLMTransformRotate(center_x: f32, center_y: f32, angle: f32) {
    saw("XPLMTransformRotate");
    saw_args(&[center_x as f64, center_y as f64, angle as f64]);
}

#[no_mangle]
pub unsafe extern "C" fn XPLMTransformScale(scale_x: f32, scale_y: f32) {
    saw("XPLMTransformScale");
    saw_args(&[scale_x as f64, scale_y as f64]);
}

#[no_mangle]
pub unsafe extern "C" fn XPLMScissorPush() {
    saw("XPLMScissorPush");
}

#[no_mangle]
pub unsafe extern "C" fn XPLMScissorPop() {
    saw("XPLMScissorPop");
}

#[no_mangle]
pub unsafe extern "C" fn XPLMScissorSet(left: c_int, top: c_int, right: c_int, bottom: c_int) {
    saw("XPLMScissorSet");
    saw_args(&[left as f64, top as f64, right as f64, bottom as f64]);
}

#[no_mangle]
pub unsafe extern "C" fn XPLMScissorIntersect(
    left: c_int,
    top: c_int,
    right: c_int,
    bottom: c_int,
) {
    saw("XPLMScissorIntersect");
    saw_args(&[left as f64, top as f64, right as f64, bottom as f64]);
}

// ---- The nineteen primitive entry points ------------------------------

#[no_mangle]
pub unsafe extern "C" fn XPLMLines(
    color: u32,
    vertices: *const xplm_sys::XPLMVertex_t,
    count: c_int,
) {
    unsafe { saw_plain("XPLMLines", color, None, None, vertices, count) };
}

#[no_mangle]
pub unsafe extern "C" fn XPLMLinesWithWidth(
    color: u32,
    line_width: f32,
    vertices: *const xplm_sys::XPLMVertex_t,
    count: c_int,
) {
    unsafe {
        saw_plain(
            "XPLMLinesWithWidth",
            color,
            Some(line_width),
            None,
            vertices,
            count,
        );
    }
}

#[no_mangle]
pub unsafe extern "C" fn XPLMLinesc(vertices: *const xplm_sys::XPLMVertexColor_t, count: c_int) {
    unsafe { saw_colored("XPLMLinesc", None, vertices, count) };
}

#[no_mangle]
pub unsafe extern "C" fn XPLMLinescWithWidth(
    line_width: f32,
    vertices: *const xplm_sys::XPLMVertexColor_t,
    count: c_int,
) {
    unsafe { saw_colored("XPLMLinescWithWidth", Some(line_width), vertices, count) };
}

#[no_mangle]
pub unsafe extern "C" fn XPLMLinesStipple(
    color: u32,
    pts: *const xplm_sys::XPLMVertex_t,
    count: c_int,
    dash_length: f32,
    line_width: f32,
) {
    unsafe {
        saw_plain(
            "XPLMLinesStipple",
            color,
            Some(line_width),
            Some(dash_length),
            pts,
            count,
        );
    }
}

#[no_mangle]
pub unsafe extern "C" fn XPLMLineStrip(
    color: u32,
    pts: *const xplm_sys::XPLMVertex_t,
    count: c_int,
) {
    unsafe { saw_plain("XPLMLineStrip", color, None, None, pts, count) };
}

#[no_mangle]
pub unsafe extern "C" fn XPLMLineStripWithWidth(
    color: u32,
    line_width: f32,
    pts: *const xplm_sys::XPLMVertex_t,
    count: c_int,
) {
    unsafe {
        saw_plain(
            "XPLMLineStripWithWidth",
            color,
            Some(line_width),
            None,
            pts,
            count,
        );
    }
}

#[no_mangle]
pub unsafe extern "C" fn XPLMLineStripc(pts: *const xplm_sys::XPLMVertexColor_t, count: c_int) {
    unsafe { saw_colored("XPLMLineStripc", None, pts, count) };
}

#[no_mangle]
pub unsafe extern "C" fn XPLMLineStripcWithWidth(
    line_width: f32,
    pts: *const xplm_sys::XPLMVertexColor_t,
    count: c_int,
) {
    unsafe { saw_colored("XPLMLineStripcWithWidth", Some(line_width), pts, count) };
}

#[no_mangle]
pub unsafe extern "C" fn XPLMLineStripStipple(
    color: u32,
    pts: *const xplm_sys::XPLMVertex_t,
    count: c_int,
    dash_length: f32,
    line_width: f32,
) {
    unsafe {
        saw_plain(
            "XPLMLineStripStipple",
            color,
            Some(line_width),
            Some(dash_length),
            pts,
            count,
        );
    }
}

#[no_mangle]
pub unsafe extern "C" fn XPLMLineLoop(
    color: u32,
    pts: *const xplm_sys::XPLMVertex_t,
    count: c_int,
) {
    unsafe { saw_plain("XPLMLineLoop", color, None, None, pts, count) };
}

#[no_mangle]
pub unsafe extern "C" fn XPLMLineLoopWithWidth(
    color: u32,
    line_width: f32,
    pts: *const xplm_sys::XPLMVertex_t,
    count: c_int,
) {
    unsafe {
        saw_plain(
            "XPLMLineLoopWithWidth",
            color,
            Some(line_width),
            None,
            pts,
            count,
        );
    }
}

#[no_mangle]
pub unsafe extern "C" fn XPLMLineLoopc(pts: *const xplm_sys::XPLMVertexColor_t, count: c_int) {
    unsafe { saw_colored("XPLMLineLoopc", None, pts, count) };
}

#[no_mangle]
pub unsafe extern "C" fn XPLMLineLoopcWithWidth(
    line_width: f32,
    pts: *const xplm_sys::XPLMVertexColor_t,
    count: c_int,
) {
    unsafe { saw_colored("XPLMLineLoopcWithWidth", Some(line_width), pts, count) };
}

#[no_mangle]
pub unsafe extern "C" fn XPLMLineLoopStipple(
    color: u32,
    pts: *const xplm_sys::XPLMVertex_t,
    count: c_int,
    dash_length: f32,
    line_width: f32,
) {
    unsafe {
        saw_plain(
            "XPLMLineLoopStipple",
            color,
            Some(line_width),
            Some(dash_length),
            pts,
            count,
        );
    }
}

#[no_mangle]
pub unsafe extern "C" fn XPLMPolygon(
    color: u32,
    vertices: *const xplm_sys::XPLMVertex_t,
    count: c_int,
) {
    unsafe { saw_plain("XPLMPolygon", color, None, None, vertices, count) };
}

#[no_mangle]
pub unsafe extern "C" fn XPLMPolygonc(vertices: *const xplm_sys::XPLMVertexColor_t, count: c_int) {
    unsafe { saw_colored("XPLMPolygonc", None, vertices, count) };
}

#[no_mangle]
pub unsafe extern "C" fn XPLMQuadstrip(
    color: u32,
    vertices: *const xplm_sys::XPLMVertex_t,
    count: c_int,
) {
    unsafe { saw_plain("XPLMQuadstrip", color, None, None, vertices, count) };
}

#[no_mangle]
pub unsafe extern "C" fn XPLMQuadstripc(
    vertices: *const xplm_sys::XPLMVertexColor_t,
    count: c_int,
) {
    unsafe { saw_colored("XPLMQuadstripc", None, vertices, count) };
}

// ---- The fonts family -------------------------------------------------

/// What the font stubs answer, and what they saw. One struct so that `reset` clears every
/// scripted value and no test can leave an answer behind for the next one.
#[derive(Default)]
struct FontStubs {
    /// Answer `XPLMCreateFont` with a null handle instead of a font.
    creates_null: bool,
    /// Answers for successive `XPLMFontAddFace` calls, front to back; 1 once used up.
    face_answers: Vec<i32>,
    /// The character set of each created font, and the handle that creation returned.
    created_with: Vec<i32>,
    created: Vec<usize>,
    /// The `(font, path)` of each `XPLMFontAddFace` call, in call order.
    faces: Vec<(usize, String)>,
    /// The handle of each `XPLMDestroyFont` call, in call order.
    destroyed: Vec<usize>,
    /// What the metrics stub writes, and what it read: the size asked for, the handle, and
    /// the `structSize` the caller declared.
    metrics: (f32, f32, f32),
    metrics_size: Option<f32>,
    metrics_font: Option<usize>,
    metrics_struct_size: Option<i32>,
    /// What `XPLMFontMeasureString` returns, and what the three count calls return.
    measure: f32,
    counts: i32,
    /// Every text call - draw or measurement - in order.
    drawn: Vec<SeenText>,
}

impl FontStubs {
    const fn empty() -> Self {
        FontStubs {
            creates_null: false,
            face_answers: Vec::new(),
            created_with: Vec::new(),
            created: Vec::new(),
            faces: Vec::new(),
            destroyed: Vec::new(),
            metrics: (0.0, 0.0, 0.0),
            metrics_size: None,
            metrics_font: None,
            metrics_struct_size: None,
            measure: 0.0,
            counts: 0,
            drawn: Vec::new(),
        }
    }
}

/// One text call as the stub received it. A measurement carries no color, position or
/// justification, which is what those three `None`s mean.
#[derive(Debug, Clone, PartialEq)]
struct SeenText {
    name: &'static str,
    /// The handle, as a number, so it can be compared against the one creation returned.
    font: usize,
    color: Option<u32>,
    size: f32,
    at: Option<(f32, f32)>,
    text: String,
    /// `fixedSpacing`, `wrapWidth` or `angle`, whichever entry point carries one, and the
    /// `width` a count was measured against.
    extra: Option<f64>,
    justification: Option<i32>,
}

/// What a text entry point carries besides the handle and the string, so the twelve stubs
/// share one recording function.
struct TextCall {
    color: Option<u32>,
    size: f32,
    at: Option<(f32, f32)>,
    extra: Option<f64>,
    justification: Option<i32>,
}

static FONTS: Mutex<FontStubs> = Mutex::new(FontStubs::empty());
/// Handles the create stub hands out. Any distinct non-null value would do; a counter is
/// what makes "the handle a later call passed is the one this font was given" checkable.
static NEXT_FONT_HANDLE: AtomicUsize = AtomicUsize::new(0x4000);

fn fonts() -> MutexGuard<'static, FontStubs> {
    record(&FONTS)
}

fn texts() -> Vec<SeenText> {
    fonts().drawn.clone()
}

fn last_text() -> SeenText {
    fonts()
        .drawn
        .last()
        .cloned()
        .expect("a text call reached the stubs")
}

/// Copies a text call out of the arguments, including the string it carried.
///
/// # Safety
///
/// `text` must be a valid pointer to a NUL-terminated string.
unsafe fn saw_text(name: &'static str, font: *mut c_void, text: *const c_char, call: TextCall) {
    saw(name);
    let copied = unsafe { CStr::from_ptr(text) }
        .to_string_lossy()
        .into_owned();
    fonts().drawn.push(SeenText {
        name,
        font: font as usize,
        color: call.color,
        size: call.size,
        at: call.at,
        text: copied,
        extra: call.extra,
        justification: call.justification,
    });
}

/// A measurement: the font, the size and the string, and nothing a draw has.
fn call_measured(size: f32, width: Option<f64>) -> TextCall {
    TextCall {
        color: None,
        size,
        at: None,
        extra: width,
        justification: None,
    }
}

/// A draw: everything the params carried, plus whichever extra the entry point takes.
fn call_drawn(color: u32, size: f32, at: (f32, f32), extra: Option<f64>, just: c_int) -> TextCall {
    TextCall {
        color: Some(color),
        size,
        at: Some(at),
        extra,
        justification: Some(just),
    }
}

#[no_mangle]
pub unsafe extern "C" fn XPLMCreateFont(charset: c_int) -> *mut c_void {
    saw("XPLMCreateFont");
    let mut stubs = fonts();
    stubs.created_with.push(charset);
    if stubs.creates_null {
        return std::ptr::null_mut();
    }
    let handle = NEXT_FONT_HANDLE.fetch_add(1, Ordering::Relaxed);
    stubs.created.push(handle);
    handle as *mut c_void
}

#[no_mangle]
pub unsafe extern "C" fn XPLMDestroyFont(font: *mut c_void) {
    saw("XPLMDestroyFont");
    fonts().destroyed.push(font as usize);
}

#[no_mangle]
pub unsafe extern "C" fn XPLMFontAddFace(font: *mut c_void, ttf_path: *const c_char) -> c_int {
    saw("XPLMFontAddFace");
    let path = unsafe { CStr::from_ptr(ttf_path) }
        .to_string_lossy()
        .into_owned();
    let mut stubs = fonts();
    stubs.faces.push((font as usize, path));
    if stubs.face_answers.is_empty() {
        1
    } else {
        stubs.face_answers.remove(0)
    }
}

#[no_mangle]
pub unsafe extern "C" fn XPLMFontGetMetrics(
    font: *mut c_void,
    font_size: f32,
    out_metrics: *mut xplm_sys::XPLMFontMetrics_t,
) {
    saw("XPLMFontGetMetrics");
    let (height, ascent, descent) = {
        let mut stubs = fonts();
        stubs.metrics_struct_size = Some(unsafe { (*out_metrics).structSize });
        stubs.metrics_size = Some(font_size);
        stubs.metrics_font = Some(font as usize);
        stubs.metrics
    };
    unsafe {
        (*out_metrics).lineHeight = height;
        (*out_metrics).lineAscent = ascent;
        (*out_metrics).lineDescent = descent;
    }
}

#[no_mangle]
pub unsafe extern "C" fn XPLMFontMeasureString(
    font: *mut c_void,
    font_size: f32,
    string: *const c_char,
) -> f32 {
    unsafe {
        saw_text(
            "XPLMFontMeasureString",
            font,
            string,
            call_measured(font_size, None),
        )
    };
    fonts().measure
}

#[no_mangle]
pub unsafe extern "C" fn XPLMFontGetLineCount(
    font: *mut c_void,
    font_size: f32,
    string: *const c_char,
    width: f32,
) -> c_int {
    unsafe {
        saw_text(
            "XPLMFontGetLineCount",
            font,
            string,
            call_measured(font_size, Some(width as f64)),
        );
    };
    fonts().counts
}

#[no_mangle]
pub unsafe extern "C" fn XPLMFontFitForward(
    font: *mut c_void,
    font_size: f32,
    string: *const c_char,
    width: f32,
) -> c_int {
    unsafe {
        saw_text(
            "XPLMFontFitForward",
            font,
            string,
            call_measured(font_size, Some(width as f64)),
        );
    };
    fonts().counts
}

#[no_mangle]
pub unsafe extern "C" fn XPLMFontFitReverse(
    font: *mut c_void,
    font_size: f32,
    string: *const c_char,
    width: f32,
) -> c_int {
    unsafe {
        saw_text(
            "XPLMFontFitReverse",
            font,
            string,
            call_measured(font_size, Some(width as f64)),
        );
    };
    fonts().counts
}

#[no_mangle]
pub unsafe extern "C" fn XPLMFontDrawString(
    font: *mut c_void,
    color: u32,
    font_size: f32,
    x: f32,
    y: f32,
    string: *const c_char,
    justification: c_int,
) {
    unsafe {
        saw_text(
            "XPLMFontDrawString",
            font,
            string,
            call_drawn(color, font_size, (x, y), None, justification),
        );
    }
}

#[no_mangle]
pub unsafe extern "C" fn XPLMFontDrawStringFixedSpacing(
    font: *mut c_void,
    color: u32,
    font_size: f32,
    x: f32,
    y: f32,
    string: *const c_char,
    fixed_spacing: c_int,
    justification: c_int,
) {
    unsafe {
        saw_text(
            "XPLMFontDrawStringFixedSpacing",
            font,
            string,
            call_drawn(
                color,
                font_size,
                (x, y),
                Some(fixed_spacing as f64),
                justification,
            ),
        );
    }
}

#[no_mangle]
pub unsafe extern "C" fn XPLMFontDrawStringWordWrapped(
    font: *mut c_void,
    color: u32,
    font_size: f32,
    x: f32,
    y: f32,
    string: *const c_char,
    wrap_width: c_int,
    justification: c_int,
) {
    unsafe {
        saw_text(
            "XPLMFontDrawStringWordWrapped",
            font,
            string,
            call_drawn(
                color,
                font_size,
                (x, y),
                Some(wrap_width as f64),
                justification,
            ),
        );
    }
}

#[no_mangle]
pub unsafe extern "C" fn XPLMFontDrawStringRotated(
    font: *mut c_void,
    color: u32,
    font_size: f32,
    x: f32,
    y: f32,
    string: *const c_char,
    angle: f32,
    justification: c_int,
) {
    unsafe {
        saw_text(
            "XPLMFontDrawStringRotated",
            font,
            string,
            call_drawn(color, font_size, (x, y), Some(angle as f64), justification),
        );
    }
}

// ---- The atlas and texture-source families ------------------------------

/// What the atlas stubs answer, and what they saw. One struct so that `reset` clears every
/// scripted value and no test can leave an answer behind for the next one.
#[derive(Default)]
struct AtlasStubs {
    /// Answer `XPLMCreateTextureAtlas` with a null handle instead of an atlas.
    creates_null: bool,
    /// Answers for successive `add_*` calls, front to back; the next index in sequence once
    /// they run out.
    add_answers: Vec<i32>,
    /// The index the next unscripted `add_*` answers with, so a test that scripts nothing still
    /// sees X-Plane's counting rather than a constant.
    issued: i32,
    /// The handle of each created and each destroyed atlas, in call order.
    created: Vec<usize>,
    destroyed: Vec<usize>,
    /// The handle of each `XPLMTextureAtlasBake` call, in call order.
    baked: Vec<usize>,
    /// Each `add_*` call, in call order.
    added: Vec<SeenAdd>,
    /// What the two image-size getters answer.
    size: (i32, i32),
    /// The `(atlas, index)` of every size getter call, so "both getters, in either state" is a
    /// fact from the log rather than a claim.
    asked_size: Vec<(usize, i32)>,
    /// Every image draw - atlas or texture source - in call order.
    drawn: Vec<SeenImage>,
}

impl AtlasStubs {
    const fn empty() -> Self {
        AtlasStubs {
            creates_null: false,
            add_answers: Vec::new(),
            issued: 0,
            created: Vec::new(),
            destroyed: Vec::new(),
            baked: Vec::new(),
            added: Vec::new(),
            size: (0, 0),
            asked_size: Vec::new(),
            drawn: Vec::new(),
        }
    }
}

/// One `add_*` call as the stub received it, with only the payload that entry point has: four
/// forms, four shapes, so which form was called is visible in the type rather than in which
/// `Option`s happen to be `Some`.
#[derive(Debug, Clone, PartialEq)]
struct SeenAdd {
    name: &'static str,
    atlas: usize,
    payload: AddPayload,
}

#[derive(Debug, Clone, PartialEq)]
enum AddPayload {
    File {
        path: String,
    },
    FileSet {
        path: String,
        cells: (i32, i32),
    },
    /// Raw pixels: the dimensions X-Plane was given, the pointer as a number, and the four bytes
    /// it points at. The buffer's length is gone at `as_ptr()` - the gap the wrapper checks
    /// before making the call at all.
    Pixels {
        dimensions: (i32, i32),
        pixels: usize,
        first: [u8; 4],
    },
    PixelsSet {
        dimensions: (i32, i32),
        cells: (i32, i32),
        pixels: usize,
        first: [u8; 4],
    },
}

/// One image draw as the stub received it: which atlas or which texture source, which image in
/// it, the tint, the panel arguments in the order the entry point takes them, and the mesh for
/// the two commands that have one.
#[derive(Debug, Clone, PartialEq)]
struct SeenImage {
    name: &'static str,
    /// The atlas handle, or the texture source's own number for the two source draws.
    subject: usize,
    index: Option<i32>,
    tint: u32,
    scalars: Vec<f64>,
    mesh: Option<Vec<(f32, f32, f32, f32)>>,
}

static ATLASES: Mutex<AtlasStubs> = Mutex::new(AtlasStubs::empty());
/// Handles the create stub hands out. Any distinct non-null value would do; a counter is what
/// makes "the handle a later call passed is the one this atlas was given" checkable.
static NEXT_ATLAS_HANDLE: AtomicUsize = AtomicUsize::new(0x8000);

fn atlases() -> MutexGuard<'static, AtlasStubs> {
    record(&ATLASES)
}

fn added() -> Vec<SeenAdd> {
    atlases().added.clone()
}

fn last_add() -> SeenAdd {
    atlases()
        .added
        .last()
        .cloned()
        .expect("an add reached the stubs")
}

fn images() -> Vec<SeenImage> {
    atlases().drawn.clone()
}

fn last_image() -> SeenImage {
    atlases()
        .drawn
        .last()
        .cloned()
        .expect("an image draw reached the stubs")
}

/// Copies a path out of the arguments.
///
/// # Safety
///
/// `path` must be a valid pointer to a NUL-terminated string.
unsafe fn copied_path(path: *const c_char) -> String {
    unsafe { CStr::from_ptr(path) }
        .to_string_lossy()
        .into_owned()
}

/// The first pixel of a raw-pixel buffer: enough to show that the pointer X-Plane received is the
/// one the plugin handed over.
///
/// # Safety
///
/// `pixels` must point at at least four bytes.
unsafe fn copied_pixel(pixels: *const u8) -> [u8; 4] {
    let mut first = [0; 4];
    first.copy_from_slice(unsafe { std::slice::from_raw_parts(pixels, 4) });
    first
}

/// Copies a textured mesh out of the arguments, as the four floats each vertex carries.
///
/// # Safety
///
/// `mesh` must be `count` vertices long.
unsafe fn copied_mesh(
    mesh: *const xplm_sys::XPLMTextureVertex_t,
    count: c_int,
) -> Vec<(f32, f32, f32, f32)> {
    if count <= 0 {
        return Vec::new();
    }
    unsafe { std::slice::from_raw_parts(mesh, count as usize) }
        .iter()
        .map(|vertex| (vertex.x, vertex.y, vertex.s, vertex.t))
        .collect()
}

/// Records an `add_*` call and answers it the way X-Plane would: the next scripted index, or the
/// next index in sequence.
fn saw_add(name: &'static str, atlas: usize, payload: AddPayload) -> c_int {
    saw(name);
    let mut stubs = atlases();
    stubs.added.push(SeenAdd {
        name,
        atlas,
        payload,
    });
    if stubs.add_answers.is_empty() {
        let index = stubs.issued;
        stubs.issued += 1;
        index
    } else {
        stubs.add_answers.remove(0)
    }
}

/// Records one image draw.
fn saw_image(
    name: &'static str,
    subject: usize,
    index: Option<i32>,
    tint: u32,
    scalars: Vec<f64>,
    mesh: Option<Vec<(f32, f32, f32, f32)>>,
) {
    saw(name);
    atlases().drawn.push(SeenImage {
        name,
        subject,
        index,
        tint,
        scalars,
        mesh,
    });
}

#[no_mangle]
pub unsafe extern "C" fn XPLMCreateTextureAtlas() -> *mut c_void {
    saw("XPLMCreateTextureAtlas");
    let mut stubs = atlases();
    if stubs.creates_null {
        return std::ptr::null_mut();
    }
    let handle = NEXT_ATLAS_HANDLE.fetch_add(1, Ordering::Relaxed);
    stubs.created.push(handle);
    handle as *mut c_void
}

#[no_mangle]
pub unsafe extern "C" fn XPLMDestroyTextureAtlas(texture_atlas: *mut c_void) {
    saw("XPLMDestroyTextureAtlas");
    atlases().destroyed.push(texture_atlas as usize);
}

#[no_mangle]
pub unsafe extern "C" fn XPLMTextureAtlasAddImageFile(
    texture_atlas: *mut c_void,
    image_file_path: *const c_char,
) -> c_int {
    let path = unsafe { copied_path(image_file_path) };
    saw_add(
        "XPLMTextureAtlasAddImageFile",
        texture_atlas as usize,
        AddPayload::File { path },
    )
}

#[no_mangle]
pub unsafe extern "C" fn XPLMTextureAtlasAddImageFileSet(
    texture_atlas: *mut c_void,
    image_file_path: *const c_char,
    cells_x: c_int,
    cells_y: c_int,
) -> c_int {
    let path = unsafe { copied_path(image_file_path) };
    saw_add(
        "XPLMTextureAtlasAddImageFileSet",
        texture_atlas as usize,
        AddPayload::FileSet {
            path,
            cells: (cells_x, cells_y),
        },
    )
}

#[no_mangle]
pub unsafe extern "C" fn XPLMTextureAtlasAddImage(
    texture_atlas: *mut c_void,
    image: *const u8,
    width: c_int,
    height: c_int,
) -> c_int {
    let first = unsafe { copied_pixel(image) };
    saw_add(
        "XPLMTextureAtlasAddImage",
        texture_atlas as usize,
        AddPayload::Pixels {
            dimensions: (width, height),
            pixels: image as usize,
            first,
        },
    )
}

#[no_mangle]
pub unsafe extern "C" fn XPLMTextureAtlasAddImageSet(
    texture_atlas: *mut c_void,
    image: *const u8,
    width: c_int,
    height: c_int,
    cells_x: c_int,
    cells_y: c_int,
) -> c_int {
    let first = unsafe { copied_pixel(image) };
    saw_add(
        "XPLMTextureAtlasAddImageSet",
        texture_atlas as usize,
        AddPayload::PixelsSet {
            dimensions: (width, height),
            cells: (cells_x, cells_y),
            pixels: image as usize,
            first,
        },
    )
}

#[no_mangle]
pub unsafe extern "C" fn XPLMTextureAtlasBake(texture_atlas: *mut c_void) {
    saw("XPLMTextureAtlasBake");
    atlases().baked.push(texture_atlas as usize);
}

#[no_mangle]
pub unsafe extern "C" fn XPLMTextureAtlasGetImageWidth(
    texture_atlas: *mut c_void,
    image_index: c_int,
) -> c_int {
    saw("XPLMTextureAtlasGetImageWidth");
    atlases()
        .asked_size
        .push((texture_atlas as usize, image_index));
    atlases().size.0
}

#[no_mangle]
pub unsafe extern "C" fn XPLMTextureAtlasGetImageHeight(
    texture_atlas: *mut c_void,
    image_index: c_int,
) -> c_int {
    saw("XPLMTextureAtlasGetImageHeight");
    atlases()
        .asked_size
        .push((texture_atlas as usize, image_index));
    atlases().size.1
}

#[no_mangle]
pub unsafe extern "C" fn XPLMTextureAtlasDrawAt(
    texture_atlas: *mut c_void,
    image_index: c_int,
    tint_color: u32,
    x: f32,
    y: f32,
) {
    saw_image(
        "XPLMTextureAtlasDrawAt",
        texture_atlas as usize,
        Some(image_index),
        tint_color,
        vec![x as f64, y as f64],
        None,
    );
}

#[no_mangle]
pub unsafe extern "C" fn XPLMTextureAtlasDrawIn(
    texture_atlas: *mut c_void,
    image_index: c_int,
    tint_color: u32,
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
) {
    saw_image(
        "XPLMTextureAtlasDrawIn",
        texture_atlas as usize,
        Some(image_index),
        tint_color,
        vec![left as f64, top as f64, right as f64, bottom as f64],
        None,
    );
}

#[no_mangle]
pub unsafe extern "C" fn XPLMTextureAtlasDrawStretched(
    texture_atlas: *mut c_void,
    image_index: c_int,
    tint_color: u32,
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
) {
    saw_image(
        "XPLMTextureAtlasDrawStretched",
        texture_atlas as usize,
        Some(image_index),
        tint_color,
        vec![left as f64, top as f64, right as f64, bottom as f64],
        None,
    );
}

#[no_mangle]
pub unsafe extern "C" fn XPLMTextureAtlasDrawScaled(
    texture_atlas: *mut c_void,
    image_index: c_int,
    tint_color: u32,
    x_panel: f32,
    y_panel: f32,
    x_atlas: f32,
    y_atlas: f32,
    x_scale: f32,
    y_scale: f32,
    rotate_cw: f32,
) {
    saw_image(
        "XPLMTextureAtlasDrawScaled",
        texture_atlas as usize,
        Some(image_index),
        tint_color,
        vec![
            x_panel as f64,
            y_panel as f64,
            x_atlas as f64,
            y_atlas as f64,
            x_scale as f64,
            y_scale as f64,
            rotate_cw as f64,
        ],
        None,
    );
}

#[no_mangle]
pub unsafe extern "C" fn XPLMTextureAtlasDrawMesh(
    texture_atlas: *mut c_void,
    image_index: c_int,
    tint_color: u32,
    vertices: *const xplm_sys::XPLMTextureVertex_t,
    count: c_int,
) {
    let mesh = unsafe { copied_mesh(vertices, count) };
    saw_image(
        "XPLMTextureAtlasDrawMesh",
        texture_atlas as usize,
        Some(image_index),
        tint_color,
        vec![count as f64],
        Some(mesh),
    );
}

#[no_mangle]
pub unsafe extern "C" fn XPLMTextureSourceDrawIn(
    tex: c_int,
    tint: u32,
    left: c_int,
    top: c_int,
    right: c_int,
    bottom: c_int,
) {
    saw_image(
        "XPLMTextureSourceDrawIn",
        tex as usize,
        None,
        tint,
        vec![left as f64, top as f64, right as f64, bottom as f64],
        None,
    );
}

#[no_mangle]
pub unsafe extern "C" fn XPLMTextureSourceDrawMesh(
    tex: c_int,
    tint: u32,
    mesh: *const xplm_sys::XPLMTextureVertex_t,
    count: c_int,
) {
    let vertices = unsafe { copied_mesh(mesh, count) };
    saw_image(
        "XPLMTextureSourceDrawMesh",
        tex as usize,
        None,
        tint,
        vec![count as f64],
        Some(vertices),
    );
}

// ---- The stencil family ------------------------------------------------

/// What the stencil entry points saw. `EndSetup` and `Clear` carry no arguments and so live in
/// `CALLS` alone; the two that take the pair are recorded there too, because which pair arrived
/// with which call is the entire content of this family.
#[derive(Default)]
struct StencilStubs {
    /// Every `XPLMBeginSetupStencilMask` and `XPLMUseStencilMask` call, in call order.
    paired: Vec<SeenStencil>,
}

impl StencilStubs {
    const fn empty() -> Self {
        StencilStubs { paired: Vec::new() }
    }
}

/// One stencil call that took the pair, as `c_uint` received it - which is how "the `u8` arrived
/// whole" is visible at the other end.
#[derive(Debug, Clone, PartialEq)]
struct SeenStencil {
    name: &'static str,
    bits: u32,
    mask: u32,
}

static STENCIL: Mutex<StencilStubs> = Mutex::new(StencilStubs::empty());

/// The pair-taking calls as `(entry point, bits, mask)`, in call order: the shape almost every
/// assertion below is about, including the ones about calls that come between two of them.
fn stencil_pairs() -> Vec<(&'static str, u32, u32)> {
    record(&STENCIL)
        .paired
        .iter()
        .map(|call| (call.name, call.bits, call.mask))
        .collect()
}

#[no_mangle]
pub unsafe extern "C" fn XPLMBeginSetupStencilMask(bits: c_uint, mask: c_uint) {
    saw("XPLMBeginSetupStencilMask");
    record(&STENCIL).paired.push(SeenStencil {
        name: "XPLMBeginSetupStencilMask",
        bits,
        mask,
    });
}

#[no_mangle]
pub unsafe extern "C" fn XPLMEndSetupStencilMask() {
    saw("XPLMEndSetupStencilMask");
}

#[no_mangle]
pub unsafe extern "C" fn XPLMUseStencilMask(bits: c_uint, mask: c_uint) {
    saw("XPLMUseStencilMask");
    record(&STENCIL).paired.push(SeenStencil {
        name: "XPLMUseStencilMask",
        bits,
        mask,
    });
}

#[no_mangle]
pub unsafe extern "C" fn XPLMClearStencilMask() {
    saw("XPLMClearStencilMask");
}

// ---- The touch family ---------------------------------------------------

/// What the touch entry points saw, and the answer `XPLMAccumulateTouchZone` gives back.
#[derive(Default)]
struct TouchStubs {
    /// Every zone declared, in call order.
    zones: Vec<SeenZone>,
    /// The name of every `XPLMFindCommand` lookup, in order, so a test can see which command a
    /// zone was built from.
    lookups: Vec<String>,
    /// What `XPLMAccumulateTouchZone` answers: the pressed state a frame is drawn from.
    held: c_int,
}

impl TouchStubs {
    const fn empty() -> Self {
        TouchStubs {
            zones: Vec::new(),
            lookups: Vec::new(),
            held: 0,
        }
    }
}

/// One zone, as the spec reached the call.
///
/// `command` is the pointer X-Plane was handed, as a `usize`, so a test can compare it with a
/// `Command`'s own id without a reference having to outlive the call.
#[derive(Debug, Clone, PartialEq)]
struct SeenZone {
    struct_size: c_int,
    kind: c_int,
    command: usize,
    identifier: c_int,
    /// `(left, top, right, bottom)` - the order the spec spells, which is not the order this
    /// crate's `Rect` accessor yields, and swapping two of them is the bug this records.
    edges: (c_int, c_int, c_int, c_int),
}

static TOUCH: Mutex<TouchStubs> = Mutex::new(TouchStubs::empty());
/// Handles handed out for looked-up commands, so two commands are two different references.
static NEXT_COMMAND: AtomicUsize = AtomicUsize::new(0xC000);

/// The zones as declared, in call order.
fn zones() -> Vec<SeenZone> {
    record(&TOUCH).zones.clone()
}

/// Scripts `XPLMAccumulateTouchZone`'s answer, i.e. whether the next zone is being held.
fn script_held(held: bool) {
    record(&TOUCH).held = c_int::from(held);
}

#[no_mangle]
pub unsafe extern "C" fn XPLMAccumulateTouchZone(
    spec: *mut xplm_sys::XPLMTouchZoneSpec_t,
) -> c_int {
    saw("XPLMAccumulateTouchZone");
    if spec.is_null() {
        // A null here is the crate's bug, not a case to script; record nothing rather than panic
        // inside an `extern "C"` function, which takes the whole test binary with it.
        return 0;
    }
    let spec = unsafe { &*spec };
    let seen = SeenZone {
        struct_size: spec.structSize,
        kind: spec.type_,
        command: spec.command as usize,
        identifier: spec.identifier,
        edges: (spec.left, spec.top, spec.right, spec.bottom),
    };
    // Two short acquisitions rather than one guard held across both: every test here is already
    // inside `serialized()`, and a stub that could deadlock on itself would be a worse fixture
    // than one that reads the script twice.
    let held = record(&TOUCH).held;
    record(&TOUCH).zones.push(seen);
    held
}

/// A distinct non-null reference per name, which is what X-Plane's own contract is: a name that
/// exists has one command, and the same name has the same one.
#[no_mangle]
pub unsafe extern "C" fn XPLMFindCommand(name: *const c_char) -> *mut c_void {
    let text = if name.is_null() {
        "(null)".to_string()
    } else {
        unsafe { CStr::from_ptr(name) }
            .to_string_lossy()
            .into_owned()
    };
    record(&TOUCH).lookups.push(text);
    NEXT_COMMAND.fetch_add(1, Ordering::Relaxed) as *mut c_void
}

// ---- Retained drawing --------------------------------------------------

/// What the recording family scripted and saw: the pair, the replays and the releases - which
/// together are the whole of what X-Plane can be asked to do with a recorded drawing.
struct RetainedStubs {
    /// Answer `XPLMEndRetainedDrawing` with a null handle instead of a drawing.
    ends_null: bool,
    /// How many sessions X-Plane was asked to open, so "refused before the call" is a count.
    began: usize,
    /// The handle each `XPLMEndRetainedDrawing` answered with; `0` for a null.
    ended: Vec<usize>,
    /// The handle of each `XPLMDrawRetained` call, in call order.
    replayed: Vec<usize>,
    /// The handle of each `XPLMDestroyRetainedDrawing` call, in call order.
    destroyed: Vec<usize>,
}

impl RetainedStubs {
    const fn empty() -> Self {
        RetainedStubs {
            ends_null: false,
            began: 0,
            ended: Vec::new(),
            replayed: Vec::new(),
            destroyed: Vec::new(),
        }
    }
}

static RETAINED: Mutex<RetainedStubs> = Mutex::new(RetainedStubs::empty());
/// Handles handed out for finished recordings, so two recordings are two different drawings.
static NEXT_RETAINED_HANDLE: AtomicUsize = AtomicUsize::new(0xA000);

fn retained() -> MutexGuard<'static, RetainedStubs> {
    record(&RETAINED)
}

/// Scripts `XPLMEndRetainedDrawing` to answer no drawing at all.
fn script_ends_null() {
    retained().ends_null = true;
}

#[no_mangle]
pub unsafe extern "C" fn XPLMBeginRetainedDrawing() {
    saw("XPLMBeginRetainedDrawing");
    retained().began += 1;
}

#[no_mangle]
pub unsafe extern "C" fn XPLMEndRetainedDrawing() -> *mut c_void {
    saw("XPLMEndRetainedDrawing");
    if retained().ends_null {
        retained().ended.push(0);
        return std::ptr::null_mut();
    }
    let handle = NEXT_RETAINED_HANDLE.fetch_add(1, Ordering::Relaxed) as *mut c_void;
    retained().ended.push(handle as usize);
    handle
}

#[no_mangle]
pub unsafe extern "C" fn XPLMDrawRetained(drawing: *mut c_void) {
    saw("XPLMDrawRetained");
    retained().replayed.push(drawing as usize);
}

#[no_mangle]
pub unsafe extern "C" fn XPLMDestroyRetainedDrawing(drawing: *mut c_void) {
    saw("XPLMDestroyRetainedDrawing");
    retained().destroyed.push(drawing as usize);
}

// ---- Fixtures ---------------------------------------------------------

/// A root surface: what one callback's worth of painting starts from.
fn root() -> GraphicsContext<'static, Unrotated, Drawing> {
    GraphicsContext::root()
}

/// The rectangle standing in for a button, for the tests that are about a zone's payload and not
/// about where the zone is. A function because `Rect`'s constructor is not `const`.
fn zone() -> Rect<i32> {
    Rect::from_left_top_right_bottom(10, 40, 60, 5)
}

const QUAD: [Vertex; 4] = [
    Vertex { x: 0.0, y: 0.0 },
    Vertex { x: 10.0, y: 0.0 },
    Vertex { x: 10.0, y: 10.0 },
    Vertex { x: 0.0, y: 10.0 },
];

/// Three textured vertices: the smallest mesh either texture command accepts.
const TRIANGLE: [TextureVertex; 3] = [
    TextureVertex {
        x: 0.0,
        y: 0.0,
        s: 0.0,
        t: 0.0,
    },
    TextureVertex {
        x: 1.0,
        y: 0.0,
        s: 1.0,
        t: 0.0,
    },
    TextureVertex {
        x: 0.5,
        y: 1.0,
        s: 0.5,
        t: 1.0,
    },
];

/// Two vertices: enough for the line families, which have no minimum.
fn gradient_pair() -> [VertexColor; 2] {
    [
        VertexColor {
            x: 0.0,
            y: 0.0,
            color: Color::BLACK,
        },
        VertexColor {
            x: 4.0,
            y: 6.0,
            color: Color::WHITE,
        },
    ]
}

/// Four colored vertices, the smallest input the filled gradient forms accept.
fn gradient_quad() -> [VertexColor; 4] {
    [
        VertexColor {
            x: 0.0,
            y: 0.0,
            color: Color::BLACK,
        },
        VertexColor {
            x: 4.0,
            y: 0.0,
            color: Color::rgba(1.0, 0.0, 0.0, 1.0),
        },
        VertexColor {
            x: 4.0,
            y: 4.0,
            color: Color::rgba(0.0, 1.0, 0.0, 1.0),
        },
        VertexColor {
            x: 0.0,
            y: 4.0,
            color: Color::WHITE,
        },
    ]
}

/// An unbaked atlas, with a handle the stub handed out.
fn stub_atlas() -> TextureAtlas<Unbaked> {
    TextureAtlas::new().expect("the stub hands out a handle")
}

/// The handle the atlas created most recently was given.
fn atlas_handle() -> usize {
    atlases()
        .created
        .last()
        .copied()
        .expect("an atlas was created")
}

/// A baked atlas in the shape the draw commands want, with the handle behind it.
fn baked_atlas() -> (Rc<TextureAtlasBaked>, usize) {
    let atlas = stub_atlas();
    let handle = atlas_handle();
    (Rc::new(atlas.bake()), handle)
}

/// A raw-pixel buffer exactly as long as `width * height * 4`, with a first pixel that can be
/// recognized at the other end of a pointer.
fn rgba_sheet(width: u32, height: u32) -> Vec<u8> {
    let mut rgba = vec![7u8; width as usize * height as usize * BYTES_PER_PIXEL];
    rgba[..4].copy_from_slice(&[10, 20, 30, 255]);
    rgba
}

/// A non-zero dimension or cell count, which is what every one of those arguments is.
fn nz(value: u32) -> NonZeroU32 {
    NonZeroU32::new(value).expect("a non-zero size")
}

// ---- Tests -----------------------------------------------------------

/// `Color::rgba` is a pass-through to X-Plane's packing, and the constants agree with what
/// X-Plane answers for the same four components.
#[test]
fn a_color_is_abgr_whichever_way_it_is_made() {
    let _guard = serialized();
    reset();

    assert_eq!(Color::rgba(0.25, 0.5, 0.75, 1.0).as_raw(), 0xFF_BF_80_40);
    // Clamping is X-Plane's, so the answer is always a color.
    assert_eq!(Color::rgba(2.0, -1.0, 0.5, 0.0).as_raw(), 0x00_80_00_FF);
    assert_eq!(calls(), vec!["XPLMMakeColor"; 2]);

    reset();
    assert_eq!(Color::TRANSPARENT.as_raw(), 0x0000_0000);
    assert_eq!(Color::BLACK.as_raw(), 0xFF00_0000);
    assert_eq!(Color::WHITE.as_raw(), 0xFFFF_FFFF);
    assert!(calls().is_empty(), "a constant must not cost a call");
    assert_eq!(
        Color::rgba(1.0, 1.0, 1.0, 1.0).as_raw(),
        Color::WHITE.as_raw(),
        "the constants are the packing X-Plane describes"
    );
    assert_eq!(
        Color::rgba(0.0, 0.0, 0.0, 0.0).as_raw(),
        Color::TRANSPARENT.as_raw()
    );
    assert_eq!(
        Color::default(),
        Color::TRANSPARENT,
        "and the default is the one color that cannot paint anything nobody asked for"
    );
}

/// `to_rgba_bytes` reads the packed word out in memory order. It holds the stub lock because
/// `Color::rgba` goes through `XPLMMakeColor`: a value call still lands in the process-wide
/// log every other test here asserts against.
#[test]
fn rgba_bytes_are_the_packed_word_in_memory_order() {
    let _guard = serialized();
    let color = Color::rgba(0.1, 0.2, 0.3, 0.4);
    assert_eq!(
        color.to_rgba_bytes(),
        color.as_raw().to_le_bytes(),
        "the byte order is the word's own, read little-endian"
    );
    assert_eq!(
        Color::WHITE.to_rgba_bytes(),
        [0xFF, 0xFF, 0xFF, 0xFF],
        "white is the same four bytes either way"
    );
    assert_eq!(
        Color::BLACK.to_rgba_bytes(),
        [0x00, 0x00, 0x00, 0xFF],
        "opaque black is R=0 G=0 B=0 A=255, which is what a texture buffer wants"
    );
}

/// The layout that lets a `&[Vertex]` be handed over as `XPLMVertex_t`, stated as a test as
/// well as a `const` assertion: a future field must break here, not in a wrong pixel.
#[test]
fn the_vertex_types_are_the_sdk_structs() {
    assert_eq!(std::mem::size_of::<Vertex>(), 8);
    assert_eq!(std::mem::size_of::<VertexColor>(), 12);
    assert_eq!(std::mem::size_of::<TextureVertex>(), 16);
    assert_eq!(
        std::mem::size_of::<Vertex>(),
        std::mem::size_of::<xplm_sys::XPLMVertex_t>()
    );
    assert_eq!(
        std::mem::size_of::<VertexColor>(),
        std::mem::size_of::<xplm_sys::XPLMVertexColor_t>()
    );
    assert_eq!(
        std::mem::size_of::<TextureVertex>(),
        std::mem::size_of::<xplm_sys::XPLMTextureVertex_t>()
    );
}

#[test]
fn butt_is_xplanes_default_not_a_read() {
    let _guard = serialized();
    reset();

    let surface = root();
    assert_eq!(surface.line_cap(), LineCap::Butt);
    assert!(
        calls().is_empty(),
        "the answer comes from X-Plane's documented starting value, so earning it must \
         cost nothing - there is no getter to call"
    );
}

#[test]
fn setting_a_line_cap_costs_exactly_one_call() {
    let _guard = serialized();
    reset();

    let mut surface = root();
    surface.set_line_cap(LineCap::Round);
    assert_eq!(surface.line_cap(), LineCap::Round);
    assert_eq!(calls(), vec!["XPLMSetLineCap"]);
    assert_eq!(
        *record(&LAST_CAP),
        Some(xplm_sys::xplm_LineCapRound as i32),
        "the enum must arrive at X-Plane as the SDK's own number, not as a Rust discriminant \
         that drifted"
    );

    // A hundred draws later the answer is still the one that was set, and nothing else
    // asked about it.
    surface.polygon(Color::WHITE, &QUAD);
    assert_eq!(surface.line_cap(), LineCap::Round);
    assert_eq!(calls(), vec!["XPLMSetLineCap", "XPLMPolygon"]);
}

#[test]
fn a_scope_that_changes_the_cap_leaves_it_as_it_found_it() {
    let _guard = serialized();
    reset();

    let mut surface = root();
    surface.transform().perform(|inner| {
        inner.set_line_cap(LineCap::Square);
        assert_eq!(inner.line_cap(), LineCap::Square);
    });

    assert_eq!(
        calls(),
        vec!["XPLMSetLineCap", "XPLMSetLineCap"],
        "the scope's cap, then the value it inherited written back"
    );
    assert_eq!(
        *record(&LAST_CAP),
        Some(xplm_sys::xplm_LineCapButt as i32),
        "what comes back is what was there before the scope, not what the scope set"
    );
    assert_eq!(surface.line_cap(), LineCap::Butt);
}

#[test]
fn a_scope_that_never_touches_the_cap_issues_no_call() {
    let _guard = serialized();
    reset();

    let mut surface = root();
    surface.transform().perform(|inner| {
        inner.polygon(Color::WHITE, &QUAD);
    });

    assert_eq!(
        calls(),
        vec!["XPLMPolygon"],
        "the restore is conditional, so a scope that wanted nothing gets nothing"
    );
}

#[test]
fn sibling_scopes_do_not_see_each_others_cap() {
    let _guard = serialized();
    reset();

    let mut surface = root();
    surface.transform().perform(|inner| {
        inner.set_line_cap(LineCap::Round);
    });
    surface.transform().perform(|inner| {
        assert_eq!(
            inner.line_cap(),
            LineCap::Butt,
            "a second scope inherits the surface's cap, not its sibling's"
        );
        inner.set_line_cap(LineCap::Square);
    });

    assert_eq!(
        calls(),
        vec![
            "XPLMSetLineCap",
            "XPLMSetLineCap",
            "XPLMSetLineCap",
            "XPLMSetLineCap"
        ],
        "each scope's own set and its own restore, and nothing shared between them"
    );
}

#[test]
fn an_unperformed_transform_issues_nothing() {
    let _guard = serialized();
    reset();

    let mut surface = root();
    let scope = surface
        .transform()
        .translate(10.0, 10.0)
        .expect("finite offset")
        .scale(2.0, 2.0)
        .expect("finite factors");
    drop(scope);

    assert!(
        calls().is_empty(),
        "the verbs are records, not calls: abandoning a scope leaves X-Plane exactly as it was"
    );
}

#[test]
fn an_empty_scope_pushes_nothing() {
    let _guard = serialized();
    reset();

    let mut surface = root();
    let answer = surface.transform().perform(|_| "the closure still runs");
    assert_eq!(answer, "the closure still runs");
    assert!(
        calls().is_empty(),
        "`g.transform().perform(..)` is a free bracket: no operations, no SDK call at all"
    );
}

#[test]
fn a_performed_scope_pushes_and_pops_each_stack_once() {
    let _guard = serialized();
    reset();

    let mut surface = root();
    surface
        .transform()
        .translate(1.0, 2.0)
        .expect("finite offset")
        .scissor_set(Rect::from_left_top_right_bottom(0, 100, 100, 0))
        .perform(|_| ());

    assert_eq!(
        calls(),
        vec![
            "XPLMTransformPush",
            "XPLMScissorPush",
            "XPLMTransformTranslate",
            "XPLMScissorSet",
            "XPLMScissorPop",
            "XPLMTransformPop",
        ],
        "one pair per stack, and the clip restored while the transform it was computed \
         against is still in force"
    );
}

#[test]
fn each_stack_is_pushed_only_for_the_verbs_that_need_it() {
    let _guard = serialized();
    reset();

    let mut surface = root();
    surface
        .transform()
        .scissor_intersect(Rect::from_left_top_right_bottom(1, 2, 3, 4))
        .perform(|_| ());
    assert_eq!(
        calls(),
        vec!["XPLMScissorPush", "XPLMScissorIntersect", "XPLMScissorPop"],
        "a scope that only clips has no business on the transform stack"
    );

    reset();
    surface
        .transform()
        .scale(2.0, 3.0)
        .expect("finite factors")
        .perform(|_| ());
    assert_eq!(
        calls(),
        vec![
            "XPLMTransformPush",
            "XPLMTransformScale",
            "XPLMTransformPop"
        ],
        "and a scope with no clip leaves the scissor stack alone"
    );
}

#[test]
fn recorded_order_is_replay_order() {
    let _guard = serialized();
    reset();

    let mut surface = root();
    surface
        .transform()
        .translate(1.0, 2.0)
        .expect("finite offset")
        .scissor_set(Rect::from_left_top_right_bottom(0, 100, 100, 0))
        .scale(2.0, 2.0)
        .expect("finite factors")
        .perform(|_| ());

    let seen = calls();
    let position = |name: &str| seen.iter().position(|call| *call == name);
    let translate = position("XPLMTransformTranslate").expect("translate replayed");
    let scissor = position("XPLMScissorSet").expect("scissor replayed");
    let scale = position("XPLMTransformScale").expect("scale replayed");
    assert!(
        translate < scissor && scissor < scale,
        "the rectangle is put through the transform in force when it is set, so a clip \
         recorded between a translate and a scale has to be applied there, got {seen:?}"
    );
    assert_eq!(last_args(), vec![2.0, 2.0]);
}

#[test]
fn a_nested_scopes_pair_lands_inside_its_parents() {
    let _guard = serialized();
    reset();

    let mut surface = root();
    surface
        .transform()
        .translate(1.0, 1.0)
        .expect("finite offset")
        .perform(|outer| {
            outer
                .transform()
                .scale(2.0, 2.0)
                .expect("finite factors")
                .perform(|_| ());
        });

    assert_eq!(
        calls(),
        vec![
            "XPLMTransformPush",
            "XPLMTransformTranslate",
            "XPLMTransformPush",
            "XPLMTransformScale",
            "XPLMTransformPop",
            "XPLMTransformPop",
        ],
        "the inner pair sits entirely inside the outer one, as it would in C"
    );
}

#[test]
fn a_panicking_closure_still_pops() {
    let _guard = serialized();
    reset();

    let mut surface = root();
    let unwound = catch_unwind(AssertUnwindSafe(|| {
        surface
            .transform()
            .translate(1.0, 1.0)
            .expect("finite offset")
            .scissor_set(Rect::from_left_top_right_bottom(0, 1, 2, 3))
            .perform(|_| panic!("a delegate's drawing code blew up"))
    }));

    assert!(unwound.is_err(), "the panic is the delegate's to see");
    assert_eq!(
        calls(),
        vec![
            "XPLMTransformPush",
            "XPLMScissorPush",
            "XPLMTransformTranslate",
            "XPLMScissorSet",
            "XPLMScissorPop",
            "XPLMTransformPop",
        ],
        "both stacks balance on the way out: an unbalanced push would leave every later \
         callback drawing against a matrix nobody owns"
    );
}

#[test]
fn a_refused_verb_leaves_nothing_applied() {
    let _guard = serialized();
    reset();

    let mut surface = root();
    let refused = surface.transform().scale(0.0, 2.0);
    assert!(refused.is_err());
    assert!(
        calls().is_empty(),
        "a refused verb is refused before X-Plane hears of it"
    );

    // The chain stops where the error is: nothing after it was recorded either, and a
    // scope that never reaches `perform` issues nothing.
    let also_refused = surface
        .transform()
        .translate(f32::NAN, 0.0)
        .err()
        .expect("a NaN offset is refused");
    assert_eq!(
        also_refused.to_string(),
        "dx must be a finite number, got NaN",
        "compared as text because `NaN != NaN`, and text is what the message is for"
    );
    assert!(calls().is_empty());
}

#[test]
fn transform_errors_name_the_first_offending_argument() {
    let _guard = serialized();
    reset();

    let mut surface = root();
    let cases = [
        (f32::NAN, 0.0, "scale x must be a finite number, got NaN"),
        (
            0.0,
            f32::NAN,
            "scale x may not be zero: it would collapse the coordinate system",
        ),
        (
            1.0,
            f32::INFINITY,
            "scale y must be a finite number, got inf",
        ),
        (
            1.0,
            -0.0,
            "scale y may not be zero: it would collapse the coordinate system",
        ),
    ];
    for (x, y, expected) in cases {
        let got = surface
            .transform()
            .scale(x, y)
            .err()
            .expect("one of the two is unusable");
        assert_eq!(got.to_string(), expected, "for scale({x}, {y})");
    }

    // A negative factor is not an error - X-Plane says it mirrors the drawing - and a
    // huge finite angle is X-Plane's to normalize, not ours.
    surface
        .transform()
        .scale(-2.0, -0.5)
        .expect("negative factors are fine")
        .rotate(Point::from_xy(1.0, 2.0), 1.0e12)
        .expect("a huge finite angle is not our business")
        .perform(|_| ());
    assert_eq!(
        calls(),
        vec![
            "XPLMTransformPush",
            "XPLMTransformScale",
            "XPLMTransformRotate",
            "XPLMTransformPop",
        ]
    );
    assert_eq!(last_args(), vec![1.0, 2.0, 1.0e12_f32 as f64]);
}

#[test]
fn a_rotation_records_the_center_the_plugin_named() {
    let _guard = serialized();
    reset();

    let mut surface = root();
    surface
        .transform()
        .rotate(Point::from_xy(50.0, 25.0), 45.0)
        .expect("finite rotation")
        .perform(|_| ());

    assert_eq!(
        last_args(),
        vec![50.0, 25.0, 45.0],
        "the center is X-Plane's centerX/centerY, in that order"
    );
    assert!(
        surface
            .transform()
            .rotate(Point::from_xy(0.0, 0.0), 0.0)
            .is_ok(),
        "a zero-degree rotation is a real rotation, and refused only for the numbers"
    );
}

/// Every line family has to pick the plain or the `WithWidth` entry point from the same
/// `Option`, asserted per member rather than per family: one member that reads the argument
/// backwards compiles just as happily as its siblings.
#[test]
fn a_line_width_selects_the_entry_point_xplane_offers() {
    let _guard = serialized();
    reset();

    let mut surface = root();
    let color = Color::rgba(1.0, 0.5, 0.25, 1.0);
    let pair = gradient_pair();

    surface.lines(color, None, &QUAD);
    assert_eq!(last_primitive().name, "XPLMLines");
    surface.lines(color, Some(2.5), &QUAD);
    let seen = last_primitive();
    assert_eq!((seen.name, seen.width), ("XPLMLinesWithWidth", Some(2.5)));

    surface.line_strip(color, None, &QUAD);
    assert_eq!(last_primitive().name, "XPLMLineStrip");
    surface.line_strip(color, Some(2.5), &QUAD);
    let seen = last_primitive();
    assert_eq!(
        (seen.name, seen.width),
        ("XPLMLineStripWithWidth", Some(2.5))
    );

    surface.line_loop(color, None, &QUAD);
    assert_eq!(last_primitive().name, "XPLMLineLoop");
    surface.line_loop(color, Some(2.5), &QUAD);
    let seen = last_primitive();
    assert_eq!(
        (seen.name, seen.width),
        ("XPLMLineLoopWithWidth", Some(2.5))
    );
    assert_eq!(
        seen.color,
        color.as_raw(),
        "the color argument survives the choice of entry point"
    );

    // The gradient forms, which carry no color argument at all: the vertices are its only
    // source, and each has its own `WithWidth` twin.
    surface.lines_gradient(None, &pair);
    assert_eq!(last_primitive().name, "XPLMLinesc");
    surface.lines_gradient(Some(1.5), &pair);
    let seen = last_primitive();
    assert_eq!((seen.name, seen.width), ("XPLMLinescWithWidth", Some(1.5)));
    assert_eq!(
        seen.colors,
        vec![Color::BLACK.as_raw(), Color::WHITE.as_raw()],
        "per-vertex colors arrive as the struct's own words"
    );

    surface.line_strip_gradient(None, &pair);
    assert_eq!(last_primitive().name, "XPLMLineStripc");
    surface.line_strip_gradient(Some(1.5), &pair);
    assert_eq!(last_primitive().name, "XPLMLineStripcWithWidth");

    surface.line_loop_gradient(None, &pair);
    assert_eq!(last_primitive().name, "XPLMLineLoopc");
    surface.line_loop_gradient(Some(1.5), &pair);
    assert_eq!(last_primitive().name, "XPLMLineLoopcWithWidth");

    // The filled forms have no line width, so they have no twin to pick.
    surface.polygon(color, &QUAD);
    assert_eq!(last_primitive().name, "XPLMPolygon");
    surface.polygon_gradient(&gradient_quad());
    assert_eq!(last_primitive().name, "XPLMPolygonc");
    surface.quadstrip(color, &QUAD);
    assert_eq!(last_primitive().name, "XPLMQuadstrip");
    surface.quadstrip_gradient(&gradient_quad());
    assert_eq!(last_primitive().name, "XPLMQuadstripc");
}

/// The stipple forms always take a width, so both floats have to land on their own
/// parameter - and the SDK puts them *after* the count, which is the reverse of the order
/// this crate spells them in.
#[test]
fn a_stippled_line_passes_dash_and_width_separately() {
    let _guard = serialized();
    reset();

    let mut surface = root();
    surface.lines_stipple(Color::WHITE, 3.0, 2.0, &QUAD);
    let seen = last_primitive();
    assert_eq!(
        (seen.name, seen.dash, seen.width),
        ("XPLMLinesStipple", Some(3.0), Some(2.0))
    );

    surface.line_strip_stipple(Color::WHITE, 5.0, 4.0, &QUAD);
    let seen = last_primitive();
    assert_eq!(
        (seen.name, seen.dash, seen.width),
        ("XPLMLineStripStipple", Some(5.0), Some(4.0))
    );

    surface.line_loop_stipple(Color::WHITE, 7.0, 6.0, &QUAD);
    let seen = last_primitive();
    assert_eq!(
        (seen.name, seen.dash, seen.width),
        ("XPLMLineLoopStipple", Some(7.0), Some(6.0))
    );
}

/// Vertices are passed by pointer, so what X-Plane sees has to be the caller's slice: the
/// same coordinates, the same length.
#[test]
fn a_vertex_slice_reaches_xplane_as_it_was_given() {
    let _guard = serialized();
    reset();

    let mut surface = root();
    surface.polygon(Color::rgba(0.1, 0.2, 0.3, 1.0), &QUAD);
    let seen = last_primitive();
    assert_eq!(seen.color, Color::rgba(0.1, 0.2, 0.3, 1.0).as_raw());
    assert_eq!(
        seen.vertices,
        vec![(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)]
    );

    // An empty slice is a zero count, not a dangling read: `as_ptr` on an empty slice is
    // not dereferenceable, and the count is what tells X-Plane not to look at it.
    surface.line_strip(Color::WHITE, None, &[]);
    assert_eq!(last_primitive().vertices, Vec::new());
}

/// `panel_drawing` lends a surface and takes it back; a callback that asks for nothing
/// costs nothing.
#[test]
fn a_frame_lends_a_surface_and_takes_it_back() {
    let _guard = serialized();
    reset();

    let answer = panel_drawing(|g| {
        assert_eq!(g.line_cap(), LineCap::Butt);
        "the delegate saw its surface"
    });
    assert_eq!(answer, "the delegate saw its surface");
    assert!(
        calls().is_empty(),
        "a callback that derives no scope and sets no cap must leave X-Plane untouched"
    );

    // And the release is after the callback, not before it.
    reset();
    panel_drawing(|g| {
        g.set_line_cap(LineCap::Round);
        g.polygon(Color::WHITE, &QUAD);
    });
    assert_eq!(
        calls(),
        vec!["XPLMSetLineCap", "XPLMPolygon", "XPLMSetLineCap"],
        "set, draw, restore on the way out"
    );
    assert_eq!(*record(&LAST_CAP), Some(xplm_sys::xplm_LineCapButt as i32));
}

/// The scissor rectangle arrives in the SDK's parameter order, not `Rect`'s accessor order.
/// An inverted rectangle is passed through: X-Plane says nothing about one.
#[test]
fn a_scissor_rectangle_arrives_in_the_sdks_parameter_order() {
    let _guard = serialized();
    reset();

    let mut surface = root();
    surface
        .transform()
        .scissor_set(Rect::from_left_top_right_bottom(10, 90, 30, 40))
        .perform(|_| ());
    assert_eq!(
        last_args(),
        vec![10.0, 90.0, 30.0, 40.0],
        "left, top, right, bottom - not the order `Rect`'s accessor hands them over in"
    );

    reset();
    surface
        .transform()
        .scissor_intersect(Rect::from_left_top_right_bottom(40, 30, 10, 90))
        .perform(|_| ());
    assert_eq!(
        last_args(),
        vec![40.0, 30.0, 10.0, 90.0]
            .into_iter()
            .collect::<Vec<f64>>(),
        "an inverted rectangle is passed through unchanged, as X-Plane leaves it"
    );
}

// ---- Fonts ------------------------------------------------------------

/// A font the stubs handed out.
fn stub_font() -> Font {
    Font::new(CharSet::Unicode).expect("the stub hands out a handle")
}

/// The handle the most recent `XPLMCreateFont` says it returned.
fn font_handle() -> usize {
    *fonts().created.last().expect("a font was created")
}

#[test]
fn a_font_is_released_once_with_the_handle_xplane_answered() {
    let _guard = serialized();
    reset();

    let font = stub_font();
    let handle = font_handle();
    assert_eq!(
        calls(),
        vec!["XPLMCreateFont"],
        "creating a font costs one call, and no face is added that nobody asked for"
    );

    drop(font);
    assert_eq!(calls(), vec!["XPLMCreateFont", "XPLMDestroyFont"]);
    assert_eq!(
        fonts().destroyed,
        vec![handle],
        "released exactly once, as the same handle it came from"
    );
}

#[test]
fn a_null_font_handle_is_a_failed_creation_with_nothing_to_release() {
    let _guard = serialized();
    reset();
    fonts().creates_null = true;

    let error = Font::new(CharSet::Digits).expect_err("the stub answered a null handle");
    assert!(
        matches!(
            error,
            Error::Failed {
                call: "XPLMCreateFont"
            }
        ),
        "the failure names the operation and claims no reason: {error}"
    );
    assert_eq!(error.to_string(), "XPLMCreateFont failed");
    assert!(
        fonts().destroyed.is_empty(),
        "a null is never stored, so there is no font to destroy and no null to pass later"
    );
}

#[test]
fn a_character_set_arrives_as_the_number_xplane_gives_it() {
    let _guard = serialized();
    reset();

    let made: Vec<Font> = [CharSet::Digits, CharSet::Ascii, CharSet::Unicode]
        .iter()
        .map(|set| Font::new(*set).expect("the stub hands out a handle"))
        .collect();

    assert_eq!(
        fonts().created_with,
        vec![
            xplm_sys::xplm_CharSetDigits as c_int,
            xplm_sys::xplm_CharSetASCII as c_int,
            xplm_sys::xplm_CharSetUnicode as c_int,
        ],
        "each set reaches X-Plane as its own value, in the order asked for"
    );
    assert_eq!(made.len(), 3);
    assert_eq!(fonts().created.len(), 3);
    assert!(
        fonts().created.windows(2).all(|pair| pair[0] != pair[1]),
        "three fonts, three handles: nothing is handed out twice"
    );
}

#[test]
fn a_face_path_with_an_interior_nul_never_reaches_xplane() {
    let _guard = serialized();
    reset();

    let mut font = stub_font();
    let error = font
        .add_face("fonts/De\x00jaVu.ttf")
        .expect_err("an interior NUL cannot cross");
    assert!(
        matches!(error, Error::InvalidString(_)),
        "reported as a string that cannot be sent, not as a file X-Plane would not load: \
         {error}"
    );
    assert_eq!(
        calls(),
        vec!["XPLMCreateFont"],
        "the refusal happens ahead of the FFI call, so X-Plane never saw the path"
    );
    assert!(fonts().faces.is_empty());
}

#[test]
fn a_declined_face_leaves_the_font_alone_so_another_path_can_be_tried() {
    let _guard = serialized();
    reset();

    let mut font = stub_font();
    let handle = font_handle();
    fonts().face_answers = vec![0, 1];

    let error = font
        .add_face("fonts/absent.ttf")
        .expect_err("the stub answered X-Plane's 0");
    assert!(matches!(error, Error::FaceLoadFailed), "{error}");
    assert_eq!(error.to_string(), "the font would not load that face");
    assert_eq!(
        calls(),
        vec!["XPLMCreateFont", "XPLMFontAddFace"],
        "a refused face does not destroy the font it was offered to"
    );

    font.add_face("fonts/present.ttf")
        .expect("\"the font is left exactly as it was, so you can try another path\"");
    assert!(
        fonts().faces.iter().all(|(seen, _)| *seen == handle),
        "the retry is on the same font, untouched by the failure"
    );
}

#[test]
fn the_fallback_chain_is_the_order_the_faces_were_added() {
    let _guard = serialized();
    reset();

    let mut font = stub_font();
    for path in ["fonts/latin.ttf", "fonts/greek.ttf", "fonts/fallback.ttf"] {
        font.add_face(path).expect("the stub accepts a face");
    }

    assert_eq!(
        fonts()
            .faces
            .iter()
            .map(|(_, path)| path.as_str())
            .collect::<Vec<_>>(),
        vec!["fonts/latin.ttf", "fonts/greek.ttf", "fonts/fallback.ttf"],
        "the chain X-Plane searches is the sequence these calls made, in this order"
    );
}

#[test]
fn metrics_are_asked_for_at_a_size_and_arrive_in_their_own_fields() {
    let _guard = serialized();
    reset();

    let font = stub_font();
    let handle = font_handle();
    fonts().metrics = (14.0, 11.0, 3.0);

    let metrics = font.metrics(18.0);
    assert_eq!(fonts().metrics_size, Some(18.0));
    assert_eq!(fonts().metrics_font, Some(handle));
    assert_eq!(
        fonts().metrics_struct_size,
        Some(mem::size_of::<xplm_sys::XPLMFontMetrics_t>() as c_int),
        "the struct says its own size before the write, as X-Plane requires"
    );
    assert_eq!(
        metrics,
        FontMetrics {
            line_height: 14.0,
            line_ascent: 11.0,
            line_descent: 3.0
        },
        "three different values, so a field copied out of the wrong one fails"
    );
}

#[test]
fn a_measurement_carries_the_font_the_size_and_the_exact_bytes() {
    let _guard = serialized();
    reset();

    let font = stub_font();
    let handle = font_handle();
    fonts().measure = 42.5;

    assert_eq!(font.measure(16.0, "IAS").expect("no NUL"), 42.5);
    let seen = last_text();
    assert_eq!(seen.name, "XPLMFontMeasureString");
    assert_eq!(seen.font, handle);
    assert_eq!(seen.size, 16.0);
    assert_eq!(seen.text, "IAS");
    assert_eq!(
        (seen.color, seen.at, seen.justification),
        (None, None, None),
        "a measurement paints nothing, so it carries no color, anchor or justification"
    );
}

#[test]
fn a_count_is_a_usize_the_string_can_be_cut_at() {
    let _guard = serialized();
    reset();

    let font = stub_font();
    let handle = font_handle();
    fonts().counts = 4;
    let text = "120 KIAS";

    assert_eq!(font.line_count(16.0, text, 60.0).expect("no NUL"), 4);
    assert_eq!(font.fit_reverse(16.0, text, 60.0).expect("no NUL"), 4);
    let forward = font.fit_forward(16.0, text, 60.0).expect("no NUL");
    let (kept, dropped) = text.split_at(forward);
    assert_eq!(
        (kept, dropped),
        ("120 ", "KIAS"),
        "the reason a count is a `usize`: it indexes the very string it measured"
    );

    let seen = texts();
    assert_eq!(
        seen.iter().map(|seen| seen.extra).collect::<Vec<_>>(),
        vec![Some(60.0); 3],
        "the width each count was measured against"
    );
    assert!(seen
        .iter()
        .all(|seen| seen.font == handle && seen.size == 16.0));
    assert_eq!(
        calls(),
        vec![
            "XPLMCreateFont",
            "XPLMFontGetLineCount",
            "XPLMFontFitReverse",
            "XPLMFontFitForward",
        ]
    );
}

#[test]
fn a_count_that_cannot_be_negative_does_not_wrap() {
    let _guard = serialized();
    reset();

    let font = stub_font();
    fonts().counts = -1;

    assert_eq!(font.line_count(16.0, "IAS", 0.0).expect("no NUL"), 0);
    assert_eq!(font.fit_forward(16.0, "IAS", 0.0).expect("no NUL"), 0);
    assert_eq!(
        font.fit_reverse(16.0, "IAS", 0.0).expect("no NUL"),
        0,
        "an answer X-Plane documents as a count still cannot become a four-billion-character \
         string on the way to a slice"
    );
}

#[test]
fn each_text_draw_reaches_the_entry_point_xplane_offers() {
    let _guard = serialized();
    reset();

    let font = Rc::new(stub_font());
    let handle = font_handle();
    let params = TextDrawParams {
        font: Rc::clone(&font),
        color: Color::WHITE,
        size: 16.0,
    };
    let mut surface = root();
    let at = Point::from_xy(8.0, 44.0);

    surface
        .draw_text(&params, at, "IAS", Justification::Left)
        .expect("no NUL");
    surface
        .draw_text_fixed(&params, at, "120", 12, Justification::Center)
        .expect("no NUL");
    surface
        .draw_text_wrapped(&params, at, "PULL UP", 180, Justification::Right)
        .expect("no NUL");
    surface
        .draw_text_rotated(&params, at, "GS", 30.0, Justification::Center)
        .expect("no NUL");

    let seen = texts();
    assert_eq!(
        seen.iter()
            .map(|seen| seen.name)
            .collect::<Vec<&'static str>>(),
        vec![
            "XPLMFontDrawString",
            "XPLMFontDrawStringFixedSpacing",
            "XPLMFontDrawStringWordWrapped",
            "XPLMFontDrawStringRotated",
        ]
    );
    assert!(
        seen.iter().all(|seen| seen.font == handle),
        "all four draws are made with this font: {seen:?}"
    );
    assert!(
        seen.iter()
            .all(|seen| seen.color == Some(Color::WHITE.as_raw())
                && seen.size == 16.0
                && seen.at == Some((8.0, 44.0))),
        "font, color, size and anchor come out of the params, every call: {seen:?}"
    );
    assert_eq!(
        seen.iter()
            .map(|seen| seen.extra)
            .collect::<Vec<Option<f64>>>(),
        vec![None, Some(12.0), Some(180.0), Some(30.0)],
        "fixed spacing, the wrap box and the angle each reach their own call and no other"
    );
    assert_eq!(
        seen.iter()
            .map(|seen| seen.text.as_str())
            .collect::<Vec<&str>>(),
        vec!["IAS", "120", "PULL UP", "GS"]
    );
}

#[test]
fn a_justification_arrives_as_the_number_xplane_gives_it() {
    let _guard = serialized();
    reset();

    let font = Rc::new(stub_font());
    let params = TextDrawParams {
        font: Rc::clone(&font),
        color: Color::BLACK,
        size: 12.0,
    };
    let mut surface = root();

    let want = [
        xplm_sys::xplm_JustLeft,
        xplm_sys::xplm_JustCenter,
        xplm_sys::xplm_JustRight,
    ];
    for (justification, want) in [
        Justification::Left,
        Justification::Center,
        Justification::Right,
    ]
    .iter()
    .copied()
    .zip(want)
    {
        surface
            .draw_text(&params, Point::from_xy(0.0, 0.0), "x", justification)
            .expect("no NUL");
        assert_eq!(
            last_text().justification,
            Some(want as c_int),
            "{justification:?} must arrive as X-Plane's own value"
        );
    }
}

#[test]
fn a_nul_in_text_is_refused_by_every_call_that_crosses_one() {
    let _guard = serialized();
    reset();

    let font = Rc::new(stub_font());
    let params = TextDrawParams {
        font: Rc::clone(&font),
        color: Color::WHITE,
        size: 16.0,
    };
    let mut surface = root();
    let at = Point::from_xy(8.0, 8.0);
    let bad = "IAS\u{0}120";

    reset();
    let reported = vec![
        surface
            .draw_text(&params, at, bad, Justification::Left)
            .unwrap_err()
            .to_string(),
        surface
            .draw_text_fixed(&params, at, bad, 12, Justification::Left)
            .unwrap_err()
            .to_string(),
        surface
            .draw_text_wrapped(&params, at, bad, 180, Justification::Left)
            .unwrap_err()
            .to_string(),
        surface
            .draw_text_rotated(&params, at, bad, 10.0, Justification::Left)
            .unwrap_err()
            .to_string(),
        font.measure(16.0, bad).unwrap_err().to_string(),
        font.line_count(16.0, bad, 40.0).unwrap_err().to_string(),
        font.fit_forward(16.0, bad, 40.0).unwrap_err().to_string(),
        font.fit_reverse(16.0, bad, 40.0).unwrap_err().to_string(),
    ];

    assert_eq!(
        reported,
        vec!["string contains a NUL and cannot be passed to the SDK"; 8],
        "all four draws and all four measurements answer the one failure the same way"
    );
    let issued = calls();
    assert!(
        issued.is_empty(),
        "and none of the eight reached X-Plane, so nothing was drawn and nothing was \
         measured short: {issued:?}"
    );
}

#[test]
fn a_wrap_box_too_wide_for_a_signed_int_is_refused_rather_than_wrapped() {
    let _guard = serialized();
    reset();

    let font = Rc::new(stub_font());
    let params = TextDrawParams {
        font: Rc::clone(&font),
        color: Color::WHITE,
        size: 16.0,
    };
    let mut surface = root();

    let error = surface
        .draw_text_wrapped(
            &params,
            Point::from_xy(0.0, 0.0),
            "PULL UP",
            u32::MAX,
            Justification::Left,
        )
        .expect_err("no wrap box is that wide");
    assert!(
        matches!(
            error,
            Error::TooLarge {
                argument: "wrap_width",
                value: 4_294_967_295
            }
        ),
        "{error}"
    );
    assert_eq!(
        error.to_string(),
        "wrap_width must fit in a signed 32-bit int, got 4294967295"
    );
    assert_eq!(
        calls(),
        vec!["XPLMCreateFont"],
        "refused on this side, so X-Plane is never handed what would have been a negative box"
    );
}

#[test]
fn text_draw_params_count_their_font_rather_than_copying_it() {
    let _guard = serialized();
    reset();

    let font = Rc::new(stub_font());
    let handle = font_handle();
    let label = TextDrawParams {
        font: Rc::clone(&font),
        color: Color::WHITE,
        size: 16.0,
    };
    let mut value = label.clone();
    value.size = 24.0;
    assert_eq!(
        Rc::strong_count(&font),
        3,
        "one font, three owners, one handle at X-Plane"
    );

    let mut surface = root();
    surface
        .draw_text(
            &label,
            Point::from_xy(0.0, 30.0),
            "IAS",
            Justification::Left,
        )
        .expect("no NUL");
    surface
        .draw_text(&value, Point::from_xy(0.0, 8.0), "120", Justification::Left)
        .expect("no NUL");

    let seen = texts();
    assert!(
        seen.iter().all(|seen| seen.font == handle),
        "both params draw with the one font: {seen:?}"
    );
    assert_eq!(
        seen.iter().map(|seen| seen.size).collect::<Vec<f32>>(),
        vec![16.0, 24.0],
        "and each at the size its own value carries"
    );

    drop(label);
    drop(value);
    assert!(
        fonts().destroyed.is_empty(),
        "a params value that goes away does not release the font it names"
    );
    drop(font);
    assert_eq!(
        fonts().destroyed,
        vec![handle],
        "the font is released when the last owner of it is"
    );
}

#[test]
fn a_rotated_surface_still_draws_text() {
    let _guard = serialized();
    reset();

    let font = Rc::new(stub_font());
    let params = TextDrawParams {
        font: Rc::clone(&font),
        color: Color::WHITE,
        size: 14.0,
    };
    let mut surface = root();

    let drawn = surface
        .transform()
        .rotate(Point::from_xy(120.0, 120.0), 30.0)
        .expect("finite rotation")
        .perform(|rotated| {
            rotated.draw_text(
                &params,
                Point::from_xy(120.0, 120.0),
                "HDG",
                Justification::Center,
            )
        });

    drawn.expect("text is legal while a rotation is in force; only the clip commands go");
    assert_eq!(last_text().name, "XPLMFontDrawString");
}

#[test]
fn panel_error_stays_plain_data() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Error>();
    assert_send_sync::<FontMetrics>();
    assert_eq!(mem::size_of::<FontMetrics>(), 3 * mem::size_of::<f32>());

    // The one foreign thing the enum can hold, converted on the way in rather than
    // re-described, which is what lets the eight text calls and a face path share it.
    let nul = CString::new("a\0b").expect_err("a NUL is what this is testing");
    let error: Error = nul.into();
    assert!(matches!(error, Error::InvalidString(_)));
}

#[cfg(debug_assertions)]
#[test]
fn a_font_released_on_another_thread_panics_before_the_sdk_call() {
    let _guard = serialized();
    reset();

    let font = stub_font();

    // `Font` is `!Send`, so reaching another thread needs the kind of `unsafe` a handle
    // stashed in a `static`, or leaked and reclaimed later, would effectively perform.
    struct SendFont(*mut Font);
    // SAFETY: test-only stand-in for that pattern; the font is dropped exactly once, in the
    // spawned thread.
    unsafe impl Send for SendFont {}
    // Taken through a method, not `raw.0`: a field path in the closure body would capture
    // the `!Send` pointer itself instead of the wrapper.
    impl SendFont {
        fn into_raw(self) -> *mut Font {
            self.0
        }
    }

    let raw = SendFont(Box::into_raw(Box::new(font)));
    let panicked = std::thread::spawn(move || {
        catch_unwind(AssertUnwindSafe(|| {
            drop(unsafe { Box::from_raw(raw.into_raw()) });
        }))
        .is_err()
    })
    .join()
    .expect("the guard must panic, not abort the process");

    assert!(
        panicked,
        "dropping a font off the thread that created it must panic in a debug build"
    );
    assert!(
        fonts().destroyed.is_empty(),
        "the guard must fire before `XPLMDestroyFont`, not after it"
    );
}

// ---- Atlases and texture sources ---------------------------------------

#[test]
fn an_atlas_is_released_once_with_the_handle_xplane_answered() {
    let _guard = serialized();
    reset();

    let atlas = stub_atlas();
    let handle = atlas_handle();
    drop(atlas);

    assert_eq!(atlases().destroyed, vec![handle]);
    assert_eq!(
        calls(),
        vec!["XPLMCreateTextureAtlas", "XPLMDestroyTextureAtlas"]
    );
}

#[test]
fn a_null_atlas_handle_is_a_failed_creation_with_nothing_to_release() {
    let _guard = serialized();
    reset();
    atlases().creates_null = true;

    let error = TextureAtlas::new().expect_err("a null handle is the creation having failed");

    assert!(
        matches!(
            error,
            Error::Failed {
                call: "XPLMCreateTextureAtlas"
            }
        ),
        "the message names the operation, since X-Plane gives no reason: {error}"
    );
    assert!(atlases().created.is_empty());
    assert!(
        atlases().destroyed.is_empty(),
        "nothing was created, so there is nothing to release and no null to hand X-Plane later"
    );
}

#[test]
fn baking_happens_once_and_the_atlas_is_released_once_afterwards() {
    let _guard = serialized();
    reset();

    let atlas = stub_atlas();
    let handle = atlas_handle();
    let baked = atlas.bake();

    assert_eq!(
        atlases().baked,
        vec![handle],
        "the bake is done to the same handle the unbaked atlas held"
    );
    assert!(
        atlases().destroyed.is_empty(),
        "the unbaked value was consumed rather than dropped, so the handle is still live"
    );

    drop(baked);
    assert_eq!(
        atlases().destroyed,
        vec![handle],
        "exactly one release: forgetting the unbaked value is what keeps it from being two"
    );
    assert_eq!(
        calls(),
        vec![
            "XPLMCreateTextureAtlas",
            "XPLMTextureAtlasBake",
            "XPLMDestroyTextureAtlas",
        ]
    );
}

#[test]
fn each_add_reaches_the_entry_point_xplane_offers() {
    let _guard = serialized();
    reset();

    let mut atlas = stub_atlas();
    let handle = atlas_handle();
    let sheet = rgba_sheet(8, 4);

    assert_eq!(atlas.add_image_file("icon.png").expect("a good add"), 0);
    assert_eq!(
        atlas
            .add_image_file_set("knobs.png", nz(2), nz(3))
            .expect("a good add"),
        1
    );
    assert_eq!(
        atlas.add_image(&sheet, nz(8), nz(4)).expect("a good add"),
        2
    );
    assert_eq!(
        atlas
            .add_image_set(&sheet, nz(8), nz(4), nz(2), nz(2))
            .expect("a good add"),
        3,
        "the first cell of the set: the rest are addressed with `grid_cell`"
    );

    assert_eq!(
        added(),
        vec![
            SeenAdd {
                name: "XPLMTextureAtlasAddImageFile",
                atlas: handle,
                payload: AddPayload::File {
                    path: "icon.png".into()
                },
            },
            SeenAdd {
                name: "XPLMTextureAtlasAddImageFileSet",
                atlas: handle,
                payload: AddPayload::FileSet {
                    path: "knobs.png".into(),
                    cells: (2, 3),
                },
            },
            SeenAdd {
                name: "XPLMTextureAtlasAddImage",
                atlas: handle,
                payload: AddPayload::Pixels {
                    dimensions: (8, 4),
                    pixels: sheet.as_ptr() as usize,
                    first: [10, 20, 30, 255],
                },
            },
            SeenAdd {
                name: "XPLMTextureAtlasAddImageSet",
                atlas: handle,
                payload: AddPayload::PixelsSet {
                    dimensions: (8, 4),
                    cells: (2, 2),
                    pixels: sheet.as_ptr() as usize,
                    first: [10, 20, 30, 255],
                },
            },
        ],
        "four entry points, each with the arguments it takes and not the ones it does not"
    );
}

#[test]
fn the_index_an_add_answered_is_the_index_a_draw_uses() {
    let _guard = serialized();
    reset();
    atlases().add_answers = vec![7, 11];

    let mut atlas = stub_atlas();
    let icon = atlas
        .add_image_file("icon.png")
        .expect("the stub answered 7");
    let knobs = atlas
        .add_image_file("knobs.png")
        .expect("the stub answered 11");
    let atlas = Rc::new(atlas.bake());
    let handle = atlas_handle();

    let mut surface = root();
    surface.draw_image(&atlas, icon, Color::WHITE, Point::from_xy(1.0, 2.0));
    surface.draw_image_in(
        &atlas,
        knobs,
        Color::WHITE,
        Rect::from_left_top_right_bottom(1.0, 2.0, 3.0, 4.0),
    );

    let drawn = images();
    assert_eq!(
        drawn.iter().map(|seen| seen.index).collect::<Vec<_>>(),
        vec![Some(7), Some(11)],
        "one index space: what an add answered is what a draw is handed, with no renumbering"
    );
    assert!(
        drawn.iter().all(|seen| seen.subject == handle),
        "both draws are made with this atlas: {drawn:?}"
    );
}

#[test]
fn a_refused_image_is_a_failure_and_not_an_index() {
    let _guard = serialized();
    reset();
    atlases().add_answers = vec![-1];

    let mut atlas = stub_atlas();
    let error = atlas
        .add_image_file("missing.png")
        .expect_err("X-Plane said -1");

    assert!(
        matches!(error, Error::ImageLoadFailed),
        "the documented -1 becomes the one failure X-Plane describes: {error}"
    );
    assert_eq!(
        calls(),
        vec!["XPLMCreateTextureAtlas", "XPLMTextureAtlasAddImageFile"],
        "the call was made; only its answer was a refusal"
    );
}

#[test]
fn an_image_path_with_an_interior_nul_never_reaches_xplane() {
    let _guard = serialized();
    reset();

    let mut atlas = stub_atlas();
    for attempt in [
        atlas.add_image_file("bad\0path.png"),
        atlas.add_image_file_set("bad\0path.png", nz(2), nz(2)),
    ] {
        assert!(
            matches!(attempt, Err(Error::InvalidString(_))),
            "an unencodable path is not the same bug as a declined file: {attempt:?}"
        );
    }

    assert!(atlases().added.is_empty());
    assert_eq!(
        calls(),
        vec!["XPLMCreateTextureAtlas"],
        "no add symbol was reached, so nothing was half-added to the atlas"
    );
}

#[test]
fn a_cell_count_above_a_signed_int_is_refused_rather_than_wrapped() {
    let _guard = serialized();
    reset();

    let mut atlas = stub_atlas();
    let error = atlas
        .add_image_file_set("sheet.png", nz(u32::MAX), nz(2))
        .expect_err("a cell count above `i32::MAX` cannot cross");
    assert_eq!(
        error.to_string(),
        "cells_x must fit in a signed 32-bit int, got 4294967295"
    );

    let error = atlas
        .add_image_set(&rgba_sheet(8, 4), nz(8), nz(4), nz(2), nz(u32::MAX))
        .expect_err("the same rule on the other form");
    match error {
        Error::TooLarge { argument, value } => {
            assert_eq!(argument, "cells_y");
            assert_eq!(value, u64::from(u32::MAX));
        }
        other => panic!("expected TooLarge naming cells_y, got {other}"),
    }

    assert!(atlases().added.is_empty());
    assert_eq!(
        calls(),
        vec!["XPLMCreateTextureAtlas"],
        "no negative size or cell count ever reached `xplm-sys`"
    );
}

#[test]
fn image_size_answers_the_same_before_and_after_baking() {
    let _guard = serialized();
    reset();
    atlases().size = (64, 32);

    let mut atlas = stub_atlas();
    let handle = atlas_handle();
    let index = atlas
        .add_image_file("art.png")
        .expect("the stub counted it");

    let before = atlas.image_size(index).expect("64x32 is a size");
    let baked = atlas.bake();
    let after = baked
        .image_size(index)
        .expect("packing does not resize the image");

    assert_eq!((before.width(), before.height()), (nz(64), nz(32)));
    assert_eq!(
        (after.width(), after.height()),
        (nz(64), nz(32)),
        "the same answer in either state, which is why the command is on the generic block"
    );
    assert_eq!(
        atlases().asked_size,
        vec![(handle, 0); 4],
        "both getters, on both sides of the bake, about the same image"
    );
}

#[test]
fn a_size_that_is_not_a_pixel_count_is_no_such_image() {
    let _guard = serialized();
    reset();

    let atlas = stub_atlas();
    for answer in [(0, 32), (64, 0), (-1, -1), (0, 0)] {
        atlases().size = answer;
        assert_eq!(
            atlas
                .image_size(0)
                .map(|size| (size.width().get(), size.height().get())),
            None,
            "a {answer:?} answer is not an image any of these signatures could have added"
        );
    }

    assert_eq!(
        atlases().asked_size.len(),
        5,
        "a zero or negative width settles the question before the height is asked: 1 + 2 + 1 + 1"
    );

    atlas.image_size(ImageIndex::MAX);
    assert_eq!(
        atlases().asked_size.len(),
        5,
        "an index X-Plane could never have handed out is refused here rather than asked about"
    );
}

#[test]
fn grid_cell_addresses_a_sheet_the_way_xplane_numbers_it() {
    // X-Plane's `index + y * inCellsX + x`, checked against a hand-written table of the whole
    // 4x3 grid rather than against the same arithmetic.
    let cells_x = nz(4);
    let table = [[0, 1, 2, 3], [4, 5, 6, 7], [8, 9, 10, 11]];
    for (row, want) in table.iter().enumerate() {
        for (col, want) in want.iter().enumerate() {
            assert_eq!(
                grid_cell(0, cells_x, col as u32, row as u32),
                *want as ImageIndex,
                "column {col} of row {row}"
            );
        }
    }

    // A single-cell grid is the identity, and a set that did not start at zero is offset by the
    // index its add answered.
    assert_eq!(grid_cell(9, nz(1), 0, 3), 12);
    assert_eq!(grid_cell(20, nz(4), 3, 2), 31);
}

#[test]
fn grid_cell_does_not_wrap_past_the_end_of_a_sheet() {
    // A row or column off the end of the sheet is out of range whatever number it produces, but
    // wrapping into a plausible low index would draw somebody else's image instead of nothing.
    assert_eq!(grid_cell(0, nz(2), 0, u32::MAX), ImageIndex::MAX);
    assert_eq!(grid_cell(ImageIndex::MAX, nz(1), 0, 1), ImageIndex::MAX);
}

#[test]
fn a_buffer_that_is_not_the_image_it_claims_is_refused() {
    let _guard = serialized();
    reset();

    let mut atlas = stub_atlas();
    let expected = 8 * 4 * BYTES_PER_PIXEL;
    let buffers: [Vec<u8>; 4] = [
        vec![0; expected - 1],
        vec![0; expected + 1],
        Vec::new(),
        vec![0; expected * 2],
    ];

    for buffer in &buffers {
        for attempt in [
            atlas.add_image(buffer, nz(8), nz(4)),
            atlas.add_image_set(buffer, nz(8), nz(4), nz(2), nz(2)),
        ] {
            match attempt {
                Err(Error::BufferSizeMismatch {
                    provided,
                    expected: want,
                    width,
                    height,
                }) => {
                    assert_eq!(provided, buffer.len());
                    assert_eq!(want, expected);
                    assert_eq!((width, height), (8, 4));
                }
                other => panic!(
                    "a {}-byte buffer against an 8x4 image is a mismatch, got {other:?}",
                    buffer.len()
                ),
            }
        }
    }

    assert!(atlases().added.is_empty());
    assert_eq!(
        calls(),
        vec!["XPLMCreateTextureAtlas"],
        "the check runs ahead of the FFI call, so X-Plane never gets a pointer to read past"
    );
}

#[test]
fn a_buffer_mismatch_names_both_numbers_and_the_image() {
    let _guard = serialized();
    reset();

    let mut atlas = stub_atlas();
    let short = vec![0u8; 4800];
    let error = atlas
        .add_image(&short, nz(64), nz(50))
        .expect_err("4800 bytes is not a 64x50 image");

    assert_eq!(
        error.to_string(),
        "4800 bytes of RGBA were given; a 64x50 image needs 12800",
        "four numbers is a bug report; 'invalid buffer' is a mystery"
    );
    assert_eq!(calls(), vec!["XPLMCreateTextureAtlas"]);
}

#[test]
fn the_set_form_wants_a_sheet_sized_buffer_not_a_cell_sized_one() {
    let _guard = serialized();
    reset();

    let mut atlas = stub_atlas();
    let sheet = rgba_sheet(32, 16);
    assert!(atlas
        .add_image_set(&sheet, nz(32), nz(16), nz(2), nz(2))
        .is_ok());
    assert_eq!(
        last_add().payload,
        AddPayload::PixelsSet {
            dimensions: (32, 16),
            cells: (2, 2),
            pixels: sheet.as_ptr() as usize,
            first: [10, 20, 30, 255],
        },
        "the whole sheet's dimensions cross, and the cell counts are the SDK's to subdivide"
    );

    let per_cell = vec![0u8; 32 * 16 * BYTES_PER_PIXEL * 2 * 2];
    let error = atlas
        .add_image_set(&per_cell, nz(32), nz(16), nz(2), nz(2))
        .expect_err("a buffer sized per cell is four sheets, not one");
    assert!(
        matches!(error,
            Error::BufferSizeMismatch { provided, expected, .. }
                if provided == per_cell.len() && expected == 32 * 16 * BYTES_PER_PIXEL),
        "{error}"
    );
    assert_eq!(
        atlases().added.len(),
        1,
        "only the sheet-sized buffer reached X-Plane"
    );
}

#[test]
fn rgba_buffer_len_refuses_a_product_no_buffer_can_hold() {
    assert_eq!(rgba_buffer_len(64, 50), Some(64 * 50 * BYTES_PER_PIXEL));
    assert_eq!(rgba_buffer_len(1, 1), Some(BYTES_PER_PIXEL));
    // Two dimensions whose byte count does not fit any integer this side can compare against:
    // reported as a mismatch, where an unchecked `* 4` would wrap into something acceptable.
    assert_eq!(rgba_buffer_len(u32::MAX, u32::MAX), None);
    if cfg!(target_pointer_width = "64") {
        // And the largest dimensions X-Plane can be told about at all still multiply exactly,
        // which is what makes the ceiling in `check_rgba_len` unreachable in practice.
        assert_eq!(
            rgba_buffer_len(i32::MAX as u32, 4),
            Some(i32::MAX as usize * 4 * BYTES_PER_PIXEL)
        );
    }
}

#[test]
fn each_image_draw_reaches_the_entry_point_xplane_offers() {
    let _guard = serialized();
    reset();

    let (atlas, handle) = baked_atlas();
    let mut surface = root();
    let rect = Rect::from_left_top_right_bottom(10.0, 90.0, 210.0, 30.0);
    let tint = Color::rgba(1.0, 0.75, 0.0, 1.0);

    surface.draw_image(&atlas, 3, tint, Point::from_xy(12.0, 200.0));
    surface.draw_image_in(&atlas, 4, tint, rect);
    surface.draw_image_stretched(&atlas, 5, tint, rect);
    surface.draw_image_scaled(
        &atlas,
        6,
        tint,
        ImagePlacement {
            at_panel: Point::from_xy(120.0, 120.0),
            pivot_in_image: Point::from_xy(16.0, 4.0),
            scale: Size::from_wh(2.0, 0.5),
            rotate_cw_deg: 45.0,
        },
    );
    surface.draw_image_mesh(&atlas, 7, tint, &TRIANGLE);

    let drawn = images();
    assert_eq!(
        drawn.iter().map(|seen| seen.name).collect::<Vec<_>>(),
        vec![
            "XPLMTextureAtlasDrawAt",
            "XPLMTextureAtlasDrawIn",
            "XPLMTextureAtlasDrawStretched",
            "XPLMTextureAtlasDrawScaled",
            "XPLMTextureAtlasDrawMesh",
        ]
    );
    assert!(
        drawn.iter().all(|seen| seen.subject == handle),
        "every draw is made with this atlas: {drawn:?}"
    );
    assert!(
        drawn.iter().all(|seen| seen.tint == tint.as_raw()),
        "the tint reaches every entry point that has one"
    );
    assert_eq!(
        drawn.iter().map(|seen| seen.index).collect::<Vec<_>>(),
        vec![Some(3), Some(4), Some(5), Some(6), Some(7)]
    );

    // The panel geometry in the order each entry point takes it: a corner, then left/top/right/
    // bottom twice over, then the destination, the pivot, the two factors and the turn.
    assert_eq!(drawn[0].scalars, vec![12.0, 200.0]);
    assert_eq!(drawn[1].scalars, vec![10.0, 90.0, 210.0, 30.0]);
    assert_eq!(drawn[2].scalars, vec![10.0, 90.0, 210.0, 30.0]);
    assert_eq!(
        drawn[3].scalars,
        vec![120.0, 120.0, 16.0, 4.0, 2.0, 0.5, 45.0]
    );
    assert_eq!(
        drawn[4]
            .mesh
            .clone()
            .expect("a mesh draw carries its vertices"),
        TRIANGLE
            .iter()
            .map(|vertex| (vertex.x, vertex.y, vertex.s, vertex.t))
            .collect::<Vec<_>>()
    );
}

#[test]
fn a_white_tint_is_the_identity_xplane_names() {
    let _guard = serialized();
    reset();

    let (atlas, _) = baked_atlas();
    let mut surface = root();
    surface.draw_image(&atlas, 0, Color::WHITE, Point::from_xy(0.0, 0.0));

    assert_eq!(
        last_image().tint,
        Color::rgba(1.0, 1.0, 1.0, 1.0).as_raw(),
        "`XPLMMakeColor(1, 1, 1, 1)` is no tinting, and so is `Color::WHITE`"
    );
}

#[test]
fn an_index_above_a_signed_int_arrives_as_xplanes_own_no_such_image() {
    let _guard = serialized();
    reset();

    let (atlas, _) = baked_atlas();
    let mut surface = root();
    surface.draw_image(
        &atlas,
        ImageIndex::MAX,
        Color::WHITE,
        Point::from_xy(0.0, 0.0),
    );

    assert_eq!(
        last_image().index,
        Some(-1),
        "an index no add handed out is outside what X-Plane defines, so it arrives as its own \
         'no image' value rather than a wrapped arbitrary one"
    );
}

#[test]
fn a_texture_source_arrives_as_the_number_xplane_gives_it() {
    let _guard = serialized();
    reset();

    let mut surface = root();
    surface.draw_texture_in(
        TextureSource::WeatherRadar1,
        Color::WHITE,
        Rect::from_left_top_right_bottom(20, 220, 220, 20),
    );
    surface.draw_texture_in(
        TextureSource::WeatherRadar2,
        Color::BLACK,
        Rect::from_left_top_right_bottom(0, 8, 8, 0),
    );

    let drawn = images();
    assert_eq!(
        drawn.iter().map(|seen| seen.subject).collect::<Vec<_>>(),
        vec![0, 1],
        "each source reaches X-Plane as its own SDK number, not as a position in this list"
    );
    assert_eq!(
        drawn[0].scalars,
        vec![20.0, 220.0, 220.0, 20.0],
        "left, top, right, bottom - whole numbers, because this entry point takes ints"
    );
    assert_eq!(drawn[1].tint, Color::BLACK.as_raw());
    assert!(
        drawn.iter().all(|seen| seen.index.is_none()),
        "a texture source has no image index to carry"
    );
}

#[test]
fn one_texture_vertex_array_means_the_same_thing_to_both_mesh_commands() {
    let _guard = serialized();
    reset();

    let (atlas, handle) = baked_atlas();
    let mut surface = root();
    surface.draw_image_mesh(&atlas, 2, Color::WHITE, &TRIANGLE);
    surface.draw_texture_mesh(TextureSource::WeatherRadar1, Color::WHITE, &TRIANGLE);

    let drawn = images();
    let meshes = drawn
        .iter()
        .map(|seen| {
            seen.mesh
                .clone()
                .expect("a mesh command records its vertices")
        })
        .collect::<Vec<_>>();
    assert_eq!(meshes[0], meshes[1]);
    assert_eq!(
        meshes[0],
        vec![
            (0.0, 0.0, 0.0, 0.0),
            (1.0, 0.0, 1.0, 0.0),
            (0.5, 1.0, 0.5, 1.0)
        ],
        "all four floats of a vertex arrive unchanged: they are per image and per texture, never \
         per sheet, so one array serves both commands"
    );
    assert_eq!(drawn[0].subject, handle);
    assert_eq!(drawn[1].subject, 0);
    assert_eq!(drawn[0].index, Some(2));
    assert_eq!(
        drawn
            .iter()
            .map(|seen| seen.scalars.clone())
            .collect::<Vec<_>>(),
        vec![vec![3.0], vec![3.0]],
        "each mesh is sent with the length of the slice it came from"
    );
}

#[cfg(debug_assertions)]
#[test]
fn a_mesh_shorter_than_a_triangle_is_refused_in_a_debug_build() {
    let _guard = serialized();
    reset();

    let (atlas, _) = baked_atlas();
    let mut surface = root();
    let two = &TRIANGLE[..2];

    let atlas_short = catch_unwind(AssertUnwindSafe(|| {
        surface.draw_image_mesh(&atlas, 0, Color::WHITE, two);
    }))
    .is_err();
    let source_short = catch_unwind(AssertUnwindSafe(|| {
        surface.draw_texture_mesh(TextureSource::WeatherRadar1, Color::WHITE, two);
    }))
    .is_err();

    assert!(atlas_short, "two vertices cannot be a triangle strip");
    assert!(source_short, "nor the source's");
    assert!(
        images().is_empty(),
        "the assertion fires before either entry point is called"
    );
}

#[test]
fn a_baked_atlas_draws_from_a_rotated_surface() {
    let _guard = serialized();
    reset();

    let (atlas, _) = baked_atlas();
    let mut surface = root();

    surface
        .transform()
        .rotate(Point::from_xy(120.0, 120.0), 30.0)
        .expect("finite rotation")
        .perform(|rotated| {
            rotated.draw_image_in(
                &atlas,
                0,
                Color::WHITE,
                Rect::from_left_top_right_bottom(0.0, 10.0, 10.0, 0.0),
            );
            rotated.draw_texture_in(
                TextureSource::WeatherRadar1,
                Color::WHITE,
                Rect::from_left_top_right_bottom(0, 10, 10, 0),
            );
        });

    assert_eq!(
        calls()
            .iter()
            .filter(|call| call.ends_with("DrawIn"))
            .copied()
            .collect::<Vec<_>>(),
        vec!["XPLMTextureAtlasDrawIn", "XPLMTextureSourceDrawIn"],
        "neither the atlas draws nor the texture sources are on X-Plane's list of calls that \
         need an axis-aligned rectangle, so a rotation leaves them alone"
    );
}

#[test]
fn an_atlas_and_a_font_are_their_own_handles() {
    let _guard = serialized();
    reset();

    let font = stub_font();
    let atlas = stub_atlas();

    assert_eq!(fonts().created.len(), 1);
    assert_eq!(atlases().created.len(), 1);
    assert_ne!(
        fonts().created[0],
        atlases().created[0],
        "two counters, two handles: the atlas is not the font's handle restated"
    );
    drop(font);
    drop(atlas);
    assert_eq!(
        calls(),
        vec![
            "XPLMCreateFont",
            "XPLMCreateTextureAtlas",
            "XPLMDestroyFont",
            "XPLMDestroyTextureAtlas",
        ],
        "each is released by its own type's `Drop`, in the order they went out of scope"
    );
}

#[cfg(debug_assertions)]
#[test]
fn an_atlas_released_on_another_thread_panics_before_the_sdk_call() {
    let _guard = serialized();
    reset();

    let atlas = stub_atlas();

    // `TextureAtlas` is `!Send`, so reaching another thread needs the kind of `unsafe` a handle
    // stashed in a `static`, or leaked and reclaimed later, would effectively perform.
    struct SendAtlas(*mut TextureAtlas<Unbaked>);
    // SAFETY: test-only stand-in for that pattern; the atlas is dropped exactly once, in the
    // spawned thread.
    unsafe impl Send for SendAtlas {}
    impl SendAtlas {
        fn into_raw(self) -> *mut TextureAtlas<Unbaked> {
            self.0
        }
    }

    let raw = SendAtlas(Box::into_raw(Box::new(atlas)));
    let panicked = std::thread::spawn(move || {
        catch_unwind(AssertUnwindSafe(|| {
            drop(unsafe { Box::from_raw(raw.into_raw()) });
        }))
        .is_err()
    })
    .join()
    .expect("the guard must panic, not abort the process");

    assert!(
        panicked,
        "dropping an atlas off the thread that created it must panic in a debug build"
    );
    assert!(
        atlases().destroyed.is_empty(),
        "the guard must fire before `XPLMDestroyTextureAtlas`, not after it"
    );
}

// ---- Stencil masks -----------------------------------------------------

/// The window in call order: one `Begin`, then the geometry that marks the bits, then one `End` -
/// and the closure's answer back out at the call.
#[test]
fn a_window_is_begin_then_the_painting_then_end() {
    let _guard = serialized();
    reset();

    let mut surface = root();
    let corners = surface.setup_stencil_mask(0b0000_0010, 0b0000_0010, |stencil| {
        stencil.polygon(Color::WHITE, &QUAD);
        QUAD.len()
    });

    assert_eq!(
        corners, 4,
        "a closure that reports what it painted gets the answer handed back"
    );
    assert_eq!(
        calls(),
        vec![
            "XPLMBeginSetupStencilMask",
            "XPLMPolygon",
            "XPLMEndSetupStencilMask"
        ],
        "the painting has to land between the two halves, since that is the only way it marks a \
         stencil instead of the screen"
    );
    assert_eq!(
        stencil_pairs(),
        vec![("XPLMBeginSetupStencilMask", 2, 2)],
        "one `Begin`, with the pair as it was written"
    );
}

/// A `?` inside a window must not leave the SDK in setup mode. That is the failure the guard is
/// for: every later drawing in the process would mark a stencil instead of painting, with nothing
/// logged about why the screens went blank.
#[test]
fn the_pair_is_closed_when_the_closure_leaves_early() {
    let _guard = serialized();
    reset();

    let mut surface = root();
    let outcome: Result<usize, &str> = surface.setup_stencil_mask(1, 1, |stencil| {
        stencil.polygon(Color::WHITE, &QUAD);
        Err("the painter gave up")
    });

    assert_eq!(outcome, Err("the painter gave up"));
    assert_eq!(
        calls(),
        vec![
            "XPLMBeginSetupStencilMask",
            "XPLMPolygon",
            "XPLMEndSetupStencilMask"
        ]
    );
}

/// Unwinding is the other way out of a closure, and the pair closes on that one too.
#[test]
fn the_pair_is_closed_when_the_closure_panics() {
    let _guard = serialized();
    reset();

    let mut surface = root();
    let unwound = catch_unwind(AssertUnwindSafe(|| {
        surface.setup_stencil_mask(1, 1, |stencil| {
            stencil.polygon(Color::WHITE, &QUAD);
            panic!("a mask painter blew up")
        });
    }));

    assert!(unwound.is_err(), "the panic is the caller's to see");
    assert_eq!(
        calls(),
        vec![
            "XPLMBeginSetupStencilMask",
            "XPLMPolygon",
            "XPLMEndSetupStencilMask"
        ]
    );
}

/// The phase change is a restatement of the surface that was already there, so everything the
/// surface had is still there inside the window - which is a fact about the value, not only about
/// the code compiling.
#[test]
fn a_window_restates_the_phase_and_keeps_the_surface() {
    let _guard = serialized();
    reset();

    let mut surface = root();
    surface.set_line_cap(LineCap::Round);
    let cap_inside = surface.setup_stencil_mask(1, 1, |stencil| stencil.line_cap());

    assert_eq!(
        cap_inside,
        LineCap::Round,
        "the closure paints with the same surface, not with a fresh one that forgot the cap"
    );
    assert_eq!(
        calls(),
        vec![
            "XPLMSetLineCap",
            "XPLMBeginSetupStencilMask",
            "XPLMEndSetupStencilMask"
        ]
    );
}

/// X-Plane asks that "stencil testing must be off (see XPLMUseStencilMask) when you call this"
/// and gives no way to ask whether it is, so the surface's own record answers - and a plugin that
/// drew through one mask and came back for another is not left in the middle of a documented must.
#[test]
fn a_selection_is_stopped_before_a_window_opens() {
    let _guard = serialized();
    reset();

    let mut surface = root();
    surface.use_stencil_mask(0b0000_0001, 0b0000_0001);
    surface.setup_stencil_mask(0b0000_0010, 0b0000_0010, |stencil| {
        stencil.polygon(Color::WHITE, &QUAD);
    });

    assert_eq!(
        stencil_pairs(),
        vec![
            ("XPLMUseStencilMask", 1, 1),
            ("XPLMUseStencilMask", 0, 0),
            ("XPLMBeginSetupStencilMask", 2, 2),
        ],
        "the `(0, 0)` in the middle is a call this crate made, and its position is only reachable \
         from a record of what was selected"
    );
}

/// "After this call, drawing commands once again render to the screen, and stencil testing is
/// off", so the surface knows the test is over and the second window has nothing to undo.
#[test]
fn a_window_leaves_testing_off_so_the_next_window_costs_nothing() {
    let _guard = serialized();
    reset();

    let mut surface = root();
    surface.setup_stencil_mask(1, 1, |_| {});
    surface.setup_stencil_mask(2, 2, |_| {});

    assert_eq!(
        stencil_pairs(),
        vec![
            ("XPLMBeginSetupStencilMask", 1, 1),
            ("XPLMBeginSetupStencilMask", 2, 2),
        ],
        "no `(0, 0)` between them"
    );
}

/// The selection is X-Plane state with no stack, like the line cap, so a scope inherits it and
/// gives it back. The restore lands inside the pushed transform: a scope's own changes are
/// unwound first, then the stack it pushed.
#[test]
fn a_scope_inherits_a_selection_and_leaves_it_as_it_found_it() {
    let _guard = serialized();
    reset();

    let mut surface = root();
    surface
        .transform()
        .translate(1.0, 0.0)
        .expect("finite offset")
        .perform(|inner| inner.use_stencil_mask(0b0000_0001, 0b0000_0001));

    assert_eq!(
        stencil_pairs(),
        vec![("XPLMUseStencilMask", 1, 1), ("XPLMUseStencilMask", 0, 0)]
    );
    assert_eq!(
        calls(),
        vec![
            "XPLMTransformPush",
            "XPLMTransformTranslate",
            "XPLMUseStencilMask",
            "XPLMUseStencilMask",
            "XPLMTransformPop",
        ],
        "the second one is the scope putting back the 'nothing selected' it inherited"
    );
}

/// The interesting half of that inheritance: a window inside a scope ends the selection the
/// parent was drawing through, and the scope gives it back on the way out - otherwise the parent
/// would go on drawing believing a mask was clipping it when nothing was.
#[test]
fn a_window_inside_a_scope_gives_the_parents_selection_back() {
    let _guard = serialized();
    reset();

    let mut surface = root();
    surface.use_stencil_mask(0b0000_0001, 0b0000_0001);
    surface.transform().perform(|inner| {
        inner.setup_stencil_mask(0b0000_0010, 0b0000_0010, |_| {});
    });

    assert_eq!(
        stencil_pairs(),
        vec![
            ("XPLMUseStencilMask", 1, 1),
            ("XPLMUseStencilMask", 0, 0),
            ("XPLMBeginSetupStencilMask", 2, 2),
            ("XPLMUseStencilMask", 1, 1),
        ],
        "stop for the window, then back to the parent's own mask: four calls for a rule X-Plane \
         states as a must and cannot be queried"
    );
}

/// The other half of that restore, and the half that cannot be done: a scope gives back the
/// *selection* it changed, but the eight masks are one buffer X-Plane cannot read back, so a nested
/// window that records over a bit leaves its shapes there for the parent to clip with.
#[test]
fn a_scope_restores_the_selection_and_not_the_mask_contents() {
    let _guard = serialized();
    reset();

    let mut surface = root();
    // The parent's dial, in bit 1.
    surface.setup_stencil_mask(0b0000_0001, 0b0000_0001, |stencil| {
        stencil.polygon(Color::WHITE, &QUAD);
    });
    // A nested scope recording over the same bit: allowed, and there is nothing to save.
    surface.transform().perform(|inner| {
        inner.setup_stencil_mask(0b0000_0001, 0b0000_0001, |stencil| {
            stencil.polygon(Color::WHITE, &QUAD);
        });
    });
    // So the parent's next selection of bit 1 clips to the nested shape.
    surface.use_stencil_mask(0b0000_0001, 0b0000_0001);

    assert_eq!(
        calls(),
        vec![
            "XPLMBeginSetupStencilMask",
            "XPLMPolygon",
            "XPLMEndSetupStencilMask",
            "XPLMBeginSetupStencilMask",
            "XPLMPolygon",
            "XPLMEndSetupStencilMask",
            "XPLMUseStencilMask",
        ],
        "the nested window is the last thing that wrote bit 1, and no call here - or available - \
         puts the parent's own shape back"
    );
}

/// "It is safe to call at any time as a way of asking for a known starting state, even if you
/// have recorded nothing" - and asking for one that is already known costs nothing extra.
#[test]
fn a_clear_is_one_call_and_a_known_starting_state() {
    let _guard = serialized();
    reset();

    let mut surface = root();
    surface.clear_stencil_mask();

    assert_eq!(calls(), vec!["XPLMClearStencilMask"]);
    assert!(
        stencil_pairs().is_empty(),
        "with nothing selected the precondition is already met, so there is nothing to pay for it"
    );
}

/// The two sentences about `XPLMClearStencilMask` that pull in opposite directions: it "does not
/// change whether stencil testing is on", and "stencil testing must be off" to call it at all.
/// Meeting the second is one call, and after it the honest answer to the first is off.
#[test]
fn a_clear_while_a_mask_is_selected_pays_the_precondition_first() {
    let _guard = serialized();
    reset();

    let mut surface = root();
    surface.use_stencil_mask(0b0000_0001, 0b0000_0001);
    surface.clear_stencil_mask();
    // And the surface is left believing what X-Plane is left doing, so the next window is cheap.
    surface.setup_stencil_mask(0b0000_0010, 0b0000_0010, |_| {});

    assert_eq!(
        stencil_pairs(),
        vec![
            ("XPLMUseStencilMask", 1, 1),
            ("XPLMUseStencilMask", 0, 0),
            ("XPLMBeginSetupStencilMask", 2, 2),
        ]
    );
}

/// `(0, 0)` is not a value this crate invented, and it is worth one call rather than a flag: it
/// is what X-Plane reads as "not testing", so the window behind it has nothing left to undo.
#[test]
fn zero_for_both_stops_the_test_and_saves_the_next_call() {
    let _guard = serialized();
    reset();

    let mut surface = root();
    surface.use_stencil_mask(1, 1);
    surface.use_stencil_mask(0, 0);
    surface.setup_stencil_mask(2, 2, |_| {});

    assert_eq!(
        stencil_pairs(),
        vec![
            ("XPLMUseStencilMask", 1, 1),
            ("XPLMUseStencilMask", 0, 0),
            ("XPLMBeginSetupStencilMask", 2, 2),
        ]
    );
}

/// The range half of X-Plane's two rules lives in the argument types, so the widest legal pair,
/// a multi-bit test and the top bit all arrive exactly as written: "out-of-range values are not
/// truncated for you" is X-Plane's problem only for a number a `u8` cannot hold.
#[test]
fn a_pair_of_bytes_arrives_whole() {
    let _guard = serialized();
    reset();

    let mut surface = root();
    surface.setup_stencil_mask(u8::MAX, u8::MAX, |_| {});
    surface.use_stencil_mask(0b0101_0101, 0b1111_1111);
    surface.use_stencil_mask(0b1000_0000, 0b1000_0000);

    assert_eq!(
        stencil_pairs(),
        vec![
            ("XPLMBeginSetupStencilMask", 255, 255),
            ("XPLMUseStencilMask", 0b0101_0101, 0b1111_1111),
            ("XPLMUseStencilMask", 0b1000_0000, 0b1000_0000),
        ]
    );
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "XPLMUseStencilMask: every bit set in bits must also be set in mask")]
fn a_bit_outside_the_mask_panics_naming_the_entry_point() {
    let _guard = serialized();
    reset();

    let mut surface = root();
    surface.use_stencil_mask(0b0000_0010, 0b0000_0001);
}

/// Both commands refuse the same pair, and neither reaches X-Plane to be ignored: a bit outside
/// the mask is a bug in the calling code, and the debug assertion says so on the line that made
/// it instead of in a log file several frames later.
#[cfg(debug_assertions)]
#[test]
fn an_impossible_pair_reaches_no_entry_point() {
    let _guard = serialized();
    reset();

    let mut surface = root();
    let from_use = catch_unwind(AssertUnwindSafe(|| {
        surface.use_stencil_mask(0b0000_0010, 0b0000_0001);
    }));
    let from_setup = catch_unwind(AssertUnwindSafe(|| {
        surface.setup_stencil_mask(0b0000_0010, 0b0000_0001, |_| unreachable!());
    }));

    assert!(from_use.is_err() && from_setup.is_err());
    assert!(
        calls().is_empty(),
        "a refused pair costs nothing at X-Plane - not even the `Begin` of a window whose \
         painting never happened, which would have needed the guard to close it"
    );
}

/// Neither half of this family asks for an unrotated surface, which is a checked fact rather than
/// an assumption: X-Plane's list of calls that cannot survive a rotation is enumerated, and the
/// stencil is not on it. It is also the case the feature exists for - a turned needle, clipped.
#[test]
fn a_mask_can_be_recorded_and_selected_while_rotated() {
    let _guard = serialized();
    reset();

    let mut surface = root();
    surface
        .transform()
        .rotate(Point::from_xy(50.0, 50.0), 45.0)
        .expect("finite rotation")
        .perform(|rotated| {
            rotated.setup_stencil_mask(1, 1, |stencil| stencil.polygon(Color::WHITE, &QUAD));
            rotated.use_stencil_mask(1, 1);
        });

    assert_eq!(
        calls(),
        vec![
            "XPLMTransformPush",
            "XPLMTransformRotate",
            "XPLMBeginSetupStencilMask",
            "XPLMPolygon",
            "XPLMEndSetupStencilMask",
            "XPLMUseStencilMask",
            "XPLMUseStencilMask",
            "XPLMTransformPop",
        ],
        "a recording and a selection from a rotated surface, and the scope's own restore of the \
         mask it selected - all of it inside one pushed rotation"
    );
}

/// The mask geometry is allowed to move: inside the window a plugin opens an ordinary transform
/// scope, and the clip set is the only thing that window does not have.
#[test]
fn a_window_can_open_a_transform_scope_for_its_geometry() {
    let _guard = serialized();
    reset();

    let mut surface = root();
    surface.setup_stencil_mask(1, 1, |stencil| {
        stencil
            .transform()
            .translate(10.0, 20.0)
            .expect("finite offset")
            .perform(|inner| inner.polygon(Color::WHITE, &QUAD));
    });

    assert_eq!(
        calls(),
        vec![
            "XPLMBeginSetupStencilMask",
            "XPLMTransformPush",
            "XPLMTransformTranslate",
            "XPLMPolygon",
            "XPLMTransformPop",
            "XPLMEndSetupStencilMask",
        ],
        "the scope is nested inside the window, so the shape marks the stencil where it was moved \
         to and the window still closes last"
    );
}

/// An atlas image is X-Plane's own way "to record a mask that is not simply a polygon", so the
/// alpha-tested forms have to be reachable inside a window - a phase that blocked them would
/// block the recommended technique.
#[test]
fn an_atlas_draw_is_reachable_inside_a_window() {
    let _guard = serialized();
    reset();

    let (atlas, _) = baked_atlas();
    reset();
    let mut surface = root();
    surface.setup_stencil_mask(1, 1, |stencil| {
        stencil.draw_image(&atlas, 0, Color::WHITE, Point::from_xy(0.0, 0.0));
    });

    assert_eq!(
        calls(),
        vec![
            "XPLMBeginSetupStencilMask",
            "XPLMTextureAtlasDrawAt",
            "XPLMEndSetupStencilMask"
        ]
    );
    assert_eq!(last_image().name, "XPLMTextureAtlasDrawAt");
}

/// The `const` assertion beside the surface, stated as a test too: a phase change is a pointer
/// restatement, so an instantiation that grew or reordered a field would be unsound rather than
/// merely different, and that is worth a failing test with this name.
#[test]
fn every_surface_instantiation_has_the_layout_a_phase_change_needs() {
    type Root = GraphicsContext<'static, Unrotated, Drawing>;
    let root = (std::mem::size_of::<Root>(), std::mem::align_of::<Root>());
    assert_eq!(
        std::mem::size_of::<GraphicsContext<'_, Rotated, Drawing>>(),
        root.0
    );
    assert_eq!(
        std::mem::align_of::<GraphicsContext<'_, Rotated, Drawing>>(),
        root.1
    );
    assert_eq!(
        std::mem::size_of::<GraphicsContext<'_, Unrotated, MaskSetup>>(),
        root.0
    );
    assert_eq!(
        std::mem::align_of::<GraphicsContext<'_, Unrotated, MaskSetup>>(),
        root.1
    );
    assert_eq!(
        std::mem::size_of::<GraphicsContext<'_, Rotated, MaskSetup>>(),
        root.0
    );
    assert_eq!(
        std::mem::align_of::<GraphicsContext<'_, Rotated, MaskSetup>>(),
        root.1
    );
    assert_eq!(
        std::mem::size_of::<GraphicsContext<'_, Unrotated, Recording>>(),
        root.0
    );
    assert_eq!(
        std::mem::align_of::<GraphicsContext<'_, Unrotated, Recording>>(),
        root.1
    );
    assert_eq!(
        std::mem::size_of::<GraphicsContext<'_, Rotated, Recording>>(),
        root.0
    );
    assert_eq!(
        std::mem::align_of::<GraphicsContext<'_, Rotated, Recording>>(),
        root.1
    );
}

// ---- Touch zones --------------------------------------------------------

/// The struct is the one thing this family sends, so every rule about it is visible here: the size
/// X-Plane checks, the numbering of the response type, and the four edges in the order the spec
/// spells them rather than the order this crate's `Rect` accessor does.
#[test]
fn a_zone_arrives_as_the_struct_x_plane_reads() {
    let _guard = serialized();
    reset();

    let mut surface = root();
    let held = surface.accumulate_touch_zone(TouchZone {
        kind: TouchZoneKind::Nothing,
        rect: Rect::from_left_top_right_bottom(120, 40, 180, 10),
    });

    assert!(
        !held,
        "nothing is scripted, so the honest answer is that nobody is holding it"
    );
    let seen = zones();
    assert_eq!(seen.len(), 1);
    assert_eq!(
        seen[0].struct_size,
        std::mem::size_of::<xplm_sys::XPLMTouchZoneSpec_t>() as c_int,
        "\"structSize ... is checked; a size X-Plane does not recognise is an error and is \
         reported\", so it has to be the size of exactly what was filled in"
    );
    assert_eq!(
        seen[0].kind,
        xplm_sys::xplm_TouchZone_Nothing as c_int,
        "the response type arrives as X-Plane's own number for it"
    );
    assert_eq!(
        seen[0].edges,
        (120, 40, 180, 10),
        "left, top, right and bottom reach the spec in the spec's order"
    );
}

/// The two payload fields are each documented as belonging to exactly one type, so the flat struct
/// this crate builds gets the values that makes irrelevant for the two kinds that do not use them.
#[test]
fn each_kind_of_zone_carries_the_payload_its_own_type_uses() {
    let _guard = serialized();
    reset();
    let command = Command::find("sim/custom/touch_a").expect("the stub answers every name");

    let mut surface = root();
    surface.accumulate_touch_zone(TouchZone {
        kind: TouchZoneKind::Nothing,
        rect: zone(),
    });
    surface.accumulate_touch_zone(TouchZone {
        kind: TouchZoneKind::Command(command.id()),
        rect: zone(),
    });
    surface.accumulate_touch_zone(TouchZone {
        kind: TouchZoneKind::Identifier(7),
        rect: zone(),
    });

    let seen = zones();
    assert_eq!(
        seen.iter()
            .map(|zone| (zone.kind, zone.command, zone.identifier))
            .collect::<Vec<_>>(),
        vec![
            (xplm_sys::xplm_TouchZone_Nothing as c_int, 0, 0),
            (
                xplm_sys::xplm_TouchZone_Command as c_int,
                command.id().as_ptr() as usize,
                0
            ),
            (xplm_sys::xplm_TouchZone_Identifier as c_int, 0, 7),
        ],
        "each type gets exactly the payload its own documentation says it reads - and a null \
         command and a zero identifier for the fields its type ignores"
    );
}

/// A zone built from one command must not be the same pointer as one built from another: the
/// `Copy` of a spec that forgot which command it came from would fire the wrong thing silently.
#[test]
fn a_zone_carries_the_command_the_lookup_answered() {
    let _guard = serialized();
    reset();
    let first = Command::find("sim/custom/touch_a").expect("the stub answers every name");
    let second = Command::find("sim/custom/touch_b").expect("the stub answers every name");
    assert_ne!(first.id(), second.id());

    let mut surface = root();
    surface.accumulate_touch_zone(TouchZone {
        kind: TouchZoneKind::Command(second.id()),
        rect: zone(),
    });
    surface.accumulate_touch_zone(TouchZone {
        kind: TouchZoneKind::Command(first.id()),
        rect: zone(),
    });

    assert_eq!(
        zones().iter().map(|zone| zone.command).collect::<Vec<_>>(),
        vec![second.id().as_ptr() as usize, first.id().as_ptr() as usize],
        "each zone carries the reference it was built from, in the order they were declared"
    );
}

/// A zone rides the transform: the rectangle it is declared with is handed over untouched, and the
/// call sits inside the pushed state that moves it. Doing the arithmetic here instead would apply
/// the transform twice, which is what the entry point warns against by name.
#[test]
fn a_zone_declared_in_a_scope_is_handed_the_untouched_rectangle() {
    let _guard = serialized();
    reset();

    let mut surface = root();
    surface
        .transform()
        .translate(30.0, -10.0)
        .expect("finite offset")
        .perform(|moved| {
            moved.accumulate_touch_zone(TouchZone {
                kind: TouchZoneKind::Identifier(1),
                rect: Rect::from_left_top_right_bottom(10, 20, 30, 5),
            });
        });

    assert_eq!(
        calls(),
        vec![
            "XPLMTransformPush",
            "XPLMTransformTranslate",
            "XPLMAccumulateTouchZone",
            "XPLMTransformPop",
        ],
        "the zone is declared with the scope's transform in force, so X-Plane is the one that \
         moves it"
    );
    assert_eq!(
        zones()[0].edges,
        (10, 20, 30, 5),
        "the rectangle arrives as it was drawn with, un-offset"
    );
}

/// The answer is the pressed state, and it is the only way a panel gets one: ask, then paint the
/// button dark.
#[test]
fn the_answer_says_whether_the_zone_is_being_held() {
    let _guard = serialized();
    reset();
    script_held(true);

    let mut surface = root();
    let held = surface.accumulate_touch_zone(TouchZone {
        kind: TouchZoneKind::Nothing,
        rect: zone(),
    });

    assert!(held, "a zone X-Plane says is held is held");
}

/// An inverted rectangle is passed through, as it is for the clip set: X-Plane says nothing about
/// one, so this crate has no rule of its own to add - and a zone nobody can press is the harmless
/// reading of a mistake that cannot be detected from here.
#[test]
fn an_inverted_zone_is_passed_through() {
    let _guard = serialized();
    reset();

    let mut surface = root();
    surface.accumulate_touch_zone(TouchZone {
        kind: TouchZoneKind::Nothing,
        rect: Rect::from_left_top_right_bottom(80, 10, 20, 60),
    });

    assert_eq!(
        zones()[0].edges,
        (80, 10, 20, 60),
        "left is greater than right and bottom greater than top, and both arrive as written"
    );
}

// ---- Retained drawing --------------------------------------------------

/// The simplest recording that can be made, for the tests about the session rather than about what
/// it contains.
fn stub_recording() -> RetainedDrawing<PlaceUnrotated> {
    RetainedDrawing::record(|g| {
        g.polygon(Color::WHITE, &QUAD);
    })
    .expect("the stub answers a handle for a finished recording")
}

/// The handle the last finished recording was given.
fn recording_handle() -> usize {
    *retained()
        .ended
        .last()
        .expect("a recording was closed by the stub")
}

#[test]
fn a_recording_brackets_its_body_with_x_planes_pair() {
    let _guard = serialized();
    reset();

    let drawing = stub_recording();

    assert_eq!(
        calls(),
        vec![
            "XPLMBeginRetainedDrawing",
            "XPLMPolygon",
            "XPLMEndRetainedDrawing"
        ],
        "the session opens, the body reaches X-Plane inside it, and the pair closes"
    );
    assert_eq!(retained().began, 1, "one session for one recording");
    assert!(
        retained().destroyed.is_empty(),
        "a recording nobody has dropped is not released"
    );

    let handle = recording_handle();
    drop(drawing);
    assert_eq!(
        retained().destroyed,
        vec![handle],
        "released exactly once, as the same handle the session answered with"
    );
}

#[test]
fn a_nested_recording_is_refused_before_x_plane_is_asked() {
    let _guard = serialized();
    reset();

    let refused = Cell::new(false);
    let inner_ran = Cell::new(false);
    let _outer = RetainedDrawing::record(|g| {
        match RetainedDrawing::record_rotatable(|_| {
            inner_ran.set(true);
        }) {
            Err(RecordingError::RecordingNested) => refused.set(true),
            other => panic!("a nested recording answered {other:?}"),
        }
        g.polygon(Color::WHITE, &QUAD);
    })
    .expect("the outer session was never nested from its own point of view");

    assert!(refused.get(), "the inner attempt got the one named answer");
    assert!(
        !inner_ran.get(),
        "`Err` means as if the call had not been made: its body never ran"
    );
    assert_eq!(
        retained().began,
        1,
        "the refused attempt never reached X-Plane"
    );
    assert_eq!(
        calls(),
        vec![
            "XPLMBeginRetainedDrawing",
            "XPLMPolygon",
            "XPLMEndRetainedDrawing"
        ],
        "nothing the inner body would have drawn is in the log either"
    );
}

#[test]
fn the_two_flavors_share_the_one_nesting_answer() {
    let _guard = serialized();
    reset();

    // The other direction, and the same flag answers it: recording may be entered twice by
    // accident through either door, because neither takes a surface to watch.
    let refused = Cell::new(false);
    let _outer = RetainedDrawing::record_rotatable(|g| {
        if matches!(
            RetainedDrawing::record(|_| ()),
            Err(RecordingError::RecordingNested)
        ) {
            refused.set(true);
        }
        g.polygon(Color::WHITE, &QUAD);
    })
    .expect("the outer rotatable session opened");

    assert!(
        refused.get(),
        "a permissive session nested in a rotatable one is refused"
    );
    assert_eq!(retained().began, 1);

    let _second = stub_recording();
    assert_eq!(
        retained().began,
        2,
        "and the flag is free once a session is closed, so recordings may follow one another"
    );
}

#[test]
fn a_failing_body_leaves_no_session_and_no_half_built_drawing() {
    let _guard = serialized();
    reset();

    #[derive(Debug, thiserror::Error)]
    #[error("the sheet could not be decoded")]
    struct SheetError;

    let error = RetainedDrawing::try_record(|g| {
        g.polygon(Color::WHITE, &QUAD);
        Err(SheetError)
    })
    .expect_err("the body said no");

    assert!(
        matches!(error, RecordingError::ClosureFailed(SheetError)),
        "the plugin's own error arrives as itself: {error}"
    );
    assert_eq!(
        error.to_string(),
        "the recording closure failed: the sheet could not be decoded",
        "one line, with the body's reason in it, because that is what reaches Log.txt"
    );
    assert_eq!(
        std::error::Error::source(&error)
            .expect("the body's error is the source")
            .to_string(),
        "the sheet could not be decoded",
        "and a caller that walks the chain finds the same reason"
    );

    assert_eq!(
        calls(),
        vec![
            "XPLMBeginRetainedDrawing",
            "XPLMPolygon",
            "XPLMEndRetainedDrawing",
            "XPLMDestroyRetainedDrawing"
        ],
        "the session is closed and what X-Plane built out of an unfinished body is released, \
         before the failure propagates"
    );
    // The stub lock is not reentrant, so the script is read once and then compared.
    let answered = retained().ended.clone();
    assert_eq!(
        retained().destroyed,
        answered,
        "the handle destroyed is the handle the session answered with"
    );

    let _again = stub_recording();
    assert_eq!(
        retained().began,
        2,
        "a failed recording leaves nothing wedged open"
    );
}

/// The nesting flag is process-wide and does not care which door was used: a plain body, a
/// fallible body and the rotatable flavor all get the same answer from inside a session.
#[test]
fn every_recording_form_answers_nesting_the_same_way() {
    let _guard = serialized();
    reset();

    let answers = Cell::new(0);
    let _outer = RetainedDrawing::try_record(|g| -> Result<(), Error> {
        if matches!(
            RetainedDrawing::record(|_| ()),
            Err(RecordingError::RecordingNested)
        ) {
            answers.set(answers.get() + 1);
        }
        if matches!(
            RetainedDrawing::try_record(|_| Ok::<(), Error>(())),
            Err(RecordingError::RecordingNested)
        ) {
            answers.set(answers.get() + 1);
        }
        if matches!(
            RetainedDrawing::try_record_rotatable(|_| Ok::<(), Error>(())),
            Err(RecordingError::RecordingNested)
        ) {
            answers.set(answers.get() + 1);
        }
        g.polygon(Color::WHITE, &QUAD);
        Ok(())
    })
    .expect("the outer session opened");

    assert_eq!(
        answers.get(),
        3,
        "all three nested attempts were refused, and none of them reached X-Plane"
    );
    assert_eq!(
        retained().began,
        1,
        "one session for the outer recording, and nothing for the refused attempts"
    );
}

/// A panic is the other way out of a body, and it cannot leave the session open either: X-Plane
/// reports a session left open and discards the drawing, so the handle it would have answered is
/// nobody's to release.
#[test]
fn the_session_is_closed_when_the_body_panics() {
    let _guard = serialized();
    reset();

    let unwound = catch_unwind(AssertUnwindSafe(|| {
        RetainedDrawing::record(|g| {
            g.polygon(Color::WHITE, &QUAD);
            panic!("a recording body blew up")
        })
    }));

    assert!(unwound.is_err(), "the panic is the caller's to see");
    assert_eq!(
        calls(),
        vec![
            "XPLMBeginRetainedDrawing",
            "XPLMPolygon",
            "XPLMEndRetainedDrawing",
            "XPLMDestroyRetainedDrawing"
        ]
    );
    let answered = retained().ended.clone();
    assert_eq!(retained().destroyed, answered);

    let _again = stub_recording();
    assert_eq!(
        retained().began,
        2,
        "one unwind does not disable recording for the rest of the session"
    );
}

#[test]
fn a_null_answer_refuses_the_drawing_it_could_not_build() {
    let _guard = serialized();
    reset();

    script_ends_null();
    let error = RetainedDrawing::record(|g| {
        g.polygon(Color::WHITE, &QUAD);
    })
    .expect_err("the stub was scripted to answer no drawing");

    assert!(matches!(error, RecordingError::CreationFailed), "{error}");
    assert_eq!(
        error.to_string(),
        "XPLMEndRetainedDrawing returned no drawing"
    );
    assert!(
        retained().destroyed.is_empty(),
        "a null is not a handle, so there is nothing to release and no null to hand X-Plane later"
    );

    retained().ends_null = false;
    let _again = stub_recording();
    assert_eq!(
        retained().began,
        2,
        "and the refusal costs the plugin no wedged session"
    );
}

/// Replaying a recording while another recording is in progress is the composition X-Plane's
/// capture rule describes, so it is not refused. The outer recording then holds the inner one,
/// which also gives the destroy order X-Plane asks for.
#[test]
fn replaying_while_recording_is_composition_not_nesting() {
    let _guard = serialized();
    reset();

    let inner = Rc::new(
        RetainedDrawing::record_rotatable(|g| {
            g.polygon(Color::WHITE, &QUAD);
        })
        .expect("the inner recording"),
    );
    let inner_handle = recording_handle();

    reset();
    let outer = RetainedDrawing::record(|g| {
        g.draw_retained(&inner);
    })
    .expect("a replay inside a session is not a nested session");
    let outer_handle = recording_handle();

    assert_eq!(
        calls(),
        vec![
            "XPLMBeginRetainedDrawing",
            "XPLMDrawRetained",
            "XPLMEndRetainedDrawing"
        ],
        "the inner recording replays inside the outer session, which is how a recorded widget \
         gets composed into a bigger one"
    );
    assert_eq!(
        Rc::strong_count(&inner),
        2,
        "the outer recording holds the inner, not only this test"
    );

    drop(inner);
    assert!(
        retained().destroyed.is_empty(),
        "the inner drawing is still referenced by the outer one, so it cannot go yet"
    );

    drop(outer);
    assert_eq!(
        retained().destroyed,
        vec![outer_handle, inner_handle],
        "a recording that has another drawn into it is destroyed first, which is X-Plane's order"
    );
}

/// X-Plane has no line-cap stack, so this crate keeps one. Inside a recording the restore belongs
/// in the recording, so it is captured while the session is still open instead of changing the
/// state around it.
#[test]
fn a_cap_changed_while_recording_is_written_back_inside_the_session() {
    let _guard = serialized();
    reset();

    let _drawing = RetainedDrawing::record(|g| {
        g.set_line_cap(LineCap::Round);
        assert_eq!(
            g.line_cap(),
            LineCap::Round,
            "and readable back from inside the body"
        );
    })
    .expect("the recording");

    assert_eq!(
        calls(),
        vec![
            "XPLMBeginRetainedDrawing",
            "XPLMSetLineCap",
            "XPLMSetLineCap",
            "XPLMEndRetainedDrawing"
        ],
        "the change and this crate's restore are both inside the session"
    );
    assert_eq!(
        *record(&LAST_CAP),
        Some(xplm_sys::xplm_LineCapButt as i32),
        "so the last thing the session captured puts the cap back, and replaying leaves it as it \
         found it"
    );
}

#[test]
fn a_recording_replays_as_the_handle_xplane_answered() {
    let _guard = serialized();
    reset();

    let drawing = Rc::new(stub_recording());
    let handle = recording_handle();
    reset();

    let mut surface = root();
    surface.draw_retained(&drawing);

    assert_eq!(calls(), vec!["XPLMDrawRetained"], "replay costs one call");
    assert_eq!(
        retained().replayed,
        vec![handle],
        "and X-Plane is asked for the drawing by the handle its session answered with"
    );
}

/// Placing a recording by a rotation, which is the case the marker axis exists for: a body recorded
/// without the clip commands can be replayed on a `Rotated` surface.
#[test]
fn a_rotatable_recording_replays_under_a_rotation() {
    let _guard = serialized();
    reset();

    let needle = Rc::new(
        RetainedDrawing::record_rotatable(|g| {
            g.polygon(Color::WHITE, &QUAD);
        })
        .expect("the rotatable recording"),
    );
    let handle = recording_handle();
    reset();

    let mut surface = root();
    surface
        .transform()
        .rotate(Point::from_xy(10.0, 20.0), 30.0)
        .expect("finite rotation")
        .perform(|inner| inner.draw_retained(&needle));

    assert_eq!(
        calls(),
        vec![
            "XPLMTransformPush",
            "XPLMTransformRotate",
            "XPLMDrawRetained",
            "XPLMTransformPop"
        ],
        "the scope does nothing but place the recording, and the replay happens inside it"
    );
    assert_eq!(retained().replayed, vec![handle]);
}

// ---- What a recording captures -----------------------------------------

/// A font and an atlas are drawn with inside a recording, and then released by the plugin.
#[test]
fn a_recording_holds_every_resource_its_body_drew_with() {
    let _guard = serialized();
    reset();

    let font = Rc::new(stub_font());
    let font_handle = font_handle();
    let (atlas, atlas_handle) = baked_atlas();
    let label = TextDrawParams {
        font: Rc::clone(&font),
        color: Color::WHITE,
        size: 16.0,
    };

    let drawing = RetainedDrawing::try_record(|g| -> Result<(), Error> {
        g.draw_image(&atlas, 0, Color::WHITE, Point::from_xy(4.0, 4.0));
        g.draw_text(
            &label,
            Point::from_xy(8.0, 30.0),
            "IAS",
            Justification::Left,
        )?;
        Ok(())
    })
    .expect("a recording that draws with both resources");

    assert_eq!(
        Rc::strong_count(&label.font),
        3,
        "this test's handle, the params it is drawn from, and the recording"
    );
    assert_eq!(
        Rc::strong_count(&atlas),
        2,
        "this test's handle and the recording"
    );

    // The plugin's own handles go first, which is the case X-Plane's capture rule calls undefined
    // behavior and which is why these parameters are shared handles at all.
    drop(font);
    drop(atlas);
    drop(label);
    assert!(
        fonts().destroyed.is_empty() && atlases().destroyed.is_empty(),
        "the recording was drawn with both, so neither can be released while it lives"
    );

    drop(drawing);
    assert_eq!(fonts().destroyed, vec![font_handle]);
    assert_eq!(atlases().destroyed, vec![atlas_handle]);
    let released = calls()
        .into_iter()
        .filter(|call| call.starts_with("XPLMDestroy"))
        .collect::<Vec<_>>();
    assert_eq!(
        released,
        vec![
            "XPLMDestroyRetainedDrawing",
            "XPLMDestroyTextureAtlas",
            "XPLMDestroyFont"
        ],
        "the recording is released before the resources it referred to, which is the direction \
         the capture rule needs"
    );
}

/// The capture list deduplicates: a label loop can draw with one font hundreds of times, and the
/// capture rule only needs that font to stay alive.
#[test]
fn one_resource_drawn_two_hundred_times_is_held_once() {
    let _guard = serialized();
    reset();

    let font = Rc::new(stub_font());
    let label = TextDrawParams {
        font: Rc::clone(&font),
        color: Color::WHITE,
        size: 12.0,
    };

    let drawing = RetainedDrawing::try_record(|g| -> Result<(), Error> {
        for row in 0..200 {
            let at = Point::from_xy(6.0, 6.0 + row as f32);
            g.draw_text(&label, at, "0", Justification::Left)?;
        }
        Ok(())
    })
    .expect("two hundred draws with one font");

    assert_eq!(
        Rc::strong_count(&label.font),
        3,
        "the list deduplicates by identity, so a busy readout holds one reference rather than one \
         per glyph"
    );
    let handle = font_handle();
    drop(label);
    drop(font);
    assert!(
        fonts().destroyed.is_empty(),
        "the recording is the only thing left holding the font, which is the whole point"
    );
    drop(drawing);
    assert_eq!(
        fonts().destroyed,
        vec![handle],
        "released once, as the one font it was"
    );
}

/// The other side of identity: two distinct fonts are two resources, even when they differ only in
/// face.
#[test]
fn two_fonts_are_two_references() {
    let _guard = serialized();
    reset();

    let first = Rc::new(stub_font());
    let second = Rc::new(stub_font());
    let created = fonts().created.clone();
    let (first_handle, second_handle) = (created[0], created[1]);

    let drawing = RetainedDrawing::try_record(|g| -> Result<(), Error> {
        for font in [Rc::clone(&first), Rc::clone(&second)] {
            let label = TextDrawParams {
                font,
                color: Color::WHITE,
                size: 12.0,
            };
            g.draw_text(&label, Point::from_xy(0.0, 0.0), "A", Justification::Left)?;
        }
        Ok(())
    })
    .expect("a body that draws with both fonts");

    assert_eq!(Rc::strong_count(&first), 2, "this test and the recording");
    assert_eq!(Rc::strong_count(&second), 2);
    assert_ne!(
        first_handle, second_handle,
        "two distinct fonts, so two references"
    );

    drop(first);
    drop(second);
    assert!(
        fonts().destroyed.is_empty(),
        "both are still referenced by the recording, so neither can go"
    );

    drop(drawing);
    assert_eq!(
        fonts().destroyed,
        vec![first_handle, second_handle],
        "both released, and each exactly once"
    );
}

/// And nothing at all outside a recording: the phase that cannot be replayed later keeps no
/// references, allocates nothing, and leaves the plugin's own count alone.
#[test]
fn drawing_outside_a_recording_holds_nothing() {
    let _guard = serialized();
    reset();

    let font = Rc::new(stub_font());
    let label = TextDrawParams {
        font: Rc::clone(&font),
        color: Color::WHITE,
        size: 12.0,
    };
    drop(font);
    let (atlas, _) = baked_atlas();
    assert_eq!(Rc::strong_count(&label.font), 1);
    assert_eq!(Rc::strong_count(&atlas), 1);
    reset();

    let mut surface = root();
    surface.draw_image(&atlas, 0, Color::WHITE, Point::from_xy(4.0, 4.0));
    surface
        .draw_text(
            &label,
            Point::from_xy(8.0, 30.0),
            "IAS",
            Justification::Left,
        )
        .expect("a caption without a NUL in it");

    assert_eq!(
        Rc::strong_count(&label.font),
        1,
        "a draw that renders now has nothing to outlive, so nothing is counted"
    );
    assert_eq!(Rc::strong_count(&atlas), 1);
    assert_eq!(
        calls(),
        vec!["XPLMTextureAtlasDrawAt", "XPLMFontDrawString"],
        "the draws themselves happened - it is only the holding that did not"
    );
}
