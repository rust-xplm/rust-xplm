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

//! Tests for the synthetic-vision family: the SVT stubs, and what a draw handed X-Plane.
//! `panel::svt`'s counterpart in `tests.rs`, in its own file the way `avionics` arranges its
//! sub-actors. These stubs came along with the tests, because nothing outside this family
//! creates an SVT display; what stays shared is the call log, so the tests below assert on
//! `calls()` exactly as the rest of the module's do.

use super::*;

// ---- FFI stubs -------------------------------------------------------

/// What the synthetic-vision family scripted and saw: one creation, its draws and its release.
/// The interesting part of a draw is what arrived with it, because X-Plane has nothing to answer.
struct SvtStubs {
    /// Answer `XPLMCreateSVTDisplay` with a null handle.
    create_null: bool,
    /// Each `XPLMCreateSVT_t` the stub read back, with the handle answered for it.
    created: Vec<SeenSvtCreate>,
    /// The handle of each `XPLMDestroySVTDisplay` call, in call order.
    destroyed: Vec<usize>,
    /// Each `XPLMSVTDisplayDrawIn` call, in order.
    drawn: Vec<SeenSvtDraw>,
}

impl SvtStubs {
    const fn empty() -> Self {
        SvtStubs {
            create_null: false,
            created: Vec::new(),
            destroyed: Vec::new(),
            drawn: Vec::new(),
        }
    }
}

/// One creation, as the stub read it out of the pointer X-Plane was handed.
#[derive(Debug, Clone, PartialEq)]
struct SeenSvtCreate {
    struct_size: c_int,
    pilot_index: c_int,
    pixels_per_degree: f32,
    /// The handle this creation was answered with.
    handle: usize,
}

/// One draw. The override block is the stub's copy of what the pointer referred to, which is the
/// only way to see it after the call.
#[derive(Debug, Clone, PartialEq)]
struct SeenSvtDraw {
    view: usize,
    features: c_int,
    /// `(left, top, right, bottom)` - the order X-Plane's own argument list uses.
    rect: (c_int, c_int, c_int, c_int),
    overrides: Option<SeenSvtCustom>,
}

/// The nine values of `XPLMSVTCustomData_t`, plus the size X-Plane checks before reading them.
#[derive(Debug, Clone, PartialEq)]
struct SeenSvtCustom {
    struct_size: c_int,
    pitch_deg: f32,
    roll_deg: f32,
    heading_mag_deg: f32,
    mag_var_deg: f32,
    indicated_alt_ft: f32,
    baro_setting_inhg: f32,
    hsi_source: c_int,
    hdef_dots: f32,
    vdef_dots: f32,
}

static SVT: Mutex<SvtStubs> = Mutex::new(SvtStubs::empty());
/// Handles handed out for views, so two views are two different displays.
static NEXT_SVT_HANDLE: AtomicUsize = AtomicUsize::new(0xE000);

fn svt() -> MutexGuard<'static, SvtStubs> {
    record(&SVT)
}

/// Scripts `XPLMCreateSVTDisplay` to answer no view at all.
fn script_create_null() {
    svt().create_null = true;
}

/// A view at the scale X-Plane names for its own PFD, following the pilot side.
fn stub_view() -> SvtDisplay {
    SvtDisplay::new(SvtOptions {
        side: SimSide::Pilot,
        pixels_per_degree: 14.0,
    })
    .expect("the stub answers a handle for a usable scale")
}

/// The handle the most recent `XPLMCreateSVTDisplay` says it returned.
fn svt_handle() -> usize {
    svt().created.last().expect("a view was created").handle
}

/// The one `SeenSvtDraw` the stub holds, and nothing else: the tests that draw once all ask for
/// the same thing.
fn only_draw() -> SeenSvtDraw {
    let seen = svt().drawn.clone();
    assert_eq!(seen.len(), 1, "one draw was expected");
    seen.into_iter().next().expect("one draw")
}

