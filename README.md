# X-Plane plugin APIs for Rust

[![Crates.io Version](https://img.shields.io/crates/v/xplm.svg)](https://crates.io/crates/xplm)
[![Documentation](https://docs.rs/xplm/badge.svg)](https://docs.rs/xplm)
[![License](https://img.shields.io/crates/l/xplm.svg)](https://github.com/rust-xplm/rust-xplm#license)

## Purpose

**Rust XPLM** provides a convenient interface for X-Plane plugin development in the Rust programming language for all
platforms.

This crate uses the [X-Plane SDK](https://developer.x-plane.com/sdk/) and
supports the following SDK versions via cargo feature flags:

- XPLM 4.4.0, which is the default (X-Plane 12.4.4 or newer)
- XPLM 4.3.0 (X-Plane 12.4.0 or newer)
- XPLM 4.2.0 (X-Plane 12.3.0 or newer)
- XPLM 4.1.0 (X-Plane 12.1.0 or newer)

See **Features** below for more details.

## Status

The library may not expose all functions and capabilities of the X-Plane
SDK. If you find a particular feature you'd like to see added, please
open an issue or submit a pull request with the implementation.

Features that are implemented include the following major XPLM functions:

- [x] Compiles and is callable from X-Plane
- [x] Debug logging to the console / log file
- [x] DataRef reading and writing
- [x] Commands
- [x] GUI
- [x] Drawing

## Example

Some more examples can be found in the `examples/` directory.

This small snippet is the minimal boilerplate needed to make your plugin compile.

```rust
extern crate xplm;

use xplm::plugin::{Plugin, PluginInfo};
use xplm::{debugln, xplane_plugin};

struct MinimalPlugin;

impl Plugin for MinimalPlugin {
    type Error = std::convert::Infallible;

    fn start() -> Result<Self, Self::Error> {
        // The following message should be visible in the developer console and the Log.txt file
        debugln!("Hello, World! From the Minimal Rust Plugin");
        Ok(MinimalPlugin)
    }

    fn info(&self) -> PluginInfo {
        PluginInfo {
            name: String::from("Minimal Rust Plugin"),
            signature: String::from("org.samcrow.xplm.examples.minimal"),
            description: String::from("A plugin written in Rust"),
        }
    }
}

xplane_plugin!(MinimalPlugin);
```

### Compiling and installing a plugin

```bash
cargo new --lib my-rxplm-project
cd my-rxplm-project
cargo add xplm
```

Then add to `Cargo.toml`:

```toml
[lib]
crate-type = ["cdylib"]
```

Copy minimal example from above into `src/lib.rs`

`cargo build`

Rename `target/debug/my_rxplm_project.dll` to `win.xpl` (or `my_rxplm_project.so` to `lin.xpl`, etc) and copy to the aircraft/scenery/sim plugins folder

> Note: as this crate depends on `xplm-sys`, which utilizes dynamic X-Plane
> binding generation via the [bindgen](https://crates.io/crates/bindgen) crate,
> you must have `libclang` available in your build environment. See
> [bindgen requirements](https://rust-lang.github.io/rust-bindgen/requirements.html#clang)
> for more information.

## Cross-compiling

The [cross](https://github.com/cross-rs/cross) tool may help compile plugins for multiple operating systems/architectures.

## Features

This crate supports configuring various feature flags for additional
capabilities or for supporting older versions of X-Plane:

- The defaults enable features up to XPLM 4.4.0 (X-Plane 12.4.4+).
  This adds a dependency on the `unicode-ident` crate.
- To enable features up to XPLM 4.3.0 (X-Plane 12.4.0+), add the following line to your `Cargo.toml`:
  `xplm = { version = "0.5.1", default-features = false, features = ["xplm430"] }`
- To enable features up to XPLM 4.2.0 (X-Plane 12.3.0+), add the following line to your `Cargo.toml`:
  `xplm = { version = "0.5.1", default-features = false, features = ["xplm420"] }`
- To enable features up to XPLM 4.1.0 (X-Plane 12.1.0+), add the following line to your `Cargo.toml`:
  `xplm = { version = "0.5.1", default-features = false }`
- To enable automatically providing conversions to/from types in the `uom` crate,
  enable the `uom_conv` feature: `xplm = { version = "0.5.1", features = ["uom_conv"] }`
  This adds dependencies on the `uom` and `num` crates.
- To enable numeric dataref validation providers, enable the `number_validation` feature:
  `xplm = { version = "0.5.1", features = ["number_validation"] }`
  This adds a dependency on the `num` crate.
- To enable typed flight-initialization config builders (`flight::config`), enable the
  `flight_config` feature: `xplm = { version = "0.5.1", features = ["flight_config"] }`
  This also enables the `xplm430` feature, and adds dependencies on `serde` and `serde_json` crates.

## License

Licensed under either of

* Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or http://www.apache.org/licenses/LICENSE-2.0)
* MIT license ([LICENSE-MIT](LICENSE-MIT) or http://opensource.org/licenses/MIT)

at your option.

### Contribution

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in the work by you shall
be dual licensed as above, without any additional terms or conditions.
