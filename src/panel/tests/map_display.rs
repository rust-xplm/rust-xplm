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

//! Tests for the map-display family: the stubs behind the draw call and the five queries, and
//! what each of them hands X-Plane. `panel::map_display`'s counterpart, in its own file like
//! `tests::svt`. Drawing is only half of this family: four of its calls are queries that run
//! without a surface, so the tests cover both halves. Scripted answers matter as much as the
//! arguments here, because a draw reports nothing and a query reports one code.

use super::*;

// ---- FFI stubs -------------------------------------------------------

/// What the map family scripted and saw. A draw leaves nothing to read back, so what the stubs
/// hold is the arguments for the drawing calls and the scripted answer for the queries.
struct MapStubs {
    /// Answer `XPLMCreateMapDisplay` with a null handle.
    create_null: bool,
    /// Each `XPLMCreateMap_t` the stub read back, with the handle answered for it.
    created: Vec<SeenMapCreate>,
    /// The handle of each `XPLMDestroyMapDisplay` call, in call order.
    destroyed: Vec<usize>,
    /// Each `XPLMMapDisplayDrawIn` call, in order.
    drawn: Vec<SeenMapDraw>,
    /// What `XPLMMapDisplayProject` answers: the code, then the position it writes when the code
    /// is the documented success. A code of its own is here so a value X-Plane does not document
    /// can be handed over.
    project: (c_int, f32, f32),
    /// Each `XPLMMapDisplayProject` call, in order.
    projected: Vec<SeenProject>,
    /// What `XPLMMapDisplayUnproject` answers, in the same shape.
    unproject: (c_int, f64, f64),
    /// Each `XPLMMapDisplayUnproject` call, in order.
    unprojected: Vec<SeenUnproject>,
    /// What `XPLMMapDisplayScaleMeter` returns, and each call, in order.
    scale: f32,
    scaled: Vec<SeenScale>,
    /// What `XPLMMapDisplayGetNorthHeading` returns, and each call, in order.
    heading: f32,
    headed: Vec<SeenHeading>,
    /// What `XPLMMapDisplayGetTerrainAltitudes` answers, in the same shape, and each call.
    altitudes: (c_int, f32, f32),
    altitude_reads: Vec<SeenAltitudes>,
}

impl MapStubs {
    const fn empty() -> Self {
        MapStubs {
            create_null: false,
            created: Vec::new(),
            destroyed: Vec::new(),
            drawn: Vec::new(),
            project: (1, 12.5, 30.0),
            projected: Vec::new(),
            unproject: (1, 46.5, 15.9),
            unprojected: Vec::new(),
            scale: 0.0,
            scaled: Vec::new(),
            heading: 0.0,
            headed: Vec::new(),
            altitudes: (1, 800.0, 4200.0),
            altitude_reads: Vec::new(),
        }
    }
}

/// One creation, as the stub read it out of the pointer X-Plane was handed.
#[derive(Debug, Clone, PartialEq)]
struct SeenMapCreate {
    struct_size: c_int,
    pilot_index: c_int,
    /// The handle this creation was answered with.
    handle: usize,
}

/// The `XPLMMapDrawInfo_t` a stub read back. The draw and all four queries are handed one, so the
/// same shape is recorded for all five.
#[derive(Debug, Clone, Copy, PartialEq)]
struct SeenInfo {
    struct_size: c_int,
    layers: c_int,
    /// `(left, top, right, bottom)` - the order X-Plane's fields use.
    rect: (c_int, c_int, c_int, c_int),
}

/// One draw.
#[derive(Debug, Clone, PartialEq)]
struct SeenMapDraw {
    map: usize,
    info: SeenInfo,
    /// The stub's copy of what the override pointer referred to, which is the only way to see it
    /// after the call.
    overrides: Option<SeenMapCustom>,
}

/// The fifteen values of `XPLMMapCustomData_t`, plus the size X-Plane checks before reading them.
#[derive(Debug, Clone, Copy, PartialEq)]
struct SeenMapCustom {
    struct_size: c_int,
    datum: (f32, f32),
    center: (c_int, c_int),
    rose_radius_px: c_int,
    range_nm: f32,
    orientation: c_int,
    terrain_warn_ft: f32,
    terrain_caution_ft: f32,
    ownship_alt_ft: f32,
    gear_down: c_int,
    true_rotation_deg: f32,
    nearest_rwy_elev_ft: f32,
    egpws_brightness: f32,
    egpws_style: c_int,
}

/// One projection. `answered` is what the stub wrote into the two out-parameters, so a wrapper
/// that read them anyway could be caught by a test rather than by luck.
#[derive(Debug, Clone, Copy, PartialEq)]
struct SeenProject {
    map: usize,
    info: SeenInfo,
    place: (f64, f64),
    overrides: Option<SeenMapCustom>,
    answered: Option<(f32, f32)>,
}