#[no_mangle]
pub unsafe extern "C" fn XPLMCreateSVTDisplay(
    params: *mut xplm_sys::XPLMCreateSVT_t,
) -> *mut c_void {
    saw("XPLMCreateSVTDisplay");
    // The parameter comes from this crate's own stack frame, so reading it back is what X-Plane
    // does with it.
    let params = unsafe { &*params };
    let handle = if svt().create_null {
        0
    } else {
        NEXT_SVT_HANDLE.fetch_add(1, Ordering::Relaxed)
    };
    svt().created.push(SeenSvtCreate {
        struct_size: params.structSize,
        pilot_index: params.pilotIndex,
        pixels_per_degree: params.pixelsPerDegree,
        handle,
    });
    handle as *mut c_void
}

#[no_mangle]
pub unsafe extern "C" fn XPLMDestroySVTDisplay(view: *mut c_void) {
    saw("XPLMDestroySVTDisplay");
    svt().destroyed.push(view as usize);
}

#[no_mangle]
pub unsafe extern "C" fn XPLMSVTDisplayDrawIn(
    view: *mut c_void,
    features: c_int,
    left: c_int,
    top: c_int,
    right: c_int,
    bottom: c_int,
    data_overrides: *mut xplm_sys::XPLMSVTCustomData_t,
) {
    saw("XPLMSVTDisplayDrawIn");
    let overrides = if data_overrides.is_null() {
        None
    } else {
        let raw = unsafe { &*data_overrides };
        Some(SeenSvtCustom {
            struct_size: raw.structSize,
            pitch_deg: raw.pitchDeg,
            roll_deg: raw.rollDeg,
            heading_mag_deg: raw.headingMagDeg,
            mag_var_deg: raw.magVarDeg,
            indicated_alt_ft: raw.indicatedAltFt,
            baro_setting_inhg: raw.baroSettingInHg,
            hsi_source: raw.hsiSource,
            hdef_dots: raw.hdefDots,
            vdef_dots: raw.vdefDots,
        })
    };
    svt().drawn.push(SeenSvtDraw {
        view: view as usize,
        features,
        rect: (left, top, right, bottom),
        overrides,
    });
}

/// This family's share of the module-wide `reset`, which cannot name these statics from above.
/// It is not called `reset` so that `reset()` inside the tests below keeps meaning the shared
/// one: a local item shadows a glob import, and a same-named hook here would quietly clear only
/// these stubs while the call log filled up behind it.
pub(super) fn clear() {
    *record(&SVT) = SvtStubs::empty();
}

// ---- Tests -----------------------------------------------------------

/// The layer set is X-Plane's bit field: combining, testing and intersecting behave as the bits
/// do, and `ALL` is the number the SDK publishes for it.
#[test]
fn layers_combine_and_are_tested_by_bit() {
    let _guard = serialized();
    reset();

    let terrain = SvtFeatures::TERRAIN;
    let set = terrain | SvtFeatures::RUNWAYS | SvtFeatures::HORIZON_HEADING;

    assert!(set.contains(terrain));
    assert!(set.contains(SvtFeatures::RUNWAYS));
    assert!(
        !set.contains(SvtFeatures::TRAFFIC),
        "a bit nobody set stayed clear"
    );
    assert_eq!(
        set & SvtFeatures::TRAFFIC,
        SvtFeatures::EMPTY,
        "intersecting with a bit that is not there leaves nothing"
    );
    assert_eq!(
        set & SvtFeatures::RUNWAYS,
        SvtFeatures::RUNWAYS,
        "intersecting with a bit that is there keeps it"
    );
    assert_eq!(
        SvtFeatures::ALL.as_raw(),
        255,
        "every layer is the number X-Plane publishes for every layer"
    );
    assert!(SvtFeatures::ALL.contains(set));
    assert!(
        terrain.contains(SvtFeatures::EMPTY),
        "the empty set asks for nothing, which is inside anything"
    );
    assert_eq!(
        SvtFeatures::default(),
        SvtFeatures::EMPTY,
        "a layer set left to its own default draws nothing"
    );
}

