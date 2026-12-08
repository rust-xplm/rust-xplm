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
 * FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL
 * THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR
 * OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE,
 * ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR
 * OTHER DEALINGS IN THE SOFTWARE.
 */

//! Instanced drawing of scenery objects (wraps `XPLMInstance.h`).
//!
//! Instancing is how a plugin draws many `.obj` files cheaply: rather than
//! drawing anything yourself, you register an object with the simulator once
//! and afterwards only *move* it. The SDK's reason for existing is that all
//! dataref access has to happen on the main thread, so a plugin touching
//! datarefs per-object-per-frame makes the whole (increasingly multithreaded)
//! simulator wait for it; instancing isolates that traffic into one place
//! inside X-Plane. Concretely,
//! [`Instance::new`](crate::instance::Instance::new) takes a loaded
//! [`Object`](crate::scenery::Object) plus the dataref ids you want to drive
//! it, and each frame you call
//! [`Instance::set_position`](crate::instance::Instance::set_position) with a
//! pose and one float per registered id. No drawing callback is involved -
//! and adding one would defeat the point.
//!
//! # The float block
//!
//! Slot *i* of the block passed to
//! [`Instance::set_position`](crate::instance::Instance::set_position)
//! belongs to the *i*-th id you registered, and getting that wrong is silent,
//! so this module treats the registration order as data:
//! [`InstanceDatarefs`](crate::instance::InstanceDatarefs) is immutable once
//! built,
//! [`InstanceDatarefs::index_of`](crate::instance::InstanceDatarefs::index_of)
//! means you never hardcode a slot number, and
//! [`InstanceDatarefs::block`](crate::instance::InstanceDatarefs::block)
//! hands you a zero-filled block of exactly the right length. An
//! [`Instance`](crate::instance::Instance) keeps the set it was built with
//! and reports it from
//! [`Instance::datarefs`](crate::instance::Instance::datarefs), so the length
//! you have to satisfy is always reachable.
//!
//! # Shared handles
//!
//! An instance holds a strong reference to the object it draws and to its
//! dataref set, and
//! [`Instance::object`](crate::instance::Instance::object)
//! and [`Instance::datarefs`](crate::instance::Instance::datarefs)
//! hand those `Rc`s back, so spawning another instance from an existing one's
//! parts is `Instance::new(one.object(), one.datarefs())` - no second load,
//! and both instances provably share one float-block layout because they
//! share the set. Consequence worth knowing: destroying an instance does not
//! necessarily unload its `.obj`, since a `Rc<Object>` you kept elsewhere is
//! enough to keep it resident; the unload happens when the last handle goes
//! away.
//!
//! # Call site
//!
//! Everything here is main-thread only and must be called from a simulator
//! callback, as with most of the SDK. [`Instance`](crate::instance::Instance)
//! is neither `Send` nor `Sync` (it stores a raw handle and `Rc`s).
//! [`InstanceDatarefs`](crate::instance::InstanceDatarefs) is the exception:
//! it is pure owned data, so it is `Send + Sync` and a plugin can build the
//! schema on a worker thread - reading a config file, say - and hand it to
//! [`Instance::new`](crate::instance::Instance::new) on the main thread.
//!
//! # Feature gates
//!
//! The base API - [`Instance`](crate::instance::Instance),
//! [`InstanceDatarefs`](crate::instance::InstanceDatarefs) and
//! [`Instance::set_position`](crate::instance::Instance::set_position) -
//! needs no feature. `Instance::set_auto_shift` and
//! `Instance::set_position_double` require `xplm420`; the multi-object and
//! coordinate-space API - `Instance::new_ex`, `InstanceOptions`,
//! `InstanceObject`, `CoordinateSpace` and `Instance::set_coordinate_space` -
//! requires `xplm440`.
//!
//! # Ordering
//!
//! Two ordering rules the SDK imposes and cannot check for you: the object must
//! already be loaded when the instance is created, and every *custom* dataref
//! your object animates from must be registered before that load - even when
//! its values arrive through the instance block, which is how an instance feeds
//! them. [`crate::data::owned`] registers a dataref this plugin stores, and
//! [`crate::data::dynamic`] one whose value it computes on demand; both
//! unregister again when the handle is dropped, so keep it alive as long as any
//! instance depends on it.

use std::ffi::CString;
use std::os::raw::c_char;
use std::rc::Rc;

// Only the 4.4.0 multi-object API uses the shared 3-D types.
#[cfg(feature = "xplm440")]
use crate::geometry::{EulerAngles, Vector3};
#[cfg(feature = "xplm440")]
use std::os::raw::c_int;

use crate::internal::SameThread;
use crate::scenery::{DrawInfo, Object};

/// The datarefs an [`Instance`] manipulates, in registration order.
///
/// Slot *i* of the float block given to [`Instance::set_position`] carries the
/// value for the *i*-th id in this set, so the set *is* the block's layout.
///
/// Built once from any iterator of ids and never modified afterwards: there is no
/// supported way to change a set an instance was already created from, so build a
/// second one. That is also what makes sharing safe - any number of instances can
/// hold the same `Rc<InstanceDatarefs>` and cannot disagree about slot ordering.
///
/// # Examples
///
/// ```no_run
/// use xplm::instance::InstanceDatarefs;
///
/// // An array literal, a `Vec<String>` and an iterator all work; the order you
/// // pass in is the order the float block follows.
/// let refs = InstanceDatarefs::new([
///     "sim/aircraft/view/acf_peX",
///     "sim/aircraft/view/acf_peY",
/// ])?;
/// assert_eq!(refs.len(), 2);
/// assert_eq!(refs.index_of("sim/aircraft/view/acf_peY"), Some(1));
/// assert_eq!(refs.block(), vec![0.0, 0.0]);
///
/// let owned = vec!["sim/a".to_string(), "sim/b".to_string()];
/// let from_strings = InstanceDatarefs::new(owned)?;
/// assert_eq!(from_strings.iter().next(), Some("sim/a"));
/// # Ok::<(), xplm::instance::InstanceDatarefsError>(())
/// ```
///
/// A borrowed slice needs `.iter().copied()`, because `&["a", "b"]` itself
/// iterates `&&str`:
///
/// ```no_run
/// use xplm::instance::InstanceDatarefs;
///
/// const IDS: [&str; 2] = ["sim/a", "sim/b"];
/// let refs = InstanceDatarefs::new(IDS.iter().copied())?;
/// assert_eq!(refs.len(), 2);
/// # Ok::<(), xplm::instance::InstanceDatarefsError>(())
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InstanceDatarefs {
    /// Owned because the SDK wants NUL-terminated C strings and the caller's
    /// `&str`s do not have to outlive the instance creation.
    ids: Vec<CString>,
}

