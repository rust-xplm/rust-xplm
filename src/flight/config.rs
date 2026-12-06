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

//! Typed builders for the flight initialization JSON format
//! (requires the `flight_config` feature).
//!
//! [`FlightConfig`] mirrors the format documented in the
//! [X-Plane Flight Initialization API article][spec] and serializes with
//! `serde` to exactly the JSON accepted by [`init_flight`](super::init_flight)
//! and [`update_flight`](super::update_flight).
//!
//! [spec]: https://developer.x-plane.com/article/flight-initialization-api/

use serde::{Serialize, Serializer};

use super::InitError;

/// A typed flight configuration, serializing to the SDK's JSON format.
///
/// For [`init_flight`](Self::init_flight) the `aircraft` and exactly one
/// `start` location are required by the simulator (the type permits `None`
/// so the same structure can be reused for updates, where all keys are
/// optional); violating that yields [`InitError::Invalid`]. For
/// [`update_flight`](Self::update_flight), all keys are optional and omitted
/// keys leave the ongoing flight's parameters unchanged; `aircraft` and
/// `start` cannot be changed by an update.
#[derive(Debug, Clone, Default, Serialize)]
pub struct FlightConfig {
    /// The user aircraft. Required for a new flight.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aircraft: Option<Aircraft>,
    /// The start location: exactly one variant, required for a new
    /// flight, not changeable via [`update_flight`](Self::update_flight).
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub start: Option<StartLocation>,
    /// Weight and balance configuration.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weight: Option<Weight>,
    /// Whether the engines should be running at start.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engine_status: Option<EngineStatus>,
    /// Weapon loadout (military aircraft).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weapons: Option<Vec<Weapon>>,
    /// System failure configuration.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failures: Option<Failures>,
    /// AI aircraft to spawn.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ai_aircraft: Option<Vec<AiAircraft>>,
    /// An AI aircraft to fly in formation with the user.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub formation_aircraft: Option<Aircraft>,
    /// A runway/flight incursion scenario to set up.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub incursion: Option<Incursion>,
    /// Date and time configuration; at most one variant.
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub time: Option<TimeConfig>,
    /// Weather configuration.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weather: Option<Weather>,
}

impl FlightConfig {
    /// Serialize this configuration and start a new flight with it.
    ///
    /// # Safety
    ///
    /// Identical to [`super::init_flight`]: command handlers, menu handlers,
    /// UI handlers, or the pre-flightmodel processing callback only, on the
    /// main thread; other contexts can cause undefined behavior inside the
    /// simulator.
    pub unsafe fn init_flight(&self) -> Result<(), InitError> {
        let json = serde_json::to_string(self).map_err(|_| InitError::Invalid)?;
        unsafe { super::init_flight(json) }
    }

    /// Serialize this configuration and apply it to the ongoing flight.
    ///
    /// # Safety
    ///
    /// Identical to [`super::update_flight`]: command handlers, menu
    /// handlers, UI handlers, or the pre-flightmodel processing callback
    /// only, on the main thread; other contexts can cause undefined behavior
    /// inside the simulator.
    pub unsafe fn update_flight(&self) -> Result<(), InitError> {
        let json = serde_json::to_string(self).map_err(|_| InitError::Invalid)?;
        unsafe { super::update_flight(json) }
    }
}

/// An aircraft specification.
#[derive(Debug, Clone, Serialize)]
pub struct Aircraft {
    /// Path to the `.acf` file, relative to the X-Plane root directory.
    pub path: String,
    /// Name of the livery subdirectory in the aircraft's `liveries`
    /// folder.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub livery: Option<String>,
}

/// The start location; exactly one variant may be present (enforced by
/// the type). Serializes to the corresponding top-level JSON key.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StartLocation {
    /// Start on a runway (or on final approach to it).
    #[serde(rename = "runway_start")]
    Runway(RunwayStart),
    /// Start at a named ramp position at an airport.
    #[serde(rename = "ramp_start")]
    Ramp(RampStart),
    /// Start on the ground at an arbitrary latitude/longitude.
    #[serde(rename = "lle_ground_start")]
    Ground(GroundStart),
    /// Start in the air at an arbitrary position.
    #[serde(rename = "lle_air_start")]
    Air(AirStart),
    /// Start on or near a boat (carrier/frigate).
    #[serde(rename = "boat_start")]
    Boat(BoatStart),
}