/// One inverse projection.
#[derive(Debug, Clone, Copy, PartialEq)]
struct SeenUnproject {
    map: usize,
    info: SeenInfo,
    at: (f32, f32),
    overrides: Option<SeenMapCustom>,
    answered: Option<(f64, f64)>,
}

/// One scale query, whose answer is a return value rather than an out-parameter.
#[derive(Debug, Clone, Copy, PartialEq)]
struct SeenScale {
    map: usize,
    info: SeenInfo,
    at: (f32, f32),
    overrides: Option<SeenMapCustom>,
    pixels_per_meter: f32,
}

/// One north-heading query.
#[derive(Debug, Clone, Copy, PartialEq)]
struct SeenHeading {
    map: usize,
    info: SeenInfo,
    at: (f32, f32),
    overrides: Option<SeenMapCustom>,
    heading_deg: f32,
}

/// One EGPWS range read. `answered` is what the stub wrote into the two pointers it was given, and
/// both pointers are recorded as present or absent, because X-Plane says either may be null.
#[derive(Debug, Clone, Copy, PartialEq)]
struct SeenAltitudes {
    map: usize,
    answered: Option<(f32, f32)>,
}

static MAP: Mutex<MapStubs> = Mutex::new(MapStubs::empty());
/// Handles handed out for maps, so two displays are two different maps.
static NEXT_MAP_HANDLE: AtomicUsize = AtomicUsize::new(0x10000);

fn map_stubs() -> MutexGuard<'static, MapStubs> {
    record(&MAP)
}

/// Reads the draw info back the way X-Plane does, from the pointer it was handed.
unsafe fn read_info(info: *mut xplm_sys::XPLMMapDrawInfo_t) -> SeenInfo {
    let info = unsafe { &*info };
    SeenInfo {
        struct_size: info.structSize,
        layers: info.layers,
        rect: (info.left, info.top, info.right, info.bottom),
    }
}

/// Reads the override block, or notes that X-Plane was handed a null pointer.
unsafe fn read_overrides(overrides: *mut xplm_sys::XPLMMapCustomData_t) -> Option<SeenMapCustom> {
    if overrides.is_null() {
        return None;
    }
    let raw = unsafe { &*overrides };
    Some(SeenMapCustom {
        struct_size: raw.structSize,
        datum: (raw.datLat, raw.datLon),
        center: (raw.centerX, raw.centerY),
        rose_radius_px: raw.roseRadius,
        range_nm: raw.mapRange,
        orientation: raw.orientation,
        terrain_warn_ft: raw.terrainWarn,
        terrain_caution_ft: raw.terrainCaution,
        ownship_alt_ft: raw.acfAlt,
        gear_down: raw.gearDown,
        true_rotation_deg: raw.trueRotation,
        nearest_rwy_elev_ft: raw.nearestRwyElev,
        egpws_brightness: raw.egpwsBrightness,
        egpws_style: raw.egpwsStyle,
    })
}

/// Scripts `XPLMCreateMapDisplay` to answer no map at all.
fn script_create_null() {
    map_stubs().create_null = true;
}

/// Scripts the answer of `XPLMMapDisplayProject`: a code, and the position to write when the code
/// says success.
fn script_project(code: c_int, x: f32, y: f32) {
    let mut stubs = map_stubs();
    stubs.project = (code, x, y);
}

/// Scripts the answer of `XPLMMapDisplayUnproject`.
fn script_unproject(code: c_int, latitude: f64, longitude: f64) {
    let mut stubs = map_stubs();
    stubs.unproject = (code, latitude, longitude);
}

/// Scripts what `XPLMMapDisplayScaleMeter` returns.
fn script_scale(pixels_per_meter: f32) {
    map_stubs().scale = pixels_per_meter;
}

/// Scripts what `XPLMMapDisplayGetNorthHeading` returns.
fn script_heading(heading_deg: f32) {
    map_stubs().heading = heading_deg;
}

/// Scripts the answer of `XPLMMapDisplayGetTerrainAltitudes`.
fn script_altitudes(code: c_int, min: f32, max: f32) {
    let mut stubs = map_stubs();
    stubs.altitudes = (code, min, max);
}

/// A map following the pilot side.
fn stub_map() -> MapDisplay {
    MapDisplay::new(MapOptions {
        side: SimSide::Pilot,
    })
    .expect("the stub answers a handle")
}

/// The handle the most recent `XPLMCreateMapDisplay` says it returned.
fn map_handle() -> usize {
    map_stubs()
        .created
        .last()
        .expect("a map was created")
        .handle
}