/// The two sides and the CDI source reach X-Plane as the numbers X-Plane's own comments and
/// dataref table give them.
#[test]
fn the_side_and_the_cdi_source_carry_their_documented_numbers() {
    let _guard = serialized();
    reset();

    assert_eq!(SimSide::default(), SimSide::Pilot);
    assert_eq!(HsiSource::default(), HsiSource::Nav1);

    SvtDisplay::new(SvtOptions {
        side: SimSide::Copilot,
        pixels_per_degree: 9.0,
    })
    .expect("the stub answers a handle");
    SvtDisplay::new(SvtOptions {
        side: SimSide::Pilot,
        pixels_per_degree: 9.0,
    })
    .expect("the stub answers a handle");

    let created = svt().created.clone();
    assert_eq!(
        created
            .iter()
            .map(|seen| seen.pilot_index)
            .collect::<Vec<_>>(),
        vec![1, 0],
        "the side is what the `pilotIndex` field is for"
    );
}

/// A creation is one call whose structure X-Plane reads back: its size, the side, the scale.
#[test]
fn a_creation_hands_xplane_the_structure_it_reads() {
    let _guard = serialized();
    reset();

    // The display itself is only here to be created; the assertion is about what the stub read out
    // of the pointer X-Plane was handed. It goes at the end of the test, so `calls` below is the
    // creation and nothing else.
    let view = stub_view();
    let handle = svt_handle();

    let created = svt().created.clone();
    assert_eq!(
        created,
        vec![SeenSvtCreate {
            struct_size: std::mem::size_of::<xplm_sys::XPLMCreateSVT_t>() as c_int,
            pilot_index: 0,
            pixels_per_degree: 14.0,
            handle,
        }],
        "the size has to be the SDK's own, since X-Plane compares it before reading anything else"
    );
    assert_eq!(
        calls(),
        vec!["XPLMCreateSVTDisplay"],
        "one call, and this is it"
    );
    drop(view);
}

/// The scale is the one argument X-Plane requires, so a value it cannot draw at is refused here
/// rather than becoming a display that shows nothing.
#[test]
fn a_scale_xplane_cannot_draw_is_refused_before_the_call() {
    let _guard = serialized();
    reset();

    for scale in [0.0, -1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let error = SvtDisplay::new(SvtOptions {
            side: SimSide::Pilot,
            pixels_per_degree: scale,
        })
        .err()
        .unwrap_or_else(|| panic!("{scale} is not a scale X-Plane can use"));
        assert!(
            matches!(error, Error::BadScale { value, .. } if value == scale || scale.is_nan()),
            "{error}"
        );
    }

    // The boundary is X-Plane's rule and nothing else: a scale this small is still a scale.
    let smallest = SvtDisplay::new(SvtOptions {
        side: SimSide::Pilot,
        pixels_per_degree: f32::MIN_POSITIVE,
    });
    assert!(smallest.is_ok(), "{smallest:?}");

    assert_eq!(
        calls(),
        vec!["XPLMCreateSVTDisplay"],
        "a refused scale never reaches X-Plane, so five refusures are not five calls"
    );
    assert!(svt().destroyed.is_empty());

    let created = svt().created.clone();
    let accepted = created[0].handle;
    drop(smallest);
    assert_eq!(
        svt().destroyed,
        vec![accepted],
        "the one display that was accepted is the one that gets released"
    );
}

/// X-Plane can answer a creation with no display and no reason; that comes back as a failure, and
/// nothing is destroyed that was never handed over.
#[test]
fn a_null_answer_is_reported_as_a_failure() {
    let _guard = serialized();
    reset();
    script_create_null();

    let error = SvtDisplay::new(SvtOptions {
        side: SimSide::Pilot,
        pixels_per_degree: 14.0,
    })
    .expect_err("the stub was scripted to answer nothing");

    assert!(
        matches!(
            error,
            Error::Failed {
                call: "XPLMCreateSVTDisplay"
            }
        ),
        "{error}"
    );
    assert_eq!(calls(), vec!["XPLMCreateSVTDisplay"]);
    assert!(svt().created[0].handle == 0);
}

