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

//! Tests for the ImGui batch family: the stubs behind `XPLMCreateTexture`, `XPLMDestroyTexture`
//! and `XPLMDrawCalls`, and what the wrappers hand them. `panel::imgui`'s counterpart, in a file
//! of its own like `tests::map_display`.
//!
//! Two kinds of thing are checked here, because the family has two jobs. The mesh and its batches
//! have to reach X-Plane as one C array built from the Rust slices, which is what the recorded
//! structs show. And the preflight has to refuse a batch that would read outside the mesh, which
//! is what an empty record shows: a refused call leaves no `XPLMDrawCalls` behind at all.

use super::*;
use std::os::raw::c_uchar;

// ---- FFI stubs -------------------------------------------------------

/// What the batch family saw. `XPLMDrawCalls` returns nothing, so a draw is recorded whole: the
/// mesh as the stub read it, plus every batch in the array.
struct ImguiStubs {
    /// Answer `XPLMCreateTexture` with a null handle.
    create_null: bool,
    /// Each texture created, with the handle answered for it.
    created: Vec<SeenTextureCreate>,
    /// The handle of each `XPLMDestroyTexture` call, in call order.
    destroyed: Vec<usize>,
    /// Each `XPLMDrawCalls` call, in order.
    drawn: Vec<SeenBatch>,
}

impl ImguiStubs {
    const fn empty() -> Self {
        ImguiStubs {
            create_null: false,
            created: Vec::new(),
            destroyed: Vec::new(),
            drawn: Vec::new(),
        }
    }
}

/// One `XPLMCreateTexture` call. `first` and `last` are the two ends of the byte window X-Plane
/// would read, so a stub reading them proves the pointer arrived as its own buffer.
#[derive(Debug, Clone, Copy, PartialEq)]
struct SeenTextureCreate {
    width: c_int,
    height: c_int,
    first: u8,
    last: u8,
    /// The handle this creation was answered with.
    handle: usize,
}

/// One `XPLMDrawCalls` call. The mesh is recorded by its two counts and the first bytes the
/// wrapper's slices hold, which is enough to show the C struct points where it should.
#[derive(Debug, Clone, PartialEq)]
struct SeenBatch {
    vertex_count: c_int,
    index_count: c_int,
    /// The first vertex, five floats: `pos.x`, `pos.y`, `uv.x`, `uv.y`, packed color.
    first_vertex: [f32; 5],
    /// The first index of the mesh.
    first_index: u16,
    /// The `inCount` X-Plane was handed.
    count: c_int,
    /// The array itself, in order.
    calls: Vec<SeenCall>,
}

/// One `XPLMDrawCall_t` as the stub read it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct SeenCall {
    tex: usize,
    scissor: [f32; 4],
    idx_offset: c_int,
    element_count: c_int,
    vtx_offset: c_int,
}

static IMGUI: Mutex<ImguiStubs> = Mutex::new(ImguiStubs::empty());
/// Handles handed out for textures, so two textures are two different handles.
static NEXT_TEXTURE_HANDLE: AtomicUsize = AtomicUsize::new(0x12000);

fn textures() -> MutexGuard<'static, ImguiStubs> {
    record(&IMGUI)
}

/// Forgets everything the batch-family stubs recorded. Called by `reset()`.
pub(super) fn clear() {
    *record(&IMGUI) = ImguiStubs::empty();
}

/// Scripts `XPLMCreateTexture` to answer no texture at all.
fn script_create_null() {
    textures().create_null = true;
}

/// Pixels for a `width * height` RGBA8 texture. Each byte says where it is, so a test can name the
/// window X-Plane was given.
fn pixels(width: u32, height: u32) -> Vec<u8> {
    let mut rgba = vec![0u8; (width * height * 4) as usize];
    if let Some((first, rest)) = rgba.split_first_mut() {
        *first = 0x11;
        if let Some(last) = rest.last_mut() {
            *last = 0x7e;
        }
    }
    rgba
}