impl InstanceDatarefs {
    /// Builds a set from `ids`, in the order the iterator yields them.
    ///
    /// Each id is copied into an owned C string here, so `ids` and everything it
    /// yields are only borrowed for the duration of the call. Fails with
    /// [`InstanceDatarefsError::InteriorNul`] naming the first id containing a
    /// NUL byte; the index is reported because a caller handing over an arbitrary
    /// iterator does not necessarily know what order it produced.
    ///
    /// Duplicates are kept as given - they are two independent slots of the float
    /// block - and so is the caller's ordering.
    pub fn new<I, S>(ids: I) -> Result<Self, InstanceDatarefsError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut owned = Vec::new();
        for (index, id) in ids.into_iter().enumerate() {
            owned.push(
                CString::new(id.as_ref())
                    .map_err(|nul| InstanceDatarefsError::InteriorNul { index, nul })?,
            );
        }
        Ok(InstanceDatarefs { ids: owned })
    }

    /// How many datarefs are registered, i.e. how many floats
    /// [`Instance::set_position`] expects.
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    /// Whether no datarefs are registered. Legal - such an instance is moved but
    /// carries no animation data - and still a valid SDK call.
    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    /// The ids in registration order, i.e. the float block's layout.
    ///
    /// These are the caller's own strings (they were built from `&str`s, so they
    /// are valid UTF-8 by construction); the fallback only exists to keep a panic
    /// path out of a getter.
    pub fn iter(&self) -> impl Iterator<Item = &str> + '_ {
        self.ids.iter().map(|id| id.to_str().unwrap_or_default())
    }

    /// Which slot of the float block `id` was registered in, or `None` if it is
    /// not part of this set. A duplicate reports its first occurrence.
    ///
    /// This is the intended way to fill a block without hardcoding indices:
    ///
    /// ```no_run
    /// use xplm::instance::InstanceDatarefs;
    ///
    /// let refs = InstanceDatarefs::new(["sim/a", "sim/b", "sim/c"])?;
    /// let mut block = refs.block();
    /// if let Some(slot) = refs.index_of("sim/b") {
    ///     block[slot] = 42.0;
    /// }
    /// assert_eq!(block, vec![0.0, 42.0, 0.0]);
    /// # Ok::<(), xplm::instance::InstanceDatarefsError>(())
    /// ```
    pub fn index_of(&self, id: &str) -> Option<usize> {
        self.ids
            .iter()
            .position(|stored| stored.as_bytes() == id.as_bytes())
    }

    /// A zero-filled float block of exactly the length
    /// [`Instance::set_position`] requires for this set.
    pub fn block(&self) -> Vec<f32> {
        vec![0.0; self.ids.len()]
    }

    /// A NULL-terminated `char const*[]` of the ids, for the SDK's create calls.
    ///
    /// Built per call rather than cached on purpose: caching would store raw
    /// pointers and make the type `!Send`, and rebuilding a handful of pointers is
    /// nothing next to creating an instance. The pointers address the C strings
    /// owned by `self`, so the returned array must not outlive this set - which it
    /// never does, since every caller uses it for a single FFI call.
    ///
    /// An empty set still yields a one-element array holding only the terminating
    /// null, because `XPLMCreateInstance` requires a non-null array pointer even
    /// when there are no datarefs.
    fn as_null_terminated(&self) -> Vec<*const c_char> {
        let mut pointers: Vec<*const c_char> = self.ids.iter().map(|id| id.as_ptr()).collect();
        pointers.push(std::ptr::null());
        pointers
    }
}

/// A dataref id rejected by [`InstanceDatarefs::new`].
#[derive(thiserror::Error, Debug)]
pub enum InstanceDatarefsError {
    /// The id at position `index` (in iteration order) contains a NUL byte, so it
    /// cannot become a C string.
    #[error("dataref #{index} contains an interior NUL byte")]
    InteriorNul {
        /// Zero-based position in the iterator `InstanceDatarefs::new` consumed.
        index: usize,
        /// The underlying conversion failure.
        #[source]
        nul: std::ffi::NulError,
    },
}

/// How positions given to [`Instance::set_position`] and
/// [`Instance::set_coordinate_space`] are interpreted (requires `xplm440`).
#[cfg(feature = "xplm440")]
#[derive(Debug, Copy, Clone, Default, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum CoordinateSpace {
    /// Global OGL/tangent-plane coordinates - the classic behavior, and the one
    /// [`Default`] picks.
    #[default]
    World = xplm_sys::xplm_CoordSpace_World as _,
    /// Relative to an aircraft's CG and body axes, for objects inside the
    /// cockpit/cabin.
    AircraftInterior = xplm_sys::xplm_CoordSpace_AircraftInterior as _,
    /// Relative to an aircraft's CG and body axes, for objects mounted outside.
    AircraftExterior = xplm_sys::xplm_CoordSpace_AircraftExterior as _,
    /// Relative to the camera's position and orientation.
    Camera = xplm_sys::xplm_CoordSpace_Camera as _,
}

#[cfg(feature = "xplm440")]
impl CoordinateSpace {
    fn as_xplm(self) -> xplm_sys::XPLMCoordinateSpace_t {
        self as xplm_sys::XPLMCoordinateSpace_t
    }
}

/// One object inside a multi-object instance, with a fixed offset and orientation
/// relative to the instance origin (requires `xplm440`).
///
/// Every object in an instance moves rigidly with it; these values say where this
/// object sits relative to the shared origin, and cannot change after creation -
/// make a different instance to move something independently.
#[cfg(feature = "xplm440")]
#[derive(Debug, Clone)]
pub struct InstanceObject {
    /// Shared, because one loaded object normally backs many instances.
    pub object: Rc<Object>,
    /// Where this object sits relative to the instance origin, in instance-local
    /// meters. Named `offset` rather than `position` because it is relative to that
    /// origin; the group's own place is the `DrawInfo::position` given to
    /// [`Instance::set_position`], which every object in the instance shares.
    pub offset: Vector3<f32>,
    /// Rotation relative to the instance, in degrees; [`EulerAngles`] gives the
    /// order the three compose in and the sign conventions (positive roll is right
    /// wing down).
    pub orientation: EulerAngles<f32>,
}

/// Everything [`Instance::new_ex`] needs (requires `xplm440`).
///
/// [`Default`] fills in the world coordinate space, the user aircraft and no
/// auto-shift, so a caller normally writes
/// `InstanceOptions { objects, datarefs, ..Default::default() }`: the two lists
/// are the only fields with no sensible default. An empty `objects` is legal to
/// construct but [`Instance::new_ex`] rejects it.
#[cfg(feature = "xplm440")]
#[derive(Debug, Clone, Default)]
pub struct InstanceOptions {
    /// The objects to draw as one rigid group. At least one, or
    /// [`Error::EmptyObjectList`] is returned.
    pub objects: Vec<InstanceObject>,
    /// One dataref list shared by every object in the instance: the float block
    /// fills a single shared block for the whole group.
    pub datarefs: Rc<InstanceDatarefs>,
    /// How positions for this instance are interpreted.
    pub coordinate_space: CoordinateSpace,
    /// Aircraft index, 0 being the user aircraft. Only used by the two aircraft
    /// coordinate spaces.
    pub aircraft_index: i32,
    /// Keep the instance pinned when the simulator's local coordinate system
    /// shifts, so a static instance does not have to be moved by the plugin.
    /// Ignored for non-world coordinate spaces.
    pub auto_shift: bool,
}

/// A registered object (or group of objects) that X-Plane draws, positioned by
/// [`Instance::set_position`].
///
/// Destroying the instance (dropping this value) is the only way to unregister it;
/// the object references and the dataref set it holds are released after that, so
/// an instance can never outlive either.
///
/// Not `Send` or `Sync`: it stores a raw SDK handle and `Rc`s, and all instancing
/// calls are main-thread only.
#[derive(Debug)]
pub struct Instance {
    /// Never null: both constructors reject a null handle.
    handle: xplm_sys::XPLMInstanceRef,
    /// Held until *after* `XPLMDestroyInstance`, which `Drop` guarantees by
    /// running before any field is released. One entry for [`Instance::new`], one
    /// per object for `Instance::new_ex` (xplm440); never empty.
    objects: Vec<Rc<Object>>,
    datarefs: Rc<InstanceDatarefs>,
    // Debug-build guard: this handle's release must run on the thread that
    // created it. See `internal::SameThread`.
    created_on: SameThread,
}