/// The handle is released exactly once, when the last owner lets go, and not while anyone can
/// still draw with it.
#[test]
fn a_view_is_destroyed_when_it_goes_away() {
    let _guard = serialized();
    reset();

    let view = Rc::new(stub_view());
    let handle = svt_handle();
    let other = Rc::clone(&view);

    assert!(
        svt().destroyed.is_empty(),
        "a second owner does not make the display anyone else's to destroy"
    );
    drop(other);
    assert!(svt().destroyed.is_empty(), "the display still has an owner");
    drop(view);

    assert_eq!(svt().destroyed, vec![handle]);
    assert_eq!(
        calls(),
        vec!["XPLMCreateSVTDisplay", "XPLMDestroySVTDisplay"],
        "one handle is created once and destroyed once"
    );
}

/// Destroying a display is a main-thread call, and the guard fires before the SDK does.
#[cfg(debug_assertions)]
#[test]
fn a_view_released_on_another_thread_panics_before_the_sdk_call() {
    let _guard = serialized();
    reset();

    let view = stub_view();
    let handle = svt_handle();

    // `SvtDisplay` is `!Send` by its own make-up, so reaching another thread needs the kind of
    // `unsafe` a handle stashed in a `static`, or leaked and reclaimed later, would perform.
    struct SendView(*mut SvtDisplay);
    // SAFETY: test-only stand-in for that pattern; the display is dropped exactly once, in the
    // spawned thread.
    unsafe impl Send for SendView {}
    impl SendView {
        // Accessor rather than a field read: a closure that touched `raw.0` would capture the raw
        // pointer alone, and that is not `Send`.
        fn into_raw(self) -> *mut SvtDisplay {
            self.0
        }
    }

    let raw = SendView(Box::into_raw(Box::new(view)));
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
        "dropping a display off the thread that created it must panic in a debug build"
    );
    let destroyed = svt().destroyed.clone();
    assert!(
        !destroyed.contains(&handle),
        "the guard must fire before `XPLMDestroySVTDisplay`, not after it"
    );
}

/// A draw is the whole of the interesting surface: which view, which layers, which rectangle - and
/// the rectangle in the order X-Plane asks for it, which is not the order `Rect` reads it back in.
#[test]
fn a_draw_sends_the_view_the_layers_and_the_rectangle() {
    let _guard = serialized();
    reset();

    let view = stub_view();
    let handle = svt_handle();

    let mut surface = root();
    surface.draw_svt(
        &view,
        SvtFeatures::TERRAIN | SvtFeatures::OBSTACLES,
        Rect::from_left_top_right_bottom(60, 220, 220, 60),
        None,
    );

    let drawn = only_draw();
    assert_eq!(
        drawn.view, handle,
        "the draw names the view it was asked for"
    );
    assert_eq!(
        drawn.features,
        (xplm_sys::xplm_SVT_Terrain | xplm_sys::xplm_SVT_Obstacles) as c_int
    );
    assert_eq!(
        drawn.rect,
        (60, 220, 220, 60),
        "left, top, right, bottom - the order X-Plane's argument list uses"
    );
    assert!(
        drawn.overrides.is_none(),
        "no overrides means X-Plane is handed a null pointer, not a block of zeros"
    );

    let second = stub_view();
    let second_handle = svt_handle();
    surface.draw_svt(&second, SvtFeatures::ALL, zone(), None);

    let drawn = svt().drawn.clone();
    assert_eq!(drawn.len(), 2);
    assert_eq!(
        drawn[1].view, second_handle,
        "each draw carries the view it was made on"
    );
    assert_eq!(
        drawn[1].features,
        SvtFeatures::ALL.as_raw(),
        "asking for every layer is asking for the SDK's own everything"
    );
}

