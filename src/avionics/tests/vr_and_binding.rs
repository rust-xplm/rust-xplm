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
 * The above copyright notice and this permission notice shall be included in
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
//! Tests for the two things only a device this plugin created can do from 4.4 on: put its
//! popup in a VR floating window, and put its screen on a scenery object. The four stubs here
//! are exactly those calls; the device being bound is made by the shared creation stub above,
//! because what matters about it here is the provenance - both of these are refused for
//! X-Plane's own devices, and the type is where that refusal lives.

use super::*;
use std::rc::Rc;

/// The flag the `XPLMSetAvionicsMappedToVR` stub last received.
static LAST_MAPPED: Mutex<Option<c_int>> = Mutex::new(None);
/// What the `XPLMIsAvionicsMappedToVR` stub answers. Deliberately nothing to do with what
/// `set_mapped_to_vr` was last asked for: that difference is one of the assertions below.
static SCRIPT_MAPPED: AtomicI32 = AtomicI32::new(0);
/// What the `XPLMSetObjectAvionics` stub answers: 1 for "this object has that screen", 0 for
/// the mismatch this crate turns into an error.
static SCRIPT_BIND: AtomicI32 = AtomicI32::new(1);
/// Each `(object, avionics)` pair the bind stub *accepted*, as addresses. A refusal is in the
/// call log, which is where a request belongs: this list is what a guard could later undo.
static BOUND: Mutex<Vec<(usize, usize)>> = Mutex::new(Vec::new());
/// Each pair the clear stub was asked for, in the order it was asked: who is released, and
/// when, is the whole design of a guard type.
static CLEARED: Mutex<Vec<(usize, usize)>> = Mutex::new(Vec::new());

/// Clears what these four stubs recorded, as part of `super::reset()` - named so it cannot
/// shadow the parent's `reset()`, which every test here still calls.
pub(super) fn clear_recorded() {
    *record(&LAST_MAPPED) = None;
    SCRIPT_MAPPED.store(0, Ordering::SeqCst);
    SCRIPT_BIND.store(1, Ordering::SeqCst);
    record(&BOUND).clear();
    record(&CLEARED).clear();
}

/// A created device with the no-op delegate, in the `Rc` a binding asks for: this module is
/// about where a device's screen goes, not what is drawn on it.
fn bound_device(device_id: &str) -> Rc<Avionics<Created, OpenGl>> {
    Rc::new(created(create_options(device_id), BlankCanvas))
}

/// An `Object` that never went through the loader, plus the handle address it names - the same
/// shape `instance`'s tests use, since the pairing rule is the same: the handle is one nothing
/// else will free, and the unload stub only counts.
fn test_object() -> (Rc<Object>, usize) {
    let handle = fake_handle();
    let object = Rc::new(Object::from_raw_for_test(handle, "Objects/test_panel.obj"));
    (object, handle as usize)
}

/// The pairs either stub recorded, oldest first.
fn pairs(recorded: &'static Mutex<Vec<(usize, usize)>>) -> Vec<(usize, usize)> {
    record(recorded).clone()
}

/// The SDK marks the VR pair "no effect and a warning" for a device it did not create, so the
/// methods are not on a handle for one to offer - the same rule the rest of the module applies
/// to a provenance's capabilities, enforced by the marker bound rather than by a check.
#[test]
fn vr_mapping_sends_the_flag_and_reads_back_the_answer() {
    let _guard = serialized();
    reset();
    let device = bound_device("com.example.vr");
    let address = unsafe { device.handle() } as usize;
    reset();

    device.set_mapped_to_vr(true);
    assert_eq!(
        *record(&LAST_MAPPED),
        Some(1),
        "X-Plane's true is 1, and a bool is what the caller has"
    );
    assert_eq!(
        last_handle(),
        Some(address),
        "and it is this device being mapped"
    );

    SCRIPT_MAPPED.store(1, Ordering::SeqCst);
    assert!(
        device.is_mapped_to_vr(),
        "a non-zero answer is X-Plane's true, and this reports it as ours"
    );

    device.set_mapped_to_vr(false);
    assert_eq!(
        *record(&LAST_MAPPED),
        Some(0),
        "bringing a device back from VR is the same call with the other flag"
    );

    assert_eq!(
        calls(),
        vec![
            "XPLMSetAvionicsMappedToVR",
            "XPLMIsAvionicsMappedToVR",
            "XPLMSetAvionicsMappedToVR",
        ],
        "each method is exactly one call"
    );
}

