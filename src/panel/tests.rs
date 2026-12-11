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
use crate::geometry::{Point, Rect};
use std::os::raw::c_int;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Mutex, MutexGuard};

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
    // The header's own packing and clamping: "ABGR byte order (alpha in the high byte, red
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

// ---- Fixtures ---------------------------------------------------------

/// A root surface: what one callback's worth of painting starts from.
fn root() -> GraphicsContext<'static, Unrotated, Drawing> {
    GraphicsContext::root()
}

const QUAD: [Vertex; 4] = [
    Vertex { x: 0.0, y: 0.0 },
    Vertex { x: 10.0, y: 0.0 },
    Vertex { x: 10.0, y: 10.0 },
    Vertex { x: 0.0, y: 10.0 },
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
        "the constants are the packing the header describes"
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

#[test]
fn rgba_bytes_are_the_packed_word_in_memory_order() {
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
    assert_eq!(
        std::mem::size_of::<Vertex>(),
        std::mem::size_of::<xplm_sys::XPLMVertex_t>()
    );
    assert_eq!(
        std::mem::size_of::<VertexColor>(),
        std::mem::size_of::<xplm_sys::XPLMVertexColor_t>()
    );
    // Every marker instantiation is the same size, so later code can restate a phase.
    assert_eq!(
        std::mem::size_of::<GraphicsContext<'_, Unrotated, Drawing>>(),
        std::mem::size_of::<GraphicsContext<'_, Rotated, Drawing>>()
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
        "the answer comes from the header's documented starting value, so earning it must \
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

    // A negative factor is not an error - the header says it mirrors the drawing - and a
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
/// An inverted rectangle is passed through: the header says nothing about one.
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
        "an inverted rectangle is passed through unchanged, as the header leaves it"
    );
}