/// A texture every test draws with: 4x2 RGBA8.
fn stub_texture() -> Rc<PanelTexture> {
    Rc::new(
        PanelTexture::new(
            &pixels(4, 2),
            NonZeroU32::new(4).unwrap(),
            NonZeroU32::new(2).unwrap(),
        )
        .expect("the stub answers a handle"),
    )
}

/// The handle the most recent `XPLMCreateTexture` says it returned.
fn texture_handle() -> usize {
    textures()
        .created
        .last()
        .expect("a texture was created")
        .handle
}

/// One quad: four vertices, two triangles, and the six indices that make them. A vertex is
/// `pos.x`, `pos.y`, `uv.x`, `uv.y`, packed color, and every one of the five is a different value
/// so a wrong stride shows up as a wrong vertex.
const QUAD_VERTS: [f32; 20] = [
    0.0, 0.0, 0.25, 0.75, 1.0, // vertex 0
    16.0, 0.0, 0.5, 0.75, 2.0, // vertex 1
    16.0, 16.0, 0.5, 0.5, 3.0, // vertex 2
    0.0, 16.0, 0.25, 0.5, 4.0, // vertex 3
];

/// Indices into [`QUAD_VERTS`], two triangles sharing the diagonal.
const QUAD_INDICES: [u16; 6] = [0, 1, 2, 2, 3, 0];

/// The mesh every test draws with.
fn quad<'a>() -> Mesh<'a> {
    Mesh {
        vertices: &QUAD_VERTS,
        indices: &QUAD_INDICES,
    }
}

/// A batch over `texture`, drawing `element_count` indices from `idx_offset`. The scissor is a
/// rectangle that is neither square nor symmetric about the origin, so a transposed or normalized
/// pair of corners is visible.
fn batch(texture: &Rc<PanelTexture>, idx_offset: u32, element_count: u32) -> DrawCall {
    DrawCall {
        texture: Rc::clone(texture),
        scissor: [4.0, 9.0, 21.0, 30.0],
        idx_offset,
        element_count,
        vtx_offset: 0,
    }
}

/// The one `SeenBatch` a test that draws once expects.
fn only_batch() -> SeenBatch {
    let seen = textures().drawn.clone();
    assert_eq!(seen.len(), 1, "one batch call was expected");
    seen.into_iter().next().expect("one batch call")
}

#[no_mangle]
pub unsafe extern "C" fn XPLMCreateTexture(
    rgba_image: *const c_uchar,
    width: c_int,
    height: c_int,
) -> *mut c_void {
    saw("XPLMCreateTexture");
    let mut stubs = record(&IMGUI);
    let handle = if stubs.create_null {
        std::ptr::null_mut()
    } else {
        NEXT_TEXTURE_HANDLE.fetch_add(1, Ordering::Relaxed) as *mut c_void
    };
    // The pixels come from the caller's own buffer, so reading the window X-Plane implies is what
    // X-Plane does with it. A test that expects no call at all never gets here.
    let bytes = (width * height * 4) as usize;
    let (first, last) = if bytes == 0 {
        (0, 0)
    } else {
        unsafe { (*rgba_image, *rgba_image.add(bytes - 1)) }
    };
    stubs.created.push(SeenTextureCreate {
        width,
        height,
        first,
        last,
        handle: handle as usize,
    });
    handle
}

#[no_mangle]
pub unsafe extern "C" fn XPLMDestroyTexture(tex_ref: *mut c_void) {
    saw("XPLMDestroyTexture");
    record(&IMGUI).destroyed.push(tex_ref as usize);
}

