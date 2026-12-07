extern crate xplm;

use std::cell::RefCell;
use std::rc::Rc;

use xplm::flight_loop::{FlightLoop, FlightLoopCallback, LoopState};
use xplm::geometry::{EulerAngles, Vector3};
use xplm::plugin::{Plugin, PluginInfo};
use xplm::scenery::{self, DrawInfo, Object, ObjectError, Probe, ProbeError, ProbeType};
use xplm::{debugln, xplane_plugin};

/// Where to ask the scenery library for objects, and where to report magnetic
/// variation for. Library packages may restrict their objects to regions, so a
/// lookup must name where the objects will actually be used; reading
/// `sim/aircraft/view/acf_lat`/`acf_lon` would be the dynamic version of these
/// constants.
const LOOKUP_LATITUDE: f32 = 47.45;
const LOOKUP_LONGITUDE: f32 = -122.31;
const LOOKUP_VIRTUAL_PATH: &str = "/airport/objects/*";

/// How long to hold a loaded object before releasing it, in flight-loop calls.
const HOLD_LOOPS: u32 = 300;

/// Where to probe the terrain, in local coordinates: 300 m up and 100 m ahead
/// of the aircraft, so what we find is the ground (or water) below it.
const PROBE_POINT: Vector3<f32> = Vector3 {
    x: 0.0,
    y: 300.0,
    z: -100.0,
};

/// Shared between the load callback and the flight loop: the callback may run
/// long after `start()` has returned, so the `Object` is handed over through a
/// reference-counted slot instead of being borrowed from the plugin. Holding an
/// `Object` here is what keeps the reference alive; clearing the slot releases
/// it, and the object is purged once nothing else uses it either.
type SharedObject = Rc<RefCell<Option<Object>>>;

/// Reports the async load landing, probes the terrain once, then releases the
/// object after a few seconds.
struct SceneryWatcher {
    object: SharedObject,
    /// Created once and reused. Probes cache their queries, and the SDK advises
    /// reusing them instead of allocating one per point or probing every frame.
    probe: Option<Probe>,
    ticks: u32,
    reported: bool,
    probed: bool,
}

impl SceneryWatcher {
    /// One probe of the terrain ahead of the aircraft, demonstrating hit mapping
    /// and the difference between a miss and an API error.
    fn probe_terrain(&mut self) {
        self.probed = true;
        let Some(probe) = self.probe.as_ref() else {
            debugln!("[scenery] The simulator would not give us a terrain probe.");
            return;
        };

        match probe.probe(PROBE_POINT) {
            Ok(hit) => debugln!(
                "[scenery] Probed ({}, {}, {}): ground at y={}, surface normal y={}, \
                 terrain velocity ({}, {}, {}), {}",
                PROBE_POINT.x,
                PROBE_POINT.y,
                PROBE_POINT.z,
                hit.location.y,
                hit.normal.y,
                hit.velocity.x,
                hit.velocity.y,
                hit.velocity.z,
                if hit.on_water { "water" } else { "land" }
            ),
            Err(ProbeError::Missed) => debugln!("[scenery] No terrain under that point."),
            Err(e) => debugln!("[scenery] Probe call rejected: {}", e),
        }
    }

    /// Shows the pose a placement API would take, and the two flavors of
    /// magnetic conversion: headings at the aircraft's position, declination at
    /// an arbitrary one.
    fn report_pose_and_headings(&self, object: &Object) {
        debugln!("[scenery] Object ready: {}", object.path());
        // The pose any object-placing API takes, including `instance`'s:
        // a position and an orientation, both in the crate's shared geometry
        // types. Turning right by heading puts the object due east.
        let pose = DrawInfo::new(
            Vector3::new(0.0, 0.0, -100.0),
            EulerAngles::new(90.0, 0.0, 0.0),
        );
        debugln!(
            "[scenery] Would place it at ({}, {}, {}) with heading {} true.",
            pose.position.x,
            pose.position.y,
            pose.position.z,
            pose.orientation.heading
        );

        let magnetic = scenery::deg_true_to_magnetic(pose.orientation.heading);
        let round_trip = scenery::deg_magnetic_to_true(magnetic);
        debugln!(
            "[scenery] Heading {} true is {} magnetic (and {} again in true).",
            pose.orientation.heading,
            magnetic,
            round_trip
        );
        debugln!(
            "[scenery] Declination at ({}, {}) is {} degrees.",
            LOOKUP_LATITUDE,
            LOOKUP_LONGITUDE,
            scenery::magnetic_variation(f64::from(LOOKUP_LATITUDE), f64::from(LOOKUP_LONGITUDE))
        );
    }
}