/// A complete override block, every field a value of its own. There is no `MapCustomData::default`
/// to start from: placing and scaling a map is the plugin's decision, so a block has to be written.
/// A test that cares about one field changes it from here.
fn block() -> MapCustomData {
    MapCustomData {
        datum: GeoPos2::new(12.25, -3.5),
        center: Point::from_xy(100, 90),
        rose: MapRose::new(80, 40.0).expect("80 pixels of rose for 40 nautical miles"),
        orientation: MapOrientation::NorthUp,
        terrain_warn_ft: 500.0,
        terrain_caution_ft: 1000.0,
        ownship_alt_ft: 4500.0,
        gear_down: true,
        nearest_rwy_elev_ft: 333.5,
        egpws_brightness: 0.75,
        egpws_style: EgpwsStyle::Smooth,
    }
}

/// The layers and rectangle every test draws with. The rectangle is not symmetric about its own
/// center, so a swapped pair of coordinates shows up as a different rectangle.
fn view() -> MapDrawInfo {
    MapDrawInfo {
        layers: MapLayers::TOPO | MapLayers::WATER,
        overlay: Some(MapOverlay::Nexrad),
        rect: Rect::from_left_top_right_bottom(60, 200, 200, 20),
    }
}

/// The `SeenMapDraw` a test that draws once expects.
fn only_draw() -> SeenMapDraw {
    let seen = map_stubs().drawn.clone();
    assert_eq!(seen.len(), 1, "one draw was expected");
    seen.into_iter().next().expect("one draw")
}

/// The one `SeenProject` a test that projects once expects.
fn only_project() -> SeenProject {
    let seen = map_stubs().projected.clone();
    assert_eq!(seen.len(), 1, "one projection was expected");
    seen.into_iter().next().expect("one projection")
}

#[no_mangle]
pub unsafe extern "C" fn XPLMCreateMapDisplay(
    params: *mut xplm_sys::XPLMCreateMap_t,
) -> *mut c_void {
    saw("XPLMCreateMapDisplay");
    // The parameter comes from this crate's own stack frame, so reading it back is what X-Plane
    // does with it.
    let params = unsafe { &*params };
    let handle = if map_stubs().create_null {
        0
    } else {
        NEXT_MAP_HANDLE.fetch_add(1, Ordering::Relaxed)
    };
    map_stubs().created.push(SeenMapCreate {
        struct_size: params.structSize,
        pilot_index: params.pilotIndex,
        handle,
    });
    handle as *mut c_void
}

#[no_mangle]
pub unsafe extern "C" fn XPLMDestroyMapDisplay(map: *mut c_void) {
    saw("XPLMDestroyMapDisplay");
    map_stubs().destroyed.push(map as usize);
}

#[no_mangle]
pub unsafe extern "C" fn XPLMMapDisplayDrawIn(
    map: *mut c_void,
    info: *mut xplm_sys::XPLMMapDrawInfo_t,
    data_overrides: *mut xplm_sys::XPLMMapCustomData_t,
) {
    saw("XPLMMapDisplayDrawIn");
    let info = unsafe { read_info(info) };
    let overrides = unsafe { read_overrides(data_overrides) };
    map_stubs().drawn.push(SeenMapDraw {
        map: map as usize,
        info,
        overrides,
    });
}

#[no_mangle]
pub unsafe extern "C" fn XPLMMapDisplayProject(
    map: *mut c_void,
    info: *mut xplm_sys::XPLMMapDrawInfo_t,
    data_overrides: *mut xplm_sys::XPLMMapCustomData_t,
    latitude: f64,
    longitude: f64,
    out_x: *mut f32,
    out_y: *mut f32,
) -> c_int {
    saw("XPLMMapDisplayProject");
    let info = unsafe { read_info(info) };
    let overrides = unsafe { read_overrides(data_overrides) };
    let (code, x, y) = map_stubs().project;
    // Only the documented success writes the outputs. A third code writes them too, so a wrapper
    // that trusted truthiness would report a position this test can see.
    if code != 0 {
        unsafe {
            *out_x = x;
            *out_y = y;
        }
    }
    map_stubs().projected.push(SeenProject {
        map: map as usize,
        info,
        place: (latitude, longitude),
        overrides,
        answered: (code != 0).then_some((x, y)),
    });
    code
}

#[no_mangle]
pub unsafe extern "C" fn XPLMMapDisplayUnproject(
    map: *mut c_void,
    info: *mut xplm_sys::XPLMMapDrawInfo_t,
    data_overrides: *mut xplm_sys::XPLMMapCustomData_t,
    x: f32,
    y: f32,
    out_latitude: *mut f64,
    out_longitude: *mut f64,
) -> c_int {
    saw("XPLMMapDisplayUnproject");
    let info = unsafe { read_info(info) };
    let overrides = unsafe { read_overrides(data_overrides) };
    let (code, latitude, longitude) = map_stubs().unproject;
    if code == 1 {
        unsafe {
            *out_latitude = latitude;
            *out_longitude = longitude;
        }
    }
    map_stubs().unprojected.push(SeenUnproject {
        map: map as usize,
        info,
        at: (x, y),
        overrides,
        answered: (code == 1).then_some((latitude, longitude)),
    });
    code
}