#[no_mangle]
pub unsafe extern "C" fn XPLMDrawCalls(
    in_mesh: *const xplm_sys::XPLMMesh_t,
    in_count: c_int,
    in_draw_calls: *const xplm_sys::XPLMDrawCall_t,
) {
    saw("XPLMDrawCalls");
    // Both pointers come from the wrapper's own frame: the mesh struct, and the array it built.
    let mesh = unsafe { &*in_mesh };
    let first_vertex = if mesh.vertex_count > 0 {
        let mut vertex = [0.0f32; 5];
        vertex.copy_from_slice(unsafe { std::slice::from_raw_parts(mesh.vertices, 5) });
        vertex
    } else {
        [0.0; 5]
    };
    let first_index = if mesh.index_count > 0 {
        unsafe { *mesh.indices }
    } else {
        0
    };
    let calls = if in_count <= 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(in_draw_calls, in_count as usize) }
            .iter()
            .map(|raw| SeenCall {
                tex: raw.tex_ref as usize,
                scissor: raw.scissors,
                idx_offset: raw.idx_offset,
                element_count: raw.element_count,
                vtx_offset: raw.vtx_offset,
            })
            .collect()
    };
    record(&IMGUI).drawn.push(SeenBatch {
        vertex_count: mesh.vertex_count,
        index_count: mesh.index_count,
        first_vertex,
        first_index,
        count: in_count,
        calls,
    });
}

// ---- Textures --------------------------------------------------------

/// The wrapper hands over the pixels, both dimensions, and gets one handle back; dropping the
/// texture is the one destroy X-Plane sees.
#[test]
fn a_texture_is_made_from_its_pixels_and_released_once() {
    let _guard = serialized();
    reset();

    let rgba = pixels(4, 2);
    let texture = PanelTexture::new(
        &rgba,
        NonZeroU32::new(4).expect("4 is not zero"),
        NonZeroU32::new(2).expect("2 is not zero"),
    )
    .expect("the stub answers a handle");
    let handle = texture_handle();

    assert_eq!(
        textures().created,
        vec![SeenTextureCreate {
            width: 4,
            height: 2,
            first: 0x11,
            last: 0x7e,
            handle,
        }],
        "the buffer X-Plane reads is the one that was given, both ends of it"
    );

    drop(texture);
    assert_eq!(textures().destroyed, vec![handle]);
    assert_eq!(
        calls(),
        vec!["XPLMCreateTexture", "XPLMDestroyTexture"],
        "no other call is made for one texture"
    );
}

#[test]
fn a_null_answer_names_the_call_that_failed() {
    let _guard = serialized();
    reset();
    script_create_null();

    let error = PanelTexture::new(
        &pixels(1, 1),
        NonZeroU32::new(1).expect("1 is not zero"),
        NonZeroU32::new(1).expect("1 is not zero"),
    )
    .expect_err("a null handle is a failure");
    assert!(
        matches!(error, Error::Failed { call } if call == "XPLMCreateTexture"),
        "{error}"
    );
    assert!(
        textures().destroyed.is_empty(),
        "nothing was made, so there is nothing to destroy"
    );
}

/// The buffer is checked against the dimensions before the call, because `XPLMCreateTexture` gets
/// a pointer and two ints: a short buffer would be read past its end inside the simulator.
#[test]
fn a_buffer_that_is_not_the_texture_it_claims_is_refused_before_the_call() {
    let _guard = serialized();
    reset();

    let short = pixels(4, 2);
    let error = PanelTexture::new(
        &short[..short.len() - 1],
        NonZeroU32::new(4).expect("4 is not zero"),
        NonZeroU32::new(2).expect("2 is not zero"),
    )
    .expect_err("31 bytes is not a 4x2 RGBA image");
    assert!(
        matches!(error, Error::BufferSizeMismatch { provided, expected, width, height }
        if provided == 31 && expected == 32 && width == 4 && height == 2),
        "{error}"
    );
    assert!(
        calls().is_empty(),
        "a refused buffer never reaches X-Plane, so no texture is half-made"
    );
}

// ---- The C shapes ----------------------------------------------------

