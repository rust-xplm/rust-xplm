extern crate xplm;

use std::cell::RefCell;
use std::rc::Rc;

use xplm::flight_loop::{FlightLoop, FlightLoopCallback, LoopState};
use xplm::plugin::{Plugin, PluginInfo};
use xplm::scenery::{self, DrawInfo, Object, ObjectError};
use xplm::{debugln, xplane_plugin};

/// Where to ask the scenery library for objects. Library packages may restrict
/// their objects to regions, so this must be where the objects will actually be
/// used; reading `sim/aircraft/view/acf_lat`/`acf_lon` would be the dynamic
/// version of these constants.
const LOOKUP_LATITUDE: f32 = 47.45;
const LOOKUP_LONGITUDE: f32 = -122.31;
const LOOKUP_VIRTUAL_PATH: &str = "/airport/objects/*";

/// How long to hold a loaded object before releasing it, in flight-loop calls.
const HOLD_LOOPS: u32 = 300;

/// Shared between the load callback and the flight loop: the callback may run
/// long after `start()` has returned, so the `Object` is handed over through a
/// reference-counted slot instead of being borrowed from the plugin. Holding an
/// `Object` here is what keeps the reference alive; clearing the slot releases
/// it, and the object is purged once nothing else uses it either.
type SharedObject = Rc<RefCell<Option<Object>>>;

/// Reports the async load landing, shows where the object would be placed, then
/// releases it after a few seconds.
struct ObjectWatcher {
    object: SharedObject,
    ticks: u32,
    reported: bool,
}

impl FlightLoopCallback for ObjectWatcher {
    fn flight_loop(&mut self, state: &mut LoopState) {
        let borrowed = self.object.borrow();
        let Some(object) = borrowed.as_ref() else {
            // Still loading (or the load failed); check again next loop.
            state.call_next_loop();
            return;
        };

        if !self.reported {
            self.reported = true;
            debugln!("[scenery] Object ready: {}", object.path());
            // The pose any object-placing API takes. Instanced drawing is not
            // wrapped yet, so this only shows the carrier type; `instance` will
            // consume it when it lands.
            let pose = DrawInfo {
                x: 0.0,
                y: 0.0,
                z: -100.0,
                pitch: 0.0,
                heading: 90.0,
                roll: 0.0,
            };
            debugln!(
                "[scenery] Would place it at ({}, {}, {}) with heading {}",
                pose.x,
                pose.y,
                pose.z,
                pose.heading
            );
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

        let mut flight_loop = FlightLoop::new(ObjectWatcher {
            object,
            ticks: 0,
            reported: false,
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
                "Looks up a scenery-library object and loads it asynchronously",
            ),
        }
    }
}

xplane_plugin!(SceneryPlugin);