#[no_mangle]
pub unsafe extern "C" fn XPLMMapDisplayScaleMeter(
    map: *mut c_void,
    info: *mut xplm_sys::XPLMMapDrawInfo_t,
    data_overrides: *mut xplm_sys::XPLMMapCustomData_t,
    x: f32,
    y: f32,
) -> f32 {
    saw("XPLMMapDisplayScaleMeter");
    let info = unsafe { read_info(info) };
    let overrides = unsafe { read_overrides(data_overrides) };
    let pixels = map_stubs().scale;
    map_stubs().scaled.push(SeenScale {
        map: map as usize,
        info,
        at: (x, y),
        overrides,
        pixels_per_meter: pixels,
    });
    pixels
}

#[no_mangle]
pub unsafe extern "C" fn XPLMMapDisplayGetNorthHeading(
    map: *mut c_void,
    info: *mut xplm_sys::XPLMMapDrawInfo_t,
    data_overrides: *mut xplm_sys::XPLMMapCustomData_t,
    x: f32,
    y: f32,
) -> f32 {
    saw("XPLMMapDisplayGetNorthHeading");
    let info = unsafe { read_info(info) };
    let overrides = unsafe { read_overrides(data_overrides) };
    let heading = map_stubs().heading;
    map_stubs().headed.push(SeenHeading {
        map: map as usize,
        info,
        at: (x, y),
        overrides,
        heading_deg: heading,
    });
    heading
}

#[no_mangle]
pub unsafe extern "C" fn XPLMMapDisplayGetTerrainAltitudes(
    map: *mut c_void,
    min: *mut f32,
    max: *mut f32,
) -> c_int {
    saw("XPLMMapDisplayGetTerrainAltitudes");
    // Both pointers are non-null from this crate; a null one would be a bug here rather than a
    // case X-Plane's own documentation asks the stub to imitate.
    assert!(
        !min.is_null() && !max.is_null(),
        "both pointers were passed"
    );
    let (code, low, high) = map_stubs().altitudes;
    if code != 0 {
        unsafe {
            *min = low;
            *max = high;
        }
    }
    map_stubs().altitude_reads.push(SeenAltitudes {
        map: map as usize,
        answered: (code != 0).then_some((low, high)),
    });
    code
}

/// This family's share of the module-wide `reset`, spelled out for the same reason `svt`'s is: a
/// local `reset` would shadow the shared one for every test below.
pub(super) fn clear() {
    *record(&MAP) = MapStubs::empty();
}

// ---- Tests -----------------------------------------------------------

/// The combinable layers behave as X-Plane's bit field, and the picture slot is not part of them.
#[test]
fn layers_combine_and_are_tested_by_bit() {
    let _guard = serialized();
    reset();

    let topo = MapLayers::TOPO;
    let set = topo | MapLayers::TERRAIN | MapLayers::WATER;

    assert!(set.contains(topo));
    assert!(set.contains(MapLayers::WATER));
    assert!(
        !set.contains(MapLayers::SAFE_TAXI),
        "a bit nobody set stayed clear"
    );
    assert_eq!(
        set & MapLayers::SAFE_TAXI,
        MapLayers::EMPTY,
        "intersecting with a bit that is not there leaves nothing"
    );
    assert_eq!(set & MapLayers::TERRAIN, MapLayers::TERRAIN);
    assert_eq!(MapLayers::default(), MapLayers::EMPTY);
    assert_eq!(
        set.as_raw(),
        (xplm_sys::xplm_Map_Topo | xplm_sys::xplm_Map_Terrain | xplm_sys::xplm_Map_Water) as c_int
    );
}

/// The four layers that share the picture slot are the four bits X-Plane gives them. One of them,
/// plus a set of combinable layers, arrives as the single `layers` field X-Plane reads.
#[test]
fn one_overlay_and_the_layers_collapse_into_the_bit_field_xplane_reads() {
    let _guard = serialized();
    reset();

    let map = stub_map();
    let mut surface = root();
    for (overlay, bit) in [
        (MapOverlay::Nexrad, xplm_sys::xplm_Map_Nexrad),
        (MapOverlay::Clouds, xplm_sys::xplm_Map_clouds),
        (MapOverlay::ColorIr, xplm_sys::xplm_Map_color_IR),
        (MapOverlay::Egpws, xplm_sys::xplm_Map_EGPWS),
    ] {
        surface.draw_map(
            &map,
            MapDrawInfo {
                layers: MapLayers::TOPO,
                overlay: Some(overlay),
                rect: view().rect,
            },
            None,
        );
        let seen = map_stubs().drawn.last().expect("a draw").info;
        assert_eq!(
            seen.layers,
            (xplm_sys::xplm_Map_Topo | bit) as c_int,
            "{overlay:?} over topography"
        );
    }

    surface.draw_map(
        &map,
        MapDrawInfo {
            layers: MapLayers::EMPTY,
            overlay: None,
            rect: view().rect,
        },
        None,
    );
    let seen = map_stubs().drawn.last().expect("a draw").info;
    assert_eq!(
        seen.layers, 0,
        "neither a weather layer nor EGPWS is a bit, not the zeroth one"
    );
}