/// Start on a runway.
#[derive(Debug, Clone, Serialize)]
pub struct RunwayStart {
    /// Valid X-Plane airport ID (e.g. `KBOS`).
    pub airport_id: String,
    /// Runway ID at the airport (e.g. `22L`).
    pub runway: String,
    /// If present, start on final approach at this distance (nm) instead
    /// of at the runway threshold. Cannot be combined with `tow_type`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub final_distance_in_nautical_miles: Option<f32>,
    /// How the glider is launched. Cannot be combined with
    /// `final_distance_in_nautical_miles`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tow_type: Option<TowType>,
    /// Tow plane; required if `tow_type` is `Tug`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tow_aircraft: Option<Aircraft>,
}

/// Glider launch method for a runway start.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TowType {
    Tug,
    Winch,
    /// No towing (the default in the simulator if omitted).
    #[serde(rename = "none")]
    NoneTow,
}

/// Start at a named ramp position.
#[derive(Debug, Clone, Serialize)]
pub struct RampStart {
    /// Valid X-Plane airport ID.
    pub airport_id: String,
    /// Name of the ramp start position at the airport (e.g. `B3`).
    pub ramp: String,
}

/// Start on the ground at an arbitrary position.
#[derive(Debug, Copy, Clone, Serialize)]
pub struct GroundStart {
    /// Latitude in degrees (-90..=90).
    pub latitude: f64,
    /// Longitude in degrees (-180..=180).
    pub longitude: f64,
    /// True heading in degrees (0..=360).
    pub heading_true: f32,
}

/// Start in the air at an arbitrary position.
///
/// Exactly one of `speed_in_meters_per_second` / `speed_enum` must be
/// set (the simulator rejects configurations with neither or both).
#[derive(Debug, Copy, Clone, Serialize)]
pub struct AirStart {
    /// Latitude in degrees (-90..=90).
    pub latitude: f64,
    /// Longitude in degrees (-180..=180).
    pub longitude: f64,
    /// Elevation MSL, in meters.
    pub elevation_in_meters: f32,
    /// True heading in degrees (0..=360).
    pub heading_true: f32,
    /// Speed in meters per second.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speed_in_meters_per_second: Option<f32>,
    /// Or a named approach/cruise speed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speed_enum: Option<ApproachSpeed>,
    /// Aircraft pitch in degrees (default: 0).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pitch_in_degrees: Option<f32>,
}

/// Named air-start speeds.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ApproachSpeed {
    ShortFieldApproach,
    NormalApproach,
    Cruise,
}

/// Start on or near a boat.
#[derive(Debug, Clone, Serialize)]
pub struct BoatStart {
    /// Which boat to use.
    pub boat_name: BoatName,
    /// Required for carrier deck starts; not allowed together with
    /// `final_distance_in_nautical_miles`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_position: Option<BoatPosition>,
    /// Latitude/longitude to relocate the boat to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub boat_location: Option<BoatLocation>,
    /// If present, start on final approach at this distance (nm).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub final_distance_in_nautical_miles: Option<f32>,
}

/// Boats available for boat starts.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BoatName {
    Carrier,
    Frigate,
}

/// Positions on a carrier deck.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize)]
pub enum BoatPosition {
    #[serde(rename = "catapult_1")]
    Catapult1,
    #[serde(rename = "catapult_2")]
    Catapult2,
    #[serde(rename = "catapult_3")]
    Catapult3,
    #[serde(rename = "catapult_4")]
    Catapult4,
    Deck,
}

/// A latitude/longitude pair for relocating a boat.
#[derive(Debug, Copy, Clone, Serialize)]
pub struct BoatLocation {
    pub latitude: f64,
    pub longitude: f64,
}

/// Weight and balance configuration.
#[derive(Debug, Clone, Serialize)]
pub struct Weight {
    /// Up to 9 payload station weights, in kilograms.
    pub payload_weight_in_kilograms: Vec<f32>,
    /// 1-9 fuel tank weights, in kilograms.
    pub fueltank_weight_in_kilograms: Vec<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jato_weight_in_kilograms: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slung_load: Option<SlungLoad>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jettisonable_weight_in_kilograms: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shiftable_weight_in_kilograms: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deice_holdover_time_in_minutes: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oxygen_pressure_in_millibars: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deice_fluid_in_liters: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external_fueltank_weight_in_kilograms: Option<Vec<f32>>,
}

/// A slung external load.
#[derive(Debug, Clone, Serialize)]
pub struct SlungLoad {
    /// Path to the `.obj` of the slung load.
    pub path_to_obj: String,
    pub weight_in_kilograms: f32,
}

