extern crate xplm;

use xplm::command::{CommandCreateError, CommandHandler, OwnedCommand};
use xplm::flight::{self, InitError};
use xplm::plugin::{Plugin, PluginInfo};
use xplm::{debugln, xplane_plugin};

/// Minimal flight configuration from the X-Plane Flight Initialization API
/// article; starts the default 737 at a ramp position in Portland.
const FLIGHT_JSON: &str = r#"{
    "ramp_start": {
        "airport_id": "KPDX",
        "ramp": "A1"
    },
    "aircraft": {
        "path": "Aircraft/Laminar Research/Boeing 737-800/b738.acf"
    },
    "local_time": { "day_of_year": 150, "time_in_24_hours": 14.5 },
    "engine_status": { "all_engines": { "running": true } }
}"#;

/// Handler for the example command; re-inits the flight when triggered.
struct InitFlightHandler;

impl CommandHandler for InitFlightHandler {
    fn command_begin(&mut self) {
        debugln!("[flight_init] Initializing flight...");
        // A command handler is one of the few contexts where calling
        // `init_flight` is legal, which is why this unsafe call is sound.
        let result = unsafe { flight::init_flight(FLIGHT_JSON) };
        report(result);
    }
}

#[cfg(feature = "flight_config")]
fn build_with_typed_config() -> Result<(), InitError> {
    use xplm::flight::config::{
        Aircraft, EngineGroup, EngineStatus, FlightConfig, RampStart, StartLocation, TimeConfig,
        TimeOfDay,
    };

    // The same flight as FLIGHT_JSON above, built from typed values.
    let cfg = FlightConfig {
        aircraft: Some(Aircraft {
            path: "Aircraft/Laminar Research/Boeing 737-800/b738.acf".into(),
            livery: None,
        }),
        start: Some(StartLocation::Ramp(RampStart {
            airport_id: "KPDX".into(),
            ramp: "A1".into(),
        })),
        engine_status: Some(EngineStatus {
            all_engines: EngineGroup { running: true },
        }),
        time: Some(TimeConfig::LocalTime(TimeOfDay {
            day_of_year: 150,
            time_in_24_hours: 14.5,
        })),
        ..Default::default()
    };
    // Same safety contract as `flight::init_flight`: command handler context.
    unsafe { cfg.init_flight() }
}

fn report(result: Result<(), InitError>) {
    match result {
        Ok(()) => debugln!("[flight_init] Flight initialized."),
        Err(e) => debugln!(
            "[flight_init] Flight init failed: {} (see the error callback)",
            e
        ),
    }
    // With the `flight_config` feature, also demonstrate the typed path.
    #[cfg(feature = "flight_config")]
    if let Err(e) = build_with_typed_config() {
        debugln!("[flight_init] Typed config init failed: {}", e);
    }
}

struct FlightInitPlugin {
    /// Command appears in the X-Plane UI/keystroke assigners as
    /// "Rust Example: Reinitialize Flight".
    _command: OwnedCommand,
}

impl Plugin for FlightInitPlugin {
    type Error = CommandCreateError;

    fn start() -> Result<Self, Self::Error> {
        let command = OwnedCommand::new(
            "org.samcrow.xplm.examples/init_flight",
            "Rust Example: Reinitialize Flight",
            InitFlightHandler,
        )?;
        Ok(FlightInitPlugin { _command: command })
    }

    fn info(&self) -> PluginInfo {
        PluginInfo {
            name: String::from("Rust XPLM Flight Init Example"),
            signature: String::from("org.samcrow.xplm.examples.flight_init"),
            description: String::from(
                "Reinitializes the flight from a JSON configuration via a command",
            ),
        }
    }
}

xplane_plugin!(FlightInitPlugin);