/// `Rect` reads its corners back as left, top, bottom, right; X-Plane's fields are left, top,
/// right, bottom. The rectangle these tests use is not symmetric, so a swap is a different
/// rectangle rather than the same one.
#[test]
fn the_rectangle_reaches_xplane_in_its_own_order() {
    let _guard = serialized();
    reset();

    let map = stub_map();
    let mut surface = root();
    surface.draw_map(&map, view(), None);

    let drawn = only_draw();
    assert_eq!(
        drawn.info.rect,
        (60, 200, 200, 20),
        "left, top, right, bottom - the order the SDK's fields are declared in"
    );
    assert_eq!(
        drawn.info.struct_size,
        std::mem::size_of::<xplm_sys::XPLMMapDrawInfo_t>() as c_int,
        "the size has to be the SDK's own, since X-Plane compares it before reading anything else"
    );
    assert!(
        drawn.overrides.is_none(),
        "no overrides means a null pointer"
    );
}

/// A creation is one call whose structure X-Plane reads back: its size, and which side of the
/// cockpit the map follows.
#[test]
fn a_creation_hands_xplane_the_structure_it_reads() {
    let _guard = serialized();
    reset();

    let map = stub_map();
    let handle = map_handle();
    let copilot = MapDisplay::new(MapOptions {
        side: SimSide::Copilot,
    })
    .expect("the stub answers a handle");

    let created = map_stubs().created.clone();
    assert_eq!(
        created,
        vec![
            SeenMapCreate {
                struct_size: std::mem::size_of::<xplm_sys::XPLMCreateMap_t>() as c_int,
                pilot_index: 0,
                handle,
            },
            SeenMapCreate {
                struct_size: std::mem::size_of::<xplm_sys::XPLMCreateMap_t>() as c_int,
                pilot_index: 1,
                handle: map_handle(),
            },
        ],
        "the side is what the `pilotIndex` field is for"
    );
    assert_eq!(
        calls(),
        vec!["XPLMCreateMapDisplay"; 2],
        "one call per display, and neither has been released yet"
    );
    drop(copilot);
    drop(map);
}

/// X-Plane can answer a creation with no map and no reason; that comes back as a failure, and
/// nothing is destroyed that was never handed over.
#[test]
fn a_null_answer_is_reported_as_a_failure() {
    let _guard = serialized();
    reset();
    script_create_null();

    let error = MapDisplay::new(MapOptions {
        side: SimSide::Pilot,
    })
    .expect_err("the stub was scripted to answer nothing");

    assert!(
        matches!(
            error,
            Error::Failed {
                call: "XPLMCreateMapDisplay"
            }
        ),
        "{error}"
    );
    assert_eq!(calls(), vec!["XPLMCreateMapDisplay"]);
    assert!(map_stubs().created[0].handle == 0);
}

/// The handle is released exactly once, when the last owner lets go, and not while anyone can
/// still draw with it.
#[test]
fn a_display_is_destroyed_when_it_goes_away() {
    let _guard = serialized();
    reset();

    let map = Rc::new(stub_map());
    let handle = map_handle();
    let other = Rc::clone(&map);

    assert!(
        map_stubs().destroyed.is_empty(),
        "a second owner does not make the map anyone else's to destroy"
    );
    drop(other);
    assert!(map_stubs().destroyed.is_empty());
    drop(map);

    assert_eq!(map_stubs().destroyed, vec![handle]);
    assert_eq!(
        calls(),
        vec!["XPLMCreateMapDisplay", "XPLMDestroyMapDisplay"],
        "one handle is created once and destroyed once"
    );
}

/// Destroying a display is a main-thread call, and the guard fires before the SDK does.
#[cfg(debug_assertions)]
#[test]
fn a_display_released_on_another_thread_panics_before_the_sdk_call() {
    let _guard = serialized();
    reset();

    let map = stub_map();
    let handle = map_handle();

    // `MapDisplay` is `!Send` by its own make-up, so reaching another thread needs the kind of
    // `unsafe` a handle stashed in a `static`, or leaked and reclaimed later, would perform.
    struct SendMap(*mut MapDisplay);
    // SAFETY: test-only stand-in for that pattern; the display is dropped exactly once, in the
    // spawned thread.
    unsafe impl Send for SendMap {}
    impl SendMap {
        // Accessor rather than a field read: a closure that touched `raw.0` would capture the raw
        // pointer alone, and that is not `Send`.
        fn into_raw(self) -> *mut MapDisplay {
            self.0
        }
    }

    let raw = SendMap(Box::into_raw(Box::new(map)));
    let panicked = std::thread::spawn(move || {
        catch_unwind(AssertUnwindSafe(|| {
            drop(unsafe { Box::from_raw(raw.into_raw()) });
        }))
        .is_err()
    })
    .join()
    .expect("the guard must panic, not abort the process");

    assert!(panicked);
    let destroyed = map_stubs().destroyed.clone();
    assert!(
        !destroyed.contains(&handle),
        "the guard must fire before `XPLMDestroyMapDisplay`, not after it"
    );
}

