extern crate xplm;

use std::time::Duration;

use xplm::flight_loop::{FlightLoop, FlightLoopCallback, LoopState};
use xplm::geometry::{GeoPos3, Vector3};
use xplm::graphics;
use xplm::plugin::{Plugin, PluginInfo};
use xplm::{debugln, xplane_plugin};

/// How often to report, and how many reports the example makes before it stops
/// its flight loop.
const REPORT_EVERY: Duration = Duration::from_secs(1);
const REPORTS_TOTAL: u32 = 5;

/// A point in local coordinates, held in single precision the way an
/// `XPLMProbeInfo_t` hit or a `DrawInfo` pose would be. Because the local frame
/// moves with the user's aircraft, this one point is a different place on the
/// planet every second.
const LOCAL_POINT: Vector3<f32> = Vector3 {
    x: 12.5,
    y: -180.25,
    z: 40.0,
};

/// Converts one local point to a geographic position, and back again, reporting
/// what each step gives and what it costs.
struct CoordinatesTracker {
    reports: u32,
}

impl CoordinatesTracker {
    /// local -> world -> local for [`LOCAL_POINT`].
    fn report(&mut self) {
        // The conversions are declared with `double`, so the f32 above has to be
        // widened first. Widening is lossless, which is why it is a plain `From`.
        let local: Vector3<f64> = LOCAL_POINT.into();
        let world: GeoPos3<f64, f64> = graphics::local_to_world(local);
        let (latitude, longitude, elevation) = world.into_tuple();
        debugln!(
            "[coordinates] Local ({}, {}, {}) m is lat {}, lon {}, elev {} m MSL.",
            local.x,
            local.y,
            local.z,
            latitude,
            longitude,
            elevation
        );

        // Storing or displaying the position in single precision is where a
        // conversion can go wrong, so it is fallible: components that `f32`
        // cannot hold are refused instead of quietly turning into an infinity.
        // Any position X-Plane reports fits, so in practice this arm is about
        // catching a bug upstream rather than a legal coordinate.
        let narrow: Result<GeoPos3<f32, f32>, _> = world.try_into();
        match narrow {
            Ok(narrow) => debugln!(
                "[coordinates] As f32: lat {}, lon {}, elev {}.",
                narrow.latitude,
                narrow.longitude,
                narrow.elevation
            ),
            Err(e) => debugln!("[coordinates] Would not fit in f32: {}", e),
        }

        // And the way back. The SDK warns that world coordinates are less
        // precise than local ones, so this is never exact; printing the error is
        // a concrete way to see what that warning costs in a running sim.
        let again = graphics::world_to_local(world);
        debugln!(
            "[coordinates] Round-trip error: {} m (x), {} m (y), {} m (z).",
            again.x - local.x,
            again.y - local.y,
            again.z - local.z
        );

        // Probing and object placement want local coordinates in `f32`, so the
        // way back narrows - fallibly, for the same reason a `GeoPos3` does.
        match Vector3::<f32>::try_from(again) {
            Ok(short) => debugln!(
                "[coordinates] As an f32 local vector again: ({}, {}, {}).",
                short.x,
                short.y,
                short.z
            ),
            Err(e) => debugln!("[coordinates] Local vector would not fit in f32: {}", e),
        }
    }

    /// The rejection the fallible narrowing conversion exists for, on a position
    /// no simulator would ever report.
    fn show_rejection() {
        let impossible = GeoPos3::new(f64::from(f32::MAX) * 2.0, f64::NAN, 0.0);
        let narrow: Result<GeoPos3<f32, f32>, _> = impossible.try_into();
        match narrow {
            Ok(_) => debugln!("[coordinates] Accepted an impossible position - that is a bug."),
            Err(e) => debugln!("[coordinates] Rejected an impossible position: {}", e),
        }
    }
}

impl FlightLoopCallback for CoordinatesTracker {
    fn flight_loop(&mut self, state: &mut LoopState) {
        self.report();

        self.reports += 1;
        if self.reports >= REPORTS_TOTAL {
            debugln!("[coordinates] Done watching the local origin.");
            state.deactivate();
            return;
        }
        state.call_after(REPORT_EVERY);
    }
}

struct CoordinatesPlugin {
    _flight_loop: FlightLoop,
}

impl Plugin for CoordinatesPlugin {
    type Error = std::convert::Infallible;

    fn start() -> Result<Self, Self::Error> {
        CoordinatesTracker::show_rejection();

        let mut flight_loop = FlightLoop::new(CoordinatesTracker { reports: 0 });
        flight_loop.schedule_immediate();

        Ok(CoordinatesPlugin {
            _flight_loop: flight_loop,
        })
    }

    fn info(&self) -> PluginInfo {
        PluginInfo {
            name: String::from("Rust XPLM Coordinate Conversion Example"),
            signature: String::from("org.samcrow.xplm.examples.coordinates"),
            description: String::from(
                "Converts local scene coordinates to latitude/longitude/elevation and back",
            ),
        }
    }
}

xplane_plugin!(CoordinatesPlugin);