impl Instance {
    /// Register `object` for instanced drawing, driven by `datarefs`.
    ///
    /// The instance keeps a strong reference to both: to the object, because
    /// `XPLMInstance.h` is ambiguous about whether it takes a reference of its own
    /// (see the note in the module docs of [`crate::scenery`]) and holding one is
    /// correct under either reading, and to the dataref set, so the layout of the
    /// float block can be checked and reported for the instance's whole life. The
    /// caller may drop its own handles at any point.
    ///
    /// # Errors
    ///
    /// [`Error::CreateFailed`] when the simulator refuses the registration, which
    /// the SDK attributes to an object that is not fully loaded or datarefs that
    /// were not registered before the object was loaded.
    pub fn new(object: Rc<Object>, datarefs: Rc<InstanceDatarefs>) -> Result<Self, Error> {
        let mut pointers = datarefs.as_null_terminated();
        let handle =
            unsafe { xplm_sys::XPLMCreateInstance(object.as_raw(), pointers.as_mut_ptr()) };
        if handle.is_null() {
            return Err(Error::CreateFailed);
        }
        Ok(Instance {
            handle,
            objects: vec![object],
            datarefs,
            created_on: SameThread::capture(),
        })
    }

    /// Register a rigid group of objects as one instance, choosing the coordinate
    /// space and auto-shift behavior up front (requires `xplm440`).
    ///
    /// A strict superset of [`Instance::new`]: the same rules apply to every
    /// object, and the dataref list is shared by the whole group, so the float
    /// block fills one shared block for all of them.
    #[cfg(feature = "xplm440")]
    pub fn new_ex(options: &InstanceOptions) -> Result<Self, Error> {
        if options.objects.is_empty() {
            return Err(Error::EmptyObjectList);
        }

        // Written field-by-field rather than zeroed, so a field added to
        // XPLMInstanceObject_t or XPLMCreateInstance_t by a future SDK breaks the
        // build loudly instead of being silently skipped.
        let objects: Vec<xplm_sys::XPLMInstanceObject_t> = options
            .objects
            .iter()
            .map(|entry| xplm_sys::XPLMInstanceObject_t {
                object: entry.object.as_raw(),
                x: entry.offset.x,
                y: entry.offset.y,
                z: entry.offset.z,
                pitch: entry.orientation.pitch,
                heading: entry.orientation.heading,
                roll: entry.orientation.roll,
            })
            .collect();
        let mut pointers = options.datarefs.as_null_terminated();
        let params = xplm_sys::XPLMCreateInstance_t {
            structSize: std::mem::size_of::<xplm_sys::XPLMCreateInstance_t>() as c_int,
            objects: objects.as_ptr(),
            objectCount: objects.len() as c_int,
            datarefs: pointers.as_mut_ptr(),
            coordinateSpace: options.coordinate_space.as_xplm(),
            aircraftIndex: options.aircraft_index,
            autoShift: c_int::from(options.auto_shift),
        };

        let handle = unsafe { xplm_sys::XPLMCreateInstanceEx(&params) };
        if handle.is_null() {
            return Err(Error::CreateFailed);
        }
        Ok(Instance {
            handle,
            objects: options
                .objects
                .iter()
                .map(|entry| entry.object.clone())
                .collect(),
            datarefs: Rc::clone(&options.datarefs),
            created_on: SameThread::capture(),
        })
    }

    /// The objects this instance draws: exactly one for an instance built by
    /// [`Instance::new`], one per entry for `Instance::new_ex` (xplm440). Shared
    /// handles, ready to be handed to another [`Instance::new`].
    pub fn objects(&self) -> Vec<Rc<Object>> {
        self.objects.clone()
    }

    /// The single object this instance draws, or `None` for a multi-object
    /// instance built by `Instance::new_ex` (xplm440), where no one object
    /// identifies it - see [`Instance::objects`].
    pub fn object(&self) -> Option<Rc<Object>> {
        match self.objects.as_slice() {
            [only] => Some(Rc::clone(only)),
            _ => None,
        }
    }

    /// The dataref set whose order defines this instance's float block. Shared,
    /// not copied, so `Rc::ptr_eq(&a.datarefs(), &b.datarefs())` tells you two
    /// instances agree on the layout.
    pub fn datarefs(&self) -> Rc<InstanceDatarefs> {
        Rc::clone(&self.datarefs)
    }

    /// Move the instance and push its dataref values.
    ///
    /// `pos` is where it goes and how it is turned, in the same local meters and
    /// degrees as every other pose in the crate - see [`DrawInfo`].
    ///
    /// `data` must hold exactly one float per registered dataref, in the
    /// registration order reported by [`Instance::datarefs`];
    /// [`InstanceDatarefs::block`] builds one.
    ///
    /// # Call site
    ///
    /// Call this from a flight-loop or UI callback. **Never** from a drawing
    /// callback: the SDK warns that doing so can have undefined consequences, and
    /// needing no drawing callback is the entire reason this API exists.
    ///
    /// # Errors
    ///
    /// [`Error::DataLenMismatch`] when `data`'s length differs from the registered
    /// count, which would make the simulator read past the end of the block.
    pub fn set_position(&mut self, pos: &DrawInfo, data: &[f32]) -> Result<(), Error> {
        self.check_data_len(data)?;
        let raw = xplm_sys::XPLMDrawInfo_t::from(*pos);
        unsafe {
            xplm_sys::XPLMInstanceSetPosition(self.handle, &raw, data_pointer(data));
        }
        Ok(())
    }

    /// [`Instance::set_position`] with a double-precision pose (requires
    /// `xplm420`). The dataref block stays single-precision, as the SDK declares
    /// it.
    #[cfg(feature = "xplm420")]
    pub fn set_position_double(
        &mut self,
        pos: &crate::scenery::DrawInfoDouble,
        data: &[f32],
    ) -> Result<(), Error> {
        self.check_data_len(data)?;
        let raw = xplm_sys::XPLMDrawInfoDouble_t::from(*pos);
        unsafe {
            xplm_sys::XPLMInstanceSetPositionDouble(self.handle, &raw, data_pointer(data));
        }
        Ok(())
    }

    /// Tell X-Plane to move this instance whenever the simulator's local
    /// coordinate system shifts, so a static instance does not have to be moved by
    /// the plugin (requires `xplm420`).
    ///
    /// Enabling this is independent of the coordinate space, but it only has an
    /// effect while the instance is in world space; `Instance::set_coordinate_space`
    /// (xplm440) is what moves an instance between spaces.
    #[cfg(feature = "xplm420")]
    pub fn set_auto_shift(&mut self) {
        unsafe { xplm_sys::XPLMInstanceSetAutoShift(self.handle) };
    }

    /// Reinterpret this instance's positions in another coordinate space, without
    /// moving it visually: X-Plane re-expresses the current world location in the
    /// new space, so the object stays put and then tracks its new parent (requires
    /// `xplm440`).
    ///
    /// Afterwards the numbers you pass to [`Instance::set_position`] must be
    /// correct *for the new space* - pushing the old space's values again moves
    /// the object. `aircraft_index` is used only by the two aircraft spaces, 0
    /// being the user aircraft, and this does not turn auto-shift off (it merely
    /// stops having an effect outside world space).
    #[cfg(feature = "xplm440")]
    pub fn set_coordinate_space(&mut self, space: CoordinateSpace, aircraft_index: i32) {
        unsafe {
            xplm_sys::XPLMInstanceSetCoordinateSpace(self.handle, space.as_xplm(), aircraft_index)
        };
    }