/// A draw without overrides hands X-Plane a null pointer, which is what makes the map follow the
/// simulator's own navigation display.
#[test]
fn a_draw_without_overrides_hands_xplane_a_null_pointer() {
    let _guard = serialized();
    reset();

    let map = stub_map();
    let mut surface = root();
    surface.draw_map(&map, view(), None);

    let drawn = only_draw();
    assert_eq!(
        drawn.map,
        map_handle(),
        "the draw names the map it was asked for"
    );
    assert!(drawn.overrides.is_none());
    assert_eq!(
        calls(),
        vec!["XPLMCreateMapDisplay", "XPLMMapDisplayDrawIn"]
    );
}

/// The override block is fifteen values plus the size X-Plane checks, and each one has to arrive
/// where the SDK put the field.
#[test]
fn overrides_marshal_into_every_field_xplane_reads() {
    let _guard = serialized();
    reset();

    let map = stub_map();
    let overrides = MapCustomData {
        datum: GeoPos2::new(46.5, 15.9),
        center: Point::from_xy(100, 90),
        rose: MapRose::new(80, 40.0).expect("80 pixels of rose for 40 nautical miles"),
        orientation: MapOrientation::Custom(90.0),
        terrain_warn_ft: 500.0,
        terrain_caution_ft: 1000.0,
        ownship_alt_ft: 4500.0,
        gear_down: true,
        nearest_rwy_elev_ft: 333.5,
        egpws_brightness: 0.75,
        egpws_style: EgpwsStyle::Smooth,
    };

    let mut surface = root();
    surface.draw_map(&map, view(), Some(overrides));

    let seen = only_draw().overrides.expect("the block was asked for");
    assert_eq!(
        seen,
        SeenMapCustom {
            struct_size: std::mem::size_of::<xplm_sys::XPLMMapCustomData_t>() as c_int,
            datum: (46.5, 15.9),
            center: (100, 90),
            rose_radius_px: 80,
            range_nm: 40.0,
            orientation: 3,
            terrain_warn_ft: 500.0,
            terrain_caution_ft: 1000.0,
            ownship_alt_ft: 4500.0,
            gear_down: 1,
            true_rotation_deg: 90.0,
            nearest_rwy_elev_ft: 333.5,
            egpws_brightness: 0.75,
            egpws_style: 1,
        },
        "gear down is X-Plane's 1, and so are the orientation and the EGPWS style"
    );
}

/// The scale pair is checked where it is built. A draw has nothing to report with, and a zero on
/// either side leaves the world-to-panel conversion nothing to divide by.
#[test]
fn a_rose_that_cannot_scale_a_map_is_refused_where_it_is_built() {
    let _guard = serialized();
    reset();

    let usable = MapRose::new(80, 40.0).expect("80 pixels of rose for 40 nautical miles");
    assert_eq!((usable.radius_px(), usable.range_nm()), (80, 40.0));

    for (radius, range) in [
        (80, 0.0),
        (80, -40.0),
        (80, f32::NAN),
        (80, f32::INFINITY),
        (0, 40.0),
        (-80, 40.0),
    ] {
        let error = MapRose::new(radius, range)
            .err()
            .unwrap_or_else(|| panic!("{radius} px for {range} nm is not a scale X-Plane can use"));
        assert!(
            matches!(error, Error::BadRose { radius_px, range_nm }
            if radius_px == radius && (range_nm == range || range.is_nan())),
            "{error}"
        );
    }

    assert!(
        calls().is_empty(),
        "refusing a rose happens before X-Plane is reached"
    );
}

/// The pair X-Plane keeps in two structure fields cannot be made to disagree. The heading travels
/// with the orientation that uses it, and the other three answer zero for it.
#[test]
fn the_rotation_field_follows_the_orientation_that_uses_it() {
    let _guard = serialized();
    reset();

    let map = stub_map();
    let mut surface = root();
    for orientation in [
        MapOrientation::NorthUp,
        MapOrientation::TrackUp,
        MapOrientation::HeadingUp,
    ] {
        surface.draw_map(
            &map,
            view(),
            Some(MapCustomData {
                orientation,
                ..block()
            }),
        );
    }
    surface.draw_map(
        &map,
        view(),
        Some(MapCustomData {
            orientation: MapOrientation::Custom(270.0),
            ..block()
        }),
    );

    let drawn = map_stubs().drawn.clone();
    let pairs = drawn
        .iter()
        .map(|seen| {
            let block = seen.overrides.expect("every draw was given a block");
            (block.orientation, block.true_rotation_deg)
        })
        .collect::<Vec<_>>();
    assert_eq!(pairs, vec![(0, 0.0), (1, 0.0), (2, 0.0), (3, 270.0)]);
    assert_eq!(
        drawn.len(),
        4,
        "there is no stale heading in a block to leave behind from the draw before it"
    );
}

