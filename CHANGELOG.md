# Changelog

## 0.5.1 - 2026-12-17

`GraphicsContext::draw_calls` is now safe. It always checks the index values
of every batch against the mesh's vertices, and an index that fetches outside
them is refused with the new `Error::BatchFetchOutOfRange`, which names the
batch, the index, the offset and the vertex count. Previously the index values
were only checked in debug builds, and that check panicked, which is what made
the call `unsafe` in release builds.

The old behavior moved to `GraphicsContext::draw_calls_unchecked`. It is still
`unsafe`: in release builds it skips the index-value scan, for callers whose
indices come from a known in-range source, such as ImGui's own graphics
backend. Debug builds still run the scan and panic.

## 0.5.0 - 2026-12-15

This release moves the crate onto xplm-sys 0.6.0, which bundles the X-Plane
SDK 4.4.0-r2, and adds cumulative SDK-version features: `xplm420`, `xplm430`
and `xplm440` (the default), each implying the older ones and forwarding to
the matching xplm-sys feature. Everything up to SDK 4.1.x remains always
available; to target an older X-Plane release, disable default features and
enable the highest rung your target supports.

The bulk of the work is new modules covering previously unwrapped SDK
surfaces: `avionics` (cockpit devices), `panel` (the 4.4 panel-graphics
toolkit), `weather` (enhanced weather reads and batched writes), `sound`
(in-memory PCM playback), `scenery` (object loading, terrain probing,
magnetic variation), `instance` (instanced object drawing), `flight`
(flight initialization and user placement, plus an optional
`serde`-based `flight_config` builder), `geometry` (shared vector,
rotation and position types, with optional `uom` conversions), `screen`
(monitor bounds and global mouse queries) and `js` (browser-function
registration shared by browser devices and windows).

`window` was split by content type - OpenGL, panel graphics and browser
- with `Result`-returning constructors, per-type delegates, and browser
page and scripting APIs; the legacy constructors are deprecated. Across
the crate, SDK sentinel values are surfaced as `Option`/`Result` instead
of magic numbers, RAII handles verify main-thread affinity in debug
builds, and documented SDK rules are encoded in the type system.
Breaking changes for 0.4.x users are limited to the re-typed command
references and the deprecated window constructors.

Example plugins cover the new surface end to end - from the minimal
boilerplate through avionics gauges and browser devices, a G1000-style
panel-graphics instrument, weather control, sound, scenery and instanced
drawing - and CI now builds and tests every rung of the SDK feature ladder
on stable and beta. `cargo doc` is warning-free at every feature level.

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