/// `XPLMMesh_t`'s two counts come from the slice lengths, and the pointers are the slices'.
#[test]
fn the_mesh_struct_is_built_from_the_slice_lengths() {
    let _guard = serialized();
    reset();

    let texture = stub_texture();
    let mut surface = root();
    let mesh = quad();
    surface
        .draw_calls(&mesh, &[batch(&texture, 0, 6)])
        .expect("two triangles inside a four-index mesh");

    let seen = only_batch();
    assert_eq!(
        (seen.vertex_count, seen.index_count, seen.count),
        (4, 6, 1),
        "four vertices of five floats, six indices, one batch"
    );
    assert_eq!(
        seen.first_vertex,
        QUAD_VERTS[..5],
        "the vertex pointer is the slice that was given"
    );
    assert_eq!(seen.first_index, QUAD_INDICES[0]);
}

/// Five floats per vertex is X-Plane's layout. A slice with a remainder cannot be read as
/// vertices, and dividing it away would describe fewer of them than the caller handed over.
#[test]
fn vertex_data_that_is_not_whole_vertices_is_refused() {
    let _guard = serialized();
    reset();

    let texture = stub_texture();
    let mut surface = root();
    let ragged = Mesh {
        vertices: &QUAD_VERTS[..18],
        indices: &QUAD_INDICES,
    };

    let error = surface
        .draw_calls(&ragged, &[batch(&texture, 0, 3)])
        .expect_err("18 floats is not a whole number of vertices");
    assert!(
        matches!(error, Error::MeshNotStrided { floats } if floats == 18),
        "{error}"
    );
    assert!(
        textures().drawn.is_empty(),
        "a mesh that cannot be described is never dispatched"
    );
}

/// Two batches, so a nonzero `vtx_offset` is asserted as well as a zero one. Both are legal: the
/// mesh has four vertices, and the second batch reads indices 0, 1 and 2 with a base of 1, which
/// reaches vertex 3 and no further. The safe `draw_calls` checks that fetch in every build.
#[test]
fn a_batch_carries_its_texture_its_clip_and_its_three_counts() {
    let _guard = serialized();
    reset();

    let texture = stub_texture();
    let handle = texture_handle();
    let mut surface = root();
    let mut shifted = batch(&texture, 0, 3);
    shifted.vtx_offset = 1;
    surface
        .draw_calls(&quad(), &[batch(&texture, 3, 3), shifted])
        .expect("both windows are inside the mesh");

    let seen = only_batch().calls;
    let given = SeenCall {
        tex: handle,
        scissor: [4.0, 9.0, 21.0, 30.0],
        idx_offset: 3,
        element_count: 3,
        vtx_offset: 0,
    };
    assert_eq!(
        seen,
        vec![
            given,
            SeenCall {
                vtx_offset: 1,
                idx_offset: 0,
                ..given
            },
        ],
        "`tex_ref` is a `PanelTexture` handle, the scissor is the array it was given, and the \
         counts cross as `int`s"
    );
}

/// ImGui gives two opposite corners, so they are handed over as they came. A rectangle with no
/// area is X-Plane's "produces no output", not this crate's to filter.
#[test]
fn the_scissor_is_handed_over_without_being_ordered_or_weeded() {
    let _guard = serialized();
    reset();

    let texture = stub_texture();
    let mut surface = root();
    let mut inverted = batch(&texture, 0, 3);
    inverted.scissor = [80.0, 10.0, 20.0, 60.0];
    let mut empty = batch(&texture, 0, 3);
    empty.scissor = [12.0, 12.0, 12.0, 40.0];
    surface
        .draw_calls(&quad(), &[inverted, empty])
        .expect("two whole triangles");

    let scissors = only_batch()
        .calls
        .iter()
        .map(|call| call.scissor)
        .collect::<Vec<_>>();
    assert_eq!(
        scissors,
        vec![[80.0, 10.0, 20.0, 60.0], [12.0, 12.0, 12.0, 40.0]],
        "the corners are not swapped into order, and a zero-width rect is not dropped"
    );
}

// ---- The preflight ---------------------------------------------------