/// The override block is nine values plus the size X-Plane checks, and every one of them has to
/// arrive where the SDK put the field.
#[test]
fn overrides_marshal_into_every_field_xplane_reads() {
    let _guard = serialized();
    reset();

    let view = stub_view();
    let overrides = SvtCustomData {
        pitch_deg: -12.5,
        roll_deg: 7.0,
        heading_mag_deg: 305.0,
        mag_var_deg: -3.25,
        indicated_alt_ft: 4500.0,
        baro_setting_inhg: 29.92,
        hsi_source: HsiSource::Gps2,
        hdef_dots: -2.5,
        vdef_dots: 0.5,
    };

    let mut surface = root();
    surface.draw_svt(
        &view,
        SvtFeatures::TERRAIN,
        Rect::from_left_top_right_bottom(0, 100, 100, 0),
        Some(overrides),
    );

    let seen = only_draw().overrides.expect("the block was asked for");
    assert_eq!(
        seen,
        SeenSvtCustom {
            struct_size: std::mem::size_of::<xplm_sys::XPLMSVTCustomData_t>() as c_int,
            pitch_deg: -12.5,
            roll_deg: 7.0,
            heading_mag_deg: 305.0,
            mag_var_deg: -3.25,
            indicated_alt_ft: 4500.0,
            baro_setting_inhg: 29.92,
            hsi_source: 3,
            hdef_dots: -2.5,
            vdef_dots: 0.5,
        }
    );
}

/// Two draws of the same view keep their own blocks: nothing from the first is still in force, and
/// nothing from the second is left behind for the next plugin.
#[test]
fn each_draw_hands_xplane_only_what_that_draw_asked_for() {
    let _guard = serialized();
    reset();

    let view = stub_view();
    let mut surface = root();

    surface.draw_svt(
        &view,
        SvtFeatures::TERRAIN,
        zone(),
        Some(SvtCustomData {
            pitch_deg: 3.0,
            ..SvtCustomData::default()
        }),
    );
    surface.draw_svt(&view, SvtFeatures::TERRAIN, zone(), None);

    let drawn = svt().drawn.clone();
    assert_eq!(
        drawn[0]
            .overrides
            .as_ref()
            .expect("the first draw supplied a block")
            .pitch_deg,
        3.0
    );
    assert!(
        drawn[1].overrides.is_none(),
        "a draw without overrides does not reuse the block from before it"
    );
}

/// A view can be captured into a retained drawing, which is the phase half of the gate: recording
/// is a target, and the layer drawn while capturing is the layer the stub sees.
#[test]
fn a_view_can_be_captured_into_a_retained_drawing() {
    let _guard = serialized();
    reset();

    let view = stub_view();
    let handle = svt_handle();

    let drawing = RetainedDrawing::<PlaceUnrotated>::record(|g| {
        g.draw_svt(
            &view,
            SvtFeatures::TERRAIN | SvtFeatures::TRAFFIC,
            zone(),
            None,
        )
    })
    .expect("a synthetic-vision draw is capturable");

    let drawn = only_draw();
    assert_eq!(
        drawn.view, handle,
        "the captured draw names the view it was made on"
    );
    assert_eq!(
        drawn.features,
        (xplm_sys::xplm_SVT_Terrain | xplm_sys::xplm_SVT_Traffic) as c_int
    );
    assert_eq!(
        calls(),
        vec![
            "XPLMCreateSVTDisplay",
            "XPLMBeginRetainedDrawing",
            "XPLMSVTDisplayDrawIn",
            "XPLMEndRetainedDrawing",
        ],
        "the draw happened inside the capture window, not after it"
    );

    // Whether X-Plane's captured stream holds a reference of its own to a display is not something
    // the SDK says, so this crate neither keeps one for the caller nor forbids releasing it. The
    // probe in this unit's notes settles what replaying after a release does in the simulator.
    drop(drawing);
    drop(view);
}