/// Each draw hands X-Plane only its own block: a draw that follows without overrides does not
/// reuse the one before it.
#[test]
fn each_draw_hands_xplane_only_what_that_draw_asked_for() {
    let _guard = serialized();
    reset();

    let map = stub_map();
    let mut surface = root();

    surface.draw_map(
        &map,
        view(),
        Some(MapCustomData {
            rose: MapRose::new(80, 80.0).expect("80 pixels of rose for 80 nautical miles"),
            ..block()
        }),
    );
    surface.draw_map(&map, view(), None);

    let drawn = map_stubs().drawn.clone();
    assert_eq!(drawn.len(), 2);
    assert_eq!(
        drawn[0]
            .overrides
            .as_ref()
            .expect("the first draw supplied a block")
            .range_nm,
        80.0
    );
    assert!(drawn[1].overrides.is_none());
}

/// A query needs no surface: X-Plane says a projection is "equally valid from a click handler or a
/// flight loop", so the wrapper takes no context either.
#[test]
fn a_projection_needs_no_surface_to_answer() {
    let _guard = serialized();
    reset();

    let map = stub_map();
    let place = GeoPos2::new(46.503, 15.9232);

    let at = map.project(view(), None, place);

    assert_eq!(at.map(|at| (at.x(), at.y())), Some((12.5, 30.0)));
    let seen = only_project();
    assert_eq!(seen.map, map_handle());
    assert_eq!(seen.place, (46.503, 15.9232));
    assert_eq!(
        seen.info.layers,
        (xplm_sys::xplm_Map_Nexrad | xplm_sys::xplm_Map_Water | xplm_sys::xplm_Map_Topo) as c_int
    );
    assert_eq!(seen.info.rect, (60, 200, 200, 20));
}

/// `None` covers both of X-Plane's reasons: tiles not loaded, or no position for this place. The
/// wrapper does not read the out-parameters when the answer is not the documented success.
#[test]
fn a_projection_xplane_cannot_answer_is_none() {
    let _guard = serialized();
    reset();
    script_project(0, 0.0, 0.0);

    let map = stub_map();
    let at = map.project(view(), None, GeoPos2::new(-0.0001, 180.0));

    assert!(
        at.is_none(),
        "a position was reported where X-Plane had none"
    );
    assert_eq!(only_project().answered, None);
}

/// X-Plane documents 1 and 0. A third value is treated as no answer, because that is the reading
/// the documented values support and the outputs of an undocumented one are not specified.
#[test]
fn an_answer_xplane_does_not_document_is_no_answer() {
    let _guard = serialized();
    reset();
    script_project(2, 12.5, 30.0);
    script_altitudes(2, 800.0, 4200.0);

    let map = stub_map();
    let place = GeoPos2::new(1.0, 2.0);
    assert!(map.project(view(), None, place).is_none());

    // Reading the range asks nothing of the surface, so it takes it immutably.
    let surface = root();
    assert_eq!(surface.map_terrain_altitudes(&map), None);
    assert_eq!(map_stubs().projected.len(), 1);
    assert_eq!(map_stubs().altitude_reads.len(), 1);
}

/// The inverse query keeps `f64` precision end to end, which is the difference between a waypoint
/// and a waypoint plus two metres.
#[test]
fn an_inverse_projection_keeps_the_precision_it_was_given() {
    let _guard = serialized();
    reset();
    script_unproject(1, 46.5030002, 15.9232001);

    let map = stub_map();
    let place = map
        .unproject(view(), None, Point::from_xy(100.0, 90.0))
        .expect("the stub answered success");

    assert_eq!(place.latitude, 46.5030002);
    assert_eq!(place.longitude, 15.9232001);
    assert_ne!(
        place.latitude,
        f64::from(place.latitude as f32),
        "the value the stub answered is not one an `f32` could carry"
    );
    let seen = map_stubs().unprojected.clone();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].at, (100.0, 90.0));
    assert_eq!(
        seen[0].info.rect,
        (60, 200, 200, 20),
        "a query carries the same rectangle a draw would"
    );
}