    fn check_data_len(&self, data: &[f32]) -> Result<(), Error> {
        let want = self.datarefs.len();
        if data.len() != want {
            return Err(Error::DataLenMismatch {
                data: data.len(),
                want,
            });
        }
        Ok(())
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        // Runs before any field is dropped, which is what keeps the object
        // references alive across `XPLMDestroyInstance` - the SDK says both "you
        // are still responsible for releasing the OBJ ref" and that the instance
        // "will maintain its own reference", and this ordering is sound under
        // either.
        self.created_on
            .assert_same("instance::Instance (XPLMDestroyInstance)");
        unsafe { xplm_sys::XPLMDestroyInstance(self.handle) };
    }
}

/// `data` as the SDK wants it: always a valid pointer.
///
/// An empty Rust slice has a dangling (aligned but never allocated) pointer, and
/// the SDK records a bug in releases before 11.50 where `XPLMInstanceSetPosition`
/// dereferences `data` even when no dataref is registered, so hand it a real float
/// in that case. The value is never read on a simulator without that bug.
fn data_pointer(data: &[f32]) -> *const f32 {
    const UNUSED: [f32; 1] = [0.0];
    if data.is_empty() {
        UNUSED.as_ptr()
    } else {
        data.as_ptr()
    }
}

/// Why an instancing operation could not be carried out.
#[derive(thiserror::Error, Debug)]
pub enum Error {
    /// The simulator refused to create the instance. The SDK attributes this to an
    /// object that is not fully loaded yet, or to custom datarefs that were not
    /// registered before the object was loaded - see [`crate::data::owned`] and
    /// [`crate::data::dynamic`], noting that those handles unregister the dataref
    /// when they are dropped.
    #[error(
        "the simulator would not create the instance (object fully loaded? \
         custom datarefs registered before loading?)"
    )]
    CreateFailed,

    /// The float block does not match the registered datarefs, which would make
    /// the simulator read past the end of it.
    #[error("position data length {data} != registered datarefs {want}")]
    DataLenMismatch { data: usize, want: usize },

    /// A multi-object instance was asked for with no objects (requires `xplm440`).
    #[cfg(feature = "xplm440")]
    #[error("an instance needs at least one object")]
    EmptyObjectList,
}