/// The window X-Plane reads out of the index buffer is checked against that buffer, and the error
/// names the batch, the numbers and the limit.
#[test]
fn a_window_past_the_index_buffer_names_the_batch_and_both_numbers() {
    let _guard = serialized();
    reset();

    let texture = stub_texture();
    let mut surface = root();
    // Two indices exist at `idx_offset` 4, and the batch asks for four.
    let error = surface
        .draw_calls(&quad(), &[batch(&texture, 4, 4)])
        .expect_err("six indices cannot serve an offset of 4 plus 4");
    assert!(
        matches!(error, Error::BatchOutOfRange { index, what, given, limit }
        if index == 0 && what == "indices" && given == 8 && limit == 6),
        "{error}"
    );

    // The same window at the far edge of `u32` cannot wrap into a passing comparison.
    let error = surface
        .draw_calls(&quad(), &[batch(&texture, u32::MAX, 4)])
        .expect_err("an offset at the top of u32 is still outside six indices");
    assert!(
        matches!(error, Error::BatchOutOfRange { given, limit, .. }
        if given == u64::from(u32::MAX) + 4 && limit == 6),
        "{error}, which says the sum was widened rather than wrapped"
    );
}

#[test]
fn a_batch_that_is_not_whole_triangles_is_refused_and_named() {
    let _guard = serialized();
    reset();

    let texture = stub_texture();
    let mut surface = root();
    let good = batch(&texture, 0, 3);
    let bad = batch(&texture, 0, 4);
    let error = surface
        .draw_calls(&quad(), &[good, bad])
        .expect_err("four indices is not a number of triangles");
    assert!(
        matches!(error, Error::BatchNotTriangles { index, element_count }
        if index == 1 && element_count == 4),
        "{error}"
    );
}

/// A frame with a hole in it looks like a bug in the plugin's own drawing, so nothing is drawn
/// when one batch is wrong.
#[test]
fn one_bad_batch_draws_nothing_at_all() {
    let _guard = serialized();
    reset();

    let texture = stub_texture();
    let mut surface = root();
    let batches = [
        batch(&texture, 0, 3),
        batch(&texture, 0, 5),
        batch(&texture, 0, 3),
    ];
    assert!(surface.draw_calls(&quad(), &batches).is_err());

    assert!(
        textures().drawn.is_empty(),
        "the two good batches were not drawn either, which is the choice"
    );
    assert!(
        !calls().contains(&"XPLMDrawCalls"),
        "and X-Plane was not reached at all"
    );
}

/// Zero is documented as allowed, both for a batch and for the whole list.
#[test]
fn zero_is_a_count_xplane_answers_itself() {
    let _guard = serialized();
    reset();

    let texture = stub_texture();
    let mut surface = root();
    surface
        .draw_calls(&quad(), &[batch(&texture, 0, 0)])
        .expect("zero is not an error");
    assert_eq!(only_batch().calls[0].element_count, 0);

    surface
        .draw_calls(&quad(), &[])
        .expect("an empty list is not an error either");
    let drawn = textures().drawn.clone();
    assert_eq!(
        drawn[1].count, 0,
        "X-Plane is told the list is empty rather than being skipped over"
    );
    assert!(drawn[1].calls.is_empty());
}

/// `vtx_offset` is the absurd value a test can reach: an `idx_offset` or `element_count` too big
/// for a `c_int` is also outside any index buffer a test can hold, so the window check answers
/// first. The conversion refuses the value before the index scan runs, in every build mode.
#[test]
fn a_value_too_large_for_a_c_int_names_its_argument() {
    let _guard = serialized();
    reset();

    let texture = stub_texture();
    let mut surface = root();
    let mut call = batch(&texture, 0, 0);
    call.vtx_offset = u32::MAX;
    let error = surface
        .draw_calls(&quad(), &[call])
        .expect_err("u32::MAX is not a c_int");
    assert!(
        matches!(error, Error::TooLarge { argument, value }
        if argument == "vtx_offset" && value == u64::from(u32::MAX)),
        "{error}"
    );
}