/// A query follows the same all-or-nothing rule as a draw. The block it is given reaches X-Plane,
/// and a query given none does not inherit the one before it.
#[test]
fn a_query_carries_the_block_it_was_given() {
    let _guard = serialized();
    reset();

    let map = stub_map();
    let here = Point::from_xy(100.0, 90.0);
    let place = GeoPos2::new(46.503, 15.9232);
    let overrides = block();

    map.project(view(), Some(overrides), place);
    map.unproject(view(), Some(overrides), here);
    map.scale_meter(view(), Some(overrides), here);
    map.north_heading(view(), Some(overrides), here);
    map.project(view(), None, place);

    let projected = map_stubs().projected.clone();
    assert_eq!(projected.len(), 2);
    let with = projected[0]
        .overrides
        .expect("the block was handed to the projection");
    assert_eq!(with.range_nm, 40.0);
    assert!(
        projected[1].overrides.is_none(),
        "the next projection without one is handed a null pointer"
    );
    let unprojected = map_stubs().unprojected.clone();
    assert!(unprojected[0].overrides.is_some());
    let scaled = map_stubs().scaled.clone();
    assert!(scaled[0].overrides.is_some());
    let headed = map_stubs().headed.clone();
    assert!(headed[0].overrides.is_some());
}

/// X-Plane's 0 for a scale can only mean the tiles have not loaded, so it becomes `None`.
#[test]
fn a_scale_of_zero_becomes_none() {
    let _guard = serialized();
    reset();

    let map = stub_map();
    assert_eq!(
        map.scale_meter(view(), None, Point::from_xy(10.0, 10.0)),
        None
    );

    script_scale(1.2e-4);
    assert_eq!(
        map.scale_meter(view(), None, Point::from_xy(10.0, 10.0)),
        Some(1.2e-4),
        "a real scale this small is a real answer"
    );
    assert_eq!(map_stubs().scaled.len(), 2);
}

/// X-Plane's 0 for a heading is also the honest answer: north is straight up at the center of a
/// north-up map. So it is kept rather than turned into `None`.
#[test]
fn a_north_heading_of_zero_is_kept() {
    let _guard = serialized();
    reset();

    let map = stub_map();
    assert_eq!(
        map.north_heading(view(), None, Point::from_xy(100.0, 100.0)),
        0.0
    );

    script_heading(37.5);
    assert_eq!(
        map.north_heading(view(), None, Point::from_xy(100.0, 100.0)),
        37.5
    );
    let headed = map_stubs().headed.clone();
    assert_eq!(headed.len(), 2);
    assert_eq!(headed[1].heading_deg, 37.5);
}

/// The EGPWS range is a reading of what was drawn, so it is a method on the surface, and it
/// answers both ends of the range X-Plane reports.
#[test]
fn terrain_altitudes_read_back_both_ends() {
    let _guard = serialized();
    reset();

    let map = stub_map();
    // The read asks nothing of the surface, so it holds one immutably.
    let surface = root();
    assert_eq!(surface.map_terrain_altitudes(&map), Some((800.0, 4200.0)));

    script_altitudes(0, 800.0, 4200.0);
    assert_eq!(
        surface.map_terrain_altitudes(&map),
        None,
        "a map drawn without the EGPWS overlay has no range to report"
    );
    assert_eq!(
        calls(),
        vec![
            "XPLMCreateMapDisplay",
            "XPLMMapDisplayGetTerrainAltitudes",
            "XPLMMapDisplayGetTerrainAltitudes",
        ]
    );
}

/// Reading the range asks nothing of a rectangle, so a rotated surface can still ask - the gate on
/// it is the callback, not the rotation.
#[test]
fn a_rotated_surface_can_still_read_the_terrain_range() {
    let _guard = serialized();
    reset();

    let map = stub_map();
    let mut surface = root();
    let read = surface
        .transform()
        .rotate(Point::from_xy(100.0, 100.0), 30.0)
        .expect("a finite angle")
        .perform(|inner| inner.map_terrain_altitudes(&map));

    assert_eq!(read, Some((800.0, 4200.0)));
    assert_eq!(
        calls(),
        vec![
            "XPLMCreateMapDisplay",
            "XPLMTransformPush",
            "XPLMTransformRotate",
            "XPLMMapDisplayGetTerrainAltitudes",
            "XPLMTransformPop",
        ]
    );
}

/// A map draw can be captured, which is the phase half of the gate: recording is a clip target,
/// and the layers captured are the layers the stub sees.
#[test]
fn a_map_can_be_captured_into_a_retained_drawing() {
    let _guard = serialized();
    reset();

    let map = stub_map();
    let drawing = RetainedDrawing::<PlaceUnrotated>::record(|g| {
        g.draw_map(&map, view(), None);
    })
    .expect("a map draw is capturable");

    let drawn = only_draw();
    assert_eq!(drawn.map, map_handle());
    assert_eq!(
        drawn.info.layers,
        (xplm_sys::xplm_Map_Nexrad | xplm_sys::xplm_Map_Water | xplm_sys::xplm_Map_Topo) as c_int
    );
    assert_eq!(
        calls(),
        vec![
            "XPLMCreateMapDisplay",
            "XPLMBeginRetainedDrawing",
            "XPLMMapDisplayDrawIn",
            "XPLMEndRetainedDrawing",
        ],
        "the draw happened inside the capture window, not after it"
    );

    drop(drawing);
    drop(map);
}