impl FlightLoopCallback for SceneryWatcher {
    fn flight_loop(&mut self, state: &mut LoopState) {
        if !self.probed {
            self.probe_terrain();
        }

        let borrowed = self.object.borrow();
        let Some(object) = borrowed.as_ref() else {
            // Still loading (or the load failed); check again next loop.
            state.call_next_loop();
            return;
        };

        if !self.reported {
            self.reported = true;
            self.report_pose_and_headings(object);
        }

        self.ticks += 1;
        if self.ticks >= HOLD_LOOPS {
            // Releasing the object only needs the handle to go away; dropping
            // the `Object` is what calls `XPLMUnloadObject`.
            drop(borrowed);
            *self.object.borrow_mut() = None;
            debugln!("[scenery] Released the object after {} loops.", self.ticks);
            state.deactivate();
            return;
        }
        state.call_next_loop();
    }
}

struct SceneryPlugin {
    _flight_loop: FlightLoop,
}

impl Plugin for SceneryPlugin {
    type Error = std::convert::Infallible;

    fn start() -> Result<Self, Self::Error> {
        let object: SharedObject = Rc::default();

        match scenery::lookup_objects(LOOKUP_VIRTUAL_PATH, LOOKUP_LATITUDE, LOOKUP_LONGITUDE) {
            Err(ObjectError::InvalidPath(e)) => {
                debugln!("[scenery] Bad virtual path: {}", e);
            }
            Err(e) => debugln!("[scenery] Library lookup failed: {}", e),
            Ok(paths) => {
                // The lookup already enumerated everything; the `Vec` is just
                // what it found, so all we decide is what to do with it.
                debugln!("[scenery] Library matched {} object path(s).", paths.len());
                for path in &paths {
                    debugln!("[scenery]   candidate: {}", path);
                }
                let candidate = paths.iter().find(|path| path.ends_with(".obj"));

                match candidate {
                    None => debugln!("[scenery] No .obj in the library at this position."),
                    Some(path) => {
                        let sink = Rc::clone(&object);
                        debugln!("[scenery] Loading {} in the background...", path);
                        // Async so a large object does not stall the sim on the
                        // thread that called `start()`. The closure must be
                        // `'static`: the crate holds it until delivery, and the
                        // load cannot be cancelled.
                        let started = scenery::Object::load_async(
                            path,
                            move |result: Result<Object, ObjectError>| match result {
                                Ok(object) => {
                                    debugln!("[scenery] Loaded: {}", object.path());
                                    *sink.borrow_mut() = Some(object);
                                }
                                Err(e) => debugln!("[scenery] Load failed: {}", e),
                            },
                        );
                        if let Err(e) = started {
                            debugln!("[scenery] Could not start the load: {}", e);
                        }
                    }
                }
            }
        }

        let mut flight_loop = FlightLoop::new(SceneryWatcher {
            object,
            probe: Probe::new(ProbeType::Y),
            ticks: 0,
            reported: false,
            probed: false,
        });
        flight_loop.schedule_immediate();

        Ok(SceneryPlugin {
            _flight_loop: flight_loop,
        })
    }

    fn info(&self) -> PluginInfo {
        PluginInfo {
            name: String::from("Rust XPLM Scenery Example"),
            signature: String::from("org.samcrow.xplm.examples.scenery"),
            description: String::from(
                "Loads a scenery-library object asynchronously and probes the terrain",
            ),
        }
    }
}

xplane_plugin!(SceneryPlugin);