/// Engine run state at flight start.
#[derive(Debug, Copy, Clone, Serialize)]
pub struct EngineStatus {
    /// The state to apply to all engines.
    pub all_engines: EngineGroup,
}

/// Run state for an engine group.
#[derive(Debug, Copy, Clone, Serialize)]
pub struct EngineGroup {
    /// Whether the engines should be running.
    pub running: bool,
}

/// A weapon on a hardpoint.
#[derive(Debug, Clone, Serialize)]
pub struct Weapon {
    /// Hardpoint index from Plane Maker.
    pub index: i32,
    /// Name of the `.wpn` file (searches the aircraft folder first, then
    /// global).
    pub filename: String,
}

/// System failure configuration.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Failures {
    /// Whether to fix all systems before applying new failures
    /// (default: true).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix_everything: Option<bool>,
    /// Mean time between random failures, in hours (0 = disabled).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mean_time_between_failures_in_hours: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operation_failures: Option<Vec<OperationFailure>>,
}

/// One specific system failure.
#[derive(Debug, Clone, Serialize)]
pub struct OperationFailure {
    /// Failure system name (e.g. `fuel_water`, `inverter0`).
    pub name: String,
    /// How/when the system fails.
    pub status: FailureMode,
    /// Required for the time/speed/altitude failure modes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<f32>,
}

/// Failure modes for a system.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureMode {
    AlwaysWork,
    FailMeanTimeInHours,
    FailExactTimeInHours,
    FailAtSpeedInKnots,
    FailAtAltitudeInFeet,
    FailAtCommandTrigger,
    Inoperative,
}

/// An AI aircraft to spawn.
#[derive(Debug, Clone, Serialize)]
pub struct AiAircraft {
    /// The aircraft to use.
    pub aircraft: Aircraft,
    /// The behavior mission to assign.
    pub mission: AiMission,
}

/// AI aircraft missions.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AiMission {
    Atc,
    CombatTeamRed,
    CombatTeamBlue,
    CombatTeamGreen,
    CombatTeamGold,
}

/// A runway/flight incursion scenario.
#[derive(Debug, Clone, Serialize)]
pub struct Incursion {
    /// The AI aircraft performing the incursion.
    pub aircraft: Aircraft,
    /// What to do with the incursion scenario.
    #[serde(rename = "type")]
    pub incursion_type: IncursionType,
}

/// Incursion scenario operations.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IncursionType {
    FlightIncursion,
    RunwayIncursionArm,
    RunwayIncursionExecute,
    ClearIncursion,
}

/// Date and time configuration; at most one variant may be present
/// (enforced by the type). Serializes to the corresponding top-level JSON
/// key.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TimeConfig {
    /// Use the host system's date and time.
    #[serde(rename = "use_system_time")]
    UseSystemTime(bool),
    /// Local simulator time.
    #[serde(rename = "local_time")]
    LocalTime(TimeOfDay),
    /// GMT time.
    #[serde(rename = "gmt_time")]
    GmtTime(TimeOfDay),
    /// A time-of-day preset.
    #[serde(rename = "time_enum")]
    Preset(TimePreset),
}

/// A day-of-year plus fractional-hours time of day.
#[derive(Debug, Copy, Clone, Serialize)]
pub struct TimeOfDay {
    /// Day of year (0 = January 1).
    pub day_of_year: i32,
    /// Time of day in hours (e.g. 13.5 = 1:30 PM).
    pub time_in_24_hours: f32,
}

/// Time-of-day presets.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TimePreset {
    Day,
    Sunset,
    Evening,
    Night,
}

/// Weather configuration: real-world weather or a scenario.
#[derive(Debug, Clone)]
pub enum Weather {
    /// Use downloaded real-world weather.
    Real,
    /// A weather scenario.
    Scenario(WeatherScenario),
}

impl Serialize for Weather {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Weather::Real => serializer.serialize_str("use_real_weather"),
            Weather::Scenario(scenario) => scenario.serialize(serializer),
        }
    }
}

/// A weather scenario. All fields are required by the SDK when a
/// scenario is given.
#[derive(Debug, Clone, Serialize)]
pub struct WeatherScenario {
    /// A preset or a custom weather definition.
    pub definition: WeatherDefinition,
    pub vertical_speed_in_thermal_in_feet_per_minute: f32,
    pub wave_height_in_meters: f32,
    /// Wave direction, true heading.
    pub wave_direction_in_degrees: f32,
    pub terrain_state: TerrainState,
    pub variation_across_region_percentage: f32,
    pub evolution_over_time_enum: WeatherEvolution,
}

