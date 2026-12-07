extern crate xplm;

use std::rc::Rc;

use xplm::data::owned::OwnedData;
use xplm::data::ReadWrite;
use xplm::flight_loop::{FlightLoop, FlightLoopCallback, LoopState};
// Both are needed for a plain `DrawInfo`, not only for the 4.4.0 group below.
use xplm::geometry::{EulerAngles, Vector3};
#[cfg(feature = "xplm440")]
use xplm::instance::{CoordinateSpace, InstanceObject, InstanceOptions};
use xplm::instance::{Instance, InstanceDatarefs};
use xplm::plugin::{Plugin, PluginInfo};
use xplm::scenery::{self, DrawInfo, Object};
use xplm::{debugln, xplane_plugin};

/// Where to ask the scenery library for an object, as in the `scenery` example.
const LOOKUP_LATITUDE: f32 = 47.45;
const LOOKUP_LONGITUDE: f32 = -122.31;
const LOOKUP_VIRTUAL_PATH: &str = "/airport/objects/*";

/// The dataref id this example registers and feeds. A `.obj` would name it in one
/// of its `DATAPREF` entries; `xplm::data::owned` registers it and
/// `xplm::data::dynamic` does the same for a value computed on demand.
const CUSTOM_DATAREF: &str = "org.samcrow.xplm.example/instance_phase";

/// The ids registered with each instance, in the order that defines the float
/// block. A real plugin lists every id its object's `DATAPREF` entries read,
/// which can mix its own (registered first, as below) with simulator ones.
const DATAREFS: [&str; 1] = [CUSTOM_DATAREF];

/// How long to keep the instances registered, in flight-loop calls.
const ANIMATE_LOOPS: u32 = 300;

/// The instances, animated from the flight loop and unregistered when this
/// example stops.
struct InstanceWatcher {
    /// Retention only. Redundant while the instances are alive - each one keeps
    /// its own reference to this object - but holding a handle here also keeps the
    /// `.obj` resident across an instance teardown, until this watcher goes away.
    /// Underscored like `sound::SoundChannel`'s buffer, since nothing reads it.
    _object: Option<Rc<Object>>,
    instances: Vec<Instance>,
    /// Shared by both instances, so they cannot disagree about the float block.
    datarefs: Rc<InstanceDatarefs>,
    ticks: u32,
}

impl InstanceWatcher {
    /// One animation step: fill a block by dataref *name*, then move both
    /// instances. No drawing callback is involved anywhere - that is the point of
    /// the instancing API.
    fn tick(&mut self) {
        let Some(slot) = self.datarefs.index_of(CUSTOM_DATAREF) else {
            return;
        };

        // `block()` is exactly as long as `set_position` requires, so the only
        // thing left to decide is the values. Note what is *not* happening here:
        // the example never writes the dataref itself. That is now the
        // simulator's job - it applies each instance's value while drawing it,
        // which is exactly the per-frame plugin dataref traffic this API exists
        // to remove.
        let mut block = self.datarefs.block();
        block[slot] = (self.ticks as f32) * 0.1;

        // One pose for both instances, with the heading sweeping over time; each
        // instance gets its own offset from it below.
        let pose = DrawInfo::new(
            Vector3::new(0.0, 10.0, -50.0),
            EulerAngles::new((self.ticks as f32) * 2.0, 0.0, 0.0),
        );

        for (index, instance) in self.instances.iter_mut().enumerate() {
            // `set_position` is main-thread, in a callback, and must never be
            // called from a drawing callback.
            if let Err(e) = instance.set_position(&shifted(&pose, index), &block) {
                debugln!("[instance] Instance {} rejected its data: {}", index, e);
            }
        }
    }
}

impl FlightLoopCallback for InstanceWatcher {
    fn flight_loop(&mut self, state: &mut LoopState) {
        if self.instances.is_empty() {
            // Nothing registered (no library object, or the simulator refused);
            // no reason to keep waking up.
            state.deactivate();
            return;
        }

        #[cfg(feature = "xplm420")]
        if self.ticks == 0 {
            // A one-off: ask X-Plane to keep the instances pinned when the local
            // coordinate system shifts, so static ones never have to be moved.
            for instance in self.instances.iter_mut() {
                instance.set_auto_shift();
            }
        }

        self.tick();
        self.ticks += 1;

        if self.ticks >= ANIMATE_LOOPS {
            debugln!(
                "[instance] Unregistering {} instance(s).",
                self.instances.len()
            );
            // Dropping the instances is what calls `XPLMDestroyInstance`; the
            // `Object` is released when the last `Rc` to it goes away, which here
            // is when this watcher itself is dropped.
            self.instances.clear();
            state.deactivate();
            return;
        }
        state.call_next_loop();
    }
}

/// Offsets `pose` along Z, so the two instances sit apart from each other.
fn shifted(pose: &DrawInfo, index: usize) -> DrawInfo {
    let mut pose = *pose;
    pose.position.z -= 20.0 * index as f32;
    pose
}