/// The reason `is_mapped_to_vr` is worth calling at all: it is X-Plane's state, including the
/// parts X-Plane changes on its own - a pop-out, or VR shutting down beneath the device.
#[test]
fn vr_mapping_reports_x_planes_state_rather_than_our_own_request() {
    let _guard = serialized();
    reset();
    let device = bound_device("com.example.vr_query");

    device.set_mapped_to_vr(true);
    assert!(
        !device.is_mapped_to_vr(),
        "this crate remembers nothing, so an answer of `false` here is X-Plane's - which is \
         what \"no effect while VR is off\" has to look like from the plugin's side"
    );

    SCRIPT_MAPPED.store(1, Ordering::SeqCst);
    assert!(
        device.is_mapped_to_vr(),
        "and the same query follows X-Plane, not the last call made here"
    );
}

#[test]
fn binding_a_device_to_an_object_names_both_sides_of_the_pair() {
    let _guard = serialized();
    reset();
    let device = bound_device("com.example.bind");
    let address = unsafe { device.handle() } as usize;
    let (object, object_handle) = test_object();
    reset();

    let binding = device
        .bind_to(Rc::clone(&object))
        .expect("the stub is scripted to accept the binding");

    assert_eq!(calls(), vec!["XPLMSetObjectAvionics"]);
    assert_eq!(
        pairs(&BOUND),
        vec![(object_handle, address)],
        "X-Plane is given the object and the device, in that order - a binding is a property \
         of the pair"
    );
    assert!(
        pairs(&CLEARED).is_empty(),
        "binding must not clear anything, let alone the binding it just made"
    );
    assert_eq!(
        binding.object().path(),
        "Objects/test_panel.obj",
        "and the guard knows the object it holds"
    );
}

#[test]
fn dropping_the_binding_clears_exactly_the_pair_it_bound() {
    let _guard = serialized();
    reset();
    let device = bound_device("com.example.unbind");
    let address = unsafe { device.handle() } as usize;
    let (object, object_handle) = test_object();
    let binding = device
        .bind_to(Rc::clone(&object))
        .expect("the stub is scripted to accept the binding");
    reset();

    drop(binding);

    assert_eq!(
        calls(),
        vec!["XPLMClearObjectAvionics"],
        "releasing a binding is the one call that undoes it, and no second destroy of anything"
    );
    assert_eq!(
        pairs(&CLEARED),
        vec![(object_handle, address)],
        "the clear must name the same pair, since `XPLMClearObjectAvionics` takes both"
    );
    assert!(
        pairs(&BOUND).is_empty(),
        "and dropping must not re-bind on the way out"
    );
}

/// X-Plane reports a mismatch, which is the rare kindness here, so the error has to say both of
/// the things that failed to agree: an object's `ATTR_cockpit_device` directive and a device id
/// are authored in two different languages, and a black screen is not a diagnosis.
#[test]
fn a_refused_binding_names_both_sides_of_the_mismatch_and_undoes_nothing() {
    let _guard = serialized();
    reset();
    let device = bound_device("com.example.mismatch");
    let (object, _) = test_object();
    reset();
    SCRIPT_BIND.store(0, Ordering::SeqCst);

    let refused = device.bind_to(Rc::clone(&object));

    assert!(
        matches!(
            &refused,
            Err(Error::NoMatchingObjectScreen { object: path, device_id })
                if path == "Objects/test_panel.obj" && device_id == "com.example.mismatch"
        ),
        "a refusal has to name the object and the id that no screen matched, got {refused:?}"
    );
    assert_eq!(
        calls(),
        vec!["XPLMSetObjectAvionics"],
        "X-Plane made no binding, so there is exactly one call here"
    );
    assert!(
        pairs(&BOUND).is_empty() && pairs(&CLEARED).is_empty(),
        "nothing bound means nothing to clear, and no guard exists to clear it"
    );
}

/// The guard's `Rc` is not decoration: X-Plane has no way to drop the bindings an object had,
/// so an object that unloaded first would leave a clear naming a freed handle.
#[test]
fn a_binding_holds_its_object_up_and_still_clears_the_same_handle() {
    let _guard = serialized();
    reset();
    let device = bound_device("com.example.retained");
    let address = unsafe { device.handle() } as usize;
    let (object, object_handle) = test_object();
    reset();

    let binding = device
        .bind_to(Rc::clone(&object))
        .expect("the stub is scripted to accept the binding");
    assert_eq!(
        Rc::strong_count(&object),
        2,
        "the guard holds its own reference rather than trusting the plugin to keep one"
    );

    drop(object);
    // Only the guard holds the `.obj` now, which is what makes it sound for the clear below to
    // name the handle at all: `Object`'s unload runs when the last reference goes, and that is
    // this guard's own drop.
    assert_eq!(
        binding.object().path(),
        "Objects/test_panel.obj",
        "the object is still the loaded one, as the guard's reference is what keeps it so"
    );

    drop(binding);
    assert_eq!(
        pairs(&CLEARED),
        vec![(object_handle, address)],
        "and the clear after the plugin's own reference is gone still names the object the \
         guard kept alive"
    );
}