/// Weather scenario definition: preset name or custom definition.
#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
pub enum WeatherDefinition {
    Preset(WeatherPreset),
    Custom(CustomWeather),
}

/// Built-in weather scenario presets.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WeatherPreset {
    VfrFewClouds,
    VfrScattered,
    VfrBroken,
    MarginalVfrOvercast,
    IfrNonPrecision,
    IfrPrecision,
    Convective,
    LargeCellThunderstorm,
}

/// Ground conditions.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TerrainState {
    Dry,
    LightlyWet,
    MediumWet,
    VeryWet,
    LightlyPuddly,
    MediumPuddly,
    VeryPuddly,
    LightlySnowy,
    MediumSnowy,
    VerySnowy,
    LightlyIcy,
    MediumIcy,
    VeryIcy,
    LightlySnowyAndIcy,
    MediumSnowyAndIcy,
    VerySnowyAndIcy,
}

/// How the weather evolves over time.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WeatherEvolution {
    RapidlyImproving,
    Improving,
    GraduallyImproving,
    Static,
    GraduallyDeteriorating,
    Deteriorating,
    RapidlyDeteriorating,
}

/// A custom weather definition, centered on a station position.
#[derive(Debug, Clone, Serialize)]
pub struct CustomWeather {
    pub latitude_in_degrees: f64,
    pub longitude_in_degrees: f64,
    pub elevation_in_meters: f32,
    pub visibility_in_kilometers: f32,
    /// Default: ISA (15°C at MSL).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature_in_degrees_celsius: Option<f32>,
    /// Default: 1013.25.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub altimeter_setting_in_hpa: Option<f32>,
    /// 0.0 to 1.0 (default: 0).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub precipitation_ratio: Option<f32>,
    /// Up to 3 cloud layers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clouds: Option<Vec<CloudLayer>>,
    /// Up to 13 wind layers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wind: Option<Vec<WindLayer>>,
}

/// A cloud layer in a custom weather definition.
#[derive(Debug, Copy, Clone, Serialize)]
pub struct CloudLayer {
    #[serde(rename = "type")]
    pub cloud_type: CloudType,
    /// Coverage ratio, 0.0 to 1.0.
    pub cover_ratio: f32,
    pub bases_in_feet_msl: f32,
    pub tops_in_feet_msl: f32,
}

/// Cloud types (spelling as in the SDK specification).
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CloudType {
    Cirrus,
    Stratus,
    Cumulus,
    Cumulunimbus,
}