/// The scan adds `vtx_offset` to each index it reads, and a fetch outside the vertices is refused
/// with an error that names the batch, the index, the offset and the vertex count. The window
/// starts at index 1, so the first fetch is the one that fails.
#[test]
fn an_index_that_fetches_outside_the_vertices_is_refused_and_named() {
    let _guard = serialized();
    reset();

    let texture = stub_texture();
    let mut surface = root();
    // The mesh has four vertices, and the batch reads indices 1, 2 and 2 with a base of 4, so
    // the first fetch is vertex 5.
    let mut call = batch(&texture, 1, 3);
    call.vtx_offset = 4;
    let error = surface
        .draw_calls(&quad(), &[call])
        .expect_err("vertex 5 is outside a mesh of four vertices");
    assert!(
        matches!(error, Error::BatchFetchOutOfRange { index, value, vtx_offset, fetch, limit }
        if index == 0 && value == 1 && vtx_offset == 4 && fetch == 5 && limit == 4),
        "{error}"
    );
    assert!(
        !calls().contains(&"XPLMDrawCalls"),
        "a refused call never reaches X-Plane"
    );
}

/// A debug build runs the scan even for the unchecked call, so a plugin that ignores the
/// `Result` still meets the bug at the call rather than in the driver.
#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "draw_calls_unchecked: batch 0 fetches index 1 plus vtx_offset 4")]
fn draw_calls_unchecked_still_scans_in_debug_builds() {
    let _guard = serialized();
    reset();

    let texture = stub_texture();
    let mut surface = root();
    let mut call = batch(&texture, 1, 3);
    call.vtx_offset = 4;
    _ = unsafe { surface.draw_calls_unchecked(&quad(), &[call]) };
}

// ---- Recordings ------------------------------------------------------

/// A recording holds what it drew with, so the texture a batch named cannot be dropped first.
/// This is the rule the header states as a hazard for the plugin to keep.
#[test]
fn a_recording_holds_the_textures_it_was_given() {
    let _guard = serialized();
    reset();

    let texture = stub_texture();
    let handle = texture_handle();
    let batches = vec![batch(&texture, 0, 6)];

    let drawing = RetainedDrawing::<PlaceUnrotated>::try_record(|g| -> Result<(), Error> {
        g.draw_calls(&quad(), &batches)
    })
    .expect("a batch of two triangles records");

    assert_eq!(
        Rc::strong_count(&texture),
        3,
        "this test, the batch it was put in, and one more the recording took"
    );
    drop(batches);
    assert_eq!(
        Rc::strong_count(&texture),
        2,
        "the batch went away and the recording's reference did not"
    );

    drop(texture);
    assert!(
        textures().destroyed.is_empty(),
        "the recording is the only thing left holding the texture, which is the whole point"
    );

    drop(drawing);
    assert_eq!(
        textures().destroyed,
        vec![handle],
        "released once, when the recording that named it was gone"
    );
}

/// The capture list deduplicates by identity, as it does for fonts: two batches on one texture
/// need that texture alive, not two references to it.
#[test]
fn one_texture_in_two_batches_is_held_once() {
    let _guard = serialized();
    reset();

    let texture = stub_texture();
    let batches = vec![batch(&texture, 0, 3), batch(&texture, 3, 3)];

    let drawing = RetainedDrawing::<PlaceUnrotated>::try_record(|g| -> Result<(), Error> {
        g.draw_calls(&quad(), &batches)
    })
    .expect("two batches of one mesh record as one call");

    assert_eq!(
        Rc::strong_count(&texture),
        4,
        "this test, two batches, and one reference for the recording rather than two"
    );
    drop(batches);
    assert_eq!(Rc::strong_count(&texture), 2);
    drop(texture);
    assert!(
        textures().destroyed.is_empty(),
        "the recording holds the one reference that is left"
    );

    drop(drawing);
    assert_eq!(textures().destroyed.len(), 1);
}