struct InstancePlugin {
    _flight_loop: FlightLoop,
    /// Registered by `XPLMCreateInstanceEx` and left where it is: a rigid group
    /// drawn relative to the camera, needing no animation of its own (4.4.0).
    #[cfg(feature = "xplm440")]
    _camera_group: Option<Instance>,
    /// Declared last on purpose: fields drop in declaration order, so the flight
    /// loop (and with it every instance) is destroyed before this dataref is
    /// unregistered.
    _phase: Option<OwnedData<f32, ReadWrite>>,
}

impl Plugin for InstancePlugin {
    type Error = std::convert::Infallible;

    fn start() -> Result<Self, Self::Error> {
        // The SDK's ordering rule: a custom dataref must be registered before the
        // object that reads it is loaded, even though an instance supplies its
        // values. `OwnedData` unregisters again when it is dropped, so the handle
        // outlives the instances by way of the field order in `InstancePlugin`.
        let phase = match OwnedData::<f32, ReadWrite>::create(CUSTOM_DATAREF) {
            Err(e) => {
                debugln!("[instance] Could not register {}: {}", CUSTOM_DATAREF, e);
                None
            }
            Ok(registered) => Some(registered),
        };

        // A single dataref set, shared by every instance in this example. The ids
        // become owned C strings here, so nothing below has to keep `DATAREFS`
        // alive.
        let datarefs = Rc::new(
            InstanceDatarefs::new(DATAREFS.iter().copied())
                .expect("the ids above contain no NUL byte"),
        );

        // Find something to draw. Loading is synchronous here for brevity; it
        // blocks this thread, and `Object::load_async` is the right call for a
        // large object (see the `scenery` example).
        let candidate =
            match scenery::lookup_objects(LOOKUP_VIRTUAL_PATH, LOOKUP_LATITUDE, LOOKUP_LONGITUDE) {
                Err(e) => {
                    debugln!("[instance] Library lookup failed: {}", e);
                    None
                }
                Ok(paths) => paths.into_iter().find(|path| path.ends_with(".obj")),
            };

        let mut instances = Vec::new();
        let mut object = None;

        match candidate.map(|path| Object::load(&path)) {
            None => debugln!("[instance] No .obj offered by the library at that position."),
            Some(Err(e)) => debugln!("[instance] Could not load the library object: {}", e),
            Some(Ok(loaded)) => {
                let loaded = Rc::new(loaded);
                debugln!("[instance] Loaded {} once.", loaded.path());

                match Instance::new(Rc::clone(&loaded), Rc::clone(&datarefs)) {
                    Err(e) => debugln!("[instance] First instance refused: {}", e),
                    Ok(first) => {
                        // Spawn a second instance from the first one's parts: the
                        // same object reference and the same dataref set, so no
                        // second load and one shared float-block layout.
                        let second = Instance::new(
                            first.object().expect("a single-object instance"),
                            first.datarefs(),
                        );
                        instances.push(first);
                        match second {
                            Err(e) => debugln!("[instance] Second instance refused: {}", e),
                            Ok(second) => instances.push(second),
                        }
                        debugln!("[instance] Registered {} instance(s).", instances.len());
                        object = Some(loaded);
                    }
                }
            }
        }

        #[cfg(feature = "xplm440")]
        let camera_group = object.as_ref().and_then(|object| {
            // The 4.4.0 superset: several objects with fixed relative offsets,
            // one shared dataref list, and a chosen coordinate space.
            let options = InstanceOptions {
                objects: vec![
                    InstanceObject {
                        object: Rc::clone(object),
                        offset: Vector3::new(0.0, 0.0, 0.0),
                        orientation: EulerAngles::new(0.0, 0.0, 0.0),
                    },
                    InstanceObject {
                        object: Rc::clone(object),
                        offset: Vector3::new(0.0, 1.5, 0.0),
                        // The same object, one above the other, rolled 90 degrees
                        // (heading and pitch first, then roll - see `EulerAngles`).
                        orientation: EulerAngles::new(0.0, 0.0, 90.0),
                    },
                ],
                datarefs: Rc::clone(&datarefs),
                coordinate_space: CoordinateSpace::Camera,
                ..Default::default()
            };
            match Instance::new_ex(&options) {
                Ok(group) => {
                    debugln!(
                        "[instance] Also registered a {}-object camera-space group.",
                        group.objects().len()
                    );
                    Some(group)
                }
                Err(e) => {
                    debugln!("[instance] Camera-space group refused: {}", e);
                    None
                }
            }
        });

        let mut flight_loop = FlightLoop::new(InstanceWatcher {
            _object: object,
            instances,
            datarefs,
            ticks: 0,
        });
        flight_loop.schedule_immediate();

        Ok(InstancePlugin {
            _flight_loop: flight_loop,
            #[cfg(feature = "xplm440")]
            _camera_group: camera_group,
            _phase: phase,
        })
    }

    fn info(&self) -> PluginInfo {
        PluginInfo {
            name: String::from("Rust XPLM Instancing Example"),
            signature: String::from("org.samcrow.xplm.examples.instance"),
            description: String::from(
                "Registers one object as two instances and animates them without drawing",
            ),
        }
    }
}

xplane_plugin!(InstancePlugin);