/// A wind layer in a custom weather definition.
#[derive(Debug, Copy, Clone, Serialize)]
pub struct WindLayer {
    pub altitude_in_feet_msl: f32,
    pub speed_in_knots: f32,
    pub direction_in_degrees_true: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gust_increase_in_knots: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shear_in_degrees: Option<f32>,
    /// 0.0 to 1.0.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turbulence_ratio: Option<f32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn to_value(cfg: &FlightConfig) -> serde_json::Value {
        serde_json::to_value(cfg).expect("config should serialize")
    }

    #[test]
    fn minimal_start_snapshot() {
        let cfg = FlightConfig {
            aircraft: Some(Aircraft {
                path: "Aircraft/Laminar Research/Boeing 737-800/b738.acf".into(),
                livery: None,
            }),
            start: Some(StartLocation::Ramp(RampStart {
                airport_id: "KPDX".into(),
                ramp: "A1".into(),
            })),
            ..Default::default()
        };
        assert_eq!(
            to_value(&cfg),
            serde_json::json!({
                "aircraft": {
                    "path": "Aircraft/Laminar Research/Boeing 737-800/b738.acf"
                },
                "ramp_start": { "airport_id": "KPDX", "ramp": "A1" }
            })
        );
    }

    #[test]
    fn start_variants_use_spec_keys() {
        let with = |start| FlightConfig {
            start: Some(start),
            ..Default::default()
        };
        for (cfg, key) in [
            (
                with(StartLocation::Runway(RunwayStart {
                    airport_id: "KBOS".into(),
                    runway: "22L".into(),
                    final_distance_in_nautical_miles: None,
                    tow_type: None,
                    tow_aircraft: None,
                })),
                "runway_start",
            ),
            (
                with(StartLocation::Ground(GroundStart {
                    latitude: 42.2,
                    longitude: -72.1,
                    heading_true: 310.0,
                })),
                "lle_ground_start",
            ),
            (
                with(StartLocation::Air(AirStart {
                    latitude: 42.1,
                    longitude: -71.2,
                    elevation_in_meters: 310.0,
                    heading_true: 150.0,
                    speed_in_meters_per_second: Some(120.0),
                    speed_enum: None,
                    pitch_in_degrees: None,
                })),
                "lle_air_start",
            ),
            (
                with(StartLocation::Boat(BoatStart {
                    boat_name: BoatName::Carrier,
                    start_position: Some(BoatPosition::Catapult1),
                    boat_location: None,
                    final_distance_in_nautical_miles: None,
                })),
                "boat_start",
            ),
        ] {
            let v = to_value(&cfg);
            assert!(v.get(key).is_some(), "missing key {}", key);
        }
    }

    #[test]
    fn time_and_weather_shapes() {
        let cfg = FlightConfig {
            time: Some(TimeConfig::LocalTime(TimeOfDay {
                day_of_year: 150,
                time_in_24_hours: 14.5,
            })),
            weather: Some(Weather::Scenario(WeatherScenario {
                definition: WeatherDefinition::Preset(WeatherPreset::VfrScattered),
                vertical_speed_in_thermal_in_feet_per_minute: 200.0,
                wave_height_in_meters: 1.5,
                wave_direction_in_degrees: 180.0,
                terrain_state: TerrainState::Dry,
                variation_across_region_percentage: 50.0,
                evolution_over_time_enum: WeatherEvolution::Static,
            })),
            ..Default::default()
        };
        assert_eq!(
            to_value(&cfg),
            serde_json::json!({
                "local_time": { "day_of_year": 150, "time_in_24_hours": 14.5 },
                "weather": {
                    "definition": "vfr_scattered",
                    "vertical_speed_in_thermal_in_feet_per_minute": 200.0,
                    "wave_height_in_meters": 1.5,
                    "wave_direction_in_degrees": 180.0,
                    "terrain_state": "dry",
                    "variation_across_region_percentage": 50.0,
                    "evolution_over_time_enum": "static"
                }
            })
        );

        let real = FlightConfig {
            time: Some(TimeConfig::Preset(TimePreset::Sunset)),
            weather: Some(Weather::Real),
            ..Default::default()
        };
        assert_eq!(
            to_value(&real),
            serde_json::json!({ "time_enum": "sunset", "weather": "use_real_weather" })
        );
    }

    #[test]
    fn custom_weather_roundtrip() {
        let cfg = FlightConfig {
            weather: Some(Weather::Scenario(WeatherScenario {
                definition: WeatherDefinition::Custom(CustomWeather {
                    latitude_in_degrees: 42.2,
                    longitude_in_degrees: -72.3,
                    elevation_in_meters: 500.0,
                    visibility_in_kilometers: 10.0,
                    temperature_in_degrees_celsius: Some(15.0),
                    altimeter_setting_in_hpa: None,
                    precipitation_ratio: None,
                    clouds: Some(vec![CloudLayer {
                        cloud_type: CloudType::Cumulus,
                        cover_ratio: 0.2,
                        bases_in_feet_msl: 5000.0,
                        tops_in_feet_msl: 8000.0,
                    }]),
                    wind: Some(vec![WindLayer {
                        altitude_in_feet_msl: 3000.0,
                        speed_in_knots: 15.0,
                        direction_in_degrees_true: 260.0,
                        gust_increase_in_knots: Some(10.0),
                        shear_in_degrees: None,
                        turbulence_ratio: Some(0.2),
                    }]),
                }),
                vertical_speed_in_thermal_in_feet_per_minute: 0.0,
                wave_height_in_meters: 0.0,
                wave_direction_in_degrees: 0.0,
                terrain_state: TerrainState::Dry,
                variation_across_region_percentage: 100.0,
                evolution_over_time_enum: WeatherEvolution::Static,
            })),
            ..Default::default()
        };
        let v = to_value(&cfg);
        let def = &v["weather"]["definition"];
        assert!(
            def.is_object(),
            "custom definition must serialize as object"
        );
        assert_eq!(def["clouds"][0]["type"], "cumulus");
        assert_eq!(def["wind"][0]["gust_increase_in_knots"], 10.0);
        assert!(def["wind"][0].get("shear_in_degrees").is_none());
    }

    #[test]
    fn update_allows_empty_config() {
        // Every key optional for updates, omitted keys skipped.
        assert_eq!(to_value(&FlightConfig::default()), serde_json::json!({}));
    }
}