#[cfg(test)]
#[allow(non_snake_case)]
mod tests {
    use super::*;
    // `super` imports these only for the 4.4.0 API, and the pose tests below need
    // them on every rung.
    use crate::geometry::{EulerAngles, Vector3};
    use std::ffi::CStr;
    // `super`'s own `c_int` import is feature-gated, so the test harness needs its
    // own regardless of the rung.
    use std::os::raw::c_void;
    use std::os::raw::{c_char, c_int};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Mutex, MutexGuard};

    // ---- FFI stubs -------------------------------------------------------
    // Definitions for the XPLM symbols this module references, so the test
    // binary links; behavior is scripted through the statics below. These are
    // process-wide and cargo runs tests in parallel, so every stub-touching test
    // holds `serialized()`, locks are poison-tolerant, and the stubs *record*
    // rather than assert: a panic inside an `extern "C"` function aborts the
    // whole test binary instead of failing one test.
    //
    // `Object`'s own load/unload stubs live in `scenery`'s test module and are
    // part of the same test binary, so a test-only `Object` created here reaches
    // them harmlessly (they only count and record). That is why `XPLMLoadObject`
    // and `XPLMUnloadObject` are deliberately *not* defined again below: a second
    // `#[no_mangle]` definition of either would fail to link.

    static STUB_LOCK: Mutex<()> = Mutex::new(());
    static CREATE_CALLS: AtomicUsize = AtomicUsize::new(0);
    static DESTROY_CALLS: AtomicUsize = AtomicUsize::new(0);
    static SET_POSITION_CALLS: AtomicUsize = AtomicUsize::new(0);
    static FAIL_NEXT_CREATE: AtomicBool = AtomicBool::new(false);
    /// Whether the last create call received a null dataref array pointer. The SDK
    /// forbids that even for an empty set, so this must stay `false`.
    static LAST_ARRAY_NULL: AtomicBool = AtomicBool::new(false);
    /// Whether the last `XPLMInstanceSetPosition` received a null float block.
    static LAST_DATA_NULL: AtomicBool = AtomicBool::new(false);
    /// How many floats the stub may read from the block pointer; the callback has
    /// no way to learn the length otherwise, so the test scripts it.
    static DATA_LEN_HINT: AtomicUsize = AtomicUsize::new(0);
    /// The dataref ids handed to the last create call, in array order.
    static LAST_DATAREFS: Mutex<Vec<String>> = Mutex::new(Vec::new());
    /// The `XPLMDrawInfo_t` the last position call received.
    static LAST_POSE: Mutex<Option<Pose>> = Mutex::new(None);
    /// The float block the last position call received.
    static LAST_DATA: Mutex<Vec<f32>> = Mutex::new(Vec::new());
    /// Handle returned by the last successful create, and the object it named.
    static LAST_CREATED_HANDLE: Mutex<Option<usize>> = Mutex::new(None);
    static LAST_CREATE_OBJECT: Mutex<Option<usize>> = Mutex::new(None);
    /// Instance handles passed to `XPLMDestroyInstance`, in call order.
    static DESTROYED: Mutex<Vec<usize>> = Mutex::new(Vec::new());

    /// The pose fields the stub saw, so the C marshaling can be asserted.
    #[derive(Debug, Copy, Clone, PartialEq)]
    struct Pose {
        struct_size: c_int,
        x: f32,
        y: f32,
        z: f32,
        pitch: f32,
        heading: f32,
        roll: f32,
    }

    #[cfg(feature = "xplm420")]
    static SET_AUTO_SHIFT_CALLS: AtomicUsize = AtomicUsize::new(0);
    #[cfg(feature = "xplm420")]
    /// `structSize` plus `(x, y, z, pitch, heading, roll)` of the double pose.
    static LAST_POSE_DOUBLE: Mutex<Option<(c_int, [f64; 6])>> = Mutex::new(None);

    #[cfg(feature = "xplm440")]
    static CREATE_EX_CALLS: AtomicUsize = AtomicUsize::new(0);
    #[cfg(feature = "xplm440")]
    static SET_SPACE_CALLS: AtomicUsize = AtomicUsize::new(0);
    #[cfg(feature = "xplm440")]
    static LAST_EX: Mutex<Option<ExCall>> = Mutex::new(None);
    #[cfg(feature = "xplm440")]
    /// `(space, aircraft_index)` handed to the last `XPLMInstanceSetCoordinateSpace`.
    static LAST_SPACE: Mutex<Option<(i32, i32)>> = Mutex::new(None);

    /// Everything the stub saw at the `XPLMCreateInstanceEx` boundary.
    #[cfg(feature = "xplm440")]
    #[derive(Debug, Clone, PartialEq)]
    struct ExCall {
        struct_size: c_int,
        objects: Vec<ExObject>,
        datarefs: Vec<String>,
        object_count: c_int,
        coordinate_space: xplm_sys::XPLMCoordinateSpace_t,
        aircraft_index: c_int,
        auto_shift: c_int,
    }

    /// One flattened `XPLMInstanceObject_t`.
    #[cfg(feature = "xplm440")]
    #[derive(Debug, Clone, PartialEq)]
    struct ExObject {
        object: usize,
        x: f32,
        y: f32,
        z: f32,
        pitch: f32,
        heading: f32,
        roll: f32,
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

    /// Takes a copy of a recorded `Option`; every recorded value here is `Copy`.
    fn copied<T: Copy>(mutex: &'static Mutex<Option<T>>) -> Option<T> {
        *record(mutex)
    }

    /// Distinct leaked one-byte allocations used as fake handles; never
    /// dereferenced.
    fn fake_handle() -> *mut c_void {
        let leaked: *mut u8 = Box::leak(Box::new(0u8));
        leaked.cast::<c_void>()
    }

    fn creates() -> usize {
        CREATE_CALLS.load(Ordering::SeqCst)
    }

    fn destroys() -> usize {
        DESTROY_CALLS.load(Ordering::SeqCst)
    }

    fn set_positions() -> usize {
        SET_POSITION_CALLS.load(Ordering::SeqCst)
    }

    #[cfg(feature = "xplm440")]
    fn create_exes() -> usize {
        CREATE_EX_CALLS.load(Ordering::SeqCst)
    }

    /// Clears recorded state. Counters keep accumulating process-wide, which is
    /// why tests assert against [`creates`]-style snapshots rather than absolutes.
    fn reset() {
        FAIL_NEXT_CREATE.store(false, Ordering::SeqCst);
        LAST_ARRAY_NULL.store(false, Ordering::SeqCst);
        LAST_DATA_NULL.store(false, Ordering::SeqCst);
        DATA_LEN_HINT.store(0, Ordering::SeqCst);
        *record(&LAST_DATAREFS) = Vec::new();
        *record(&LAST_POSE) = None;
        *record(&LAST_DATA) = Vec::new();
        *record(&LAST_CREATED_HANDLE) = None;
        *record(&LAST_CREATE_OBJECT) = None;
        record(&DESTROYED).clear();
        #[cfg(feature = "xplm420")]
        {
            *record(&LAST_POSE_DOUBLE) = None;
        }
        #[cfg(feature = "xplm440")]
        {
            *record(&LAST_EX) = None;
            *record(&LAST_SPACE) = None;
        }
    }

    /// An `Object` that never went through the loader, plus its handle address.
    fn test_object() -> (Rc<Object>, usize) {
        let handle = fake_handle();
        let object = Rc::new(Object::from_raw_for_test(handle, "Objects/test.obj"));
        (object, handle as usize)
    }

    /// Walks a NULL-terminated `char const*[]` into owned strings, reporting a
    /// null array pointer separately (which the SDK forbids).
    unsafe fn decode_array(array: *mut *const c_char) -> Vec<String> {
        let mut names = Vec::new();
        if array.is_null() {
            return names;
        }
        let mut cursor = array;
        loop {
            let item = unsafe { *cursor };
            if item.is_null() {
                break;
            }
            names.push(
                unsafe { CStr::from_ptr(item) }
                    .to_string_lossy()
                    .into_owned(),
            );
            cursor = unsafe { cursor.add(1) };
        }
        names
    }

    #[no_mangle]
    pub unsafe extern "C" fn XPLMCreateInstance(
        obj: xplm_sys::XPLMObjectRef,
        datarefs: *mut *const c_char,
    ) -> xplm_sys::XPLMInstanceRef {
        CREATE_CALLS.fetch_add(1, Ordering::SeqCst);
        *record(&LAST_CREATE_OBJECT) = Some(obj as usize);
        LAST_ARRAY_NULL.store(datarefs.is_null(), Ordering::SeqCst);
        *record(&LAST_DATAREFS) = unsafe { decode_array(datarefs) };
        if FAIL_NEXT_CREATE.swap(false, Ordering::SeqCst) {
            return std::ptr::null_mut();
        }
        let handle = fake_handle();
        *record(&LAST_CREATED_HANDLE) = Some(handle as usize);
        handle
    }

    #[no_mangle]
    pub unsafe extern "C" fn XPLMDestroyInstance(instance: xplm_sys::XPLMInstanceRef) {
        DESTROY_CALLS.fetch_add(1, Ordering::SeqCst);
        record(&DESTROYED).push(instance as usize);
    }

    #[no_mangle]
    pub unsafe extern "C" fn XPLMInstanceSetPosition(
        _instance: xplm_sys::XPLMInstanceRef,
        new_position: *const xplm_sys::XPLMDrawInfo_t,
        data: *const f32,
    ) {
        SET_POSITION_CALLS.fetch_add(1, Ordering::SeqCst);
        LAST_DATA_NULL.store(data.is_null(), Ordering::SeqCst);
        if !new_position.is_null() {
            let raw = unsafe { &*new_position };
            *record(&LAST_POSE) = Some(Pose {
                struct_size: raw.structSize,
                x: raw.x,
                y: raw.y,
                z: raw.z,
                pitch: raw.pitch,
                heading: raw.heading,
                roll: raw.roll,
            });
        }
        let hint = DATA_LEN_HINT.load(Ordering::SeqCst);
        if hint > 0 && !data.is_null() {
            let block = unsafe { std::slice::from_raw_parts(data, hint) };
            *record(&LAST_DATA) = block.to_vec();
        }
    }

    #[cfg(feature = "xplm420")]
    #[no_mangle]
    pub unsafe extern "C" fn XPLMInstanceSetPositionDouble(
        _instance: xplm_sys::XPLMInstanceRef,
        new_position: *const xplm_sys::XPLMDrawInfoDouble_t,
        data: *const f32,
    ) {
        SET_POSITION_CALLS.fetch_add(1, Ordering::SeqCst);
        LAST_DATA_NULL.store(data.is_null(), Ordering::SeqCst);
        let hint = DATA_LEN_HINT.load(Ordering::SeqCst);
        if hint > 0 && !data.is_null() {
            let block = unsafe { std::slice::from_raw_parts(data, hint) };
            *record(&LAST_DATA) = block.to_vec();
        }
        if !new_position.is_null() {
            let raw = unsafe { &*new_position };
            *record(&LAST_POSE_DOUBLE) = Some((
                raw.structSize,
                [raw.x, raw.y, raw.z, raw.pitch, raw.heading, raw.roll],
            ));
        }
    }

    #[cfg(feature = "xplm420")]
    #[no_mangle]
    pub unsafe extern "C" fn XPLMInstanceSetAutoShift(_instance: xplm_sys::XPLMInstanceRef) {
        SET_AUTO_SHIFT_CALLS.fetch_add(1, Ordering::SeqCst);
    }

    #[cfg(feature = "xplm440")]
    #[no_mangle]
    pub unsafe extern "C" fn XPLMCreateInstanceEx(
        in_params: *const xplm_sys::XPLMCreateInstance_t,
    ) -> xplm_sys::XPLMInstanceRef {
        CREATE_EX_CALLS.fetch_add(1, Ordering::SeqCst);
        if in_params.is_null() {
            return std::ptr::null_mut();
        }
        let params = unsafe { &*in_params };
        LAST_ARRAY_NULL.store(params.datarefs.is_null(), Ordering::SeqCst);
        let objects = if params.objects.is_null() || params.objectCount <= 0 {
            Vec::new()
        } else {
            let entries =
                unsafe { std::slice::from_raw_parts(params.objects, params.objectCount as usize) };
            entries
                .iter()
                .map(|entry| ExObject {
                    object: entry.object as usize,
                    x: entry.x,
                    y: entry.y,
                    z: entry.z,
                    pitch: entry.pitch,
                    heading: entry.heading,
                    roll: entry.roll,
                })
                .collect()
        };
        *record(&LAST_EX) = Some(ExCall {
            struct_size: params.structSize,
            object_count: params.objectCount,
            objects,
            datarefs: unsafe { decode_array(params.datarefs) },
            coordinate_space: params.coordinateSpace,
            aircraft_index: params.aircraftIndex,
            auto_shift: params.autoShift,
        });
        if FAIL_NEXT_CREATE.swap(false, Ordering::SeqCst) {
            return std::ptr::null_mut();
        }
        let handle = fake_handle();
        *record(&LAST_CREATED_HANDLE) = Some(handle as usize);
        handle
    }

    #[cfg(feature = "xplm440")]
    #[no_mangle]
    pub unsafe extern "C" fn XPLMInstanceSetCoordinateSpace(
        _instance: xplm_sys::XPLMInstanceRef,
        space: xplm_sys::XPLMCoordinateSpace_t,
        aircraft_index: c_int,
    ) {
        SET_SPACE_CALLS.fetch_add(1, Ordering::SeqCst);
        *record(&LAST_SPACE) = Some((space, aircraft_index));
    }

    // ---- InstanceDatarefs -------------------------------------------------

    #[test]
    fn datarefs_are_built_from_any_iterator() {
        let from_array = InstanceDatarefs::new(["sim/peX", "sim/peY"]).unwrap();
        let owned = vec!["sim/peX".to_string(), "sim/peY".to_string()];
        let from_strings = InstanceDatarefs::new(owned.clone()).unwrap();
        let names = ["sim/peX", "sim/peY"];
        let from_iterator = InstanceDatarefs::new(names.iter().copied()).unwrap();
        // `&String` items: the bound is `AsRef<str>`, and a caller holding owned
        // strings passes references to them rather than giving them up.
        let from_borrowed = InstanceDatarefs::new(owned.iter()).unwrap();
        let trimmed =
            InstanceDatarefs::new([" sim/peX ", " sim/peY "].iter().map(|id| id.trim())).unwrap();

        // Same ids in the same order, whatever the input shape - and the order is
        // the caller's, since it *is* the float block layout.
        for built in [&from_strings, &from_iterator, &from_borrowed, &trimmed] {
            assert_eq!(&from_array, built);
            assert_eq!(built.iter().collect::<Vec<_>>(), vec!["sim/peX", "sim/peY"]);
        }
    }

    #[test]
    fn datarefs_reject_an_interior_nul_and_report_the_index() {
        let error = InstanceDatarefs::new(["sim/ok", "bad\0id", "sim/also_ok"])
            .expect_err("a NUL byte must be rejected");
        match error {
            InstanceDatarefsError::InteriorNul { index, .. } => assert_eq!(index, 1),
        }

        // The first offender wins, and a clean set still succeeds afterwards.
        match InstanceDatarefs::new(["bad\0id", "sim/ok"]).err().unwrap() {
            InstanceDatarefsError::InteriorNul { index, .. } => assert_eq!(index, 0),
        }
        assert!(InstanceDatarefs::new(["sim/ok"]).is_ok());
    }

    #[test]
    fn dataref_slots_follow_registration_order() {
        let refs = InstanceDatarefs::new(["sim/a", "sim/b", "sim/a"]).unwrap();
        assert_eq!(refs.index_of("sim/a"), Some(0));
        assert_eq!(refs.index_of("sim/b"), Some(1));
        assert_eq!(refs.index_of("sim/missing"), None);

        // A zero-filled block of exactly the length `set_position` requires.
        assert_eq!(refs.block(), vec![0.0, 0.0, 0.0]);

        // Duplicates are kept as given: they are two independent slots.
        assert_eq!(refs.len(), 3);
        assert_eq!(
            refs.iter().collect::<Vec<_>>(),
            vec!["sim/a", "sim/b", "sim/a"]
        );
    }

    #[test]
    fn an_empty_set_is_a_legal_registration_with_a_non_null_array() {
        let _guard = serialized();
        reset();

        let refs = InstanceDatarefs::default();
        assert!(refs.is_empty());
        assert_eq!(refs.len(), 0);
        assert!(refs.block().is_empty());

        let (object, _handle) = test_object();
        let before = creates();
        let instance = Instance::new(object, Rc::new(refs)).expect("empty set is legal");
        assert_eq!(creates() - before, 1);

        // `XPLMCreateInstance` forbids a null array pointer: an empty set has to
        // arrive as a one-element array holding only the terminating null.
        assert!(!LAST_ARRAY_NULL.load(Ordering::SeqCst));
        assert!(record(&LAST_DATAREFS).is_empty());
        drop(instance);
    }

    // ---- Instance creation and lifetime -----------------------------------

    #[test]
    fn creation_forwards_the_object_and_the_datarefs_in_order() {
        let _guard = serialized();
        reset();

        let (object, handle) = test_object();
        let refs = Rc::new(InstanceDatarefs::new(["sim/peX", "sim/peY", "sim/peZ"]).unwrap());
        let before = creates();
        let instance = Instance::new(Rc::clone(&object), Rc::clone(&refs)).unwrap();

        assert_eq!(creates() - before, 1);
        assert_eq!(*record(&LAST_CREATE_OBJECT), Some(handle));
        assert!(copied(&LAST_CREATED_HANDLE).is_some());
        assert!(!LAST_ARRAY_NULL.load(Ordering::SeqCst));
        assert_eq!(
            *record(&LAST_DATAREFS),
            vec!["sim/peX", "sim/peY", "sim/peZ"]
        );
        drop(instance);
    }

    #[test]
    fn a_refused_creation_reports_an_error_and_registers_nothing() {
        let _guard = serialized();
        reset();

        let (object, _handle) = test_object();
        FAIL_NEXT_CREATE.store(true, Ordering::SeqCst);
        let before_create = creates();
        let before_destroy = destroys();

        let error = Instance::new(object, Rc::new(InstanceDatarefs::default()))
            .expect_err("a null return must be an error");
        assert!(matches!(error, Error::CreateFailed));
        assert_eq!(creates() - before_create, 1);
        // A failed creation must not schedule a destroy for a handle that does
        // not exist: `Instance` is never built, so `Drop` never runs.
        assert_eq!(destroys() - before_destroy, 0);
    }

    #[test]
    fn dropping_an_instance_destroys_it_exactly_once() {
        let _guard = serialized();
        reset();

        let (object, _handle) = test_object();
        let before = destroys();
        let instance = Instance::new(object, Rc::new(InstanceDatarefs::default())).unwrap();
        let handle = copied(&LAST_CREATED_HANDLE).expect("stub recorded the handle");

        drop(instance);
        assert_eq!(destroys() - before, 1);
        assert_eq!(*record(&DESTROYED), vec![handle]);
    }

    #[test]
    fn the_instance_holds_its_own_object_and_dataref_references() {
        let _guard = serialized();
        reset();

        let (object, _handle) = test_object();
        let refs = Rc::new(InstanceDatarefs::new(["sim/a"]).unwrap());

        // ours + the instance's
        let instance = Instance::new(Rc::clone(&object), Rc::clone(&refs)).unwrap();
        assert_eq!(Rc::strong_count(&object), 2);
        assert_eq!(Rc::strong_count(&refs), 2);

        // The getters hand back shared handles, so a caller can reuse them and
        // they address the same storage.
        let from_instance = instance.object().expect("a single-object instance");
        assert!(Rc::ptr_eq(&from_instance, &object));
        assert!(Rc::ptr_eq(&instance.datarefs(), &refs));
        assert_eq!(Rc::strong_count(&object), 3);

        drop(instance);
        // Still alive through the caller's handles, and only then released.
        assert_eq!(Rc::strong_count(&object), 2);
        assert!(Rc::ptr_eq(&from_instance, &object));
    }

    #[test]
    fn handles_taken_from_an_instance_can_build_another_one() {
        let _guard = serialized();
        reset();

        let (object, _handle) = test_object();
        let refs = Rc::new(InstanceDatarefs::new(["sim/a", "sim/b"]).unwrap());
        let first = Instance::new(Rc::clone(&object), Rc::clone(&refs)).unwrap();

        let before = creates();
        // The prototype -> spawn loop idiom: parts come out of the first
        // instance, no `Object` load happens (the crate's loader was never
        // called), and both instances share one schema.
        let second = Instance::new(first.object().unwrap(), first.datarefs()).unwrap();
        assert_eq!(creates() - before, 1);
        assert!(Rc::ptr_eq(&first.datarefs(), &second.datarefs()));
        assert!(Rc::ptr_eq(
            &first.object().unwrap(),
            &second.object().unwrap()
        ));

        // Releasing the caller's handles leaves both instances usable.
        drop(object);
        drop(refs);
        assert_eq!(Rc::strong_count(&first.object().unwrap()), 3);
        drop(second);
        drop(first);
    }

    #[test]
    fn a_held_handle_survives_a_mutable_call() {
        let _guard = serialized();
        reset();

        let (object, _handle) = test_object();
        let refs = Rc::new(InstanceDatarefs::new(["sim/a"]).unwrap());
        let mut instance = Instance::new(object, Rc::clone(&refs)).unwrap();

        // The reason the getters return `Rc` rather than `&`: this is the normal
        // loop shape, and a borrowed schema could not be held across the
        // `&mut self` call below.
        let schema = instance.datarefs();
        let pose = DrawInfo::default();
        instance.set_position(&pose, &schema.block()).unwrap();
        assert_eq!(schema.len(), 1);
        assert_eq!(schema.index_of("sim/a"), Some(0));

        let held_object = instance.object().unwrap();
        instance.set_position(&pose, &[1.0]).unwrap();
        assert_eq!(held_object.path(), "Objects/test.obj");
        drop(instance);
    }

    // ---- Position and data ------------------------------------------------

    #[test]
    fn set_position_marshals_the_pose_and_the_float_block() {
        let _guard = serialized();
        reset();

        let (object, _handle) = test_object();
        let refs = Rc::new(InstanceDatarefs::new(["sim/a", "sim/b"]).unwrap());
        let mut instance = Instance::new(object, refs).unwrap();
        DATA_LEN_HINT.store(2, Ordering::SeqCst);

        // Distinct per component, and `EulerAngles` is (heading, pitch, roll) while
        // `XPLMDrawInfo_t` is (pitch, heading, roll): the marshaling has to reorder
        // them, not just copy six floats.
        let pose = DrawInfo::new(
            Vector3::new(1.5, -2.5, 3.5),
            EulerAngles::new(90.5, 4.5, -6.5),
        );
        let before = set_positions();
        instance.set_position(&pose, &[7.0, -3.0]).unwrap();

        assert_eq!(set_positions() - before, 1);
        assert_eq!(
            *record(&LAST_POSE),
            Some(Pose {
                struct_size: std::mem::size_of::<xplm_sys::XPLMDrawInfo_t>() as c_int,
                x: 1.5,
                y: -2.5,
                z: 3.5,
                pitch: 4.5,
                heading: 90.5,
                roll: -6.5,
            })
        );
        // The block arrives intact, in the caller's order.
        assert_eq!(*record(&LAST_DATA), vec![7.0, -3.0]);
        assert!(!LAST_DATA_NULL.load(Ordering::SeqCst));
        drop(instance);
    }

    #[test]
    fn set_position_rejects_a_block_that_does_not_match_the_schema() {
        let _guard = serialized();
        reset();

        let (object, _handle) = test_object();
        let refs = Rc::new(InstanceDatarefs::new(["sim/a", "sim/b"]).unwrap());
        let mut instance = Instance::new(object, refs).unwrap();
        let before = set_positions();

        let error = instance
            .set_position(&DrawInfo::default(), &[1.0])
            .expect_err("one float for two datarefs must be rejected");
        assert_eq!(
            error.to_string(),
            "position data length 1 != registered datarefs 2"
        );

        instance
            .set_position(&DrawInfo::default(), &[1.0, 2.0, 3.0])
            .expect_err("three floats for two datarefs must be rejected too");
        // Rejected locally, before the simulator could read past the block.
        assert_eq!(set_positions() - before, 0);
        drop(instance);
    }

    #[test]
    fn set_position_passes_a_real_pointer_for_an_empty_block() {
        let _guard = serialized();
        reset();

        let (object, _handle) = test_object();
        let mut instance = Instance::new(object, Rc::new(InstanceDatarefs::default())).unwrap();

        // An empty Rust slice has a dangling pointer, and the SDK documents a
        // pre-11.50 bug where the block is dereferenced even with no datarefs.
        let before = set_positions();
        instance.set_position(&DrawInfo::default(), &[]).unwrap();
        assert_eq!(set_positions() - before, 1);
        assert!(!LAST_DATA_NULL.load(Ordering::SeqCst));
        drop(instance);
    }

    #[cfg(feature = "xplm420")]
    #[test]
    fn set_position_double_marshals_the_double_pose() {
        let _guard = serialized();
        reset();

        let (object, _handle) = test_object();
        let refs = Rc::new(InstanceDatarefs::new(["sim/a"]).unwrap());
        let mut instance = Instance::new(object, refs).unwrap();
        DATA_LEN_HINT.store(1, Ordering::SeqCst);

        let pose = crate::scenery::DrawInfoDouble::new(
            Vector3::new(1.25, 2.5, -3.75),
            EulerAngles::new(359.5, 0.125, -0.5),
        );
        instance
            .set_position_double(&pose, &[9.0])
            .expect("the double-pose variant is xplm420");

        let recorded = record(&LAST_POSE_DOUBLE).expect("stub saw the pose");
        assert_eq!(
            recorded,
            (
                std::mem::size_of::<xplm_sys::XPLMDrawInfoDouble_t>() as c_int,
                [1.25, 2.5, -3.75, 0.125, 359.5, -0.5]
            )
        );
        assert_eq!(*record(&LAST_DATA), vec![9.0]);
        drop(instance);
    }

    #[cfg(feature = "xplm420")]
    #[test]
    fn set_auto_shift_forwards_the_handle() {
        let _guard = serialized();
        reset();

        let (object, _handle) = test_object();
        let mut instance = Instance::new(object, Rc::new(InstanceDatarefs::default())).unwrap();
        let handle = copied(&LAST_CREATED_HANDLE).unwrap();
        let before = SET_AUTO_SHIFT_CALLS.load(Ordering::SeqCst);

        instance.set_auto_shift();
        assert_eq!(SET_AUTO_SHIFT_CALLS.load(Ordering::SeqCst) - before, 1);
        assert_eq!(*record(&LAST_CREATED_HANDLE), Some(handle));
        drop(instance);
    }

    // ---- 4.4.0 multi-object instances -------------------------------------

    #[cfg(feature = "xplm440")]
    fn test_options(objects: Vec<InstanceObject>, refs: Rc<InstanceDatarefs>) -> InstanceOptions {
        InstanceOptions {
            objects,
            datarefs: refs,
            ..Default::default()
        }
    }

    #[cfg(feature = "xplm440")]
    #[test]
    fn new_ex_flattens_each_object_without_swapping_axes() {
        let _guard = serialized();
        reset();

        let (one, one_handle) = test_object();
        let (two, two_handle) = test_object();
        let refs = Rc::new(InstanceDatarefs::new(["sim/a"]).unwrap());
        let options = test_options(
            vec![
                InstanceObject {
                    object: one,
                    offset: Vector3::new(1.0, 2.0, 3.0),
                    // Named fields, because the point is which C field each value
                    // lands in; `EulerAngles`' own order is heading, pitch, roll.
                    orientation: EulerAngles {
                        heading: 5.0,
                        pitch: 4.0,
                        roll: 6.0,
                    },
                },
                InstanceObject {
                    object: two,
                    offset: Vector3::new(-1.0, -2.0, -3.0),
                    orientation: EulerAngles {
                        heading: -5.0,
                        pitch: -4.0,
                        roll: -6.0,
                    },
                },
            ],
            Rc::clone(&refs),
        );

        let instance = Instance::new_ex(&options).expect("two objects is a valid group");
        let call = (*record(&LAST_EX)).clone().expect("stub saw the call");
        assert_eq!(
            call.struct_size,
            std::mem::size_of::<xplm_sys::XPLMCreateInstance_t>() as c_int
        );
        assert_eq!(call.object_count, 2);
        // Every distinct value per axis: a pitch/roll or heading/roll swap in the
        // flattening cannot slip through.
        assert_eq!(
            call.objects,
            vec![
                ExObject {
                    object: one_handle,
                    x: 1.0,
                    y: 2.0,
                    z: 3.0,
                    pitch: 4.0,
                    heading: 5.0,
                    roll: 6.0,
                },
                ExObject {
                    object: two_handle,
                    x: -1.0,
                    y: -2.0,
                    z: -3.0,
                    pitch: -4.0,
                    heading: -5.0,
                    roll: -6.0,
                },
            ]
        );
        assert_eq!(call.datarefs, vec!["sim/a"]);
        assert!(!LAST_ARRAY_NULL.load(Ordering::SeqCst));
        drop(instance);
    }

    #[cfg(feature = "xplm440")]
    #[test]
    fn new_ex_forwards_the_coordinate_space_and_auto_shift() {
        let _guard = serialized();
        reset();

        let (object, _handle) = test_object();
        let refs = Rc::new(InstanceDatarefs::default());
        let mut options = test_options(
            vec![InstanceObject {
                object,
                offset: Vector3::default(),
                orientation: EulerAngles::default(),
            }],
            Rc::clone(&refs),
        );
        options.coordinate_space = CoordinateSpace::AircraftExterior;
        options.aircraft_index = 3;
        options.auto_shift = true;

        let instance = Instance::new_ex(&options).unwrap();
        let call = (*record(&LAST_EX)).clone().unwrap();
        assert_eq!(call.coordinate_space, 2);
        assert_eq!(call.aircraft_index, 3);
        assert_eq!(call.auto_shift, 1);
        // A single-entry group is still identified by one object.
        assert_eq!(instance.objects().len(), 1);
        assert!(instance.object().is_some());
        drop(instance);

        // The defaults are world space, the user aircraft, no auto-shift.
        let (object, _handle) = test_object();
        let instance = Instance::new_ex(&test_options(
            vec![InstanceObject {
                object,
                offset: Vector3::default(),
                orientation: EulerAngles::default(),
            }],
            refs,
        ))
        .unwrap();
        let call = (*record(&LAST_EX)).clone().unwrap();
        assert_eq!(call.coordinate_space, 0);
        assert_eq!(call.aircraft_index, 0);
        assert_eq!(call.auto_shift, 0);
        drop(instance);
    }

    #[cfg(feature = "xplm440")]
    #[test]
    fn new_ex_rejects_an_empty_object_list_before_the_sdk_call() {
        let _guard = serialized();
        reset();

        let options = test_options(Vec::new(), Rc::new(InstanceDatarefs::default()));
        let before = create_exes();

        let error = Instance::new_ex(&options).expect_err("no objects is invalid");
        assert!(matches!(error, Error::EmptyObjectList));
        assert_eq!(create_exes() - before, 0);
    }

    #[cfg(feature = "xplm440")]
    #[test]
    fn a_multi_object_instance_holds_every_object() {
        let _guard = serialized();
        reset();

        let (one, _one_handle) = test_object();
        let (two, _two_handle) = test_object();
        let refs = Rc::new(InstanceDatarefs::default());
        let options = test_options(
            vec![
                InstanceObject {
                    object: Rc::clone(&one),
                    offset: Vector3::default(),
                    orientation: EulerAngles::default(),
                },
                InstanceObject {
                    object: Rc::clone(&two),
                    offset: Vector3::default(),
                    orientation: EulerAngles::default(),
                },
            ],
            Rc::clone(&refs),
        );

        let instance = Instance::new_ex(&options).unwrap();
        drop(options);
        assert!(instance.object().is_none());
        let held = instance.objects();
        assert_eq!(held.len(), 2);
        assert!(Rc::ptr_eq(&held[0], &one) && Rc::ptr_eq(&held[1], &two));
        // ours + the instance's + the clone just handed out.
        assert_eq!(Rc::strong_count(&one), 3);

        let handle = copied(&LAST_CREATED_HANDLE).unwrap();
        let before = destroys();
        drop(instance);
        assert_eq!(destroys() - before, 1);
        assert_eq!(*record(&DESTROYED), vec![handle]);
    }

    #[cfg(feature = "xplm440")]
    #[test]
    fn set_coordinate_space_forwards_the_space_and_aircraft_index() {
        let _guard = serialized();
        reset();

        let (object, _handle) = test_object();
        let mut instance = Instance::new(object, Rc::new(InstanceDatarefs::default())).unwrap();
        let before = SET_SPACE_CALLS.load(Ordering::SeqCst);

        instance.set_coordinate_space(CoordinateSpace::Camera, 0);
        assert_eq!(SET_SPACE_CALLS.load(Ordering::SeqCst) - before, 1);
        assert_eq!(*record(&LAST_SPACE), Some((3, 0)));
        drop(instance);
    }

    #[cfg(feature = "xplm440")]
    #[test]
    fn world_space_is_the_default() {
        // The SDK's default is world space, and both `Default` derives here
        // agree with it: the enum's marker, and every `InstanceOptions` field's own
        // default. A new field whose default is not the SDK's would show up as a
        // changed value at the FFI boundary in
        // `new_ex_forwards_the_coordinate_space_and_auto_shift`, but pin the shape
        // directly too.
        assert_eq!(CoordinateSpace::default(), CoordinateSpace::World);

        let options = InstanceOptions::default();
        assert_eq!(options.coordinate_space, CoordinateSpace::World);
        assert_eq!(options.aircraft_index, 0);
        assert!(!options.auto_shift);
        assert!(options.objects.is_empty());
        assert!(options.datarefs.is_empty());
    }

    #[cfg(feature = "xplm440")]
    #[test]
    fn coordinate_space_matches_the_sdk_discriminants() {
        assert_eq!(
            CoordinateSpace::World.as_xplm(),
            xplm_sys::xplm_CoordSpace_World as xplm_sys::XPLMCoordinateSpace_t
        );
        assert_eq!(
            CoordinateSpace::AircraftInterior.as_xplm(),
            xplm_sys::xplm_CoordSpace_AircraftInterior as xplm_sys::XPLMCoordinateSpace_t
        );
        assert_eq!(
            CoordinateSpace::AircraftExterior.as_xplm(),
            xplm_sys::xplm_CoordSpace_AircraftExterior as xplm_sys::XPLMCoordinateSpace_t
        );
        assert_eq!(
            CoordinateSpace::Camera.as_xplm(),
            xplm_sys::xplm_CoordSpace_Camera as xplm_sys::XPLMCoordinateSpace_t
        );
    }
}