/// X-Plane clears a destroyed device's bindings, so a guard could in principle be left naming
/// a dead id - and it is not, because the guard holds a reference to the device, which is what
/// the destroy waits for. Observed from here as a destroy that arrives late and in the right
/// order.
#[test]
fn a_bound_device_outlives_the_handle_that_asked_for_the_binding() {
    let _guard = serialized();
    reset();
    let device = bound_device("com.example.deferral");
    let address = unsafe { device.handle() } as usize;
    let (object, object_handle) = test_object();
    let binding = device
        .bind_to(Rc::clone(&object))
        .expect("the stub is scripted to accept the binding");
    reset();

    drop(device);
    assert!(
        calls().is_empty(),
        "releasing the plugin's own handle must not destroy a device that is still drawn on an \
         object, because the clear it is owed would then name a device that is gone"
    );

    drop(binding);
    assert_eq!(
        calls(),
        vec!["XPLMClearObjectAvionics", "XPLMDestroyAvionics"],
        "the last reference releases the binding first and destroys the device second, which is \
         the order the SDK documents"
    );
    assert_eq!(
        pairs(&CLEARED),
        vec![(object_handle, address)],
        "and the pair the clear names is still the one that was bound"
    );
    assert_eq!(
        last_handle(),
        Some(address),
        "and the device destroyed is the one bound"
    );
}

/// `object()` is how a plugin gets the reference back for the rest of its work - drawing the
/// very object it just bound a device to is the normal case.
#[test]
fn the_binding_gives_back_the_same_object_it_was_given() {
    let _guard = serialized();
    reset();
    let device = bound_device("com.example.accessor");
    let (object, _) = test_object();
    reset();

    let address = unsafe { device.handle() } as usize;
    let binding = device
        .bind_to(Rc::clone(&object))
        .expect("the stub is scripted to accept the binding");

    assert_eq!(Rc::strong_count(&object), 2, "guard plus plugin");
    let reported = binding.object();
    assert!(
        Rc::ptr_eq(&reported, &object),
        "the same reference-counted object, not a second `Object` for it - that would need an \
         SDK call this method does not make"
    );
    assert_eq!(
        unsafe { binding.device().handle() } as usize,
        address,
        "and the device half is the same device too, which is the one the guard keeps alive"
    );
}

// The four SDK calls those two features are. `saw` records the avionics handle, because that is
// the half of the pair every other test here asserts against.
#[no_mangle]
pub unsafe extern "C" fn XPLMSetAvionicsMappedToVR(
    in_handle: xplm_sys::XPLMAvionicsID,
    in_mapped: c_int,
) {
    saw("XPLMSetAvionicsMappedToVR", in_handle);
    *record(&LAST_MAPPED) = Some(in_mapped);
}

#[no_mangle]
pub unsafe extern "C" fn XPLMIsAvionicsMappedToVR(in_handle: xplm_sys::XPLMAvionicsID) -> c_int {
    saw("XPLMIsAvionicsMappedToVR", in_handle);
    SCRIPT_MAPPED.load(Ordering::SeqCst)
}

#[no_mangle]
pub unsafe extern "C" fn XPLMSetObjectAvionics(
    in_object: xplm_sys::XPLMObjectRef,
    in_avionics: xplm_sys::XPLMAvionicsID,
) -> c_int {
    saw("XPLMSetObjectAvionics", in_avionics);
    let answer = SCRIPT_BIND.load(Ordering::SeqCst);
    if answer != 0 {
        record(&BOUND).push((in_object as usize, in_avionics as usize));
    }
    answer
}

#[no_mangle]
pub unsafe extern "C" fn XPLMClearObjectAvionics(
    in_object: xplm_sys::XPLMObjectRef,
    in_avionics: xplm_sys::XPLMAvionicsID,
) {
    saw("XPLMClearObjectAvionics", in_avionics);
    record(&CLEARED).push((in_object as usize, in_avionics as usize));
}
