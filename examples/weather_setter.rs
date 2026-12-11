extern crate xplm;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use xplm::command::{CommandCreateError, CommandHandler, OwnedCommand};
use xplm::flight_loop::{FlightLoop, FlightLoopCallback, LoopPhase, LoopState};
use xplm::plugin::{Plugin, PluginInfo};
use xplm::weather::{self, CloudLayer, WeatherInfo, WindLayer};
use xplm::{debugln, xplane_plugin};

/// The airport whose weather this example takes over. Its identifier must exist in
/// the simulator's airport database.
const AIRPORT: &str = "KBOS";

/// How often the dormant flight loop wakes up to look for a request. The SDK's
/// "not per-frame" rule is about the weather calls themselves, which happen only
/// when something has changed.
const POLL_IDLE: Duration = Duration::from_millis(500);

/// What the plugin wants the simulator's weather to become.
#[derive(Debug, PartialEq, Eq, Copy, Clone)]
enum Pending {
    /// Nothing is waiting.
    Nothing,
    /// Start using the custom report.
    Apply,
    /// Stop using it, so other sources apply again.
    Clear,
}

/// The command handler, which only records a request.
///
/// Writing weather from here would be the wrong call site: the SDK asks for the
/// pre-flight-loop callback. The toggle flips state that the flight loop consumes.
struct WeatherToggle {
    pending: Rc<RefCell<Pending>>,
}

impl CommandHandler for WeatherToggle {
    fn command_begin(&mut self) {
        let mut pending = self.pending.borrow_mut();
        *pending = match *pending {
            Pending::Apply => Pending::Clear,
            _ => Pending::Apply,
        };
        debugln!("[weather] Requested {:?} over {}.", *pending, AIRPORT);
    }
}

/// The pre-flight-loop callback that performs the requested weather write.
struct WeatherSetter {
    pending: Rc<RefCell<Pending>>,
}

impl FlightLoopCallback for WeatherSetter {
    fn flight_loop(&mut self, state: &mut LoopState) {
        let request = std::mem::replace(&mut *self.pending.borrow_mut(), Pending::Nothing);
        match request {
            Pending::Nothing => {}
            Pending::Apply => {
                // `batch_with` opens the batch, hands the closure a borrow it cannot
                // keep, and ends the batch before it returns - so no path through
                // here, panic included, can leave the simulator waiting for an end
                // call, which is what would throw the whole batch away.
                weather::batch_with(right_now(), |update| {
                    update.set_at_airport(AIRPORT, &custom_report());
                });
                debugln!("[weather] Applied a custom report over {}.", AIRPORT);
            }
            Pending::Clear => {
                weather::batch_with(right_now(), |update| {
                    // Erasing hands the airport back to the other sources (downloaded
                    // METARs included); it does not mean "clear skies".
                    update.erase_at_airport(AIRPORT);
                });
                debugln!("[weather] Erased this plugin's weather for {}.", AIRPORT);
            }
        }
        state.call_after(POLL_IDLE);
    }
}

/// Both writes below want to take effect at once: they happen because the user asked
/// for them, not in time for the next scheduled weather update.
fn right_now() -> weather::WeatherUpdateOptions {
    weather::WeatherUpdateOptions {
        update_immediately: true,
        ..Default::default()
    }
}

/// A low, damp layer with a wind that veers with altitude.
fn custom_report() -> WeatherInfo {
    let mut info = WeatherInfo {
        temperature_alt_c: 15.0,
        dewpoint_alt_c: 12.0,
        // QNH left at 0 so the simulator uses the sea-level pressure below.
        pressure_alt_pa: 0.0,
        pressure_sl_pa: 101_325.0,
        visibility_m: 1_200.0,
        precip_rate: 0.3,
        // 4.2 fields: how far sideways and upward this report reaches.
        radius_nm: weather::DEFAULT_WXR_RADIUS_NM,
        max_altitude_msl_ft: 8_000.0,
        // The temperature and dewpoint levels stay `None`, which is how they come
        // out of `Default`: only the two ground-level values above are sent, and the
        // simulator grades the atmosphere between them and the tropopause. Name a
        // level only when the report really knows that altitude.
        ..Default::default()
    };

    info.wind_layers[0] = Some(WindLayer {
        alt_msl_m: 10.0,
        speed_mps: 4.0,
        direction_deg: 310.0,
        gust_mps: 9.0,
        shear_deg: 20.0,
        turbulence: 0.2,
    });
    info.wind_layers[1] = Some(WindLayer {
        alt_msl_m: 1_000.0,
        speed_mps: 9.0,
        direction_deg: 290.0,
        ..Default::default()
    });
    // Every higher slot stays `None` - which is how a default `WeatherInfo` starts
    // out - so the simulator keeps its own wind above 1 km instead of being told
    // those layers are empty.

    // `cloud_type` is the same float enum the weather datarefs use; its values are
    // documented in X-Plane's dataref reference rather than by the weather API, so
    // the example leaves the simulator's default alone and shapes the layer only.
    info.cloud_layers[0] = Some(CloudLayer {
        cloud_type: 0.0,
        coverage: 0.9,
        alt_top_msl_m: 900.0,
        alt_base_msl_m: 300.0,
    });

    info
}

struct WeatherPlugin {
    // Dropped last so the loop cannot outlive the state it reads.
    _toggle: OwnedCommand,
    _setter: FlightLoop,
}

impl Plugin for WeatherPlugin {
    type Error = CommandCreateError;

    fn start() -> Result<Self, Self::Error> {
        let pending = Rc::new(RefCell::new(Pending::Nothing));

        let toggle = OwnedCommand::new(
            "org.samcrow.xplm.example/weather_toggle",
            "Toggle this plugin's weather over Boston",
            WeatherToggle {
                pending: Rc::clone(&pending),
            },
        )?;

        // BeforeFlightModel is what the SDK asks for from the weather APIs.
        let mut setter =
            FlightLoop::new_with_phase(LoopPhase::BeforeFlightModel, WeatherSetter { pending });
        setter.schedule_immediate();

        Ok(WeatherPlugin {
            _toggle: toggle,
            _setter: setter,
        })
    }

    fn info(&self) -> PluginInfo {
        PluginInfo {
            name: String::from("Rust XPLM Weather Example"),
            signature: String::from("org.samcrow.xplm.examples.weather_setter"),
            description: String::from(
                "Sets and erases a custom weather report over an airport in batches",
            ),
        }
    }
}

xplane_plugin!(WeatherPlugin);
