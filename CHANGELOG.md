# Changelog

## Unreleased

* Added the `scenery` module wrapping `XPLMScenery.h` object loading: `Object`
  is an RAII handle over X-Plane's reference-counted `.obj` files, so the
  `XPLMLoadObject`/`XPLMUnloadObject` pairing the SDK demands is automatic.
  Loads are synchronous (`Object::load`, blocking) or in the background
  (`Object::load_async`, whose callback the crate holds until delivery because
  a load cannot be cancelled). `Object` is deliberately not `Clone` - a second
  reference needs a fallible SDK call - so it is shared with `Rc` or duplicated
  with `try_clone`. `lookup_objects` expands a scenery-library virtual path into
  the `Vec<String>` of paths the library offers at a position, ready to hand to
  `Object::load`. `DrawInfo` and `DrawInfoDouble` (`xplm420`) are the shared
  position/orientation carriers for object placement
* Added the `scenery` example plugin, which looks up a library object and loads
  it asynchronously

* Added the `flight` module wrapping `XPLMPlanes.h` flight initialization:
  `init_flight`/`update_flight` (SDK 4.3.0, `xplm430`) take the
  flight-initialization JSON and map results to a typed `InitError`; both are
  `unsafe` because the SDK's call-site restrictions (command/menu/UI handlers
  or the pre-flightmodel callback only) cannot be checked and violations are
  undefined behavior. The legacy conveniences `set_users_aircraft`,
  `place_user_at_airport` and `place_user_at_location` are also wrapped, all
  three `unsafe` under the same contract (they likewise initialize a flight). A
  new optional `flight_config` feature adds a full typed `serde` builder
  (`flight::config::FlightConfig`) for the JSON configuration, serializing to
  the exact format from the X-Plane Flight Initialization API specification
* Added the `flight_init` example plugin (requires `xplm430`)

* Added the `sound` module wrapping `XPLMSound.h`: `SoundChannel::play` starts
  in-memory PCM16 playback on an `AudioBus` with shared, zero-copy
  `Rc<Vec<u8>>` buffers, an RAII channel handle with liveness tracking
  (finished/stopped channels refuse operations with `SoundError::Closed`),
  3-D position/fade/volume/pitch/cone controls, and an exactly-once
  completion callback that remains valid even when delivered after the handle
  is dropped
* Added the `sound` example plugin (orbiting 3-D beep)

* Switched the xplm-sys dependency to version 0.6.0, now sourced from
  `https://git.hotstart.net/hotstart-public/xplm-sys.git` (master branch)
* Added cumulative X-Plane SDK version features `xplm420`, `xplm430` and
  `xplm440` (each implies the older ones), forwarding to the matching xplm-sys
  features. `xplm440` is enabled by default; APIs up to SDK 4.1.x remain always
  available
* `window`: initialize the fields added to `XPLMCreateWindow_t` in SDK 4.4.0
  (`contentType`, `browserLoadFinishedFunc`, `browserLoadErrorFunc`) when the
  `xplm440` feature is enabled
* CI: added a feature-matrix job to `.forgejo/workflows/ci.yml` that builds
  all targets and runs unit and doc tests on every rung of the SDK feature
  ladder (`--no-default-features`, `xplm420`, `xplm430`, default `xplm440`,
  `--all-features`)
* Fixed the doc examples for `validator::And`, `validator::Or` and the
  `validated::borrowed::ValidatedDataRef` type alias, which use validators from
  the `number_validation` feature, to compile only when that feature is active.
  Doc tests now pass on every CI feature rung

## 0.4.2 - 2024-11-18

* Added `Plugin::receive_message` function, to get messages from X-Plane or other plugins [#22](https://github.com/samcrow/rust-xplm/pull/22)

## 0.4.1 - 2024-04-21

* Added versions module with a wrapper for `XPLMGetVersions`

## 0.4.0 - 2024-03-13

* Updated xplm-sys dependency to 0.5.0
* Changed from the `quick-error` crate to the more maintained derive macro `thiserror` crate
* Implemented the `debug!` and `debugln!` macros (same usage as `print!`/`println!`)
* Marked the `debug()` function as deprecated and changed all usages over to the new macros
* Renamed the examples and adjusted their code
* Shortened the minimal example (easier to understand for newcomers)
* Updated the README again, mainly the example and status

* README badges for easy access to the docs etc.
* Flatten the module structure: e.g. `plugin/mod.rs` into `plugin.rs`
* Some refactoring for readability
* Project formatting
* Updated deprecated code
* Removed editor specific config files

## 0.3.1 - 2020-05-31

* Updated dependency xplm-sys to 0.4.0
* Updated dependency quick-error to 1.2.3
